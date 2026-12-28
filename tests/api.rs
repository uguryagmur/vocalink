//! The real program, over HTTP. Nothing is downloaded and nothing leaves this
//! computer.

mod common;

use common::*;
use serde_json::{json, Value};
use std::{
    io::Write,
    path::Path,
    process::{Command, Stdio},
    time::{Duration, Instant},
};

/// Models that are already on the developer's machine; only read.
const REAL_MODELS: &str = "/home/admin/Shop/ai/dactilo/data/models";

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
    let engines = server.get("/api/engines").json();
    let model = ["models", "command_models"]
        .iter()
        .flat_map(|k| engines[k].as_array().unwrap())
        .find(|m| m["id"] == id)
        .unwrap_or_else(|| panic!("no model {id}"))
        .clone();
    let file = server.models().join(file_of(id));
    std::fs::File::create(&file)
        .unwrap()
        .set_len(model["bytes"].as_u64().unwrap())
        .unwrap();
    file
}

fn file_of(id: &str) -> &'static str {
    match id {
        "whisper-small" => "whisper-small-Q8_0.gguf",
        "nemotron-3.5" => "nemotron-3.5-asr-streaming-0.6b-Q8_0.gguf",
        _ => panic!("add the file name of {id}"),
    }
}

fn downloaded(server: &Server, id: &str) -> bool {
    let engines = server.get("/api/engines").json();
    let models = engines["models"].as_array().unwrap();
    models.iter().find(|m| m["id"] == id).unwrap()["downloaded"] == true
}

fn transcribe(server: &Server, doc: &Value, query: &str, audio: &[u8]) -> Response {
    let doc = doc["id"].as_str().unwrap();
    let path = format!("/api/transcribe?doc={doc}&engine=local&lang=en&{query}");
    server.request("POST", &path, audio)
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
        assert_eq!(status(method, path, &[&good]), 403, "{method} {path}");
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
    assert!(!engines["models"].as_array().unwrap().is_empty());
    for list in ["models", "command_models"] {
        for model in engines[list].as_array().unwrap() {
            for key in [
                "id",
                "name",
                "bytes",
                "langs",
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
    let judge = &engines["judge"];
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
    let r = transcribe(&server, &doc, "model=nope&commands=x&quote=y", b"junk");
    assert_eq!(r.status, 400);
    assert_eq!(saved_recordings(&server, &doc), 2);
}

#[test]
fn workers_cannot_reach_the_network() {
    let probe = |program: &Path, args: &[&str]| {
        let out = Command::new(program).args(args).output().unwrap();
        assert!(
            out.status.success(),
            "{}",
            String::from_utf8_lossy(&out.stderr)
        );
        assert_eq!(String::from_utf8_lossy(&out.stdout).trim(), "blocked");
    };
    probe(Path::new(BIN), &["stt-worker", "--probe"]);
    let judge = Path::new(BIN).with_file_name("vocalink-judge");
    if judge.is_file() {
        probe(&judge, &["--probe"]);
    } else {
        eprintln!("SKIPPED the judge probe: {} is not built", judge.display());
    }
}

#[test]
fn the_worker_ends_when_its_input_closes() {
    let dir = Temp::new();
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
    while worker.try_wait().unwrap().is_none() {
        if start.elapsed() > Duration::from_secs(10) {
            worker.kill().unwrap();
            panic!("the worker stayed");
        }
        std::thread::sleep(Duration::from_millis(20));
    }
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
            (200, json!({ "text": "", "action": null, "warning": null }))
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
    let id = "nemotron-3.5";
    let real = Path::new(REAL_MODELS).join(file_of(id));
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
    pretend_downloaded(&server, "whisper-small");
    let r = transcribe(&server, &doc, "model=whisper-small", &audio);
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
