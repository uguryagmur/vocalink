use anyhow::{bail, Context, Result};
use std::{
    io::{Read, Write},
    net::TcpStream,
    path::{Path, PathBuf},
    sync::Arc,
    time::{Duration, Instant},
};
use vocalink::{
    assistant, dialogs, models, net, sandbox, settings, speech::stt, store, web, worker,
};

const USAGE: &str = "usage:
  vocalink [--port N] [--data DIR] [--models DIR] [--browser] [--no-open] [FILE...]
  vocalink transcribe [--models DIR] MODEL-ID LANG FILE.wav...   (prints file, ms, text)
  vocalink models                                (every model on offer, as JSON)
  vocalink stt-worker [--models DIR] [--probe]   (used by the app itself)";

/// The file with the running program's secret, in the data folder.
const SESSION: &str = "session";

struct Args {
    port: u16,
    data: PathBuf,
    models: PathBuf,
    exports: PathBuf,
    /// Use the web browser instead of the app's own window (always so on Linux).
    browser: bool,
    open: bool,
    rest: Vec<String>,
}

fn args() -> Result<Args> {
    // On a Mac the books go in the home folder itself: iCloud Drive can sync
    // Documents and Desktop, and these should stay on this computer.
    let home = PathBuf::from(std::env::var_os("HOME").context("HOME is not set")?);
    let (data, models, exports) = if cfg!(target_os = "macos") {
        (
            home.join("VocalInk"),
            Some(home.join("Library/Application Support/VocalInk/models")),
            Some(home.join("Downloads")),
        )
    } else if Path::new("data/docs").is_dir() {
        // The folder of the source, where it was before there were packages.
        (PathBuf::from("data"), None, None)
    } else {
        let downloads = Some(home.join("Downloads")).filter(|d| d.is_dir());
        (home.join("VocalInk"), None, downloads)
    };
    let mut a = Args {
        port: 8737,
        data,
        models: PathBuf::new(),
        exports: PathBuf::new(),
        browser: false,
        open: true,
        rest: Vec::new(),
    };
    let mut models = models;
    let mut it = std::env::args().skip(1);
    while let Some(arg) = it.next() {
        match arg.as_str() {
            "--port" => a.port = it.next().context(USAGE)?.parse()?,
            "--data" => a.data = it.next().context(USAGE)?.into(),
            "--models" => models = Some(it.next().context(USAGE)?.into()),
            "--browser" => a.browser = true,
            "--no-open" => a.open = false,
            "-h" | "--help" => {
                println!("{USAGE}");
                std::process::exit(0);
            }
            // Finder may pass a process serial number.
            s if s.starts_with("-psn_") => {}
            _ => a.rest.push(arg),
        }
    }
    a.models = models.unwrap_or_else(|| a.data.join("models"));
    a.exports = exports.unwrap_or_else(|| a.data.join("exports"));
    Ok(a)
}

fn already_running(port: u16) -> bool {
    let ping = || -> std::io::Result<String> {
        let mut s = TcpStream::connect(("127.0.0.1", port))?;
        s.set_read_timeout(Some(Duration::from_secs(2)))?;
        write!(
            s,
            "GET /api/ping HTTP/1.1\r\nHost: localhost:{port}\r\nConnection: close\r\n\r\n"
        )?;
        let mut out = String::new();
        s.read_to_string(&mut out)?;
        Ok(out)
    };
    ping().is_ok_and(|r| r.ends_with("vocalink"))
}

fn open_browser(url: &str) {
    let program = if cfg!(target_os = "macos") {
        "open"
    } else {
        "xdg-open"
    };
    if let Err(e) = std::process::Command::new(program).arg(url).spawn() {
        eprintln!("open {url} yourself ({e})");
    }
}

fn main() -> Result<()> {
    let a = args()?;
    match a.rest.first().map(String::as_str) {
        None => serve(a),
        Some("models") => list_models(),
        Some("transcribe") => {
            offline()?;
            transcribe(a)
        }
        Some("stt-worker") => {
            offline()?;
            if a.rest.get(1).is_some_and(|s| s == "--probe") {
                sandbox::prove_no_network()?;
                println!("blocked");
                return Ok(());
            }
            worker::serve(&a.models)
        }
        // Anything else is a file to open.
        Some(option) if option.starts_with('-') => bail!(USAGE),
        Some(_) => serve(a),
    }
}

/// Opens files named on the command line or by the system; the page asks for
/// them.
fn open_files(store: &store::Store, files: &[PathBuf]) {
    for file in files {
        let opened = store
            .open_file(file)
            .and_then(|(doc, _)| store.add_pending(&doc.id));
        if let Err(e) = opened {
            eprintln!("cannot open {}: {e:#}", file.display());
        }
    }
}

/// Every model as JSON, for the tests and scripts.
/// Error rates in percent by language; null for the assistants, which know all.
fn rates(m: &models::ModelSpec) -> Option<std::collections::BTreeMap<&'static str, f64>> {
    match m.languages {
        models::Languages::Measured(rates) => Some(
            rates
                .iter()
                // 3.23 as an f32 would be printed as 3.2300000191.
                .map(|&(lang, rate)| (lang, (f64::from(rate) * 100.0).round() / 100.0))
                .collect(),
        ),
        models::Languages::All => None,
    }
}

