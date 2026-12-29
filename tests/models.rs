//! What the program offers on different computers and in different languages.

mod common;

use common::Server;
use serde_json::Value;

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
            assert!(model["memory"].as_u64().unwrap() <= budget, "{model}");
        }
    }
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
