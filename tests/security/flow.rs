//! The program started for a security test, and one full use of it: dictate,
//! check a command, read aloud, save as Word and open it again.

use crate::common::*;
use serde_json::{json, Value};
use std::{
    io::{BufRead, BufReader},
    path::{Path, PathBuf},
    process::{Child, Command, Stdio},
};
use vocalink::models::{ModelSpec, Purpose, CATALOG};

/// Models that are already on the developer's machine; only read.
const REAL_MODELS: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/data/models");

/// Where real models are looked for: VOCALINK_MODELS, else the developer's.
fn real(spec: &ModelSpec) -> Option<PathBuf> {
    let dir = std::env::var_os("VOCALINK_MODELS").unwrap_or_else(|| REAL_MODELS.into());
    let file = std::fs::canonicalize(Path::new(&dir).join(spec.files[0].name())).ok()?;
    let complete = std::fs::metadata(&file).ok()?.len() == spec.bytes();
    complete.then_some(file)
}

pub struct App {
    pub child: Child,
    pub port: u16,
    pub cookie: String,
    pub dir: Temp,
}

impl App {
    /// Starts the program, behind `wrapper` (strace) if that is not empty.
    pub fn start(wrapper: &[&str]) -> App {
        let dir = Temp::new();
        std::fs::create_dir_all(dir.0.join("models")).unwrap();
        for port in 8821..=8829 {
            let mut command = match wrapper {
                [] => Command::new(BIN),
                [first, rest @ ..] => {
                    let mut c = Command::new(first);
                    c.args(rest).arg(BIN);
                    c
                }
            };
            let mut child = command
                .args(["--browser", "--no-open", "--port", &port.to_string()])
                .arg("--data")
                .arg(dir.0.join("data"))
                .arg("--models")
                .arg(dir.0.join("models"))
                .env("HOME", &dir.0)
                .env("USERPROFILE", &dir.0)
                .stdout(Stdio::piped())
                .spawn()
                .unwrap();
            let mut line = String::new();
            BufReader::new(child.stdout.as_mut().unwrap())
                .read_line(&mut line)
                .unwrap();
            if let Some(cookie) = cookie(&line, port) {
                return App {
                    child,
                    port,
                    cookie,
                    dir,
                };
            }
            let _ = child.kill();
            let _ = child.wait();
        }
        panic!("the server did not start on any of the ports 8821-8829");
    }

    pub fn request(&self, method: &str, path: &str, body: &[u8]) -> Response {
        let host = format!("Host: 127.0.0.1:{}", self.port);
        let secret = format!("x-vocalink: {}", self.cookie.rsplit('=').next().unwrap());
        let mut headers = vec![host.as_str(), &secret];
        if body.first() == Some(&b'{') {
            headers.push("Content-Type: application/json");
        }
        send(self.port, method, path, &headers, body)
    }

    fn ok(&self, method: &str, path: &str, body: &[u8]) -> Response {
        let r = self.request(method, path, body);
        assert_eq!(
            r.status,
            200,
            "{method} {path}: {}",
            String::from_utf8_lossy(&r.body)
        );
        r
    }

    /// Makes a real model available to the program, as a link.
    fn link(&self, spec: &ModelSpec, file: &Path) {
        let to = self.dir.0.join("models").join(spec.files[0].name());
        #[cfg(unix)]
        std::os::unix::fs::symlink(file, to).unwrap();
        #[cfg(not(unix))]
        std::fs::copy(file, to).map(drop).unwrap();
    }
}

impl Drop for App {
    fn drop(&mut self) {
        // Behind strace, killing only the child would leave the program running.
        #[cfg(target_os = "linux")]
        for pid in crate::watch::tree(self.child.id()).iter().skip(1).rev() {
            let _ = Command::new("kill").args(["-9", &pid.to_string()]).status();
        }
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

pub struct Done {
    /// A speech model really wrote the passage.
    pub speech: bool,
    /// A command model was really asked.
    pub judge: bool,
}

/// `check` is called while the helpers hold their models.
pub fn full_flow(app: &App, check: &mut dyn FnMut(&Done)) -> Done {
    let speech_model = [
        "nemotron-3.5",
        "whisper-small",
        "whisper-large-v3-turbo",
        "cohere-transcribe-2.0",
    ]
    .iter()
    .filter_map(|id| CATALOG.iter().find(|m| m.id == *id))
    .find_map(|m| Some((m, real(m)?)));
    let command_model = CATALOG
        .iter()
        .filter(|m| m.purpose == Purpose::Assistant && m.files.len() == 1)
        .find_map(|m| Some((m, real(m)?)));
    // "period" is also an ordinary word, so the command helper is asked.
    let audio = speech("We lived there for a long period of time.");

    let (model, audio, speech) = match (speech_model, audio) {
        (Some((m, file)), Some(audio)) => {
            app.link(m, &file);
            (m, audio, true)
        }
        _ => {
            eprintln!("SKIPPED dictating words (no speech model or no espeak-ng): silence instead");
            let m = CATALOG.iter().find(|m| m.id == "whisper-small").unwrap();
            // A file of the right size counts as downloaded; silence never loads it.
            let file =
                std::fs::File::create(app.dir.0.join("models").join(m.files[0].name())).unwrap();
            file.set_len(m.bytes()).unwrap();
            (m, wav(&[0; 16000]), false)
        }
    };
    let smart = match &command_model {
        Some((m, file)) => {
            app.link(m, file);
            m.id
        }
        None => {
            eprintln!("SKIPPED the command check by a model: none in the models folder");
            ""
        }
    };

    let doc = json!({ "title": "Secret", "blocks": [
        { "style": "p", "runs": [{ "text": "The secret chapter." }] },
    ]});
    let doc: Value = app
        .ok("POST", "/api/docs", doc.to_string().as_bytes())
        .json();
    let id = doc["id"].as_str().unwrap();

    // Dictate, with the command check.
    let stored = app
        .ok("POST", &format!("/api/docs/{id}/recordings"), &audio)
        .json();
    let path = format!(
        "/api/transcribe?doc={id}&n={}&engine=local&lang=en&model={}&smart={smart}&quote=0",
        stored["n"], model.id
    );
    let heard = app.ok("POST", &path, b"").json();
    let text = heard["text"].as_str().unwrap().to_string();
    if speech {
        assert!(text.to_lowercase().contains("time"), "heard {text:?}");
    }
    let done = Done {
        speech,
        judge: speech && !smart.is_empty(),
    };
    if done.judge {
        assert!(heard["warning"].is_null(), "{heard}");
    }
    check(&done);

    // Read aloud.
    app.ok("GET", "/api/voices?lang=en", b"");
    let speak = json!({ "text": "The secret chapter.", "lang": "en", "voice": "", "rate": 1.0 });
    let spoken = app.request("POST", "/api/speak", speak.to_string().as_bytes());
    if spoken.status == 200 {
        assert!(spoken.body.starts_with(b"RIFF"));
    } else {
        assert!(
            spoken.json()["error"].as_str().unwrap().contains("missing"),
            "{}",
            spoken.json()
        );
        eprintln!("SKIPPED reading aloud: no speech program");
    }

    // Word out and in again.
    let out = app
        .ok("POST", &format!("/api/docs/{id}/export"), b"")
        .json();
    let bytes = std::fs::read(app.dir.0.join(out["path"].as_str().unwrap())).unwrap();
    let back = app.ok("POST", "/api/import?title=Back", &bytes).json();
    assert_eq!(
        back["doc"]["blocks"][0]["runs"][0]["text"],
        "The secret chapter."
    );
    check(&done);
    done
}
