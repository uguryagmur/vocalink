//! AI services with the user's own key, against a small fake one on this
//! computer. Nothing leaves it: what the switch and the permits refuse for
//! other hosts is tested next to them in `src/net.rs`.

mod common;

use common::*;
use serde_json::{json, Value};
use std::{
    io::{BufRead, BufReader, Read, Write},
    net::TcpListener,
    sync::{Arc, Mutex},
};
use vocalink::{
    cloud,
    fault::{Fault, OFFLINE},
    net::{Body, Net},
    settings::Service,
};

const KEY: &str = "sk-test-4f9a1c7e";

#[derive(Clone, Default)]
struct Request {
    line: String,
    head: String,
    body: Vec<u8>,
}

impl Request {
    fn text(&self) -> String {
        String::from_utf8_lossy(&self.body).into_owned()
    }

    fn json(&self) -> Value {
        serde_json::from_slice(&self.body).unwrap()
    }
}

/// Answers with the given statuses and bodies in turn, the last one for good,
/// and remembers what it was asked.
struct Fake {
    port: u16,
    seen: Arc<Mutex<Vec<Request>>>,
}

impl Fake {
    fn new(answers: &[(u16, Value)]) -> Fake {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let seen = Arc::new(Mutex::new(Vec::new()));
        let (log, answers) = (seen.clone(), answers.to_vec());
        std::thread::spawn(move || {
            for (n, stream) in listener.incoming().enumerate() {
                let mut stream = stream.unwrap();
                let mut reader = BufReader::new(stream.try_clone().unwrap());
                let mut request = Request::default();
                reader.read_line(&mut request.line).unwrap();
                let mut length = 0;
                loop {
                    let mut line = String::new();
                    reader.read_line(&mut line).unwrap();
                    if line.trim().is_empty() {
                        break;
                    }
                    let line = line.to_lowercase();
                    if let Some(n) = line.strip_prefix("content-length:") {
                        length = n.trim().parse().unwrap();
                    }
                    request.head += &line;
                }
                request.body = vec![0; length];
                reader.read_exact(&mut request.body).unwrap();
                log.lock().unwrap().push(request);
                let Some((status, body)) = answers.get(n).or(answers.last()) else {
                    continue;
                };
                let body = body.to_string();
                // For the redirect test: where a 302 points to.
                let location = body.trim_matches('"');
                let location = if *status == 302 {
                    format!("Location: {location}\r\n")
                } else {
                    String::new()
                };
                let _ = write!(
                    stream,
                    "HTTP/1.1 {status} x\r\n{location}Content-Length: {}\r\nConnection: close\r\n\r\n{body}",
                    body.len()
                );
            }
        });
        Fake { port, seen }
    }

    fn url(&self) -> String {
        format!("http://127.0.0.1:{}/v1", self.port)
    }

    fn requests(&self) -> Vec<Request> {
        self.seen.lock().unwrap().clone()
    }

    fn service(&self, kind: &str, model: &str) -> Service {
        Service {
            kind: kind.into(),
            url: self.url(),
            model: model.into(),
        }
    }
}

fn schema() -> Value {
    json!({ "type": "object", "properties": { "text": { "type": "string" } } })
}

/// The switch is off: services on this computer work all the same.
fn ask(service: &Service, key: &str) -> anyhow::Result<Value> {
    let permit = Net::new(false).permit(&cloud::host(service)?, false)?;
    cloud::ask(&permit, service, key, "Be brief.", "Hello", &schema())
}

fn hear(service: &Service, key: &str, names: &[String]) -> anyhow::Result<String> {
    let permit = Net::new(false).permit(&cloud::host(service)?, false)?;
    cloud::transcribe(&permit, service, key, b"RIFFsound", "tr", names)
}

fn chat(content: &str) -> Value {
    json!({ "choices": [{ "message": { "content": content }, "finish_reason": "stop" }] })
}

fn tool(input: Value) -> Value {
    json!({ "content": [
        { "type": "thinking", "thinking": "" },
        { "type": "tool_use", "name": "answer", "input": input },
    ], "stop_reason": "tool_use" })
}

