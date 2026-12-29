//! AI Editing with the real program and a shell script in the place of the
//! model: every job comes to an end, survives a kill, and leaves no file.
#![cfg(unix)]

mod common;

use common::{cookie, send, Temp, BIN};
use serde_json::{json, Value};
use std::{
    fs::{self, File},
    io::{BufRead, BufReader, ErrorKind},
    net::TcpListener,
    path::{Path, PathBuf},
    process::{Child, Command, Stdio},
    time::{Duration, Instant},
};
use vocalink::models::{self, Models};

const MODEL: &str = "gemma-4-e4b";

/// Notes what it is asked, and wants "It was teh" to be "It was the". Files in
/// its folder make it misbehave; "Nonsense" and "Deadly" in a text do as well.
const HELPER: &str = r#"
here="$HELPER"
echo '{"ready":true}'
while read -r line; do
    printf '%s\n' "$line" >> "$here/asked"
    [ -e "$here/dead" ] && exit 1
    case $line in
    *'"op":"edit"'*'"note"'*) echo '{"value":{"note":"Something happens."}}' ;;
    *'"op":"edit"'*Nonsense*) echo '{"value":{"changes":"none"}}' ;;
    *'"op":"edit"'*Deadly*) exit 1 ;;
    *'"op":"edit"'*'[1] He had a dog'*)
        echo '{"value":{"changes":[{"at":1,"is":"He had a dog, a cat,  nad a","kind":"grammar","should":"He had a dog, a cat, and a horse.","why":"A slip."}]}}' ;;
    *'"op":"edit"'*)
        if [ -e "$here/hold" ]; then
            read -r stop
            printf '%s\n' "$stop" >> "$here/asked"
            echo '{"cancelled":true}'
            continue
        fi
        found=
        kind=spelling
        case $line in *Wordy*) kind=wording ;; esac
        for n in 1 2 3 4 5 6 7 8 9; do
            case $line in *"[$n] It was teh"*)
                found="$found,{\"at\":$n,\"is\":\"It was teh\",\"kind\":\"$kind\",\"should\":\"It was the\",\"why\":\"A slip.\"}" ;;
            esac
        done
        case $line in *"[1] “She kens whaur"*)
            found="$found,{\"at\":1,\"is\":\"She kens whaur\",\"kind\":\"spelling\",\"should\":\"She kens where\",\"why\":\"A slip.\"}" ;;
        esac
        echo "{\"value\":{\"changes\":[${found#,}]}}" ;;
    *'"op":"choose"'*doubtful*) echo '{"scores":[[-9,-1,0],[-1,-9,0]]}' ;;
    *'"op":"choose"'*) echo '{"scores":[[-9,0,-9],[0,-9,-9]]}' ;;
    *'"op":"decide"'*) echo '{"parts":[{"text":"He left."}]}' ;;
    *) echo '{"error":"bad question"}' ;;
    esac
done
exit 0
"#;

struct App {
    child: Child,
    port: u16,
    secret: String,
    dir: Temp,
}

impl Drop for App {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

fn run(dir: &Path) -> (Child, u16, String) {
    for _ in 0..5 {
        let free = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = free.local_addr().unwrap().port();
        drop(free);
        let log = File::options()
            .append(true)
            .create(true)
            .open(dir.join("log"));
        let child = Command::new(dir.join("bin/vocalink"))
            .args(["--browser", "--no-open", "--port", &port.to_string()])
            .arg("--data")
            .arg(dir.join("data"))
            .arg("--models")
            .arg(dir.join("models"))
            .env("HOME", dir)
            .env("HELPER", dir)
            .stdout(Stdio::piped())
            .stderr(log.unwrap())
            .spawn();
        // Another test, starting its program, holds our fresh copy for a moment.
        if matches!(&child, Err(e) if e.kind() == ErrorKind::ExecutableFileBusy) {
            std::thread::sleep(Duration::from_millis(100));
            continue;
        }
        let mut child = child.unwrap();
        let mut line = String::new();
        let mut out = BufReader::new(child.stdout.as_mut().unwrap());
        out.read_line(&mut line).unwrap();
        if let Some(cookie) = cookie(&line, port) {
            let secret = cookie.rsplit('=').next().unwrap().to_string();
            return (child, port, secret);
        }
        let _ = child.kill();
        let _ = child.wait();
    }
    panic!("the program did not start");
}

impl App {
    fn start() -> App {
        let dir = Temp::new();
        fs::create_dir_all(dir.0.join("bin")).unwrap();
        fs::copy(BIN, dir.0.join("bin/vocalink")).unwrap();
        // The shell in the place of the helper, the script in that of the model.
        let shell = dir.0.join("bin/vocalink-assistant");
        std::os::unix::fs::symlink("/bin/sh", shell).unwrap();
        let spec = models::spec(MODEL).unwrap();
        let file = Models::new(dir.0.join("models")).path(spec);
        fs::create_dir_all(file.parent().unwrap()).unwrap();
        fs::write(&file, HELPER).unwrap();
        // A file of the right size counts as downloaded.
        let handle = File::options().write(true).open(&file).unwrap();
        handle.set_len(spec.files[0].bytes).unwrap();
        let (child, port, secret) = run(&dir.0);
        App {
            child,
            port,
            secret,
            dir,
        }
    }