fn list_models() -> Result<()> {
    let list: Vec<_> = models::CATALOG
        .iter()
        .map(|m| {
            let files: Vec<_> = m
                .files
                .iter()
                .map(|f| serde_json::json!({ "path": f.path, "name": f.name(), "bytes": f.bytes, "sha256": f.sha256 }))
                .collect();
            serde_json::json!({
                "id": m.id, "name": m.name, "repo": m.repo, "files": files, "memory": m.memory,
                "languages": rates(m), "needs_gpu": m.needs_gpu, "from_gb": m.from_gb,
                "retired": m.retired, "note": m.note,
                "purpose": if m.purpose == models::Purpose::Speech { "speech" } else { "assistant" },
            })
        })
        .collect();
    println!("{}", serde_json::to_string_pretty(&list)?);
    Ok(())
}

/// For the processes that load a model: no network from here on, or no start.
fn offline() -> Result<()> {
    if let Err(e) = sandbox::cut_network() {
        // The server reads this line and shows it.
        println!("{}", serde_json::json!({ "error": format!("{e:#}") }));
        return Err(e);
    }
    // The engine logs several lines per passage; errors still reach us as values.
    transcribe_cpp::disable_logging();
    Ok(())
}

/// 128 random bits as text.
fn secret() -> Result<String> {
    let mut bytes = [0u8; 16];
    std::fs::File::open("/dev/urandom")?.read_exact(&mut bytes)?;
    Ok(bytes.iter().map(|b| format!("{b:02x}")).collect())
}

fn transcribe(a: Args) -> Result<()> {
    let [_, id, lang, files @ ..] = a.rest.as_slice() else {
        bail!(USAGE);
    };
    let spec = models::spec(id)?;
    let models = models::Models::new(a.models.clone());
    if !models.downloaded(spec) {
        bail!("{} is not downloaded", spec.name);
    }
    let mut engine = stt::Engine::default();
    for file in files {
        let pcm = stt::decode_wav(&std::fs::read(file)?)?;
        let start = Instant::now();
        let text = engine.run(&models.path(spec), &pcm, lang, &[])?;
        println!("{file}\t{}\t{text}", start.elapsed().as_millis());
    }
    Ok(())
}

fn paths(args: &[String]) -> Vec<PathBuf> {
    args.iter().map(PathBuf::from).collect()
}

fn serve(a: Args) -> Result<()> {
    let url = format!("http://localhost:{}", a.port);
    let own_window = cfg!(target_os = "macos") && !a.browser;
    let runtime = tokio::runtime::Runtime::new()?;
    let listener = match runtime.block_on(tokio::net::TcpListener::bind(("127.0.0.1", a.port))) {
        Ok(l) => l,
        Err(e) if already_running(a.port) => {
            println!("VocalInk is already running at {url} ({e})");
            if !a.rest.is_empty() {
                open_files(&store::Store::open(&a.data)?, &paths(&a.rest));
            }
            if a.open && !own_window {
                let key = std::fs::read_to_string(a.data.join(SESSION)).unwrap_or_default();
                open_browser(&format!("{url}/?k={key}"));
            }
            return Ok(());
        }
        Err(e) => return Err(e).context(format!("port {} is taken", a.port)),
    };
    let token = secret()?;
    let store = store::Store::open(&a.data)?;
    // For a second start, which opens the browser at this running program. The
    // folder can only be read by the user.
    store::write_atomic(&a.data.join(SESSION), token.as_bytes())?;
    let settings = settings::Settings::open(&a.data);
    open_files(&store, &paths(&a.rest));
    // The window's dialogs are answered by the thread that draws it.
    #[cfg(target_os = "macos")]
    let (window_dialogs, requests) = dialogs::Window::new();
    #[cfg(target_os = "macos")]
    let dialogs: Box<dyn dialogs::Dialogs> = if own_window {
        Box::new(window_dialogs)
    } else {
        Box::new(dialogs::None)
    };
    #[cfg(not(target_os = "macos"))]
    let dialogs: Box<dyn dialogs::Dialogs> = Box::new(dialogs::Programs);
    let app = Arc::new(web::App {
        store,
        net: net::Net::new(settings.get().network),
        settings,
        dialogs,
        stt: worker::Stt::start(a.models.clone()),
        assistant: assistant::Assistant::new(assistant::program()),
        models: models::Models::new(a.models),
        port: a.port,
        exports: a.exports,
        token: token.clone(),
        quit: Default::default(),
    });
    let page = format!("{url}/?k={token}");
    println!("VocalInk: {page}   (documents in {})", a.data.display());
    let quit = app.clone();
    #[cfg(target_os = "macos")]
    let opener = app.clone();
    let router = web::router(app);
    let server = async move {
        axum::serve(listener, router)
            .with_graceful_shutdown(async move {
                tokio::select! {
                    _ = quit.quit.notified() => {}
                    _ = tokio::signal::ctrl_c() => {}
                }
            })
            .await
    };
    #[cfg(target_os = "macos")]
    if own_window {
        let open = move |files: Vec<PathBuf>| open_files(&opener.store, &files);
        return vocalink::window::run(runtime, server, url, page, requests, Arc::new(open));
    }
    if a.open {
        open_browser(&page);
    }
    runtime.block_on(server)?;
    Ok(())
}
