//! The assistant's two routes, with a shell script in the place of the model
//! program, and the real program with a real model when one is there.

mod common;

use common::BIN;
#[cfg(unix)]
use common::{send, Temp};
use serde_json::{json, Value};
#[cfg(unix)]
use std::sync::Arc;
use std::{
    path::Path,
    time::{Duration, Instant},
};
#[cfg(unix)]
use vocalink::web;
use vocalink::{
    assistant::{Assistant, Rewrite},
    models,
};

const TOOLS: &str = include_str!("../experiments/assistant/tools.json");
const MODEL: &str = "qwen3.5-4b";

fn tools() -> Value {
    serde_json::from_str(TOOLS).unwrap()
}

/// The server, with `script` as the model file: the "program" that loads it is
/// the shell.
#[cfg(unix)]
struct Server {
    port: u16,
    _runtime: tokio::runtime::Runtime,
    dir: Temp,
}

#[cfg(unix)]
impl Server {
    fn start(script: &str) -> Server {
        Server::with("/bin/sh", script)
    }

    fn with(program: &str, script: &str) -> Server {
        let dir = Temp::new();
        let spec = models::spec(MODEL).unwrap();
        let models = models::Models::new(dir.0.join("models"));
        let file = models.path(spec);
        std::fs::create_dir_all(file.parent().unwrap()).unwrap();
        // A file of the right size counts as downloaded.
        std::fs::write(&file, script).unwrap();
        let handle = std::fs::File::options().write(true).open(&file).unwrap();
        handle.set_len(spec.files[0].bytes).unwrap();
        let runtime = tokio::runtime::Runtime::new().unwrap();
        let listener = runtime
            .block_on(tokio::net::TcpListener::bind("127.0.0.1:0"))
            .unwrap();
        let port = listener.local_addr().unwrap().port();
        let app = Arc::new(web::App {
            store: vocalink::store::Store::open(&dir.0).unwrap(),
            recordings: vocalink::recordings::Recordings::new(&dir.0),
            window: false,
            models,
            stt: vocalink::worker::Stt::start(dir.0.join("models")),
            assistant: Assistant::new(Some(program.into())),
            settings: vocalink::settings::Settings::open(&dir.0),
            net: vocalink::net::Net::new(false),
            dialogs: Box::new(vocalink::dialogs::None),
            port,
            exports: dir.0.clone(),
            token: "secret".into(),
            codes: Default::default(),
            quit: Default::default(),
        });
        runtime.spawn(async move { axum::serve(listener, web::router(app)).await });
        Server {
            port,
            _runtime: runtime,
            dir,
        }
    }

    fn post(&self, path: &str, body: &Value) -> (u16, Value) {
        self.send("POST", path, body)
    }

    fn send(&self, method: &str, path: &str, body: &Value) -> (u16, Value) {
        let host = format!("Host: localhost:{}", self.port);
        let headers = [
            host.as_str(),
            "x-vocalink: secret",
            "Content-Type: application/json",
        ];
        let reply = send(
            self.port,
            method,
            path,
            &headers,
            body.to_string().as_bytes(),
        );
        (reply.status, reply.json())
    }

    fn heard(&self, utterance: &str, model: &str) -> (u16, Value) {
        self.ask(utterance, model, false)
    }

    fn ask(&self, utterance: &str, model: &str, sure: bool) -> (u16, Value) {
        let body = json!({ "utterance": utterance, "lang": "en", "model": model, "sure": sure,
            "tools": tools(), "context": { "before": "b".repeat(5000), "secret": "x" } });
        self.post("/api/assistant", &body)
    }

    /// What the program was asked.
    fn asked(&self) -> String {
        std::fs::read_to_string(self.dir.0.join("asked")).unwrap_or_default()
    }
}

/// Answers each question with the next of `answers`, and remembers it.
#[cfg(unix)]
fn script(answers: &[&str]) -> String {
    let mut out = String::from("echo '{\"ready\":true}'\nasked=\"$(dirname \"$0\")/../asked\"\n");
    for answer in answers {
        out += &format!(
            "read -r line || exit 0\nprintf '%s\\n' \"$line\" >> \"$asked\"\necho '{answer}'\n"
        );
    }
    out + "read -r line\nexit 0\n"
}