    /// As when the power fails.
    fn kill_and_start(&mut self) {
        self.child.kill().unwrap();
        self.child.wait().unwrap();
        (self.child, self.port, self.secret) = run(&self.dir.0);
    }

    fn try_send(&self, method: &str, path: &str, body: &Value) -> (u16, Value) {
        let host = format!("Host: localhost:{}", self.port);
        let secret = format!("x-vocalink: {}", self.secret);
        let headers = [host.as_str(), &secret, "Content-Type: application/json"];
        let body = body.to_string();
        let reply = send(self.port, method, path, &headers, body.as_bytes());
        (reply.status, reply.json())
    }

    fn send(&self, method: &str, path: &str, body: Value) -> Value {
        let (status, reply) = self.try_send(method, path, &body);
        assert_eq!(status, 200, "{method} {path}: {reply}");
        reply
    }

    fn get(&self, path: &str) -> Value {
        self.send("GET", path, json!({}))
    }

    /// A new document; its address.
    fn document(&self, mode: &str, blocks: &[&str]) -> String {
        let block = |text: &&str| json!({ "style": "p", "runs": [{ "text": text }] });
        let blocks: Vec<Value> = blocks.iter().map(block).collect();
        let doc = json!({ "title": "Book", "mode": mode, "blocks": blocks });
        let doc = self.send("POST", "/api/docs", doc);
        format!("/api/docs/{}", doc["id"].as_str().unwrap())
    }

    fn edit(&self, doc: &str, strategy: &str) -> Value {
        let wish = json!({ "ruleset": "proofreading", "strategy": strategy, "model": MODEL });
        self.send("POST", &format!("{doc}/editing"), wish)
    }

    fn until(&self, doc: &str, what: &str, right: impl Fn(&Value) -> bool) -> Value {
        let end = Instant::now() + Duration::from_secs(60);
        loop {
            let now = self.get(&format!("{doc}/editing"));
            if right(&now) {
                return now;
            }
            assert!(Instant::now() < end, "waited for {what}: {now}");
            std::thread::sleep(Duration::from_millis(20));
        }
    }

    fn ended(&self, doc: &str, state: &str) -> Value {
        self.until(doc, state, |now| now["state"] == state)
    }

    fn decide(&self, doc: &str, id: u64, state: &str) -> Value {
        let body = json!({ "changes": [{ "id": id, "state": state }] });
        self.send("POST", &format!("{doc}/editing/decide"), body)
    }

    fn file(&self, name: &str) -> PathBuf {
        self.dir.0.join(name)
    }

    /// What the model was asked, one question or word to it in each line.
    fn asked(&self) -> Vec<String> {
        let text = fs::read_to_string(self.file("asked")).unwrap_or_default();
        text.lines().map(str::to_string).collect()
    }

    /// Everything in the folder of the jobs.
    fn left(&self) -> usize {
        fs::read_dir(self.file("data/editing")).map_or(0, |d| d.count())
    }

