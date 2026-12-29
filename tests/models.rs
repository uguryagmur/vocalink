//! What the program offers on different computers and in different languages.

mod common;

use common::Server;
#[cfg(unix)]
use common::{send, Temp};
use serde_json::{json, Value};
#[cfg(unix)]
use std::sync::Arc;

fn ids(list: &Value) -> Vec<&str> {
    let list = list.as_array().unwrap();
    list.iter().map(|m| m["id"].as_str().unwrap()).collect()
}

#[test]
fn a_small_computer_is_offered_small_models() {
    let server = Server::start_with(&[("VOCALINK_MEMORY_GB", "8")]);
    let hardware = server.get("/api/hardware").json();
    assert_eq!(hardware["memory"], 8u64 << 30);
    assert!(hardware["summary"]
        .as_str()
        .unwrap()
        .ends_with("8 GB memory"));
    let engines = server.get("/api/engines?lang=en").json();
    let budget = hardware["budget"].as_u64().unwrap();
    for list in ["speech", "assistant"] {
        assert!(!ids(&engines[list]).is_empty(), "{list}");
        for model in engines[list].as_array().unwrap() {
            let [memory, own, cached] =
                ["memory", "own", "cached"].map(|f| model[f].as_u64().unwrap());
            assert!(own <= budget && memory == own + cached, "{model}");
        }
    }
    // What does not fit is named, with why.
    let others = engines["others"].as_array().unwrap();
    let big = others.iter().find(|m| m["id"] == "qwen4-35b-a3b").unwrap();
    assert_eq!(big["fit"], "too_big");
    let reason = big["reason"].as_str().unwrap();
    assert!(reason.ends_with("; this computer has 8"), "{reason}");
    assert!(!ids(&engines["assistant"]).contains(&"qwen4-35b-a3b"));
    assert!(!ids(&engines["assistant"]).contains(&"gemma-4-26b-a4b"));
    assert!(engines["hidden"].as_u64().unwrap() > 0);
}

