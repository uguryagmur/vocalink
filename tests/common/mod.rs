//! Starts the real program on a free port with temporary folders, and talks to
//! it over plain TCP so that every header is under the test's control.

#![allow(dead_code)]

use serde_json::Value;
use std::{
    io::{BufRead, BufReader, Read, Write},
    net::{TcpListener, TcpStream},
    path::{Path, PathBuf},
    process::{Child, Command, Stdio},
    sync::atomic::{AtomicU32, Ordering},
    time::Duration,
};

pub const BIN: &str = env!("CARGO_BIN_EXE_vocalink");

/// A new folder that is removed again.
pub struct Temp(pub PathBuf);

impl Temp {
    pub fn new() -> Temp {
        static SEQ: AtomicU32 = AtomicU32::new(0);
        let dir = std::env::temp_dir().join(format!(
            "vocalink-it-{}-{}",
            std::process::id(),
            SEQ.fetch_add(1, Ordering::Relaxed)
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        Temp(dir)
    }
}

impl Drop for Temp {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

pub struct Server {
    pub child: Child,
    pub port: u16,
    /// `vocalink-PORT=SECRET`, as `cookie` wrote it; only the secret is used.
    pub cookie: String,
    pub dir: Temp,
}

impl Drop for Server {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

pub struct Response {
    pub status: u16,
    pub head: String,
    pub body: Vec<u8>,
}

impl Response {
    pub fn json(&self) -> Value {
        serde_json::from_slice(&self.body)
            .unwrap_or_else(|_| panic!("not JSON: {}", String::from_utf8_lossy(&self.body)))
    }
}

pub fn send(port: u16, method: &str, path: &str, headers: &[&str], body: &[u8]) -> Response {
    let mut s = TcpStream::connect(("127.0.0.1", port)).unwrap();
    s.set_read_timeout(Some(Duration::from_secs(600))).unwrap();
    let mut head = format!("{method} {path} HTTP/1.1\r\nConnection: close\r\n");
    for h in headers {
        head += h;
        head += "\r\n";
    }
    head += &format!("Content-Length: {}\r\n\r\n", body.len());
    s.write_all(head.as_bytes()).unwrap();
    // A refused request may be answered before the body is taken.
    let _ = s.write_all(body);
    let mut out = Vec::new();
    if let Err(e) = s.read_to_end(&mut out) {
        // A Mac may say "reset" after the last byte of the answer.
        assert!(!out.is_empty(), "{method} {path} on port {port}: {e}");
    }
    let end = out.windows(4).position(|w| w == b"\r\n\r\n").unwrap();
    let head = String::from_utf8_lossy(&out[..end]).to_lowercase();
    Response {
        status: head.split(' ').nth(1).unwrap().parse().unwrap(),
        head,
        body: out[end + 4..].to_vec(),
    }
}

impl Server {
    pub fn start() -> Server {
        Server::start_with(&[])
    }

    /// With these environment variables.
    pub fn start_with(variables: &[(&str, &str)]) -> Server {
        Server::start_program(Path::new(BIN), variables)
    }

    /// A copy of the program, with other programs next to it.
    pub fn start_program(program: &Path, variables: &[(&str, &str)]) -> Server {
        let dir = Temp::new();
        std::fs::create_dir_all(dir.0.join("models")).unwrap();
        for _ in 0..5 {
            let port = TcpListener::bind("127.0.0.1:0")
                .unwrap()
                .local_addr()
                .unwrap()
                .port();
            let mut child = Command::new(program)
                .args(["--browser", "--no-open", "--port", &port.to_string()])
                .arg("--data")
                .arg(dir.0.join("data"))
                .arg("--models")
                .arg(dir.0.join("models"))
                // On a Mac, "Save as Word" writes below the home folder.
                .env("HOME", &dir.0)
                .env("USERPROFILE", &dir.0)
                .envs(variables.iter().copied())
                .stdout(Stdio::piped())
                .spawn()
                .unwrap();
            // It says where it is once the port is its own. A port that
            // another test took in the meantime gets a different line.
            let mut line = String::new();
            BufReader::new(child.stdout.as_mut().unwrap())
                .read_line(&mut line)
                .unwrap();
            if let Some(cookie) = cookie(&line, port) {
                return Server {
                    child,
                    port,
                    cookie,
                    dir,
                };
            }
            let _ = child.kill();
            let _ = child.wait();
        }
        panic!("the server did not start");
    }

    pub fn models(&self) -> PathBuf {
        self.dir.0.join("models")
    }

    pub fn data(&self) -> &Path {
        &self.dir.0
    }

    /// A request as the page makes it.
    pub fn request(&self, method: &str, path: &str, body: &[u8]) -> Response {
        let host = format!("Host: localhost:{}", self.port);
        let secret = self.secret();
        let mut headers = vec![host.as_str(), &secret];
        if matches!(body.first(), Some(b'{' | b'[')) {
            headers.push("Content-Type: application/json");
        }
        send(self.port, method, path, &headers, body)
    }

    /// The header by which the page shows the secret.
    pub fn secret(&self) -> String {
        format!("x-vocalink: {}", self.cookie.rsplit('=').next().unwrap())
    }

    /// As the page does it: the recording is stored, then written down. `path`
    /// is `/api/transcribe?doc=ID&...`.
    pub fn transcribe(&self, path: &str, audio: &[u8]) -> Response {
        let id = path.split_once("doc=").unwrap().1;
        let id = id.split('&').next().unwrap();
        let stored = self.request("POST", &format!("/api/docs/{id}/recordings"), audio);
        if stored.status != 200 {
            return stored;
        }
        let n = stored.json()["n"].as_u64().unwrap();
        self.request("POST", &format!("{path}&n={n}"), b"")
    }

    pub fn get(&self, path: &str) -> Response {
        self.request("GET", path, b"")
    }
}

/// From the line "VocalInk: http://localhost:8737/?k=SECRET   (documents…".
pub fn cookie(line: &str, port: u16) -> Option<String> {
    let secret = line
        .strip_prefix("VocalInk: http")?
        .split_once("?k=")?
        .1
        .split_whitespace()
        .next()?;
    Some(format!("Cookie: vocalink-{port}={secret}"))
}

/// 16 kHz mono WAV.
pub fn wav(samples: &[i16]) -> Vec<u8> {
    let spec = hound::WavSpec {
        channels: 1,
        sample_rate: 16000,
        bits_per_sample: 16,
        sample_format: hound::SampleFormat::Int,
    };
    let mut out = std::io::Cursor::new(Vec::new());
    let mut writer = hound::WavWriter::new(&mut out, spec).unwrap();
    for &s in samples {
        writer.write_sample(s).unwrap();
    }
    writer.finalize().unwrap();
    out.into_inner()
}

/// Spoken `text` from espeak-ng, or `None` when it is not installed.
pub fn speech(text: &str) -> Option<Vec<u8>> {
    let dir = Temp::new();
    let file = dir.0.join("speech.wav");
    let made = Command::new("espeak-ng")
        .args(["-v", "en", "-s", "130", "-w"])
        .arg(&file)
        .arg(text)
        .status();
    if !made.is_ok_and(|s| s.success()) {
        return None;
    }
    // espeak-ng writes 22050 Hz; the app records at 16000.
    let mut reader = hound::WavReader::open(&file).unwrap();
    let rate = f64::from(reader.spec().sample_rate);
    let from: Vec<i16> = reader.samples().map(Result::unwrap).collect();
    let n = (from.len() as f64 * 16000.0 / rate) as usize;
    let at = |i: usize| from[((i as f64 * rate / 16000.0) as usize).min(from.len() - 1)];
    Some(wav(&(0..n).map(at).collect::<Vec<_>>()))
}

/// Live child processes of `pid`.
#[cfg(target_os = "linux")]
pub fn children(pid: u32) -> Vec<u32> {
    std::fs::read_dir("/proc")
        .unwrap()
        .filter_map(|e| e.ok()?.file_name().to_str()?.parse().ok())
        .filter(|&p| parent(p) == Some(pid))
        .collect()
}

/// The parent of a process that is still running.
#[cfg(target_os = "linux")]
pub fn parent(pid: u32) -> Option<u32> {
    let stat = std::fs::read_to_string(format!("/proc/{pid}/stat")).ok()?;
    let mut fields = stat.rsplit_once(')')?.1.split_whitespace();
    if fields.next()? == "Z" {
        return None;
    }
    fields.next()?.parse().ok()
}
