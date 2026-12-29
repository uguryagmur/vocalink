//! The real program, over HTTP. Nothing is downloaded and nothing leaves this
//! computer.

mod common;

use common::*;
use serde_json::{json, Value};
use std::{
    io::{BufRead as _, Read as _, Write},
    path::Path,
    process::{Command, Stdio},
    time::{Duration, Instant},
};

/// Models that are already on the developer's machine; only read.
#[cfg(unix)]
const REAL_MODELS: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/data/models");

fn new_doc(server: &Server, title: &str) -> Value {
    let doc = json!({ "title": title, "blocks": [
        { "style": "h1", "runs": [{ "text": "One" }] },
        { "style": "p", "runs": [{ "text": "It was a nightmare.", "i": true }] },
    ]});
    let r = server.request("POST", "/api/docs", doc.to_string().as_bytes());
    assert_eq!(r.status, 200);
    r.json()
}

/// A file of the right size counts as downloaded.
fn pretend_downloaded(server: &Server, id: &str) -> std::path::PathBuf {
    let bytes = vocalink::models::spec(id).unwrap().bytes();
    let file = server.models().join(file_of(id));
    std::fs::File::create(&file)
        .unwrap()
        .set_len(bytes)
        .unwrap();
    file
}

fn file_of(id: &str) -> &'static str {
    match id {
        "whisper-small" => "whisper-small-Q8_0.gguf",
        "nemotron-3.5" => "nemotron-3.5-asr-streaming-0.6b-Q8_0.gguf",
        "cohere-transcribe-2.0" => "cohere-transcribe-2.0-Q8_0.gguf",
        _ => panic!("add the file name of {id}"),
    }
}

fn downloaded(server: &Server, id: &str) -> bool {
    let engines = server.get("/api/engines").json();
    let models = engines["speech"].as_array().unwrap();
    // One that is no longer offered is listed only while it is here.
    models
        .iter()
        .any(|m| m["id"] == id && m["downloaded"] == true)
}

fn transcribe(server: &Server, doc: &Value, query: &str, audio: &[u8]) -> Response {
    let doc = doc["id"].as_str().unwrap();
    let path = format!("/api/transcribe?doc={doc}&engine=local&lang=en&{query}");
    server.transcribe(&path, audio)
}

fn saved_recordings(server: &Server, doc: &Value) -> usize {
    let dir = server
        .data()
        .join("data/audio")
        .join(doc["id"].as_str().unwrap());
    std::fs::read_dir(dir).map_or(0, |d| d.count())
}

#[test]
fn only_the_local_page_may_ask() {
    let server = Server::start();
    let port = server.port;
    let good = format!("Host: 127.0.0.1:{port}");
    let status = |method, path, headers: &[&str]| send(port, method, path, headers, b"").status;

    // Another account on this computer reaches the port, but has no secret.
    assert_eq!(status("GET", "/api/docs", &[&good]), 403);
    let cookie = format!("{good}\r\n{}", server.cookie);
    let good = format!("{good}\r\n{}", server.secret());
    let page = send(port, "GET", "/api/engines", &[&good], b"");
    assert_eq!(page.status, 200);
    assert!(page
        .head
        .contains("content-security-policy: default-src 'self'"));

    for host in ["Host: evil.example", "Host: localhost:1"] {
        assert_eq!(status("GET", "/api/engines", &[host]), 403);
        assert_eq!(status("GET", "/api/docs", &[host]), 403);
        let headers = [host, "x-vocalink: 1"];
        assert_eq!(status("DELETE", "/api/models/whisper-small", &headers), 403);
    }
    let file = pretend_downloaded(&server, "whisper-small");
    for (method, path) in [
        ("DELETE", "/api/models/whisper-small"),
        ("POST", "/api/models/whisper-small"),
        ("POST", "/api/transcribe?doc=1&engine=local&lang=en"),
        ("POST", "/api/quit"),
    ] {
        assert_eq!(status(method, path, &[&cookie]), 403, "{method} {path}");
    }
    assert!(file.exists());
}

#[test]
fn documents_are_created_saved_loaded_and_deleted() {
    let server = Server::start();
    let mut doc = new_doc(&server, "Book");
    let path = format!("/api/docs/{}", doc["id"].as_str().unwrap());
    assert_eq!(server.get(&path).json(), doc);

    let stale = doc.to_string();
    doc["title"] = json!("Book two");
    let saved = server.request("PUT", &path, doc.to_string().as_bytes());
    assert_eq!(saved.json()["rev"], 2);
    assert_eq!(server.request("PUT", &path, stale.as_bytes()).status, 409);
    assert_eq!(server.get(&path).json()["title"], "Book two");
    assert_eq!(server.get("/api/docs").json()[0]["title"], "Book two");

    assert_eq!(server.request("DELETE", &path, b"").status, 200);
    assert_eq!(server.get("/api/docs").json(), json!([]));
    assert_eq!(server.get(&path).status, 400);
}

