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

/// The longest a running program may take over files handed to it; a converted
/// one is slow.
const OPENING: Duration = Duration::from_secs(600);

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
    } else if Path::new("data/docs").is_dir()
        && source_checkout(Path::new("."), &std::env::current_exe()?)
    {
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

/// `./data` is used only in the source folder this program was built in: any
/// other folder with a `data/docs` in it may hold someone else's books and
/// settings.
fn source_checkout(folder: &Path, program: &Path) -> bool {
    folder.join("Cargo.toml").is_file()
        && folder
            .join("target")
            .canonicalize()
            .is_ok_and(|target| program.starts_with(target))
}

/// One request to the program that has the port; its whole answer.
fn ask_running(
    port: u16,
    line: &str,
    headers: &str,
    body: &str,
    patience: Duration,
) -> std::io::Result<String> {
    let mut s = TcpStream::connect(("127.0.0.1", port))?;
    s.set_read_timeout(Some(patience))?;
    write!(
        s,
        "{line} HTTP/1.1\r\nHost: localhost:{port}\r\n{headers}Content-Length: {}\r\nConnection: close\r\n\r\n{body}",
        body.len()
    )?;
    let mut out = String::new();
    s.read_to_string(&mut out)?;
    Ok(out)
}

fn already_running(port: u16) -> bool {
    ask_running(port, "GET /api/ping", "", "", Duration::from_secs(2))
        .is_ok_and(|r| r.ends_with("vocalink"))
}

/// A POST to the running VocalInk, showing the secret it left for us.
fn tell_running(a: &Args, path: &str, body: &str) -> Result<serde_json::Value> {
    let key = std::fs::read_to_string(a.data.join(SESSION)).unwrap_or_default();
    let headers = format!(
        "x-vocalink: 1\r\nCookie: vocalink-{}={}\r\nContent-Type: application/json\r\n",
        a.port,
        key.trim()
    );
    let reply = ask_running(a.port, &format!("POST {path}"), &headers, body, OPENING)?;
    let (head, body) = reply.split_once("\r\n\r\n").context("no answer")?;
    if !head.starts_with("HTTP/1.1 200") {
        bail!("the running VocalInk refused; is it using another folder?");
    }
    Ok(serde_json::from_str(body)?)
}

/// What a second start does: the running program opens the files, and a browser
/// is opened at it. Nothing is written here.
fn join_running(a: &Args, url: &str, own_window: bool) -> Result<()> {
    let handed = if a.rest.is_empty() {
        Ok(())
    } else {
        // It runs in another folder, so it needs whole paths.
        let paths: std::io::Result<Vec<_>> = a.rest.iter().map(std::path::absolute).collect();
        serde_json::to_string(&paths?)
            .map_err(anyhow::Error::from)
            .and_then(|body| tell_running(a, "/api/files/hand", &body))
            .map(drop)
            .context("the running VocalInk did not take the file; open it from there")
    };
    if a.open && !own_window {
        match tell_running(a, "/api/code", "") {
            Ok(reply) => {
                let code = reply["code"].as_str().unwrap_or_default();
                open_browser(&format!("{url}/?k={code}"));
            }
            // A browser that was here before still gets in.
            Err(e) => {
                eprintln!("{e:#}");
                open_browser(url);
            }
        }
    }
    handed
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
            return join_running(&a, &url, own_window);
        }
        Err(e) => return Err(e).context(format!("port {} is taken", a.port)),
    };
    let token = web::secret()?;
    let store = store::Store::open(&a.data)?;
    // For a second start, which opens the browser at this running program. The
    // folder can only be read by the user.
    store::write_atomic(&a.data.join(SESSION), token.as_bytes())?;
    let settings = settings::Settings::open(&a.data);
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
        codes: Default::default(),
        quit: Default::default(),
    });
    println!(
        "VocalInk: {url}/?k={token}   (documents in {})",
        a.data.display()
    );
    // The browser's address can be read by others: a code that works once.
    let page = format!("{url}/?k={}", app.codes.issue()?);
    let quit = app.clone();
    #[cfg(target_os = "macos")]
    let opener = app.clone();
    // Reading them may take a converter many seconds; the page asks for them
    // until they are there.
    let (files, reader) = (paths(&a.rest), app.clone());
    std::thread::spawn(move || reader.store.open_pending(&files));
    let router = web::router(app).into_make_service_with_connect_info::<std::net::SocketAddr>();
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
        let open = move |files: Vec<PathBuf>| opener.store.open_pending(&files);
        return vocalink::window::run(runtime, server, url, page, requests, Arc::new(open));
    }
    if a.open {
        open_browser(&page);
    }
    runtime.block_on(server)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_source_folder_of_the_program_has_its_data_next_to_it() {
        let dir = std::env::temp_dir().join(format!("vocalink-src-{}", std::process::id()));
        std::fs::create_dir_all(dir.join("target/release")).unwrap();
        let program = dir.canonicalize().unwrap().join("target/release/vocalink");
        assert!(!source_checkout(&dir, &program), "no Cargo.toml");
        std::fs::write(dir.join("Cargo.toml"), "").unwrap();
        assert!(source_checkout(&dir, &program));
        assert!(!source_checkout(&dir, Path::new("/usr/bin/vocalink")));
        std::fs::remove_dir_all(dir).unwrap();
    }
}