#[test]
#[cfg(unix)]
fn only_calls_that_fit_the_tools_reach_the_page() {
    let server = Server::start(&script(&[
        r#"{"parts":[{"text":"He left."},{"heard":"Do it.","calls":[{"tool":"shell","args":{}}]},{"heard":"Save.","calls":[{"tool":"save","args":{}}],"score":4}]}"#,
        r#"{"parts":[{"heard":"Save.","calls":[{"tool":"save","args":{}}],"score":4}]}"#,
        r#"{"parts":[{"text":"Save me.","maybe":[{"tool":"save","args":{}}],"score":1}]}"#,
    ]));
    let save = json!([{ "tool": "save", "args": {} }]);
    let (status, reply) = server.heard("He left. Do it. Save.", MODEL);
    assert_eq!(status, 200, "{reply}");
    let parts = json!([{ "text": "He left. Do it." }, { "heard": "Save.", "calls": save }]);
    assert_eq!(reply["parts"], parts);
    assert!(reply["warning"].is_string(), "{reply}");
    // Story and instruction together: older callers must not drop the story.
    assert_eq!(reply["calls"], json!([]));
    let (_, reply) = server.heard("Save.", MODEL);
    assert_eq!(reply["calls"], save);
    let (_, reply) = server.heard("Save me.", MODEL);
    let parts = json!([{ "text": "Save me.", "maybe": save }]);
    assert_eq!(
        reply,
        json!({ "parts": parts, "calls": [], "warning": null })
    );
    // Only the contract's fields, cut to size, go to the program.
    let asked = server.asked();
    assert!(asked.contains(&"b".repeat(600)) && !asked.contains(&"b".repeat(601)));
    assert!(!asked.contains("secret"), "{asked}");
    // A long passage is dictation without asking.
    let long = "word ".repeat(500);
    let (_, reply) = server.heard(&long, MODEL);
    assert_eq!(reply["parts"], json!([{ "text": long.trim() }]));
    assert_eq!(server.asked().lines().count(), 3);
}

#[test]
#[cfg(unix)]
fn an_answer_that_lost_words_is_not_used() {
    let said = "He left. Save.";
    for answer in [
        r#"{"parts":[{"heard":"Save.","calls":[{"tool":"save","args":{}}]}]}"#,
        r#"{"parts":[{"text":"He left. He left."},{"heard":"Save.","calls":[{"tool":"save","args":{}}]}]}"#,
        r#"{"parts":[]}"#,
    ] {
        let server = Server::start(&script(&[answer]));
        let (_, reply) = server.heard(said, MODEL);
        assert_eq!(reply["parts"], json!([{ "text": said }]), "{answer}");
        assert!(reply["warning"].is_string());
    }
}

#[test]
#[cfg(unix)]
fn a_dead_helper_leaves_the_words_to_be_written() {
    let server = Server::start("echo '{\"ready\":true}'\nexit 0\n");
    let said = "Delete the last sentence.";
    let (status, reply) = server.heard(said, MODEL);
    assert_eq!(status, 200, "{reply}");
    assert_eq!(reply["parts"], json!([{ "text": said }]));
    assert_eq!(reply["calls"], json!([]));
    let warning = reply["warning"].as_str().unwrap();
    assert!(warning.contains("did not work"), "{warning}");
    // With the instruction key it is not written, only not understood.
    let (_, reply) = server.ask(said, MODEL, true);
    assert_eq!(reply["parts"], json!([{ "heard": said, "calls": [] }]));
}

/// The helper is there and cannot be started: why is for the log.
#[test]
#[cfg(unix)]
fn what_the_system_says_does_not_reach_the_user() {
    let server = Server::with("/etc/passwd", "");
    let (_, reply) = server.heard("Save.", MODEL);
    let warning = reply["warning"].as_str().unwrap();
    assert!(!warning.contains("os error"), "{warning}");
    assert!(warning.contains("no permission"), "{warning}");
    let body = json!({ "instruction": "shorter", "text": "A.", "lang": "en", "model": MODEL });
    let measured = format!("/api/models/{MODEL}/measure");
    let picture = json!({ "kind": "characters", "text": "A.", "lang": "en", "model": MODEL });
    let prepare = json!({ "model": MODEL, "tools": tools() });
    for (path, body) in [
        ("/api/assistant/write", &body),
        ("/api/assistant/prepare", &prepare),
        ("/api/assistant/diagram", &picture),
        (measured.as_str(), &json!({})),
    ] {
        let (status, reply) = server.post(path, body);
        let error = reply["error"].as_str().unwrap();
        assert_eq!(status, 400, "{path}: {error}");
        assert!(!error.contains("os error"), "{path}: {error}");
        assert!(error.contains("no permission"), "{path}: {error}");
    }
}