#[test]
fn a_recording_is_sent_as_a_form() {
    let fake = Fake::new(&[(200, json!({ "text": " Merhaba. " }))]);
    let names = ["Ayşe".to_string(), "Uğur".to_string()];
    let text = hear(&fake.service("openai", "whisper-1"), KEY, &names).unwrap();
    assert_eq!(text, "Merhaba.");
    let request = &fake.requests()[0];
    assert!(request.line.starts_with("POST /v1/audio/transcriptions "));
    let head = &request.head;
    assert!(head.contains(&format!("authorization: bearer {KEY}\r\n")));
    assert!(head.contains("user-agent: vocalink\r\n"), "{head}");
    assert!(head.contains("content-type: multipart/form-data; boundary="));
    let body = request.text();
    for (name, value) in [
        ("model", "whisper-1"),
        ("language", "tr"),
        ("prompt", "Ayşe, Uğur"),
        ("response_format", "json"),
    ] {
        let part = format!("name=\"{name}\"\r\n\r\n{value}\r\n");
        assert!(body.contains(&part), "{name}: {body}");
    }
    assert!(body.contains("filename=\"speech.wav\"\r\nContent-Type: audio/wav\r\n\r\nRIFFsound"));

    hear(&fake.service("openai", "gpt-transcribe"), KEY, &[]).unwrap();
    let body = fake.requests()[1].text();
    assert!(body.contains("name=\"languages[]\"") && !body.contains("name=\"language\""));
    assert!(!body.contains("name=\"prompt\""));
}

#[test]
fn a_service_that_takes_no_prompt_still_hears() {
    let fake = Fake::new(&[
        (422, json!({ "message": "unknown field prompt" })),
        (200, json!({ "text": "yes" })),
    ]);
    let names = ["Ayşe".to_string()];
    assert_eq!(
        hear(&fake.service("openai", "m"), KEY, &names).unwrap(),
        "yes"
    );
    assert!(!fake.requests()[1].text().contains("name=\"prompt\""));
}