#[test]
fn word_files_go_out_and_come_back() {
    let server = Server::start();
    let doc = new_doc(&server, "Chapter");
    let export = format!("/api/docs/{}/export", doc["id"].as_str().unwrap());
    let out = server.request("POST", &export, b"").json();
    let path = out["path"].as_str().unwrap();
    // Relative paths are relative to the server's folder, which is ours.
    assert!(Path::new(path).starts_with(server.data()), "{path}");
    let bytes = std::fs::read(path).unwrap();

    let back = server.request("POST", "/api/import?title=Back", &bytes);
    assert_eq!(back.status, 200);
    let blocks = &back.json()["doc"]["blocks"];
    assert_eq!(blocks[0]["style"], "h1");
    assert_eq!(blocks[1]["runs"][0]["text"], "It was a nightmare.");
    assert_eq!(blocks[1]["runs"][0]["i"], true);

    assert_eq!(
        server
            .request("POST", "/api/import?title=x", b"not a Word file")
            .status,
        400
    );
}

#[test]
fn engines_have_the_agreed_shape() {
    let server = Server::start();
    let engines = server.get("/api/engines").json();
    assert!(!engines["speech"].as_array().unwrap().is_empty());
    for list in ["speech", "assistant"] {
        for model in engines[list].as_array().unwrap() {
            for key in [
                "id",
                "name",
                "bytes",
                "memory",
                "fit",
                "error_rate",
                "licence",
                "names",
                "note",
                "downloaded",
                "progress",
                "error",
            ] {
                assert!(model.get(key).is_some(), "{list} {key}");
            }
            assert_eq!(model["downloaded"], false);
        }
    }
    assert!(engines["apple"]["available"].is_boolean());
    let judge = &engines["helper"];
    assert_eq!(
        judge["available"].as_bool().unwrap(),
        judge["reason"].is_null()
    );
}

#[test]
fn deleting_a_model_touches_only_its_own_files() {
    let server = Server::start();
    let file = pretend_downloaded(&server, "whisper-small");
    let other = pretend_downloaded(&server, "nemotron-3.5");
    let part = file.with_extension("part");
    std::fs::write(&part, b"half").unwrap();
    let outside = server.data().join("outside.gguf");
    std::fs::write(&outside, b"keep").unwrap();
    assert!(downloaded(&server, "whisper-small"));

    for id in [
        "unknown",
        "..%2Foutside.gguf",
        "%2Fetc%2Fpasswd",
        "whisper-small-Q8_0.gguf",
        "silero-vad-v6.2-F32.gguf",
    ] {
        let r = server.request("DELETE", &format!("/api/models/{id}"), b"");
        assert_eq!(r.status, 400, "{id}");
    }
    assert!(file.exists() && other.exists() && part.exists() && outside.exists());

    let r = server.request("DELETE", "/api/models/whisper-small", b"");
    assert_eq!((r.status, r.json()), (200, json!({})));
    assert!(!file.exists() && !part.exists());
    assert!(other.exists() && outside.exists());
    assert!(!downloaded(&server, "whisper-small"));
    // Deleting what is not there is fine.
    assert_eq!(
        server
            .request("DELETE", "/api/models/whisper-small", b"")
            .status,
        200
    );

    // A model that is a link: the link goes, what it points to stays.
    #[cfg(unix)]
    {
        std::os::unix::fs::symlink(&outside, &file).unwrap();
        server.request("DELETE", "/api/models/whisper-small", b"");
        assert!(file.symlink_metadata().is_err() && outside.exists());
    }
}

#[test]
fn a_missing_model_is_refused_after_the_recording_is_kept() {
    let server = Server::start();
    let doc = new_doc(&server, "Book");
    let r = transcribe(&server, &doc, "model=whisper-small", &wav(&[0; 16000]));
    assert_eq!(r.status, 400);
    assert_eq!(r.json()["error"], "download this model first");
    // Even a request that makes no sense keeps the recording.
    let r = transcribe(&server, &doc, "model=nope&commands=x&quote=y", b"RIFFjunk");
    assert_eq!(r.status, 400);
    assert_eq!(saved_recordings(&server, &doc), 2);
}