#[test]
#[cfg(unix)]
fn writing_and_what_it_refuses() {
    let server = Server::start(&script(&[r#"{"text":"Shorter."}"#, r#"{"text":"  "}"#]));
    let write = |instruction: &str, text: &str, model: &str| {
        let body =
            json!({ "instruction": instruction, "text": text, "lang": "en", "model": model });
        server.post("/api/assistant/write", &body)
    };
    assert_eq!(
        write("shorter", "A long one.", MODEL),
        (200, json!({ "text": "Shorter." }))
    );
    // An empty answer must not replace the passage.
    for (instruction, text, model) in [
        ("shorter", "A long one.", MODEL),
        ("", "x", MODEL),
        ("shorter", &"x".repeat(6001), MODEL),
        ("shorter", "x", "whisper-large-v3"),
        ("shorter", "x", "qwen3.5-9b"),
    ] {
        let (status, reply) = write(instruction, text, model);
        assert_eq!(status, 400, "{reply}");
        assert!(reply["error"].is_string());
        assert_eq!(text.len() > 6000, reply["code"] == "too_long", "{reply}");
    }
}

#[test]
#[cfg(unix)]
fn writing_is_cancelled_by_the_name_of_its_job() {
    // Answers the question only when told to stop.
    let server = Server::start(
        "echo '{\"ready\":true}'\nasked=\"$(dirname \"$0\")/../asked\"\n\
         read -r line; printf '%s\\n' \"$line\" >> \"$asked\"\n\
         read -r stop; echo '{\"cancelled\":true}'; read -r line\n",
    );
    let body = json!({ "instruction": "shorter", "text": "A long one.", "lang": "en",
        "model": MODEL, "job": "text", "attempt": 3 });
    std::thread::scope(|scope| {
        let writing = scope.spawn(|| server.post("/api/assistant/write", &body));
        while !server.asked().contains("\"attempt\":3") {
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        let (status, _) = server.send("DELETE", "/api/assistant/jobs/text", &json!({}));
        assert_eq!(status, 200);
        let (status, reply) = writing.join().unwrap();
        assert_eq!(
            (status, &reply["code"]),
            (400, &json!("cancelled")),
            "{reply}"
        );
    });
}

#[test]
#[cfg(unix)]
fn a_pause_is_only_looked_at_on_this_computer() {
    let server = Server::start(&script(&[r#"{"scores":[-9.5,-2]}"#, r#"{"scores":[-1]}"#]));
    let pause = |model: &str, options: &[&str]| {
        let body = json!({ "model": model, "before": "She walked to the", "options": options, "job": "join1" });
        server.post("/api/assistant/join", &body)
    };
    let two = [". Harbour", " harbour"];
    let (status, reply) = pause(MODEL, &two);
    assert_eq!((status, &reply["scores"]), (200, &json!([-9.5, -2.0])));
    // An answer that does not fit is none.
    assert_eq!(pause(MODEL, &two).0, 400);
    let asked = server.asked();
    assert!(asked.contains(r#""op":"likely""#), "{asked}");
    let long = "x".repeat(20_000);
    for (model, options) in [
        ("cloud", &two[..]),
        (MODEL, &two[..1]),
        (MODEL, &[long.as_str(), "x"]),
    ] {
        assert_eq!(pause(model, options).0, 400, "{model}");
    }
    assert_eq!(server.asked(), asked);
}

#[test]
#[cfg(unix)]
fn the_cloud_is_not_asked_without_leave() {
    let server = Server::start("exit 0\n");
    let (status, reply) = server.heard("Save.", "cloud");
    // With cloud services built the refusal is "offline"; without them they
    // say that they are missing, and the words stay.
    match status {
        403 => assert_eq!(reply["code"], "offline"),
        _ => assert_eq!(reply["calls"], json!([]), "{reply}"),
    }
}

#[test]
fn a_real_model_tells_an_instruction_from_the_story() {
    let spec = models::spec(MODEL).unwrap();
    let dir = std::env::var_os("VOCALINK_MODELS")
        .unwrap_or_else(|| concat!(env!("CARGO_MANIFEST_DIR"), "/data/models").into());
    let model = Path::new(&dir).join(spec.files[0].name());
    let program = Path::new(BIN).with_file_name("vocalink-assistant");
    if !model.is_file() || !program.is_file() {
        eprintln!(
            "SKIPPED the assistant with a real model: none in the models folder, or not built"
        );
        return;
    }
    let assistant = Assistant::new(Some(program));
    let decide = |utterance| {
        assistant
            .decide(&model, "en", utterance, false, &tools(), &json!({}))
            .unwrap()
    };
    let parts = decide("The rain had stopped. Remove the last three sentences.");
    assert_eq!(parts[0], json!({ "text": "The rain had stopped." }));
    let call = &parts[1]["calls"][0];
    assert_eq!(call["tool"], "delete", "{parts}");
    assert_eq!(call["args"]["target"]["count"], 3, "{parts}");
    let story = decide("Remove the last three sentences, said the editor.");
    assert!(story[0]["calls"].is_null(), "{story}");
    let job = assistant.job("text");
    let goes_on = |before: &str, options: [&str; 2]| {
        let options = options.map(String::from);
        assistant.likely(&model, before, &options, &job).unwrap()
    };
    let pause = || {
        goes_on(
            "She walked slowly to the",
            [". Old harbour", " old harbour"],
        )
    };
    let first_pause = pause();
    assert!(first_pause[1] > first_pause[0] + 2.0, "{first_pause:?}");
    let end = goes_on(
        "The rain had stopped",
        [". Nobody was on", " nobody was on"],
    );
    assert!(end[0] > end[1], "{end:?}");
    let context = json!({});
    let write = |instruction, text, attempt, job| {
        let rewrite = Rewrite {
            lang: "en",
            instruction,
            text,
            context: &context,
            attempt,
        };
        assistant.write(&model, &rewrite, job)
    };
    let swap = "replace the word cat with the word dog";
    let text = write(swap, "The cat slept.", 1, &job).unwrap();
    assert!(text.contains("dog"), "{text}");
    let tokens = assistant.count(&model, "The cat slept.").unwrap();
    assert!((3..8).contains(&tokens), "{tokens}");
    let speed = assistant.measure(&model, &job).unwrap();
    eprintln!("measured: {speed}");
    assert!(speed["read"].as_f64() > Some(0.0), "{speed}");
    // Another attempt is another wording.
    let old = "The old man walked slowly down the empty road towards the sea.";
    let say = "say this in other words";
    let first = write(say, old, 1, &job).unwrap();
    assert_ne!(write(say, old, 2, &job).unwrap(), first);
    // Nothing of all that was asked in between is carried along.
    assert_eq!(write(say, old, 1, &job).unwrap(), first);
    assert_eq!(pause(), first_pause);
    // Too long is refused before writing.
    let began = Instant::now();
    let long = "Yağmur durmuştu ve yol bomboştu; kimse gelmedi. ".repeat(375);
    let error = write("shorten it", &long, 1, &job).unwrap_err();
    assert!(began.elapsed() < Duration::from_secs(1), "{error}");
    let code = |e: &anyhow::Error| e.downcast_ref::<vocalink::fault::Fault>().map(|f| f.code);
    assert_eq!(code(&error), Some("too_long"), "{error}");
    // A cancel ends a long answer, and the next instruction is quick.
    let cancelled = std::thread::scope(|scope| {
        let poem = scope.spawn(|| write("write a very long story", "", 1, &job));
        std::thread::sleep(Duration::from_secs(5));
        let began = Instant::now();
        assistant.cancel("text");
        let error = poem.join().unwrap().unwrap_err();
        assert_eq!(code(&error), Some("cancelled"), "{error}");
        began
    });
    // The writing stopped at once, and the model that reads is the same one.
    assert!(cancelled.elapsed() < Duration::from_secs(2));
    decide("Remove the last three sentences.");
    eprintln!("cancel, then decide: {:?}", cancelled.elapsed());
    assert_eq!(assistant.starts(), 1);
}
