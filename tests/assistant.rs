//! The assistant's two routes, with a shell script in the place of the model
//! program, and the real program with a real model when one is there.

mod common;

use common::BIN;
#[cfg(unix)]
use common::{send, Temp};
use serde_json::{json, Value};
use std::path::Path;
#[cfg(unix)]
use std::sync::Arc;
#[cfg(unix)]
use vocalink::web;
use vocalink::{assistant::Assistant, models};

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
            assistant: Assistant::new(Some("/bin/sh".into())),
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
        let host = format!("Host: localhost:{}", self.port);
        let headers = [
            host.as_str(),
            "x-vocalink: secret",
            "Content-Type: application/json",
        ];
        let reply = send(
            self.port,
            "POST",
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
    }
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
    let text = assistant
        .write(
            &model,
            "en",
            "replace the word cat with the word dog",
            "The cat slept.",
            &json!({}),
        )
        .unwrap();
    assert!(text.contains("dog"), "{text}");
}