#[test]
fn a_question_to_an_openai_service() {
    let fake = Fake::new(&[(200, chat(r#"{"text":"Hi"}"#))]);
    let service = fake.service("openai", "some-model");
    assert_eq!(ask(&service, KEY).unwrap(), json!({ "text": "Hi" }));
    let request = &fake.requests()[0];
    assert!(request.line.starts_with("POST /v1/chat/completions "));
    assert!(request.head.contains(&format!("bearer {KEY}")));
    let body = request.json();
    assert_eq!(body["model"], "some-model");
    assert_eq!(body["messages"][0]["content"], "Be brief.");
    assert_eq!(body["messages"][1]["content"], "Hello");
    assert_eq!(body["response_format"]["type"], "json_schema");
    assert_eq!(body["response_format"]["json_schema"]["schema"], schema());

    // Without a key, as for Ollama: no header at all.
    ask(&service, "").unwrap();
    assert!(!fake.requests()[1].head.contains("authorization"));
}

#[test]
fn a_refused_schema_is_asked_for_in_words_once() {
    let refused = (
        400,
        json!({ "error": { "message": "no json_schema here" } }),
    );
    let fake = Fake::new(&[refused.clone(), (200, chat("```json\n{\"a\":1}\n```"))]);
    assert_eq!(
        ask(&fake.service("openai", "m"), KEY).unwrap(),
        json!({ "a": 1 })
    );
    let body = fake.requests()[1].json();
    assert_eq!(body["response_format"], json!({ "type": "json_object" }));
    let system = body["messages"][0]["content"].as_str().unwrap();
    assert!(system.contains(&schema().to_string()), "{system}");

    let fake = Fake::new(&[refused]);
    assert!(ask(&fake.service("openai", "m"), KEY).is_err());
    assert_eq!(fake.requests().len(), 2);
}

#[test]
fn a_question_to_anthropic() {
    let fake = Fake::new(&[(200, tool(json!({ "text": "Hi" })))]);
    let service = fake.service("anthropic", "claude-x");
    assert_eq!(ask(&service, KEY).unwrap(), json!({ "text": "Hi" }));
    let request = &fake.requests()[0];
    assert!(request.line.starts_with("POST /v1/messages "));
    assert!(request.head.contains(&format!("x-api-key: {KEY}\r\n")));
    assert!(request.head.contains("anthropic-version: 2026-10-21\r\n"));
    assert!(!request.head.contains("authorization"));
    let body = request.json();
    assert_eq!(body["model"], "claude-x");
    assert_eq!(body["system"], "Be brief.");
    assert_eq!(body["messages"][0]["content"], "Hello");
    assert_eq!(body["tools"][0]["input_schema"], schema());
    assert_eq!(
        body["tool_choice"],
        json!({ "type": "tool", "name": "answer" })
    );

    // Newer models refuse to be forced.
    let fake = Fake::new(&[(400, json!({})), (200, tool(json!({})))]);
    ask(&fake.service("anthropic", "claude-x"), KEY).unwrap();
    assert_eq!(
        fake.requests()[1].json()["tool_choice"],
        json!({ "type": "auto" })
    );
}

#[test]
fn only_a_json_object_is_an_answer() {
    for (kind, answer) in [
        ("openai", chat("Sure! Here it is.")),
        ("openai", chat("[1]")),
        (
            "openai",
            json!({ "choices": [{ "message": { "content": "{" }, "finish_reason": "length" }] }),
        ),
        ("openai", json!({})),
        ("anthropic", json!({ "content": [{ "type": "text" }] })),
        ("anthropic", tool(json!("words"))),
    ] {
        let fake = Fake::new(&[(200, answer.clone())]);
        let error = ask(&fake.service(kind, "m"), KEY).unwrap_err().to_string();
        assert!(
            error.contains("cannot use") || error.contains("cut off"),
            "{answer}: {error}"
        );
    }
}

#[test]
fn errors_are_said_plainly_and_without_the_key() {
    let said = |message: &str| json!({ "error": { "message": message } });
    for (status, body, expected) in [
        (
            401,
            said(&format!("wrong key {KEY}")),
            "did not accept your API key",
        ),
        (403, said("no"), "did not accept your API key"),
        (402, said("pay"), "no credit left"),
        (
            429,
            json!({ "error": { "message": "x", "code": "insufficient_quota" } }),
            "no credit left",
        ),
        (
            400,
            said("Your credit balance is too low"),
            "no credit left",
        ),
        (429, said("slow down"), "too many requests"),
        (
            404,
            said("The model `m` does not exist"),
            "does not know the model “m”",
        ),
        (
            400,
            said("invalid model ID: not found"),
            "does not know the model",
        ),
        (404, said("Not Found"), "found nothing at this address"),
        (500, said("oops"), "has a problem right now"),
        (418, said(&format!("teapot {KEY}")), "refused the request"),
    ] {
        let fake = Fake::new(&[(status, body)]);
        for kind in ["openai", "anthropic"] {
            let service = fake.service(kind, "m");
            let error = format!("{:#}", ask(&service, KEY).unwrap_err());
            assert!(error.contains(expected), "{kind} {status}: {error}");
            assert!(!error.contains(KEY), "{error}");
        }
        let error = hear(&fake.service("openai", "m"), KEY, &[]).unwrap_err();
        let error = format!("{error:#}");
        assert!(error.contains(expected), "{status}: {error}");
        assert!(!error.contains(KEY), "{error}");
    }
}

/// The text of a service is cut short; a key across the cut must not show.
#[test]
fn a_key_across_the_cut_is_not_shown_in_part() {
    let message = format!("{}{KEY} and more", "x".repeat(295));
    let fake = Fake::new(&[(418, json!({ "error": { "message": message } }))]);
    let error = ask(&fake.service("openai", "m"), KEY).unwrap_err();
    let error = format!("{error:#}");
    assert!(error.contains("refused the request"), "{error}");
    assert!(!error.contains(&KEY[..4]), "{error}");
}

#[test]
fn what_is_missing_is_said_before_anything_is_sent() {
    let fake = Fake::new(&[]);
    let error = ask(&fake.service("openai", ""), KEY).unwrap_err();
    assert!(error.to_string().contains("choose a model"));
    let error = hear(&fake.service("anthropic", "m"), KEY, &[]).unwrap_err();
    assert!(error.to_string().contains("cannot write down speech"));
    assert!(cloud::host(&Service::default()).is_err());
    let away = Service {
        url: "https://api.invalid/v1".into(),
        model: "m".into(),
        ..Service::default()
    };
    assert_eq!(cloud::host(&away).unwrap(), "api.invalid");
    let permit = Net::new(true).permit("api.invalid", false).unwrap();
    let error = cloud::ask(&permit, &away, "", "", "", &schema()).unwrap_err();
    assert!(error.to_string().contains("add your API key"), "{error}");
    assert!(fake.requests().is_empty());
}

#[test]
fn a_service_that_is_not_there() {
    let port = TcpListener::bind("127.0.0.1:0")
        .unwrap()
        .local_addr()
        .unwrap()
        .port();
    let service = Service {
        kind: "openai".into(),
        url: format!("http://127.0.0.1:{port}/v1"),
        model: "m".into(),
    };
    let error = format!("{:#}", ask(&service, KEY).unwrap_err());
    assert!(error.contains("cannot connect"), "{error}");
    assert!(!error.contains(KEY));
}

#[test]
fn a_redirect_is_not_followed() {
    let other = Fake::new(&[(200, chat("{}"))]);
    for url in [other.url(), format!("http://localhost:{}/v1", other.port)] {
        let fake = Fake::new(&[(302, json!(url))]);
        let error = ask(&fake.service("openai", "m"), KEY).unwrap_err();
        assert!(error.to_string().contains("another address"), "{error}");
    }
    assert!(other.requests().is_empty());
}

#[test]
fn switching_off_stops_what_was_permitted_before() {
    let net = Net::new(true);
    let permit = net.permit("example.invalid", false).unwrap();
    net.set(false);
    let body = Body::Json(&Value::Null);
    let error = permit.post("https://example.invalid/", &[], body);
    let error = error.err().unwrap();
    assert_eq!(error.downcast_ref::<Fault>().unwrap().code, OFFLINE);
}

#[test]
fn a_permit_does_not_reach_another_host() {
    let fake = Fake::new(&[]);
    let permit = Net::new(true).permit("example.invalid", false).unwrap();
    for url in [fake.url(), fake.url().replace("http:", "https:")] {
        assert!(permit.post(&url, &[], Body::Json(&Value::Null)).is_err());
    }
    assert!(fake.requests().is_empty());
}

fn patch(server: &Server, body: Value) -> Response {
    server.request("PATCH", "/api/settings", body.to_string().as_bytes())
}

/// Every file under `dir`, but the one that holds the keys.
fn files(dir: &std::path::Path, out: &mut Vec<std::path::PathBuf>) {
    for entry in std::fs::read_dir(dir).unwrap() {
        let path = entry.unwrap().path();
        if path.is_dir() {
            files(&path, out);
        } else if !path.ends_with("secrets.json") {
            out.push(path);
        }
    }
}

/// Set for the copy of this test that has proxies in its environment.
const INSIDE: &str = "VOCALINK_TEST_PROXY";

/// Runs the whole use in a process of its own: so that proxy settings can be in
/// its environment, and so that everything the program prints can be read.
#[test]
fn the_program_sends_only_what_and_where_it_may() {
    if std::env::var_os(INSIDE).is_some() {
        through_the_program();
        eprintln!("went through");
        return;
    }
    let proxy = Fake::new(&[]);
    let address = format!("http://127.0.0.1:{}", proxy.port);
    let mut child = std::process::Command::new(std::env::current_exe().unwrap());
    child.args([
        "--exact",
        "the_program_sends_only_what_and_where_it_may",
        "--nocapture",
    ]);
    for name in ["ALL_PROXY", "HTTPS_PROXY", "HTTP_PROXY"] {
        child.env(name, &address);
        child.env(name.to_lowercase(), &address);
    }
    let out = child.env(INSIDE, "1").output().unwrap();
    let said = format!(
        "{}{}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
    assert!(
        out.status.success() && said.contains("went through"),
        "{said}"
    );
    assert!(!said.contains(KEY), "the key was printed: {said}");
    assert!(proxy.requests().is_empty(), "a proxy was used");
    eprint!("{said}");
}

fn through_the_program() {
    let server = Server::start();
    let echo = json!({ "error": { "message": format!("broke on {KEY}") } });
    let fake = Fake::new(&[
        (200, json!({ "text": "Hello. New paragraph. World." })),
        (418, echo),
    ]);
    let mut answers = Vec::new();
    let mut keep = |r: Response| {
        answers.push(String::from_utf8_lossy(&r.body).into_owned());
        r
    };

    let start = keep(server.get("/api/settings")).json();
    assert_eq!(start["network"], false);
    assert_eq!(start["cloud"]["speech"]["has_key"], false);
    let services = start["services"].as_array().unwrap();
    assert_eq!(services.len(), 7);
    for s in services {
        for field in ["id", "name", "kind", "url"] {
            assert!(s[field].is_string(), "{s}");
        }
        for field in ["speech_model", "assistant_model", "key_url"] {
            assert!(s.get(field).is_some(), "{s}");
        }
    }

    // What cannot be used is refused, and changes nothing.
    for bad in [
        json!({ "cloud": { "speech": { "url": "http://example.org/v1" } } }),
        json!({ "cloud": { "speech": { "url": "not an address" } } }),
        json!({ "cloud": { "speech": { "kind": "anthropic" } } }),
        json!({ "cloud": { "assistant": { "kind": "other" } } }),
        json!({ "cloud": { "assistant": { "key": format!("{KEY} and more") } } }),
        json!({ "cloud": { "assistant": { "key": [KEY] } } }),
        json!({ "language": "xx", "network": true }),
    ] {
        let r = keep(patch(&server, bad.clone()));
        assert_eq!(r.status, 400, "{bad}");
    }
    assert_eq!(keep(server.get("/api/settings")).json(), start);

    let service = |url: &str| json!({ "kind": "openai", "url": url, "model": "m", "key": KEY });
    let set = keep(patch(
        &server,
        json!({ "language": "tr", "setup_done": true, "cloud": {
            "speech": service(&format!("{}/", fake.url())),
            "assistant": service("https://service.invalid/v1"),
        } }),
    ))
    .json();
    assert_eq!(set["language"], "tr");
    assert_eq!(set["cloud"]["speech"]["url"], fake.url());
    assert_eq!(set["cloud"]["speech"]["has_key"], true);
    assert_eq!(set["cloud"]["assistant"]["has_key"], true);
    let secrets = server.data().join("data/secrets.json");
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = std::fs::metadata(&secrets).unwrap().permissions().mode();
        assert_eq!(mode & 0o777, 0o600);
    }

    let doc = json!({ "title": "Book", "blocks": [] }).to_string();
    let doc = server.request("POST", "/api/docs", doc.as_bytes()).json()["id"]
        .as_str()
        .unwrap()
        .to_string();
    let transcribe = |query: &str, audio: &[u8]| {
        let path = format!("/api/transcribe?doc={doc}&engine=cloud&{query}");
        server.request("POST", &path, audio)
    };

    // Unknown languages are refused; silence is never sent.
    let silence = wav(&[0; 16000]);
    let r = keep(transcribe("lang=xx", &silence));
    assert_eq!(r.status, 400);
    let r = keep(transcribe("lang=en", &silence));
    assert_eq!((r.status, &r.json()["text"]), (200, &json!("")));
    assert!(fake.requests().is_empty());

    // The service on this computer is asked with the switch off.
    if let Some(audio) = speech("Hello world.") {
        let r = keep(transcribe("lang=en", &audio)).json();
        assert_eq!(r["raw"], "Hello. New paragraph. World.", "{r}");
        assert!(r["text"].is_string() && r["text"] != r["raw"], "{r}");
        assert!(fake.requests()[0].body.len() > audio.len());
        // An error that repeats the key is shown without it.
        let r = keep(transcribe("lang=en", &audio));
        assert_eq!(r.status, 400);
        assert!(r.json()["error"].as_str().unwrap().contains("broke on …"));
    } else {
        eprintln!("SKIPPED sending speech: no espeak-ng");
    }

    // A service elsewhere: not without the switch, and the user is told who.
    let away = json!({ "cloud": { "speech": service("https://service.invalid/v1") } });
    keep(patch(&server, away));
    let sent = fake.requests().len();
    let r = keep(transcribe("lang=en", &silence));
    assert_eq!((r.status, &r.json()["code"]), (403, &json!("offline")));
    assert!(r.json()["error"]
        .as_str()
        .unwrap()
        .contains("service.invalid"));
    // Allowed this once, or with the switch on.
    assert_eq!(keep(transcribe("lang=en&once=1", &silence)).status, 200);
    keep(patch(&server, json!({ "network": true })));
    assert_eq!(keep(transcribe("lang=en", &silence)).status, 200);
    if let Some(audio) = speech("Hello.") {
        // Proxy settings are ignored: the name is looked up here, and fails.
        let r = keep(transcribe("lang=en", &audio));
        assert!(r.json()["error"]
            .as_str()
            .unwrap()
            .contains("cannot connect"));
    }
    keep(patch(&server, json!({ "network": false })));
    assert_eq!(keep(transcribe("lang=en", &silence)).status, 403);
    assert_eq!(fake.requests().len(), sent);

    // Another host takes the key away; an empty key removes it.
    let moved = json!({ "cloud": { "speech": { "url": "https://other.invalid/v1" } } });
    let r = keep(patch(&server, moved)).json();
    assert_eq!(r["cloud"]["speech"]["has_key"], false);
    assert_eq!(r["cloud"]["assistant"]["has_key"], true);
    let r = keep(transcribe("lang=en&once=1", &silence));
    assert!(r.json()["error"].as_str().unwrap().contains("API key"));
    let gone = json!({ "cloud": { "assistant": { "key": "" } } });
    let r = keep(patch(&server, gone)).json();
    assert_eq!(r["cloud"]["assistant"]["has_key"], false);
    keep(patch(
        &server,
        json!({ "cloud": { "assistant": { "key": KEY } } }),
    ));
    keep(server.get("/api/settings"));

    for answer in &answers {
        assert!(!answer.contains(KEY), "{answer}");
    }
    assert!(std::fs::read_to_string(&secrets).unwrap().contains(KEY));
    let mut others = Vec::new();
    files(server.data(), &mut others);
    for file in others {
        let data = std::fs::read(&file).unwrap();
        assert!(
            !String::from_utf8_lossy(&data).contains(KEY),
            "{}",
            file.display()
        );
    }
}