    fn wait_for_question(&self) {
        let end = Instant::now() + Duration::from_secs(20);
        while self.asked().is_empty() {
            assert!(Instant::now() < end, "nothing was asked");
            std::thread::sleep(Duration::from_millis(10));
        }
    }
}

/// 350 words, so that each fills a piece.
fn long(start: &str) -> String {
    format!(
        "{start} {}",
        "He went on along the road. ".repeat(48).trim()
    )
}

fn is_text(value: &Value) -> bool {
    value.as_str().is_some_and(|s| !s.is_empty())
}

#[test]
fn a_text_is_edited_and_decided() {
    let app = App::start();
    let about = app.get("/api/editing");
    let ids: Vec<&Value> = about["strategies"]
        .as_array()
        .unwrap()
        .iter()
        .map(|s| &s["id"])
        .collect();
    assert_eq!(ids, ["careful", "quick", "thorough"]);
    assert_eq!(about["rulesets"].as_array().unwrap().len(), 6);
    for rules in about["rulesets"].as_array().unwrap() {
        assert!(["id", "name", "about", "text", "level"]
            .iter()
            .all(|k| is_text(&rules[k])));
        assert_eq!(
            (&rules["shipped"], &rules["changed"]),
            (&json!(true), &json!(false))
        );
    }
    assert_eq!(about["jobs"], json!([]));

    let second = format!("{} It ended.", long("Then."));
    let doc = app.document(
        "rich",
        &[
            "It was teh end of Agnes.",
            &second,
            "It was teh doubtful end.",
        ],
    );
    let editing = format!("{doc}/editing");
    let none = app.get(&editing);
    assert_eq!(
        (&none["state"], &none["changes"]),
        (&json!("none"), &json!([]))
    );
    let wish = json!({ "strategy": "careful", "model": MODEL, "from": 0, "to": 0 });
    let guess = app.send("POST", &format!("{editing}/estimate"), wish);
    assert_eq!(
        (&guess["words"], &guess["measured"]),
        (&json!(6), &json!(false))
    );
    assert!(guess["seconds"].as_u64().unwrap() >= 1);

    app.edit(&doc, "careful");
    let wish = json!({ "ruleset": "proofreading", "strategy": "quick", "model": MODEL });
    let (status, reply) = app.try_send("POST", &editing, &wish);
    assert!(
        status == 409 && reply["code"] == "editing" || status == 200,
        "{reply}"
    );
    let done = app.ended(&doc, "done");
    // The second look did not want the last one.
    let change = json!({
        "id": 1, "p": 0, "old": "teh", "new": "the", "before": "It was ", "after": " end of Agnes.",
        "kind": "spelling", "why": "A slip.", "state": "open",
    });
    assert_eq!(done["changes"], json!([change]));
    assert_eq!(done["done"], done["words"]);
    assert_eq!(
        (&done["strategy"], &done["model"]),
        (&json!("careful"), &json!(MODEL))
    );
    assert_eq!(
        (&done["seconds_left"], &done["error"]),
        (&json!(0), &Value::Null)
    );
    assert_eq!(app.get(&format!("{editing}?after=1"))["changes"], json!([]));
    let id = doc.rsplit('/').next().unwrap();
    let jobs = json!([{ "doc": id, "title": "Book", "state": "done", "open": 1 }]);
    assert_eq!(app.get("/api/editing")["jobs"], jobs);
    let (status, reply) = app.try_send("POST", &editing, &wish);
    assert_eq!((status, &reply["code"]), (409, &json!("editing")));
    for file in ["prompt.md", "memory.md", "progress.json"] {
        assert!(
            app.file(&format!("data/editing/{id}/{file}")).is_file(),
            "{file}"
        );
    }

    // The files go with the last decision; Undo brings the change back.
    app.decide(&doc, 1, "accepted");
    assert_eq!(app.left(), 0);
    assert_eq!(app.get("/api/editing")["jobs"], json!([]));
    assert_eq!(app.decide(&doc, 1, "open")["changes"][0]["state"], "open");
    assert_eq!(
        (app.left(), &app.get("/api/editing")["jobs"][0]["open"]),
        (1, &json!(1))
    );
    app.send("DELETE", &editing, json!({}));
    assert_eq!(
        (app.left(), &app.get(&editing)["state"]),
        (0, &json!("none"))
    );

    // Quick takes both; the document is as it was.
    app.edit(&doc, "quick");
    assert_eq!(
        app.ended(&doc, "done")["changes"].as_array().unwrap().len(),
        2
    );
    assert_eq!(
        app.get(&doc)["blocks"][0]["runs"][0]["text"],
        "It was teh end of Agnes."
    );
}

#[test]
fn quick_still_doubts_what_is_a_matter_of_taste() {
    let app = App::start();
    let doc = app.document(
        "rich",
        &["It was teh doubtful end. Wordy.", "It was teh end. Wordy."],
    );
    let wish = json!({ "ruleset": "article", "strategy": "quick", "model": MODEL });
    app.send("POST", &format!("{doc}/editing"), wish);
    let done = app.ended(&doc, "done");
    let changes = done["changes"].as_array().unwrap();
    assert_eq!((changes.len(), &changes[0]["p"]), (1, &json!(1)), "{done}");
    // After a German example some models give German reasons in an English text.
    let asked = app.asked();
    assert!(asked[0].contains("On Monday the letter came") && !asked[0].contains("Am Montag"));
}

#[test]
fn a_change_does_not_correct_how_somebody_talks() {
    let app = App::start();
    let said = "“She kens whaur it was,” he said.";
    let doc = app.document("rich", &[said, "It was teh sea."]);
    app.edit(&doc, "careful");
    let done = app.ended(&doc, "done");
    let changes = done["changes"].as_array().unwrap();
    assert_eq!((changes.len(), &changes[0]["p"]), (1, &json!(1)), "{done}");
}

#[test]
fn a_thorough_job_reads_first_and_looks_again() {
    let app = App::start();
    let doc = app.document("rich", &[&long("It was teh end."), &long("Nothing here.")]);
    app.edit(&doc, "thorough");
    let done = app.ended(&doc, "done");
    assert_eq!(done["changes"].as_array().unwrap().len(), 1);
    let asked = app.asked();
    let of = |what: &str| asked.iter().filter(|a| a.contains(what)).count();
    // Two notes; two pieces, and the one that changed again, as it would be.
    assert_eq!(
        (of("\"note\""), of("\"changes\"")),
        (2, 3),
        "{}",
        asked.len()
    );
    assert!(asked.last().unwrap().contains("[1] It was the end."));
    assert!(of("What happened before: Something happens.") >= 1);
}

#[test]
fn a_killed_program_goes_on_where_it_was() {
    let mut app = App::start();
    let blocks = [
        long("It was teh first."),
        long("Second."),
        long("It was teh third."),
    ];
    let doc = app.document("rich", &blocks.each_ref().map(String::as_str));
    app.edit(&doc, "careful");
    // Held at a piece in the middle, whichever it is.
    app.until(&doc, "the first change", |now| {
        now["changes"][0].is_object()
    });
    fs::write(app.file("hold"), "").unwrap();
    std::thread::sleep(Duration::from_millis(300));
    let before = app.get(&format!("{doc}/editing"));
    app.kill_and_start();
    fs::remove_file(app.file("hold")).unwrap();
    app.kill_and_start();
    let done = app.ended(&doc, "done");
    let changes = done["changes"].as_array().unwrap();
    assert_eq!(changes.len(), 2);
    assert_eq!(changes[0], before["changes"][0]);
    assert_eq!(
        (&changes[1]["id"], &changes[1]["p"]),
        (&json!(2), &json!(2))
    );
    let first = |a: &&String| a.contains("[1] It was teh first") && a.contains("\"edit\"");
    assert_eq!(app.asked().iter().filter(first).count(), 1);
}

#[test]
fn no_answer_costs_one_piece_and_a_dead_helper_stops_the_job() {
    let app = App::start();
    let blocks = [
        long("Nonsense."),
        long("It was teh end."),
        long("Deadly."),
        long("It was teh sea."),
    ];
    let doc = app.document("rich", &blocks.each_ref().map(String::as_str));
    app.edit(&doc, "careful");
    let done = app.ended(&doc, "done");
    assert_eq!(done["changes"].as_array().unwrap().len(), 2, "{done}");
    let notes = done["notes"][0].as_str().unwrap();
    assert!(
        notes.contains("paragraph 1") && notes.contains("not checked"),
        "{notes}"
    );
    app.send("DELETE", &format!("{doc}/editing"), json!({}));

    fs::write(app.file("dead"), "").unwrap();
    app.edit(&doc, "careful");
    let failed = app.ended(&doc, "failed");
    assert!(is_text(&failed["error"]) && failed["done"] == 0, "{failed}");
    fs::remove_file(app.file("dead")).unwrap();
    app.send("POST", &format!("{doc}/editing/resume"), json!({}));
    let done = app.ended(&doc, "done");
    assert_eq!(done["changes"].as_array().unwrap().len(), 2);
    // Nothing of the text is in the log.
    let log = fs::read_to_string(app.file("log")).unwrap();
    assert!(log.contains("editing: "), "{log}");
    for word in ["Nonsense", "Deadly", "teh", "went on along"] {
        assert!(!log.contains(word), "{word}");
    }
}

#[test]
fn several_mistakes_in_one_sentence_do_not_end_the_editing() {
    let app = App::start();
    let doc = app.document("rich", &["He had a dog, a cat,  nad a"]);
    let other = app.document("rich", &["It was teh sea."]);
    app.edit(&doc, "careful");
    app.edit(&other, "careful");
    let done = app.ended(&doc, "done");
    assert_eq!(done["notes"], json!([]), "{done}");
    let new: Vec<&str> = done["changes"]
        .as_array()
        .unwrap()
        .iter()
        .map(|c| c["new"].as_str().unwrap())
        .collect();
    assert!(new.join(" ").contains("and a horse."), "{done}");
    app.ended(&other, "done");
}

/// The jobs are given places that cannot be, as a fault in our own code would.
#[test]
fn a_fault_costs_a_piece_or_a_job_and_never_the_others() {
    let mut app = App::start();
    let blocks = [long("First."), long("Second."), long("It was teh third.")];
    let blocks = blocks.each_ref().map(String::as_str);
    let (piece, whole) = (app.document("rich", &blocks), app.document("rich", &blocks));
    let sound = app.document("rich", &["It was teh sea."]);
    fs::write(app.file("hold"), "").unwrap();
    for doc in [&piece, &whole, &sound] {
        app.edit(doc, "careful");
    }
    app.wait_for_question();
    app.child.kill().unwrap();
    let file = |doc: &str| {
        let id = doc.rsplit('/').next().unwrap();
        app.file(&format!("data/editing/{id}/progress.json"))
    };
    let read =
        |doc: &str| -> Value { serde_json::from_slice(&fs::read(file(doc)).unwrap()).unwrap() };
    let mut job = read(&piece);
    let change = |id: u64, at: u64, old: &str| {
        json!({ "id": id, "p": 0, "at": at, "old": old, "new": "x", "kind": "spelling",
            "why": "", "state": "open" })
    };
    // The second piece is asked about with the end of the first one.
    job["changes"] = json!([change(1, 0, "First. He"), change(2, 7, "He went")]);
    job["next"] = json!(1);
    fs::write(file(&piece), job.to_string()).unwrap();
    let mut job = read(&whole);
    job["pieces"][1][0]["to"] = json!(1_000_000);
    fs::write(file(&whole), job.to_string()).unwrap();
    fs::remove_file(app.file("hold")).unwrap();
    app.kill_and_start();

    let done = app.ended(&piece, "done");
    assert_eq!(done["changes"].as_array().unwrap().len(), 3, "{done}");
    let note = done["notes"][0].as_str().unwrap();
    assert!(note.contains("paragraph 2") && note.contains("not checked"));
    app.ended(&sound, "done");
    let states = |app: &App| {
        let jobs = app.get("/api/editing")["jobs"].clone();
        let states = jobs.as_array().unwrap().iter();
        states
            .map(|j| j["state"].as_str().unwrap().to_string())
            .collect::<Vec<_>>()
    };
    assert_eq!(states(&app), ["done", "failed", "done"]);
    let id = whole.rsplit('/').next().unwrap();
    let job = fs::read(app.file(&format!("data/editing/{id}/progress.json"))).unwrap();
    let job: Value = serde_json::from_slice(&job).unwrap();
    assert!(is_text(&job["error"]));
    // It does not begin again by itself.
    app.kill_and_start();
    assert_eq!(states(&app), ["done", "failed", "done"]);
    app.send("DELETE", &format!("{whole}/editing"), json!({}));
}

#[test]
fn a_decision_reaches_only_its_own_job() {
    let app = App::start();
    let doc = app.document("rich", &["It was teh end."]);
    let editing = format!("{doc}/editing");
    let none = app.get(&editing);
    assert!(none["began"].is_null() && none.as_object().unwrap().contains_key("began"));
    let first = app.edit(&doc, "careful")["began"].clone();
    assert!(first.is_u64());
    assert_eq!(app.ended(&doc, "done")["began"], first);
    app.send("DELETE", &editing, json!({}));
    let reject = |began: &Value| {
        let body = json!({ "began": began, "changes": [{ "id": 1, "state": "rejected" }] });
        app.try_send("POST", &format!("{editing}/decide"), &body)
    };
    // None is there any more.
    let (status, reply) = reject(&first);
    assert_eq!((status, &reply["code"]), (409, &json!("other_job")));
    let second = app.edit(&doc, "careful")["began"].clone();
    assert_ne!(first, second);
    app.ended(&doc, "done");
    let (status, reply) = reject(&first);
    assert_eq!((status, &reply["code"]), (409, &json!("other_job")));
    assert!(is_text(&reply["error"]));
    assert_eq!(app.get(&editing)["changes"][0]["state"], "open");
    let (status, reply) = reject(&second);
    assert_eq!((status, &reply["began"]), (200, &second), "{reply}");
    assert_eq!(reply["changes"][0]["state"], "rejected");
    // Without it, as before.
    assert_eq!(app.decide(&doc, 1, "open")["changes"][0]["state"], "open");
}

#[test]
fn every_kind_of_text_ends_well() {
    let app = App::start();
    let endless = format!(
        "It was teh start. {}",
        "He went on along the road. ".repeat(833)
    );
    let arabic = "كَتَبَ الولدُ الدرسَ، ثم ذهب إلى البيت. لم يكن أحد هناك.";
    let hebrew = "It was teh שלום עולם, אמר האיש.";
    let blocks = [
        "# SECRETHEAD teh house",
        "| SECRETCELL | It was teh |",
        "```mermaid",
        "SECRETCODE --> It was teh",
        "```",
        endless.trim(),
        arabic,
        hebrew,
        "",
        "It was teh end, with a [link](https://example.org/teh).",
    ];
    let doc = app.document("markdown", &blocks);
    app.edit(&doc, "careful");
    let done = app.ended(&doc, "done");
    let changes = done["changes"].as_array().unwrap();
    let places: Vec<u64> = changes.iter().map(|c| c["p"].as_u64().unwrap()).collect();
    assert_eq!(places, [5, 7, 9]);
    for change in changes {
        let text = |key: &str| change[key].as_str().unwrap();
        let found = format!("{}{}{}", text("before"), text("old"), text("after"));
        let block = blocks[change["p"].as_u64().unwrap() as usize];
        assert_eq!(block.matches(&found).count(), 1, "{found}");
        assert!(text("before").chars().count() <= 40 && text("after").chars().count() <= 40);
    }
    let asked = app.asked().join("\n");
    assert!(!asked.contains("SECRETCELL") && !asked.contains("SECRETCODE"));
    assert!(asked.contains("SECRETHEAD") && asked.contains("كَتَبَ"));
    // All of the endless paragraph was read, in many pieces.
    assert!(asked.matches("He went on along the road.").count() >= 833);

    let code = app.document("text", &["{ \"a\": 1 }", "42"]);
    let wish = json!({ "ruleset": "proofreading", "strategy": "quick", "model": MODEL });
    let (status, reply) = app.try_send("POST", &format!("{code}/editing"), &wish);
    assert_eq!(
        (status, &reply["error"]),
        (400, &json!("there is nothing to edit in this text"))
    );
    assert_eq!(app.left(), 1);
}

#[test]
fn what_is_thrown_away_leaves_nothing() {
    let app = App::start();
    let doc = app.document("rich", &["It was teh end."]);
    let id = doc.rsplit('/').next().unwrap();
    app.edit(&doc, "careful");
    app.ended(&doc, "done");
    // In the trash it is kept, but not shown.
    app.send("DELETE", &doc, json!({}));
    assert_eq!(app.get("/api/editing")["jobs"], json!([]));
    app.send("POST", &format!("{doc}/untrash"), json!({}));
    assert_eq!(app.get("/api/editing")["jobs"][0]["open"], 1);
    app.send("DELETE", &doc, json!({}));
    app.send("DELETE", &format!("/api/trash/{id}"), json!({}));
    assert_eq!(app.left(), 0);

    // Also while the model is being asked.
    fs::write(app.file("hold"), "").unwrap();
    fs::remove_file(app.file("asked")).unwrap();
    let doc = app.document("rich", &["It was teh end."]);
    let id = doc.rsplit('/').next().unwrap();
    app.edit(&doc, "careful");
    app.wait_for_question();
    app.send("DELETE", &doc, json!({}));
    app.send("DELETE", &format!("/api/trash/{id}"), json!({}));
    let next = app.document("rich", &["It was teh end."]);
    app.edit(&next, "careful");
    // Ends the question about the text that is gone.
    app.send("POST", &format!("{next}/editing/pause"), json!({}));
    assert_eq!(app.left(), 1);
    app.send("DELETE", &format!("{next}/editing"), json!({}));
    std::thread::sleep(Duration::from_millis(300));
    assert_eq!(app.left(), 0);
}

#[test]
fn a_job_can_be_paused_and_the_user_goes_first() {
    let app = App::start();
    fs::write(app.file("hold"), "").unwrap();
    let doc = app.document("rich", &["It was teh end."]);
    let other = app.document("rich", &["It was teh sea."]);
    app.edit(&doc, "quick");
    app.wait_for_question();
    app.edit(&other, "quick");
    assert_eq!(app.get(&format!("{other}/editing"))["state"], "waiting");
    // An instruction ends the question in hand; the piece is asked again.
    let heard = json!({ "utterance": "He left.", "lang": "en", "model": MODEL,
        "tools": [{ "name": "save", "description": "Save.", "parameters": {} }] });
    fs::remove_file(app.file("hold")).unwrap();
    let reply = app.send("POST", "/api/assistant", heard);
    assert_eq!(reply["parts"][0]["text"], "He left.");
    let asked = app.asked();
    assert!(
        asked[1].contains("cancel") && asked[2].contains("decide"),
        "{asked:?}"
    );
    let paused = app.send("POST", &format!("{doc}/editing/pause"), json!({}));
    assert_eq!(paused["state"], "paused");
    // The other one takes its turn, after a quiet time.
    let began = Instant::now();
    app.ended(&other, "done");
    assert!(began.elapsed() > Duration::from_secs(3));
    assert_eq!(app.get(&format!("{doc}/editing"))["state"], "paused");
    app.send("POST", &format!("{doc}/editing/resume"), json!({}));
    assert_eq!(app.ended(&doc, "done")["changes"][0]["new"], "the");
}

#[test]
fn rulesets_belong_to_the_user() {
    let app = App::start();
    let new =
        json!({ "name": "Mine", "about": "Commas.", "text": "Only commas.", "level": "light" });
    let made = app.send("POST", "/api/rulesets", new);
    let one = format!("/api/rulesets/{}", made["id"].as_str().unwrap());
    assert_eq!(
        (&made["shipped"], &made["level"]),
        (&json!(false), &json!("light"))
    );
    let changed = app.send("PUT", &one, json!({ "name": "Ours" }));
    assert_eq!(
        (&changed["name"], &changed["text"]),
        (&json!("Ours"), &json!("Only commas."))
    );
    let gone = app.send("DELETE", &one, json!({}));
    assert_eq!(
        app.get("/api/editing")["rulesets"]
            .as_array()
            .unwrap()
            .len(),
        6
    );
    assert_eq!(app.send("POST", "/api/rulesets", gone.clone()), gone);
    let shipped = app.send(
        "PUT",
        "/api/rulesets/fiction",
        json!({ "text": "Nothing." }),
    );
    assert_eq!(
        (&shipped["shipped"], &shipped["changed"]),
        (&json!(true), &json!(true))
    );
    let back = app.send("DELETE", "/api/rulesets/fiction", json!({}));
    assert!(back["changed"] == false && back["text"].as_str().unwrap().len() > 200);
    // The user's rules and wish are what the model is told.
    let doc = app.document("rich", &["It was teh end."]);
    let wish = json!({ "ruleset": made["id"], "strategy": "quick", "model": MODEL, "wish": "Mind the sea." });
    app.send("POST", &format!("{doc}/editing"), wish);
    app.ended(&doc, "done");
    assert!(app.asked()[0].contains("Only commas.") && app.asked()[0].contains("Mind the sea."));
    let cloud = json!({ "ruleset": "fiction", "strategy": "quick", "model": "cloud" });
    let doc = app.document("rich", &["It was teh end."]);
    assert_eq!(
        app.try_send("POST", &format!("{doc}/editing"), &cloud).0,
        400
    );
}
