//! One VocalInk per data folder: who has it, and what a second start does.

use crate::{open_browser, Args};
use anyhow::{bail, Context, Result};
use std::{
    fs::{File, TryLockError},
    io::{ErrorKind, Read, Write},
    net::TcpStream,
    path::Path,
    time::{Duration, Instant},
};
/// The longest a running program may take over files handed to it; a converted
/// one is slow.
pub const OPENING: Duration = Duration::from_secs(600);

/// The file with the running program's secret, in the data folder.
pub const SESSION: &str = "session";

/// Locked as long as a VocalInk of this user works in the data folder. Only
/// that one is handed files and our secret: whoever else has the port, another
/// account's VocalInk or a stranger's program, is left alone.
pub const RUNNING: &str = "running";

/// The file with the port of the program that holds the lock.
pub const PORT: &str = "port";

/// How long a second start waits for the first, which answers only once its
/// window is there.
pub const STARTING: Duration = Duration::from_secs(90);

/// In the answer to files handed over, when the running program has a window.
pub const HAS_WINDOW: &str = "x-vocalink-window";

/// The most of an answer that is read: whoever has the port may send for ever.
const ANSWER: usize = 64 << 10;

/// How a request shows the secret. 0.2.0 asked for it in the cookie.
fn shown(port: u16, key: &str) -> String {
    let key = key.trim();
    format!("x-vocalink: {key}\r\nCookie: vocalink-{port}={key}\r\n")
}

/// One request to the program that has the port; its whole answer.
fn ask_running(
    port: u16,
    line: &str,
    headers: &str,
    body: &str,
    patience: Duration,
) -> std::io::Result<String> {
    let end = Instant::now() + patience;
    let mut s = TcpStream::connect_timeout(&([127, 0, 0, 1], port).into(), patience)?;
    s.set_write_timeout(Some(patience))?;
    write!(
        s,
        "{line} HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\n{headers}Content-Length: {}\r\nConnection: close\r\n\r\n{body}",
        body.len()
    )?;
    // One deadline for all of it: a byte now and then must not hold us for ever.
    let mut out = Vec::new();
    let mut part = [0; 4096];
    while out.len() < ANSWER {
        let left = end.saturating_duration_since(Instant::now());
        if left.is_zero() {
            return Err(ErrorKind::TimedOut.into());
        }
        s.set_read_timeout(Some(left))?;
        match s.read(&mut part)? {
            0 => break,
            n => out.extend_from_slice(&part[..n]),
        }
    }
    Ok(String::from_utf8_lossy(&out).into_owned())
}

pub fn already_running(port: u16) -> bool {
    ask_running(port, "GET /api/ping", "", "", Duration::from_secs(2))
        .is_ok_and(|r| r.ends_with("vocalink"))
}

/// Whether a VocalInk that takes no lock, from before there was one, still works
/// in this folder: it has the usual port and knows the secret kept here. Another
/// account's does not, and one that lets anybody in is no VocalInk.
pub fn older_runs(a: &Args) -> bool {
    let Ok(key) = std::fs::read_to_string(a.data.join(SESSION)) else {
        return false;
    };
    let lets_in = |key: &str| {
        let wait = Duration::from_secs(2);
        ask_running(a.port, "GET /api/settings", &shown(a.port, key), "", wait)
            .is_ok_and(|r| r.starts_with("HTTP/1.1 200"))
    };
    already_running(a.port) && !lets_in("nobody") && lets_in(&key)
}

/// The data folder is ours, or a VocalInk that answers at this port has it.
pub enum Claim {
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

pub fn claim(data: &Path, patience: Duration) -> Result<Claim> {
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

/// A POST to the running VocalInk, showing the secret it left for us: the
/// head of its answer and the answer.
fn tell_running(a: &Args, path: &str, body: &str) -> Result<(String, serde_json::Value)> {
    let key = std::fs::read_to_string(a.data.join(SESSION)).unwrap_or_default();
    let headers = format!("{}Content-Type: application/json\r\n", shown(a.port, &key));
    let reply = ask_running(a.port, &format!("POST {path}"), &headers, body, OPENING)?;
    let (head, body) = reply.split_once("\r\n\r\n").context("no answer")?;
    if !head.starts_with("HTTP/1.1 200") {
        bail!("the running VocalInk refused; is it using another folder?");
    }
    Ok((head.to_lowercase(), serde_json::from_str(body)?))
}

/// What a second start does: the running program opens the files and shows its
/// window; without one, a browser is opened at it. Nothing is written here.
pub fn join_running(a: &Args, url: &str) -> Result<()> {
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
            // The page then says how to get in.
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

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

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
    fn a_program_that_drips_or_floods_on_the_port_is_left_soon() {
        for flood in [false, true] {
            let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
            let port = listener.local_addr().unwrap().port();
            std::thread::spawn(move || {
                let mut stream = listener.accept().unwrap().0;
                let _ = stream.read(&mut [0; 512]);
                let part = vec![b'x'; if flood { 4096 } else { 1 }];
                while stream.write_all(&part).is_ok() {
                    if !flood {
                        std::thread::sleep(Duration::from_millis(100));
                    }
                }
            });
            let start = Instant::now();
            assert!(!already_running(port), "flood: {flood}");
            assert!(start.elapsed() < Duration::from_secs(4), "flood: {flood}");
        }
    }
}
