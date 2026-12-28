mod command_models;
mod commands;
mod doc;
mod docx;
mod judge;
mod models;
mod sandbox;
mod store;
mod stt;
mod threads;
mod tts;
mod web;
#[cfg(target_os = "macos")]
mod window;
mod worker;

use anyhow::{bail, Context, Result};
use std::{
    io::{Read, Write},
    net::TcpStream,
    path::PathBuf,
    sync::Arc,
    time::{Duration, Instant},
};

const USAGE: &str = "usage:
  vocalink [--port N] [--data DIR] [--models DIR] [--browser] [--no-open]
  vocalink transcribe [--models DIR] MODEL-ID LANG FILE.wav...   (prints file, ms, text)
  vocalink stt-worker [--models DIR] [--probe]   (used by the app itself)";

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
    } else {
        (PathBuf::from("data"), None, None)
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
        Some(_) => bail!(USAGE),
    }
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

fn serve(a: Args) -> Result<()> {
    let url = format!("http://localhost:{}", a.port);
    let own_window = cfg!(target_os = "macos") && !a.browser;
    let runtime = tokio::runtime::Runtime::new()?;
    let listener = match runtime.block_on(tokio::net::TcpListener::bind(("127.0.0.1", a.port))) {
        Ok(l) => l,
        Err(e) if already_running(a.port) => {
            println!("VocalInk is already running at {url} ({e})");
            if a.open && !own_window {
                open_browser(&url);
            }
            return Ok(());
        }
        Err(e) => return Err(e).context(format!("port {} is taken", a.port)),
    };
    let token = if own_window { Some(secret()?) } else { None };
    let app = Arc::new(web::App {
        store: store::Store::open(&a.data)?,
        stt: worker::Stt::start(a.models.clone()),
        judge: judge::Judge::new(judge::program()),
        models: models::Models::new(a.models),
        port: a.port,
        exports: a.exports,
        token: token.clone(),
        quit: Default::default(),
    });
    println!("VocalInk: {url}   (documents in {})", a.data.display());
    let quit = app.clone();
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
    if let Some(token) = &token {
        let page = format!("{url}/?k={token}");
        return window::run(runtime, server, url, page);
    }
    if a.open {
        open_browser(&url);
    }
    runtime.block_on(server)?;
    Ok(())
}