#[test]
fn the_worker_ends_when_its_input_closes() {
    let dir = Temp::new();
    // A worker can write nothing: the server puts the detector there before.
    vocalink::speech::stt::place_detector(&dir.0).unwrap();
    let mut worker = Command::new(BIN)
        .args(["stt-worker", "--models"])
        .arg(&dir.0)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    let mut stdin = worker.stdin.take().unwrap();
    writeln!(stdin, "not a request").unwrap();
    let mut out = std::io::BufRead::lines(std::io::BufReader::new(worker.stdout.take().unwrap()));
    assert_eq!(out.next().unwrap().unwrap(), r#"{"ready":true}"#);
    assert!(out.next().unwrap().unwrap().contains("error"));
    drop(stdin);
    let start = Instant::now();
    let status = loop {
        if let Some(status) = worker.try_wait().unwrap() {
            break status;
        }
        if start.elapsed() > Duration::from_secs(10) {
            worker.kill().unwrap();
            panic!("the worker stayed");
        }
        std::thread::sleep(Duration::from_millis(20));
    };
    // It frees its models and returns, well within its grace period.
    assert!(status.success() && start.elapsed() < Duration::from_secs(4));
}

/// What was written down is marked, so that it may go; what failed is not.
#[test]
fn a_recording_is_renamed_once_its_words_are_handed_back() {
    let server = Server::start();
    let doc = new_doc(&server, "Book");
    pretend_downloaded(&server, "whisper-small");
    let dir = server
        .data()
        .join("data/audio")
        .join(doc["id"].as_str().unwrap());
    let names = || {
        let mut names: Vec<String> = std::fs::read_dir(&dir)
            .unwrap()
            .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
            .collect();
        names.sort();
        names
    };
    // Silence is delivered too, with commands and without.
    let silence = wav(&[0; 16000]);
    for query in ["model=whisper-small", "model=whisper-small&commands=0"] {
        assert_eq!(transcribe(&server, &doc, query, &silence).status, 200);
    }
    assert!(
        names().iter().all(|n| n.ends_with(".done.wav")),
        "{:?}",
        names()
    );
    let r = transcribe(&server, &doc, "model=whisper-small", b"RIFFjunk");
    assert_eq!(r.status, 400);
    assert_eq!(names().len(), 3);
    assert!(!names()[2].ends_with(".done.wav"), "{:?}", names());
}

/// A speech service on this computer that writes `text` for anything.
fn speech_service(server: &Server, text: &'static str) {
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://{}/v1", listener.local_addr().unwrap());
    std::thread::spawn(move || {
        for stream in listener.incoming() {
            let mut stream = std::io::BufReader::new(stream.unwrap());
            let mut length = 0;
            let mut line = String::new();
            while stream.read_line(&mut line).unwrap() > 2 {
                let lower = line.to_ascii_lowercase();
                if let Some(value) = lower.strip_prefix("content-length:") {
                    length = value.trim().parse().unwrap();
                }
                line.clear();
            }
            stream.read_exact(&mut vec![0; length]).unwrap();
            let body = json!({ "text": text }).to_string();
            write!(
                stream.get_mut(),
                "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                body.len()
            )
            .unwrap();
        }
    });
    let settings = json!({ "cloud": { "speech": { "kind": "openai", "url": url, "model": "m" } } });
    let r = server.request("PATCH", "/api/settings", settings.to_string().as_bytes());
    assert_eq!(r.status, 200);
}

/// The page may be closed before it has stored the words, and speech may come
/// back as nothing: the recording then stays.
#[test]
fn a_recording_is_marked_only_when_the_page_has_dealt_with_it() {
    let Some(audio) = speech("Yesterday my sister walked to the market.") else {
        eprintln!("SKIPPED recordings of speech: espeak-ng is missing");
        return;
    };
    let server = Server::start();
    let mut doc = new_doc(&server, "Book");
    let id = doc["id"].as_str().unwrap().to_string();
    let dir = server.data().join("data/audio").join(&id);
    let marked = || {
        let files = std::fs::read_dir(&dir).unwrap();
        let mut names: Vec<_> = files
            .filter_map(|e| e.unwrap().file_name().into_string().ok())
            .filter_map(|n| {
                n.strip_suffix(".done.wav")
                    .map(|n| n.parse::<u64>().unwrap())
            })
            .collect();
        names.sort();
        names
    };
    let say = || {
        let path = format!("/api/transcribe?doc={id}&engine=cloud&lang=en");
        let r = server.transcribe(&path, &audio);
        assert_eq!(r.status, 200, "{}", r.json());
        r.json()
    };
    let done = |id: &str, numbers: Value| {
        let body = json!({ "done": numbers }).to_string();
        let path = format!("/api/docs/{id}/recordings/done");
        server.request("POST", &path, body.as_bytes()).status
    };

    speech_service(&server, "(inaudible)");
    let unheard = say();
    assert_eq!(unheard["text"], "");
    assert_eq!(unheard["recording"], Value::Null, "nobody wrote it down");

    speech_service(&server, "To the market.");
    let first = say()["recording"].as_u64().unwrap();
    let second = say()["recording"].as_u64().unwrap();
    // A save with the words of the first, and one long after the second's answer:
    // the server does not guess which words it holds.
    std::thread::sleep(std::time::Duration::from_millis(2100));
    doc["blocks"][1]["runs"][0]["text"] = json!("To the market.");
    let r = server.request(
        "PUT",
        &format!("/api/docs/{id}"),
        doc.to_string().as_bytes(),
    );
    assert_eq!(r.status, 200);
    assert_eq!(marked(), [0u64; 0]);

    let other = new_doc(&server, "Other")["id"]
        .as_str()
        .unwrap()
        .to_string();
    assert_eq!(done(&other, json!([first])), 200);
    assert_eq!(marked(), [0u64; 0], "of another document");
    assert_eq!(done(&id, json!([first, 1])), 200);
    assert_eq!(marked(), [first]);
    assert_eq!(done(&id, json!([first, second])), 200, "again does no harm");
    assert_eq!(marked(), [first, second]);
    assert_ne!(done("..", json!([first])), 200);
}

#[test]
fn the_users_own_voice_commands_are_kept_within_limits() {
    let server = Server::start();
    assert_eq!(server.get("/api/settings").json()["phrases"], json!([]));
    let change = |list: Value| {
        let body = json!({ "phrases": list }).to_string();
        server.request("PATCH", "/api/settings", body.as_bytes())
    };
    let own = json!({ "say": " my sign off ", "write": "Kind regards,\r\n\r\nAyşe " });
    let kept = json!([{ "say": "my sign off", "write": "Kind regards,\n\nAyşe" }]);
    assert_eq!(change(json!([own])).json()["phrases"], kept);

    let one = |say: &str, write: String| json!({ "say": say, "write": write });
    for refused in [
        json!([one("", "text".into())]),
        json!([one("…", "text".into())]),
        json!([one("say", "  ".into())]),
        json!([one(&"a".repeat(101), "text".into())]),
        json!([one("say", "a".repeat(5001))]),
        json!([one("Say", "one".into()), one("say", "two".into())]),
        json!((0..101)
            .map(|i| one(&format!("say {i}"), "x".into()))
            .collect::<Vec<_>>()),
    ] {
        assert_ne!(change(refused).status, 200);
    }
    // Refused lists change nothing, and other changes leave them.
    server.request("PATCH", "/api/settings", b"{\"recordings\":7}");
    assert_eq!(server.get("/api/settings").json()["phrases"], kept);
    assert_eq!(change(json!([])).json()["phrases"], json!([]));
}

/// Another port is another page to a browser, so the server keeps what the
/// page remembers.
#[test]
fn the_pages_looks_and_habits_are_kept_by_the_server() {
    let server = Server::start();
    let kept = || server.get("/api/prefs").json()["prefs"].clone();
    let change = |part: Value| {
        let body = part.to_string();
        server
            .request("PATCH", "/api/prefs", body.as_bytes())
            .status
    };
    assert_eq!(kept(), Value::Null, "the page may still hand over its own");
    assert_eq!(change(json!({ "theme": "dark", "rate": "1.4" })), 200);
    assert_eq!(change(json!({ "rate": null, "goal": "5" })), 200);
    assert_eq!(kept(), json!({ "theme": "dark", "goal": "5" }));
    // Too much changes nothing.
    assert_eq!(change(json!({ "big": "x".repeat(100_000) })), 400);
    assert_eq!(kept(), json!({ "theme": "dark", "goal": "5" }));
    let host = format!("Host: 127.0.0.1:{}", server.port);
    let get = |path: &str| send(server.port, "GET", path, &[&host], b"");
    assert_eq!(get("/api/prefs").status, 403, "only for the page");
    // The page is coloured before it has asked for anything.
    let early = || String::from_utf8(get("/js/core/early.js").body).unwrap();
    // The first line is the server's: one of four words, and nothing else of the page's.
    let set = |script: &str| {
        let line = script.lines().next().unwrap();
        let at = line.find("localStorage.setItem").unwrap();
        line[at..].to_string()
    };
    assert_eq!(
        set(&early()),
        "localStorage.setItem(\"vocalink.theme\", \"dark\");"
    );
    assert!(early().contains("dataset.theme"));
    assert_eq!(change(json!({ "theme": "\"); alert(1); (\"" })), 200);
    assert_eq!(
        set(&early()),
        "localStorage.setItem(\"vocalink.theme\", \"auto\");"
    );
}

#[test]
fn how_long_recordings_stay_is_a_setting() {
    let server = Server::start();
    assert_eq!(server.get("/api/settings").json()["recordings"], 1);
    let change = |days: &str| {
        let body = format!("{{\"recordings\":{days}}}");
        server.request("PATCH", "/api/settings", body.as_bytes())
    };
    for days in ["7", "30", "0"] {
        assert_eq!(change(days).json()["recordings"].to_string(), days);
    }
    for days in ["2", "-1", "\"never\""] {
        assert_eq!(change(days).status, 400, "{days}");
    }
    assert_eq!(server.get("/api/settings").json()["recordings"], 0);
}

/// The server inside the test: with a data folder that is filled before it
/// starts, and a shell script in the place of the language model.
#[cfg(unix)]
struct Inside {
    port: u16,
    _runtime: tokio::runtime::Runtime,
    dir: Temp,
}

#[cfg(unix)]
impl Inside {
    fn start(dir: Temp, script: &str) -> Inside {
        let spec = vocalink::models::spec("qwen3.5-4b").unwrap();
        let models = vocalink::models::Models::new(dir.0.join("models"));
        let file = models.path(spec);
        std::fs::create_dir_all(file.parent().unwrap()).unwrap();
        std::fs::write(&file, script).unwrap();
        let handle = std::fs::File::options().write(true).open(&file).unwrap();
        handle.set_len(spec.files[0].bytes).unwrap();
        let runtime = tokio::runtime::Runtime::new().unwrap();
        let listener = runtime
            .block_on(tokio::net::TcpListener::bind("127.0.0.1:0"))
            .unwrap();
        let port = listener.local_addr().unwrap().port();
        let app = std::sync::Arc::new(vocalink::web::App {
            store: vocalink::store::Store::open(&dir.0).unwrap(),
            recordings: vocalink::recordings::Recordings::new(&dir.0),
            window: false,
            models,
            stt: vocalink::worker::Stt::start(dir.0.join("models")),
            assistant: vocalink::assistant::Assistant::new(Some("/bin/sh".into())),
            settings: vocalink::settings::Settings::open(&dir.0),
            net: vocalink::net::Net::new(false),
            dialogs: Box::new(vocalink::dialogs::None),
            port,
            exports: dir.0.join("exports"),
            token: "secret".into(),
            codes: Default::default(),
            quit: Default::default(),
        });
        runtime.spawn(async move { axum::serve(listener, vocalink::web::router(app)).await });
        Inside {
            port,
            _runtime: runtime,
            dir,
        }
    }

    fn post(&self, path: &str, body: &[u8]) -> Response {
        let host = format!("Host: localhost:{}", self.port);
        let headers = [
            host.as_str(),
            "x-vocalink: secret",
            "Content-Type: application/json",
        ];
        send(self.port, "POST", path, &headers, body)
    }
}

#[cfg(unix)]
#[test]
fn old_recordings_are_cleared_away_at_the_start() {
    let dir = Temp::new();
    let audio = dir.0.join("audio/1");
    std::fs::create_dir_all(&audio).unwrap();
    let put = |name: &str, days: u64| {
        let path = audio.join(name);
        let age = Duration::from_secs(days * 24 * 60 * 60 + 60);
        std::fs::File::create(&path)
            .unwrap()
            .set_modified(std::time::SystemTime::now() - age)
            .unwrap();
        path
    };
    let written = put("1.done.wav", 1);
    // From a version that did not rename.
    let older = put("2.wav", 29);
    // Not written down, and seen for the first time: it stays, however old.
    let unseen = put("3.wav", 4000);
    let _server = Inside::start(dir, "exit 0");
    let start = Instant::now();
    while written.exists() || !dir_of(&unseen).join("seen.json").exists() {
        assert!(start.elapsed() < Duration::from_secs(10), "still there");
        std::thread::sleep(Duration::from_millis(20));
    }
    assert!(older.exists() && unseen.exists());
}

/// `audio/` of a recording.
#[cfg(unix)]
fn dir_of(recording: &Path) -> &Path {
    recording.parent().unwrap().parent().unwrap()
}

/// Answers each question with `value`, and remembers what was asked.
#[cfg(unix)]
fn filling(value: &str) -> String {
    format!(
        "echo '{{\"ready\":true}}'\nasked=\"$(dirname \"$0\")/../asked\"\n\
         while read -r line; do printf '%s\\n' \"$line\" >> \"$asked\"; echo '{{\"value\":{value}}}'; done\n"
    )
}

#[cfg(unix)]
#[test]
fn a_diagram_is_written_from_the_form_the_model_fills() {
    let server = Inside::start(
        Temp::new(),
        &filling(
            r#"{"people":[{"name":"Ann","note":"","team":""},{"name":"Bo","note":"","team":""},{"name":"Nobody","note":"","team":""}],"relations":[{"from":"Ann","label":"sister of","to":"Bo"}]}"#,
        ),
    );
    let ask = |kind: &str, text: &str| {
        let body = json!({ "kind": kind, "about": "", "text": text, "title": "Home",
            "lang": "en", "model": "qwen3.5-4b" });
        server.post("/api/assistant/diagram", body.to_string().as_bytes())
    };
    let r = ask("characters", &"Ann is the sister of Bo. ".repeat(400));
    assert_eq!(r.status, 200, "{}", r.json());
    assert_eq!(
        r.json(),
        json!({ "title": "Characters of Home", "note": null,
            "mermaid": "flowchart LR\n  p1[\"Ann\"]\n  p2[\"Bo\"]\n  p1 -->|\"sister of\"| p2" })
    );
    // A long text is read in pieces, each with the form to fill.
    let asked = std::fs::read_to_string(server.dir.0.join("asked")).unwrap();
    let asked: Vec<Value> = asked
        .lines()
        .map(|l| serde_json::from_str(l).unwrap())
        .collect();
    assert_eq!(asked.len(), 3);
    for q in &asked {
        assert_eq!(q["op"], "fill");
        assert!(q["instruction"].as_str().unwrap().contains("(English)"));
        assert!(q["schema"]["properties"]["people"].is_object());
        assert!(q["text"].as_str().unwrap().len() <= 4500);
    }

    let r = ask("story", "Nothing happens.");
    assert_eq!(r.status, 400);
    let error = r.json()["error"].as_str().unwrap().to_string();
    assert!(error.starts_with("I found no steps"), "{error}");
    assert_eq!(ask("circles", "x").status, 400);
    let body = json!({ "kind": "story", "text": "x", "lang": "en", "model": "cloud" });
    let r = server.post("/api/assistant/diagram", body.to_string().as_bytes());
    assert_eq!(r.status, 400, "no service is set up");
    // With one, the network switch is asked before anything is sent.
    let settings = json!({ "cloud": { "assistant": {
        "kind": "openai", "url": "https://words.example/v1", "model": "m" } } });
    let host = format!("Host: localhost:{}", server.port);
    let headers = [
        host.as_str(),
        "x-vocalink: secret",
        "Content-Type: application/json",
    ];
    let changed = send(
        server.port,
        "PATCH",
        "/api/settings",
        &headers,
        settings.to_string().as_bytes(),
    );
    assert_eq!(changed.status, 200);
    let r = server.post("/api/assistant/diagram", body.to_string().as_bytes());
    assert_eq!((r.status, &r.json()["code"]), (403, &json!("offline")));
}

#[cfg(unix)]
#[test]
fn a_picture_is_saved_as_a_new_file() {
    let server = Inside::start(Temp::new(), "exit 0");
    let save = |name: &str, kind: &str, data: &[u8]| {
        let path = format!("/api/diagram/save?name={name}&kind={kind}");
        server.post(&path, data)
    };
    let exports = server.dir.0.join("exports");
    for n in ["", " (2)"] {
        let r = save("..%2Fmap", "svg", b"<svg/>");
        assert_eq!(r.status, 200, "{}", r.json());
        let path = r.json()["path"].as_str().unwrap().to_string();
        assert_eq!(Path::new(&path), exports.join(format!("-map{n}.svg")));
    }
    assert_eq!(save("a", "png", b"\x89PNG...").status, 200);
    for (kind, data) in [("svg", &b"#!/bin/sh"[..]), ("sh", b"<svg/>")] {
        assert_eq!(save("a", kind, data).status, 400, "{kind}");
    }
    // What the system says about a locked folder is not for the user.
    use std::os::unix::fs::PermissionsExt as _;
    let lock = |mode| {
        std::fs::set_permissions(&exports, std::fs::Permissions::from_mode(mode)).unwrap();
    };
    lock(0o500);
    let r = save("b", "svg", b"<svg/>").json()["error"].to_string();
    lock(0o700);
    assert!(
        r.contains("has no permission") && !r.contains("os error"),
        "{r}"
    );
}

/// Silence needs only the built-in speech detector, so this runs everywhere.
#[test]
fn the_worker_starts_on_demand_recovers_and_leaves_with_the_server() {
    let mut server = Server::start();
    let doc = new_doc(&server, "Book");
    pretend_downloaded(&server, "whisper-small");
    let silence = wav(&[0; 16000]);
    let quiet = |server: &Server| {
        let r = transcribe(server, &doc, "model=whisper-small", &silence);
        assert_eq!(
            (r.status, r.json()),
            (
                200,
                json!({ "text": "", "raw": "", "action": null, "warning": null, "empty": true })
            )
        );
    };
    // The server itself loads no model, not even the speech detector.
    assert_eq!(std::fs::read_dir(server.models()).unwrap().count(), 1);
    #[cfg(target_os = "linux")]
    assert_eq!(children(server.child.id()), [0u32; 0]);
    quiet(&server);

    // A command model that cannot be used is reported, and nothing else fails.
    let r = transcribe(
        &server,
        &doc,
        "model=whisper-small&smart=nope&quote=1",
        &silence,
    );
    assert_eq!(r.status, 200);
    assert!(r.json()["warning"].as_str().unwrap().contains("rules"));
    let r = transcribe(
        &server,
        &doc,
        "model=whisper-small&smart=nope&commands=0",
        &silence,
    );
    assert!(r.json()["warning"].is_null());

    // A broken recording is an error for that passage only.
    let r = transcribe(&server, &doc, "model=whisper-small", b"junk");
    assert_eq!(r.status, 400);
    quiet(&server);

    #[cfg(target_os = "linux")]
    {
        let first = children(server.child.id());
        assert_eq!(first.len(), 1, "one worker, kept running");
        let status = std::fs::read_to_string(format!("/proc/{}/status", first[0])).unwrap();
        assert!(status.contains("Seccomp:\t2"), "no network filter");
        let maps = std::fs::read_to_string(format!("/proc/{}/maps", server.child.id())).unwrap();
        assert!(!maps.contains(".gguf"));

        assert!(Command::new("kill")
            .args(["-9", &first[0].to_string()])
            .status()
            .unwrap()
            .success());
        // If the death is not yet noticed, that one passage reports it.
        let r = transcribe(&server, &doc, "model=whisper-small", &silence);
        if r.status != 200 {
            let error = r.json()["error"].to_string();
            assert!(error.contains("crashed"), "{error}");
        }
        quiet(&server);
        let second = children(server.child.id());
        assert_eq!(second.len(), 1);
        assert_ne!(first, second);

        // The server dies without a chance to tidy up.
        server.child.kill().unwrap();
        server.child.wait().unwrap();
        let start = Instant::now();
        while parent(second[0]).is_some() {
            assert!(start.elapsed() < Duration::from_secs(10), "worker stayed");
            std::thread::sleep(Duration::from_millis(20));
        }
    }
    #[cfg(not(target_os = "linux"))]
    server.child.kill().unwrap();
}

#[cfg(unix)]
#[test]
fn a_real_passage_goes_through_the_worker() {
    let models = std::env::var_os("VOCALINK_MODELS")
        .map_or_else(|| REAL_MODELS.into(), std::path::PathBuf::from);
    let id = ["nemotron-3.5", "cohere-transcribe-2.0", "whisper-small"]
        .into_iter()
        .find(|id| models.join(file_of(id)).is_file())
        .unwrap_or("nemotron-3.5");
    let real = std::fs::canonicalize(models.join(file_of(id))).unwrap_or_default();
    let Some(audio) = speech(
        "Yesterday afternoon my sister walked to the market to buy some fresh bread and apples.",
    ) else {
        eprintln!("SKIPPED real transcription: espeak-ng is missing");
        return;
    };
    if !real.is_file() {
        eprintln!("SKIPPED real transcription: no {}", real.display());
        return;
    }
    let server = Server::start();
    std::os::unix::fs::symlink(&real, server.models().join(file_of(id))).unwrap();
    let doc = new_doc(&server, "Book");

    // A model file that cannot be loaded is an error, and the next one works.
    let broken = ["whisper-small", "nemotron-3.5"]
        .into_iter()
        .find(|b| *b != id)
        .unwrap();
    pretend_downloaded(&server, broken);
    let r = transcribe(&server, &doc, &format!("model={broken}"), &audio);
    assert_eq!(r.status, 400);
    assert!(r.json()["error"]
        .as_str()
        .unwrap()
        .contains("cannot load the model"));

    let r = transcribe(&server, &doc, &format!("model={id}"), &audio);
    assert_eq!(r.status, 200, "{}", r.json());
    let text = r.json()["text"].as_str().unwrap().to_lowercase();
    eprintln!("heard: {text}");
    assert!(text.contains("sister") && text.contains("market"), "{text}");

    // Deleting removes the link and unloads; the real file is untouched.
    let r = server.request("DELETE", &format!("/api/models/{id}"), b"");
    assert_eq!(r.status, 200);
    assert!(real.is_file());
    let r = transcribe(&server, &doc, &format!("model={id}"), &audio);
    assert_eq!(r.status, 400);
}

/// Other accounts can read the command line of a browser, so it must not hold
/// the secret, only a code that is good once.
#[cfg(target_os = "linux")]
#[test]
fn a_browser_is_started_with_a_code_that_works_once() {
    use std::io::BufReader;
    use std::process::{Command, Stdio};
    let dir = Temp::new();
    let opener = dir.0.join("xdg-open");
    let samples = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/samples");
    std::os::unix::fs::symlink(Path::new(samples).join("xdg-open"), &opener).unwrap();
    let path = format!("{}:{}", dir.0.display(), std::env::var("PATH").unwrap());
    let port = std::net::TcpListener::bind("127.0.0.1:0")
        .unwrap()
        .local_addr()
        .unwrap()
        .port();
    let command = || {
        let mut command = Command::new(BIN);
        command
            .args(["--browser", "--port", &port.to_string(), "--data"])
            .arg(dir.0.join("data"))
            .env("PATH", &path)
            .env("HOME", &dir.0)
            .stdout(Stdio::piped());
        command
    };
    let mut server = command().spawn().unwrap();
    let mut line = String::new();
    BufReader::new(server.stdout.as_mut().unwrap())
        .read_line(&mut line)
        .unwrap();
    let secret = std::fs::read_to_string(dir.0.join("data/session")).unwrap();
    let opened = |count: usize| loop {
        let text = std::fs::read_to_string(dir.0.join("opened")).unwrap_or_default();
        if text.lines().count() >= count && text.ends_with('\n') {
            break text.lines().last().unwrap().to_string();
        }
        std::thread::sleep(std::time::Duration::from_millis(20));
    };
    let first = opened(1);
    assert!(command().status().unwrap().success());
    let second = opened(2);
    let host = format!("Host: 127.0.0.1:{port}");
    for url in [first, second] {
        assert!(!url.contains(&secret), "{url}");
        let path = url
            .strip_prefix(&format!("http://127.0.0.1:{port}"))
            .unwrap();
        let get = || send(port, "GET", path, &[&host], b"").head;
        assert!(get().contains(&format!("location: /#s={secret}")));
        assert!(!get().contains("location:"), "good only once");
    }
    // The lasting secret still opens the page, for scripts.
    let page = send(port, "GET", &format!("/?k={secret}"), &[&host], b"");
    assert!(page.head.contains("location: /#s="));
    // Asking for a code takes the secret.
    let headers = [host.as_str(), "x-vocalink: 1"];
    assert_eq!(send(port, "POST", "/api/code", &headers, b"").status, 403);
    let _ = server.kill();
    let _ = server.wait();
}

/// A folder with `data/docs` in it is the library only for the program built
/// in that folder.
#[cfg(target_os = "linux")]
#[test]
fn data_next_to_the_current_folder_is_used_only_in_the_source() {
    use std::io::BufReader;
    use std::process::{Command, Stdio};
    let says = |program: &Path, folder: &Path| {
        let port = std::net::TcpListener::bind("127.0.0.1:0")
            .unwrap()
            .local_addr()
            .unwrap()
            .port();
        let mut server = Command::new(program)
            .args(["--browser", "--no-open", "--port", &port.to_string()])
            .current_dir(folder)
            .env("HOME", folder.join("home"))
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
        let mut line = String::new();
        BufReader::new(server.stdout.as_mut().unwrap())
            .read_line(&mut line)
            .unwrap();
        let _ = server.kill();
        let _ = server.wait();
        line
    };
    let dir = Temp::new();
    std::fs::create_dir_all(dir.0.join("data/docs")).unwrap();
    std::fs::create_dir(dir.0.join("home")).unwrap();
    let home = format!("(documents in {})", dir.0.join("home/VocalInk").display());
    let line = says(Path::new(BIN), &dir.0);
    assert!(line.contains(&home), "{line}");
    // The folder of the source, as `run.sh` starts it.
    let source = Path::new(env!("CARGO_TARGET_TMPDIR")).join("checkout");
    let _ = std::fs::remove_dir_all(&source);
    std::fs::create_dir_all(source.join("target/release")).unwrap();
    std::fs::create_dir_all(source.join("data/docs")).unwrap();
    std::fs::write(source.join("Cargo.toml"), "").unwrap();
    let program = source.join("target/release/vocalink");
    std::fs::hard_link(BIN, &program).unwrap();
    let line = says(&program, &source);
    assert!(line.contains("(documents in data)"), "{line}");
    std::fs::remove_dir_all(source).unwrap();
}

/// Apple's language data comes from the internet: only with leave.
#[cfg(target_os = "linux")]
#[test]
fn apples_language_data_is_downloaded_only_with_leave() {
    let Some(audio) = speech("Yesterday my sister walked to the market.") else {
        eprintln!("SKIPPED: espeak-ng is not installed");
        return;
    };
    let folder = Path::new(env!("CARGO_TARGET_TMPDIR")).join("apple");
    let _ = std::fs::remove_dir_all(&folder);
    std::fs::create_dir_all(&folder).unwrap();
    let program = folder.join("vocalink");
    std::fs::hard_link(BIN, &program).unwrap();
    let helper = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/samples/apple-dictation");
    std::os::unix::fs::symlink(helper, folder.join("apple-dictation")).unwrap();
    let server = Server::start_program(&program, &[]);
    let doc = new_doc(&server, "Said");

    let id = doc["id"].as_str().unwrap();
    let query = format!("/api/transcribe?doc={id}&engine=apple&lang=en&commands=0");
    let ask = |path: &str| server.transcribe(path, &audio);
    let refused = ask(&query);
    let body = refused.json();
    assert_eq!((refused.status, &body["code"]), (403, &json!("offline")));
    assert!(body["error"].as_str().unwrap().contains("Apple"), "{body}");
    assert!(!folder.join("language-data").exists());

    let allowed = ask(&format!("{query}&once=1"));
    assert_eq!(allowed.json()["text"], "the helper heard this");
    // Once it is there, nothing has to be asked.
    let again = ask(&query);
    assert_eq!(again.json()["text"], "the helper heard this");
    std::fs::remove_dir_all(folder).unwrap();
}
