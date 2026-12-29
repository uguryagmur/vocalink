// No black window next to the app on Windows.
#![cfg_attr(windows, windows_subsystem = "windows")]

// The window: part of the program on a Mac and on Windows, another program on
// Linux.
#[cfg(windows)]
#[path = "window.rs"]
mod own_window;
#[cfg(target_os = "linux")]
#[path = "window/remote.rs"]
mod own_window;
#[cfg(target_os = "macos")]
use vocalink::window as own_window;

use anyhow::{bail, Context, Result};
use axum::{
    extract::Request,
    http::{header, HeaderValue},
    middleware::{self, Next},
    response::{IntoResponse, Redirect, Response},
};
use std::{
    fs::{File, TryLockError},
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

/// Locked as long as a VocalInk of this user works in the data folder. Only
/// that one is handed files and our secret: whoever else has the port, another
/// account's VocalInk or a stranger's program, is left alone.
const RUNNING: &str = "running";

/// The file with the port of the program that holds the lock.
const PORT: &str = "port";

/// How long a second start waits for the first, which answers only once its
/// window is there.
const STARTING: Duration = Duration::from_secs(90);

/// In the answer to files handed over, when the running program has a window.
const HAS_WINDOW: &str = "x-vocalink-window";

struct Args {
    port: u16,
    /// The port was asked for: no other one will do.
    fixed_port: bool,
    data: PathBuf,
    models: PathBuf,
    exports: PathBuf,
    /// Where the window keeps its own things.
    window: PathBuf,
    /// Use the web browser instead of the app's own window.
    browser: bool,
    open: bool,
    rest: Vec<String>,
}

/// Where things are kept when nothing else is said.
struct Folders {
    data: PathBuf,
    models: Option<PathBuf>,
    exports: Option<PathBuf>,
    window: PathBuf,
}

fn folder(variable: &str) -> Result<PathBuf> {
    let value = std::env::var_os(variable).filter(|v| !v.is_empty());
    Ok(value
        .with_context(|| format!("{variable} is not set"))?
        .into())
}

/// The documents in the user's folder; what can be downloaded or made again
/// with the other programs' data.
#[cfg(windows)]
fn folders() -> Result<Folders> {
    let home = folder("USERPROFILE")?;
    let local = folder("LOCALAPPDATA")?.join("VocalInk");
    Ok(Folders {
        data: home.join("VocalInk"),
        models: Some(local.join("models")),
        exports: Some(home.join("Downloads")),
        window: local.join("window"),
    })
}

#[cfg(not(windows))]
fn folders() -> Result<Folders> {
    // On a Mac the books go in the home folder itself: iCloud Drive can sync
    // Documents and Desktop, and these should stay on this computer.
    let home = folder("HOME")?;
    let share = folder("XDG_DATA_HOME").unwrap_or_else(|_| home.join(".local/share"));
    let window = share.join("vocalink/window");
    Ok(if cfg!(target_os = "macos") {
        Folders {
            data: home.join("VocalInk"),
            models: Some(home.join("Library/Application Support/VocalInk/models")),
            exports: Some(home.join("Downloads")),
            window,
        }
    } else if Path::new("data/docs").is_dir()
        && source_checkout(Path::new("."), &std::env::current_exe()?)
    {
        // The folder of the source, where it was before there were packages.
        Folders {
            data: PathBuf::from("data"),
            models: None,
            exports: None,
            window,
        }
    } else {
        Folders {
            data: home.join("VocalInk"),
            models: None,
            exports: Some(home.join("Downloads")).filter(|d| d.is_dir()),
            window,
        }
    })
}

fn args() -> Result<Args> {
    let Folders {
        data,
        models,
        exports,
        window,
    } = folders()?;
    let mut a = Args {
        port: 8737,
        fixed_port: false,
        data,
        models: PathBuf::new(),
        exports: PathBuf::new(),
        window,
        browser: false,
        open: true,
        rest: Vec::new(),
    };
    let mut models = models;
    let mut it = std::env::args().skip(1);
    while let Some(arg) = it.next() {
        match arg.as_str() {
            "--port" => {
                a.port = it.next().context(USAGE)?.parse()?;
                a.fixed_port = true;
            }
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
    // Whole paths: a helper in its Windows container starts in another folder.
    if cfg!(windows) {
        a.data = std::path::absolute(&a.data)?;
    }
    a.models = models.unwrap_or_else(|| a.data.join("models"));
    if cfg!(windows) {
        a.models = std::path::absolute(&a.models)?;
    }
    a.exports = exports.unwrap_or_else(|| a.data.join("exports"));
    Ok(a)
}

#[cfg(any(test, not(windows)))]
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
        "{line} HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\n{headers}Content-Length: {}\r\nConnection: close\r\n\r\n{body}",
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

/// Where the program is opened: the address it listens on. A browser takes
/// `localhost` for `::1` first, where any program on the computer can listen.
fn address(port: u16) -> String {
    format!("http://127.0.0.1:{port}")
}

/// A page asked for as `localhost` is sent on to the right address, without the
/// query, which may hold a code.
fn moved(host: Option<&HeaderValue>, path: &str, port: u16) -> Option<Response> {
    let named = host?.to_str().ok()? == format!("localhost:{port}");
    (named && !path.starts_with("/api/"))
        .then(|| Redirect::temporary(&format!("{}/", address(port))).into_response())
}

/// Whether a VocalInk that takes no lock, from before there was one, still works
/// in this folder: it has the usual port and knows the secret kept here. Another
/// account's does not, and one that lets anybody in is no VocalInk.
fn older_runs(a: &Args) -> bool {
    let Ok(key) = std::fs::read_to_string(a.data.join(SESSION)) else {
        return false;
    };
    let lets_in = |key: &str| {
        let cookie = format!("Cookie: vocalink-{}={}\r\n", a.port, key.trim());
        let wait = Duration::from_secs(2);
        ask_running(a.port, "GET /api/settings", &cookie, "", wait)
            .is_ok_and(|r| r.starts_with("HTTP/1.1 200"))
    };
    already_running(a.port) && !lets_in("nobody") && lets_in(&key)
}

/// The data folder is ours, or a VocalInk that answers at this port has it.
enum Claim {
    Ours(File),
    Running(u16),
}

#[cfg(not(windows))]
fn try_lock(file: &File) -> Result<(), TryLockError> {
    file.try_lock()
}

/// Windows keeps others from reading what is locked, and a backup or a search
/// reads the whole folder: so one byte far behind the end of the file is.
#[cfg(windows)]
fn try_lock(file: &File) -> Result<(), TryLockError> {
    use std::os::windows::io::AsRawHandle as _;
    use windows_sys::Win32::{
        Foundation::ERROR_LOCK_VIOLATION,
        Storage::FileSystem::{LockFileEx, LOCKFILE_EXCLUSIVE_LOCK, LOCKFILE_FAIL_IMMEDIATELY},
        System::IO::OVERLAPPED,
    };
    // SAFETY: all zeros is a valid OVERLAPPED; the handle is open, and the
    // call does not wait, so `at` outlives it.
    let done = unsafe {
        let mut at: OVERLAPPED = std::mem::zeroed();
        at.Anonymous.Anonymous.OffsetHigh = 1;
        let how = LOCKFILE_EXCLUSIVE_LOCK | LOCKFILE_FAIL_IMMEDIATELY;
        LockFileEx(file.as_raw_handle(), how, 0, 1, 0, &mut at)
    };
    let error = std::io::Error::last_os_error();
    match done {
        0 if error.raw_os_error() == Some(ERROR_LOCK_VIOLATION as i32) => {
            Err(TryLockError::WouldBlock)
        }
        0 => Err(TryLockError::Error(error)),
        _ => Ok(()),
    }
}

fn claim(data: &Path, patience: Duration) -> Result<Claim> {
    std::fs::create_dir_all(data).with_context(|| format!("cannot create {}", data.display()))?;
    let lock = File::options()
        .create(true)
        .truncate(false)
        .write(true)
        .open(data.join(RUNNING))
        .with_context(|| format!("cannot write in {}", data.display()))?;
    let start = Instant::now();
    loop {
        match try_lock(&lock) {
            // Some network folders cannot lock: they are used as if alone.
            Ok(()) | Err(TryLockError::Error(_)) => {
                // What an earlier run left is of no use to a second start.
                let _ = std::fs::remove_file(data.join(PORT));
                return Ok(Claim::Ours(lock));
            }
            Err(TryLockError::WouldBlock) => {}
        }
        let port = std::fs::read_to_string(data.join(PORT)).unwrap_or_default();
        if let Ok(port) = port.trim().parse() {
            if already_running(port) {
                return Ok(Claim::Running(port));
            }
        }
        if start.elapsed() > patience {
            bail!("VocalInk is already open but does not answer; close it and try again");
        }
        std::thread::sleep(Duration::from_millis(200));
    }
}

/// The usual port, or one of the next when another program has it.
async fn listen(port: u16, fixed: bool) -> Result<tokio::net::TcpListener> {
    let last = if fixed { port } else { port.saturating_add(20) };
    let mut taken = None;
    for port in port..=last {
        match tokio::net::TcpListener::bind(("127.0.0.1", port)).await {
            Ok(listener) => return Ok(listener),
            Err(e) => taken = Some(e),
        }
    }
    Err(taken.context("no port")?).context(format!("port {port} is taken"))
}

/// A POST to the running VocalInk, showing the secret it left for us: the
/// head of its answer and the answer.
fn tell_running(a: &Args, path: &str, body: &str) -> Result<(String, serde_json::Value)> {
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
    Ok((head.to_lowercase(), serde_json::from_str(body)?))
}

/// What a second start does: the running program opens the files and shows its
/// window; without one, a browser is opened at it. Nothing is written here.
fn join_running(a: &Args, url: &str) -> Result<()> {
    // Windows lets only the program just started bring a window to the front,
    // unless it says who else may.
    #[cfg(windows)]
    // SAFETY: takes a number only.
    unsafe {
        use windows_sys::Win32::UI::WindowsAndMessaging::{AllowSetForegroundWindow, ASFW_ANY};
        AllowSetForegroundWindow(ASFW_ANY);
    }
    // It runs in another folder, so it needs whole paths.
    let paths: std::io::Result<Vec<_>> = a.rest.iter().map(std::path::absolute).collect();
    let handed = serde_json::to_string(&paths?)
        .map_err(anyhow::Error::from)
        .and_then(|body| tell_running(a, "/api/files/hand", &body));
    let has_window = matches!(&handed, Ok((head, _)) if head.contains(HAS_WINDOW));
    if a.open && !has_window {
        match tell_running(a, "/api/code", "") {
            Ok((_, reply)) => {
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
    match handed {
        Err(e) if !a.rest.is_empty() => {
            Err(e.context("the running VocalInk did not take the file; open it from there"))
        }
        _ => Ok(()),
    }
}

#[cfg(windows)]
fn open_browser(url: &str) {
    use windows_sys::Win32::UI::{Shell::ShellExecuteW, WindowsAndMessaging::SW_SHOWNORMAL};
    let wide = |text: &str| -> Vec<u16> { text.encode_utf16().chain([0]).collect() };
    // SAFETY: the strings end in zero and live until the call returns.
    let done = unsafe {
        ShellExecuteW(
            std::ptr::null_mut(),
            wide("open").as_ptr(),
            wide(url).as_ptr(),
            std::ptr::null(),
            std::ptr::null(),
            SW_SHOWNORMAL,
        )
    };
    // Above 32 means it worked.
    if done as usize <= 32 {
        eprintln!("open {url} yourself");
    }
}

#[cfg(not(windows))]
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

/// A program without a console has nowhere to write: into the terminal it was
/// started from, if there is one, and what goes wrong into a log file.
#[cfg(windows)]
fn find_somewhere_to_write() {
    use std::os::windows::io::IntoRawHandle as _;
    use windows_sys::Win32::System::Console::{
        AttachConsole, GetStdHandle, SetStdHandle, ATTACH_PARENT_PROCESS, STD_ERROR_HANDLE,
        STD_OUTPUT_HANDLE,
    };
    // SAFETY: none of these takes a pointer; the log's handle stays open.
    unsafe {
        if GetStdHandle(STD_OUTPUT_HANDLE).is_null() {
            AttachConsole(ATTACH_PARENT_PROCESS);
        }
        if !GetStdHandle(STD_ERROR_HANDLE).is_null() {
            return;
        }
        CLICKED.store(true, std::sync::atomic::Ordering::Relaxed);
        let Ok(local) = folder("LOCALAPPDATA") else {
            return;
        };
        let local = local.join("VocalInk");
        let log = std::fs::create_dir_all(&local)
            .and_then(|()| std::fs::File::create(local.join("VocalInk.log")));
        if let Ok(log) = log {
            SetStdHandle(STD_ERROR_HANDLE, log.into_raw_handle());
        }
    }
}

/// The speech and language engines are built for processors with these; on an
/// older one they would crash without a word.
fn processor_will_do() -> bool {
    #[cfg(target_arch = "x86_64")]
    return std::arch::is_x86_feature_detected!("avx2")
        && std::arch::is_x86_feature_detected!("fma")
        && std::arch::is_x86_feature_detected!("f16c");
    #[cfg(not(target_arch = "x86_64"))]
    true
}

const OLD_PROCESSOR: &str =
    "VocalInk needs a processor with AVX2 (from about 2013 or later), and this computer's has none.";

/// Set when there is nowhere to print to: the program was started by a click.
#[cfg(windows)]
static CLICKED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// What a person who clicked would otherwise not see. A script or a test, which
/// reads what is printed, is not made to wait for a box.
fn tell_user(message: &str) {
    eprintln!("{message}");
    #[cfg(windows)]
    if CLICKED.load(std::sync::atomic::Ordering::Relaxed) {
        use windows_sys::Win32::UI::WindowsAndMessaging::{MessageBoxW, MB_ICONERROR};
        let wide = |text: &str| -> Vec<u16> { text.encode_utf16().chain([0]).collect() };
        // SAFETY: the strings end in zero and live until the call returns.
        unsafe {
            MessageBoxW(
                std::ptr::null_mut(),
                wide(message).as_ptr(),
                wide("VocalInk").as_ptr(),
                MB_ICONERROR,
            )
        };
    }
    #[cfg(not(windows))]
    if !std::io::IsTerminal::is_terminal(&std::io::stderr()) {
        let shown = show_box(cfg!(target_os = "macos"), message, |program, args| {
            let status = std::process::Command::new(program).args(args).status();
            status.ok().and_then(|s| s.code())
        });
        // Not every Linux desktop has one of these, but each has a browser.
        if !shown && cfg!(target_os = "linux") {
            match write_page(message) {
                Ok(page) => open_browser(&page.display().to_string()),
                Err(e) => eprintln!("cannot show that in a window: {e:#}"),
            }
        }
    }
}

/// `&`, `<` and `>` as text where markup is read.
#[cfg(any(test, not(windows)))]
fn as_text(message: &str) -> String {
    message
        .replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
}

/// Shows `message` with the first program there is that can. It is always an
/// argument of its own, never part of a command or script.
#[cfg(any(test, not(windows)))]
fn show_box(mac: bool, message: &str, run: impl Fn(&str, &[&str]) -> Option<i32>) -> bool {
    if mac {
        let script = [
            "-e",
            "on run argv",
            "-e",
            "display alert \"VocalInk\" message (item 1 of argv) as critical",
            "-e",
            "end run",
            "--",
            message,
        ];
        return run("osascript", &script) == Some(0);
    }
    // A box that is closed with Escape answers 1.
    let seen = |code| matches!(code, Some(0 | 1));
    let zenity = [
        "--error",
        "--no-markup",
        "--title=VocalInk",
        "--text",
        message,
    ];
    let note = as_text(message);
    seen(run("zenity", &zenity))
        || seen(run("kdialog", &["--title", "VocalInk", "--error", message]))
        || run("notify-send", &["--urgency=critical", "VocalInk", &note]) == Some(0)
}

/// The message as a page of its own, in a new file that only the user can read.
#[cfg(any(test, not(windows)))]
fn write_page(message: &str) -> Result<PathBuf> {
    let name = format!("vocalink-{}.html", web::secret()?);
    let page = format!(
        "<!doctype html><meta charset=\"utf-8\"><title>VocalInk</title><p>{}</p>",
        as_text(message)
    );
    let write = |dir: PathBuf| -> Result<PathBuf> {
        let path = dir.join(&name);
        let mut options = File::options();
        options.write(true).create_new(true);
        #[cfg(unix)]
        std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
        options.open(&path)?.write_all(page.as_bytes())?;
        Ok(path)
    };
    // A full disk often leaves the folder in memory.
    let memory = folder("XDG_RUNTIME_DIR").and_then(write);
    memory.or_else(|_| write(std::env::temp_dir()))
}

/// The app, started by a person: what stops it is said where it is seen.
fn start(a: Args) -> Result<()> {
    // A script that asked for nothing to be opened reads what is printed.
    let open = a.open;
    serve(a).inspect_err(|e| {
        let message = format!("VocalInk cannot start: {e:#}");
        if open {
            tell_user(&message);
        } else {
            eprintln!("{message}");
        }
    })
}

fn main() -> Result<()> {
    #[cfg(windows)]
    find_somewhere_to_write();
    if !processor_will_do() {
        tell_user(OLD_PROCESSOR);
        std::process::exit(1);
    }
    let a = args()?;
    match a.rest.first().map(String::as_str) {
        None => start(a),
        Some("models") => list_models(),
        Some("transcribe") => {
            offline(&a.models)?;
            transcribe(a)
        }
        Some("stt-worker") => {
            offline(&a.models)?;
            if a.rest.get(1).is_some_and(|s| s == "--probe") {
                sandbox::prove_no_network()?;
                println!("blocked");
                return Ok(());
            }
            worker::serve(&a.models)
        }
        // Anything else is a file to open.
        Some(option) if option.starts_with('-') => bail!(USAGE),
        Some(_) => start(a),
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
                "id": m.id, "name": m.name, "repo": m.repo, "files": files, "memory": m.memory(),
                "own": m.own, "cached": m.cached, "from_gb_cpu": m.from_gb_cpu,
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
fn offline(models: &Path) -> Result<()> {
    // On Windows the helper may read only what it is shown; the folder may be
    // the usual one, which the command line does not name.
    // Nor may it write, so what it would put there is put there first.
    #[cfg(windows)]
    if let Err(e) = stt::place_detector(models).and_then(|_| sandbox::allow_read(models)) {
        eprintln!("{e:#}");
    }
    #[cfg(not(windows))]
    let _ = models;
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

/// Lets the installer and the uninstaller see that the app is open
/// (`AppMutex` in windows/installer.iss).
#[cfg(windows)]
fn show_that_we_run() {
    use windows_sys::Win32::System::Threading::CreateMutexW;
    let name: Vec<u16> = "VocalInk.running\0".encode_utf16().collect();
    // SAFETY: the name ends in zero. Never closed: it lasts as long as we do.
    unsafe { CreateMutexW(std::ptr::null(), 0, name.as_ptr()) };
}

fn serve(mut a: Args) -> Result<()> {
    // A folder that no VocalInk has worked in, holding the secret of one, and
    // that one's port: files for it, and nothing to write here.
    if a.fixed_port
        && !a.data.join(RUNNING).exists()
        && a.data.join(SESSION).exists()
        && already_running(a.port)
    {
        return join_running(&a, &address(a.port));
    }
    let _lock = match claim(&a.data, STARTING)? {
        Claim::Ours(lock) => lock,
        Claim::Running(port) => {
            a.port = port;
            let url = address(port);
            println!("VocalInk is already running at {url}");
            return join_running(&a, &url);
        }
    };
    if !a.fixed_port && older_runs(&a) {
        bail!("an older VocalInk is still open; close it, then start this one again");
    }
    #[cfg(windows)]
    show_that_we_run();
    let runtime = tokio::runtime::Runtime::new()?;
    let listener = runtime.block_on(listen(a.port, a.fixed_port))?;
    a.port = listener.local_addr()?.port();
    let url = address(a.port);
    store::write_atomic(&a.data.join(PORT), a.port.to_string().as_bytes())?;
    let token = web::secret()?;
    let store = store::Store::open(&a.data)?;
    models::speeds::open(&a.data);
    // For a second start, which opens the browser at this running program. The
    // folder can only be read by the user.
    store::write_atomic(&a.data.join(SESSION), token.as_bytes())?;
    let settings = settings::Settings::open(&a.data);
    let window = match a.browser {
        true => Option::None,
        false => own_window::Window::open(&url, &a.window, open_browser),
    };
    let show = window.as_ref().map(|w| w.shower());
    // The window's dialogs are answered by the thread that draws it.
    let (window_dialogs, requests) = dialogs::Window::new();
    let dialogs: Box<dyn dialogs::Dialogs> = match &window {
        Some(_) => Box::new(window_dialogs),
        // A browser on a Mac has its own way.
        Option::None if cfg!(target_os = "macos") => Box::new(dialogs::None),
        Option::None => Box::new(dialogs::Programs),
    };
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
    let (quit, closed, opener) = (app.clone(), app.clone(), app.clone());
    // Reading them may take a converter many seconds; the page asks for them
    // until they are there.
    let (files, reader) = (paths(&a.rest), app.clone());
    std::thread::spawn(move || reader.store.open_pending(&files));
    let port = a.port;
    let router = web::router(app)
        .layer(middleware::from_fn(move |request: Request, next: Next| {
            let host = request.headers().get(header::HOST);
            let away = moved(host, request.uri().path(), port);
            async move {
                match away {
                    Some(away) => away,
                    None => next.run(request).await,
                }
            }
        }))
        .layer(middleware::from_fn(move |request: Request, next: Next| {
            shown(show.clone(), request, next)
        }))
        .into_make_service_with_connect_info::<std::net::SocketAddr>();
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
    if let Some(window) = window {
        let open = move |files: Vec<PathBuf>| opener.store.open_pending(&files);
        let closed = move || closed.quit.notify_one();
        return window.run(runtime, server, page, requests, closed, Arc::new(open));
    }
    if a.open {
        open_browser(&page);
    }
    runtime.block_on(server)?;
    Ok(())
}

/// Files handed over by a second start: the window comes to the front, and the
/// answer says that there is one. Only the running program's user gets this far.
async fn shown(
    show: Option<Arc<dyn Fn() + Send + Sync>>,
    request: Request,
    next: Next,
) -> Response {
    let hand = request.uri().path() == "/api/files/hand";
    let mut response = next.run(request).await;
    if let Some(show) = show.filter(|_| hand && response.status().is_success()) {
        show();
        let yes = HeaderValue::from_static("1");
        response.headers_mut().insert(HAS_WINDOW, yes);
    }
    response
}

#[cfg(test)]
mod tests {
    use super::*;

    fn folder(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("vocalink-{name}-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn a_second_start_waits_for_a_slow_first_one() {
        let dir = folder("second");
        let Ok(Claim::Ours(first)) = claim(&dir, Duration::ZERO) else {
            panic!("an unused folder is ours");
        };
        assert!(claim(&dir, Duration::ZERO).is_err(), "no answer yet");
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        std::fs::write(dir.join(PORT), port.to_string()).unwrap();
        // Answers only after more than the patience of one try.
        std::thread::spawn(move || {
            std::thread::sleep(Duration::from_secs(3));
            for stream in listener.incoming() {
                let mut stream = stream.unwrap();
                let _ = stream.read(&mut [0; 512]);
                let _ = stream.write_all(b"HTTP/1.1 200 OK\r\n\r\nvocalink");
            }
        });
        let joined = claim(&dir, STARTING).unwrap();
        assert!(matches!(joined, Claim::Running(p) if p == port));
        drop(first);
        assert!(matches!(claim(&dir, Duration::ZERO), Ok(Claim::Ours(_))));
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn a_failed_start_is_shown_by_whatever_can() {
        let message = "cannot start: \"$(rm -rf ~)\" <b> & more";
        let asked = std::cell::RefCell::new(Vec::new());
        let only = |there: &'static str| {
            asked.borrow_mut().clear();
            let shown = show_box(there == "osascript", message, |program, args| {
                asked.borrow_mut().push(program.to_string());
                let text = if program == "notify-send" {
                    as_text(message)
                } else {
                    message.to_string()
                };
                // One argument of its own, whatever it holds.
                assert!(args.contains(&text.as_str()), "{program} {args:?}");
                (program == there).then_some(0)
            });
            (shown, asked.borrow().join(" "))
        };
        assert_eq!(only("osascript"), (true, "osascript".into()));
        assert_eq!(only("kdialog"), (true, "zenity kdialog".into()));
        assert_eq!(
            only("notify-send"),
            (true, "zenity kdialog notify-send".into())
        );
        assert!(!only("nothing").0);
        let page = write_page(message).unwrap();
        let html = std::fs::read_to_string(&page).unwrap();
        assert!(html.contains("&lt;b&gt; &amp; more") && !html.contains("<b>"));
        std::fs::remove_file(page).unwrap();
    }

    #[test]
    fn an_older_program_in_the_same_folder_is_noticed() {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        std::thread::spawn(move || {
            for stream in listener.incoming() {
                let mut stream = stream.unwrap();
                let lines = std::io::BufRead::lines(std::io::BufReader::new(&stream));
                let head = lines.map_while(Result::ok).take_while(|l| !l.is_empty());
                let asked = head.collect::<Vec<_>>().join("\n");
                let status = if asked.contains("/api/ping") || asked.contains("=ours\n") {
                    "200 OK"
                } else {
                    "403 Forbidden"
                };
                let _ = write!(stream, "HTTP/1.1 {status}\r\n\r\nvocalink");
            }
        });
        let dir = folder("older");
        let a = Args {
            port,
            fixed_port: false,
            data: dir.clone(),
            models: dir.clone(),
            exports: dir.clone(),
            window: dir.clone(),
            browser: true,
            open: false,
            rest: Vec::new(),
        };
        assert!(!older_runs(&a), "no secret here");
        std::fs::write(dir.join(SESSION), "another folder's").unwrap();
        assert!(!older_runs(&a));
        std::fs::write(dir.join(SESSION), "ours").unwrap();
        assert!(older_runs(&a));
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn a_port_that_another_program_has_is_left_to_it() {
        let taken = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let port = taken.local_addr().unwrap().port();
        let runtime = tokio::runtime::Runtime::new().unwrap();
        let other = runtime.block_on(listen(port, false)).unwrap();
        assert_ne!(other.local_addr().unwrap().port(), port);
        assert!(runtime.block_on(listen(port, true)).is_err(), "asked for");
    }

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