#[test]
fn an_assistant_says_how_often_it_was_right() {
    let server = Server::start_with(&[("VOCALINK_MEMORY_GB", "16")]);
    let engines = server.get("/api/engines?lang=en").json();
    let assistants = engines["assistant"].as_array().unwrap();
    let of = |id| assistants.iter().find(|m| m["id"] == id).unwrap();
    assert_eq!(of("gemma-4-e4b")["right"], 68);
    assert_eq!(of("gemma-4-e4b")["retired"], false);
    assert_eq!(of("gemma-4-e2b")["right"], 46);
    let e4b = of("gemma-4-e4b");
    assert_eq!(
        e4b["quality"],
        json!({ "at_once": 56, "offered": 17, "of": 92, "story": 4, "story_of": 66 })
    );
    assert_eq!(
        (&e4b["context"], &e4b["context_max"], &e4b["words"]),
        (&json!(8192), &json!(131_072), &json!(5500))
    );
    assert_eq!(e4b["speed"]["measured"], false);
    // A guess from the number of cores.
    assert!(e4b["speed"]["tokens"]["write"].as_f64().unwrap() > 0.0);
    let choices = e4b["contexts"].as_array().unwrap();
    let tokens: Vec<_> = choices
        .iter()
        .map(|c| c["tokens"].as_u64().unwrap())
        .collect();
    assert_eq!(tokens, [4096, 8192, 16384, 32768]);
    // What it holds grows with what it is given, and counts in the memory.
    assert_eq!(e4b["memory"], choices[1]["memory"]);
    assert_eq!(
        choices[3]["memory"].as_u64().unwrap() - choices[0]["memory"].as_u64().unwrap(),
        (28 * 16) << 20
    );
    assert!(choices[3]["wait"].as_f64() > choices[0]["wait"].as_f64());
    assert!(e4b["speed"]["write"].as_f64().unwrap() > 0.0);
    assert_eq!(e4b["reason"], Value::Null);
    let speech = &engines["speech"][0];
    assert_eq!(speech["context"], Value::Null);
    assert_eq!(speech["speed"]["write"], Value::Null);
    // The choice is stored for this model, and only one that goes is taken.
    let set = |body: &str| server.request("PATCH", "/api/settings", body.as_bytes());
    assert_eq!(set(r#"{"context":{"gemma-4-e4b":5000}}"#).status, 400);
    assert_eq!(set(r#"{"context":{"whisper-large-v3":4096}}"#).status, 400);
    let kept = set(r#"{"context":{"gemma-4-e4b":16384}}"#);
    assert_eq!(kept.json()["context"], json!({ "gemma-4-e4b": 16384 }));
    let engines = server.get("/api/engines?lang=en").json();
    let e4b = engines["assistant"].as_array().unwrap();
    let e4b = e4b.iter().find(|m| m["id"] == "gemma-4-e4b").unwrap();
    assert_eq!(e4b["context"], 16384);
}

#[test]
fn the_language_decides_which_speech_models_are_offered() {
    let server = Server::start_with(&[("VOCALINK_MEMORY_GB", "16")]);
    let turkish = server.get("/api/engines?lang=tr").json();
    let speech = ids(&turkish["speech"]);
    assert_eq!(speech[0], turkish["recommended"]["speech"]);
    assert!(speech.contains(&"whisper-large-v3-turbo"));
    // It does not know Turkish.
    assert!(!speech.contains(&"cohere-transcribe-2.0"));
    // Best first, and none that is bad at it.
    let rates: Vec<f64> = turkish["speech"]
        .as_array()
        .unwrap()
        .iter()
        .map(|m| m["error_rate"].as_f64().unwrap())
        .collect();
    assert!(rates.iter().all(|r| *r <= 10.0), "{rates:?}");

    let languages = server.get("/api/languages").json();
    let codes: Vec<&str> = languages
        .as_array()
        .unwrap()
        .iter()
        .map(|l| l["code"].as_str().unwrap())
        .collect();
    assert!(codes.len() >= 20 && codes.contains(&"ar"));
    for code in codes {
        let engines = server.get(&format!("/api/engines?lang={code}")).json();
        assert!(engines["recommended"]["speech"].is_string(), "{code}");
    }
}

#[test]
fn a_model_that_is_no_longer_offered_can_still_be_deleted() {
    let server = Server::start_with(&[]);
    let listed = |server: &Server| {
        let engines = server.get("/api/engines?lang=en").json();
        ids(&engines["speech"]).contains(&"whisper-small")
    };
    assert!(!listed(&server));
    let spec = vocalink::models::spec("whisper-small").unwrap();
    let file = std::fs::File::create(server.models().join(spec.files[0].name())).unwrap();
    file.set_len(spec.bytes()).unwrap();
    assert!(listed(&server));
    let gone = server.request("DELETE", "/api/models/whisper-small", b"");
    assert_eq!(gone.status, 200);
    assert!(!listed(&server));
}

#[test]
fn half_a_download_is_listed_after_a_restart_and_can_be_deleted() {
    let server = Server::start_with(&[]);
    let spec = vocalink::models::spec("whisper-small").unwrap();
    let name = std::path::Path::new(spec.files[0].name()).with_extension("part");
    let part = server.models().join(name);
    std::fs::write(&part, [0; 1000]).unwrap();
    let engines = server.get("/api/engines?lang=en").json();
    let speech = engines["speech"].as_array().unwrap();
    let small = speech.iter().find(|m| m["id"] == "whisper-small").unwrap();
    assert_eq!(small["partial"], 1000);
    assert_eq!(small["downloaded"], false);
    let gone = server.request("DELETE", "/api/models/whisper-small", b"");
    assert_eq!(gone.status, 200);
    assert!(!part.exists());
}

/// The server with a shell script in the place of the assistant's program and of
/// its model file.
#[test]
#[cfg(unix)]
fn a_measurement_is_kept_and_deleting_unloads_first() {
    use vocalink::{assistant::Assistant, models, web};
    let dir = Temp::new();
    models::speeds::open(&dir.0);
    let spec = models::spec("gemma-4-e4b").unwrap();
    let store = models::Models::new(dir.0.join("models"));
    let file = store.path(spec);
    std::fs::create_dir_all(file.parent().unwrap()).unwrap();
    // Each start of the program is noted.
    let script = "echo \"$@\" >> \"$(dirname \"$0\")/../starts\"\necho '{\"ready\":true}'\n\
        while read -r line; do echo '{\"read\":150,\"write\":30}'; done\n";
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
        models: store,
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
    // Settings are one for the program: this is what the page would change.
    let app_settings = vocalink::settings::Settings::open(&dir.0);
    runtime.spawn(async move { axum::serve(listener, web::router(app)).await });
    let ask = |method, path: &str| {
        let host = format!("Host: localhost:{port}");
        let headers = [host.as_str(), "x-vocalink: secret"];
        let reply = send(port, method, path, &headers, b"");
        (reply.status, reply.json())
    };
    let measure = "/api/models/gemma-4-e4b/measure?lang=en";
    assert_eq!(
        ask("POST", measure),
        (200, json!({ "read": 100.0, "write": 20.0 }))
    );
    let engines = ask("GET", "/api/engines?lang=en").1;
    let list = engines["assistant"].as_array().unwrap();
    let e4b = list.iter().find(|m| m["id"] == spec.id).unwrap();
    assert_eq!(
        e4b["speed"],
        json!({ "read": 100.0, "write": 20.0, "measured": true,
            "tokens": { "read": 150.0, "write": 30.0 } })
    );
    // The program was started with what it is given; another choice starts anew.
    let args = || std::fs::read_to_string(dir.0.join("starts")).unwrap();
    let first = args();
    assert!(first.starts_with("--context "), "{first}");
    // Less by itself where memory is short.
    let other = if first.starts_with("--context 4096") {
        8192
    } else {
        4096
    };
    app_settings
        .change(|v| {
            v.context.insert(spec.id.into(), other);
        })
        .unwrap();
    assert_eq!(ask("POST", measure).0, 200);
    assert!(
        args().ends_with(&format!("--context {other}\n")),
        "{}",
        args()
    );
    assert_eq!(ask("DELETE", "/api/models/gemma-4-e4b/measure").0, 200);
    assert!(dir.0.join("speeds.json").is_file());
    // A delete that fails has still unloaded the model: unloading comes first.
    let stuck = file.with_extension("part");
    std::fs::create_dir(&stuck).unwrap();
    assert_eq!(ask("DELETE", "/api/models/gemma-4-e4b").0, 400);
    assert_eq!(ask("POST", measure).0, 200);
    let starts = std::fs::read_to_string(dir.0.join("starts")).unwrap();
    assert_eq!(starts.lines().count(), 3);
    assert_eq!(ask("POST", "/api/models/whisper-small/measure").0, 400);
}
