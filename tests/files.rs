//! Real files over HTTP: open, save, save as. The computer's dialog is a fake
//! `zenity` that answers what the test wrote down. Converted formats use the
//! installed LibreOffice or textutil, and are skipped without.

mod common;

use common::*;
use serde_json::{json, Value};
use std::{
    fs,
    io::Cursor,
    path::{Path, PathBuf},
    process::Command,
    sync::Once,
};

const SAMPLES: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/samples");

/// A server whose dialogs answer with the file `answer` in its home folder.
fn start() -> Server {
    static SETUP: Once = Once::new();
    SETUP.call_once(|| {
        let bin = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join("dialogs");
        fs::create_dir_all(&bin).unwrap();
        let script = "#!/bin/sh\ncat \"$HOME/answer\" 2>/dev/null || exit 1\n";
        // Renamed into place: another copy of the tests may be running it.
        let new = bin.join(format!("zenity.{}", std::process::id()));
        fs::write(&new, script).unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            fs::set_permissions(&new, fs::Permissions::from_mode(0o755)).unwrap();
        }
        fs::rename(new, bin.join("zenity")).unwrap();
        let path = std::env::var("PATH").unwrap_or_default();
        std::env::set_var("PATH", format!("{}:{path}", bin.display()));
        std::env::set_var("DISPLAY", ":99");
    });
    Server::start()
}

#[cfg(target_os = "linux")]
fn answer(server: &Server, path: &Path) {
    fs::write(
        server.data().join("answer"),
        format!("{}\n", path.display()),
    )
    .unwrap();
}

fn post(server: &Server, path: &str, body: Value) -> Response {
    server.request("POST", path, body.to_string().as_bytes())
}

fn ok(response: Response) -> Value {
    let body = response.json();
    assert_eq!(response.status, 200, "{body}");
    body
}

/// Only Linux has a stand-in for its dialog: elsewhere the file is handed over.
#[cfg(not(target_os = "linux"))]
fn open(server: &Server, path: &Path) -> Value {
    ok(post(server, "/api/files/hand", json!([path])));
    let docs = ok(server.get("/api/files/pending"))["docs"].clone();
    load(server, &json!({ "id": docs[0] }))
}

/// Opens through the dialog, as the page does.
#[cfg(target_os = "linux")]
fn open(server: &Server, path: &Path) -> Value {
    answer(server, path);
    let reply = ok(post(server, "/api/files/open", json!({})));
    reply["docs"][0].clone()
}

fn id(doc: &Value) -> &str {
    doc["id"].as_str().unwrap()
}

fn load(server: &Server, doc: &Value) -> Value {
    ok(server.get(&format!("/api/docs/{}", id(doc))))
}

fn put(server: &Server, doc: &Value) {
    let path = format!("/api/docs/{}", id(doc));
    ok(server.request("PUT", &path, doc.to_string().as_bytes()));
}

fn save(server: &Server, doc: &Value) -> Response {
    post(server, &format!("/api/docs/{}/save", id(doc)), json!({}))
}

#[cfg(target_os = "linux")]
fn listed(server: &Server, doc: &Value) -> Value {
    let list = ok(server.get("/api/docs"));
    let found = list.as_array().unwrap().iter().find(|d| d["id"] == id(doc));
    found.unwrap().clone()
}

fn text(doc: &Value) -> String {
    let blocks = doc["blocks"].as_array().unwrap();
    let line = |b: &Value| -> String {
        let runs = b["runs"].as_array().unwrap();
        runs.iter().map(|r| r["text"].as_str().unwrap()).collect()
    };
    blocks.iter().map(line).collect::<Vec<_>>().join("\n")
}

/// Adds `words` to the end of the block that holds `after`.
fn type_after(doc: &mut Value, after: &str, words: &str) {
    for block in doc["blocks"].as_array_mut().unwrap() {
        for run in block["runs"].as_array_mut().unwrap() {
            let text = run["text"].as_str().unwrap();
            if text.contains(after) {
                run["text"] = json!(text.replace(after, &format!("{after}{words}")));
                return;
            }
        }
    }
    panic!("no {after}");
}

fn part(docx: &[u8], name: &str) -> String {
    use std::io::Read as _;
    let mut zip = zip::ZipArchive::new(Cursor::new(docx)).unwrap();
    let mut out = String::new();
    zip.by_name(name).unwrap().read_to_string(&mut out).unwrap();
    out
}

#[cfg(target_os = "linux")]
fn originals(server: &Server) -> Vec<Vec<u8>> {
    let dir = server.data().join("data/originals");
    fs::read_dir(dir)
        .unwrap()
        .map(|e| fs::read(e.unwrap().path()).unwrap())
        .collect()
}

#[test]
fn formats_are_listed() {
    let server = start();
    let list = ok(server.get("/api/formats"));
    let list = list.as_array().unwrap();
    for id in [
        "docx", "markdown", "text", "data", "doc", "odt", "rtf", "html",
    ] {
        let f = list.iter().find(|f| f["id"] == id).unwrap();
        assert_eq!(f["available"] == true, f["reason"].is_null(), "{f}");
        assert!(f["extensions"][0].is_string() && f["mode"].is_string());
    }
}

#[cfg(target_os = "linux")]
#[test]
fn a_file_is_opened_edited_and_saved_back() {
    use std::os::unix::fs::PermissionsExt;
    let server = start();
    let file = server.data().join("notes.md");
    let content = b"\xef\xbb\xbf# Title\r\n\r\nfirst\r\nlast";
    fs::write(&file, content).unwrap();
    fs::set_permissions(&file, fs::Permissions::from_mode(0o640)).unwrap();

    let mut doc = open(&server, &file);
    assert_eq!(
        (&doc["mode"], &doc["title"]),
        (&json!("markdown"), &json!("notes"))
    );
    assert_eq!(doc["home"]["kind"], "file");
    assert_eq!(listed(&server, &doc)["unsaved"], false);
    assert_eq!(id(&open(&server, &file)), id(&doc), "the same document");
    ok(save(&server, &doc));
    assert_eq!(fs::read(&file).unwrap(), content);

    type_after(&mut doc, "first", " and second");
    // The page cannot move a document to another file.
    doc["home"]["path"] = json!(server.data().join("elsewhere.md"));
    put(&server, &doc);
    assert_eq!(listed(&server, &doc)["unsaved"], true);
    ok(save(&server, &doc));
    assert_eq!(
        fs::read(&file).unwrap(),
        b"\xef\xbb\xbf# Title\r\n\r\nfirst and second\r\nlast"
    );
    assert_eq!(
        fs::metadata(&file).unwrap().permissions().mode() & 0o777,
        0o640
    );
    assert!(!server.data().join("elsewhere.md").exists());
    assert_eq!(listed(&server, &doc)["unsaved"], false);
    assert!(originals(&server).iter().any(|o| o == content));

    // Another program changes the file.
    fs::write(&file, b"theirs\n").unwrap();
    let refused = save(&server, &doc);
    assert_eq!(
        (refused.status, &refused.json()["code"]),
        (409, &json!("changed_on_disk"))
    );
    assert_eq!(fs::read(&file).unwrap(), b"theirs\n");
    let path = format!("/api/docs/{}/save", id(&doc));
    ok(post(&server, &path, json!({ "force": true })));
    assert!(fs::read(&file).unwrap().starts_with(b"\xef\xbb\xbf# Title"));
    assert!(originals(&server).iter().any(|o| o == b"theirs\n"));

    // Opening a changed file again gives the same document, newer.
    let before = load(&server, &doc)["rev"].as_u64().unwrap();
    fs::write(&file, b"new words\n").unwrap();
    let again = open(&server, &file);
    assert_eq!((id(&again), text(&again).as_str()), (id(&doc), "new words"));
    assert_eq!(again["rev"], before + 1);
    assert_eq!(listed(&server, &doc)["unsaved"], false);
    let versions = ok(server.get(&format!("/api/docs/{}/versions", id(&doc))));
    let newest = versions[0].as_str().unwrap();
    let path = format!("/api/docs/{}/versions/{newest}", id(&doc));
    let old = ok(post(&server, &path, json!({})));
    assert!(text(&old).contains("first and second"));
    assert_eq!(old["home"]["kind"], "file");
    assert_eq!(listed(&server, &doc)["unsaved"], true);
}

#[cfg(target_os = "linux")]
#[test]
fn a_word_file_with_footnotes_survives_many_saves() {
    let server = start();
    let file = server.data().join("book.docx");
    let sample = fs::read(Path::new(SAMPLES).join("footnotes.docx")).unwrap();
    fs::write(&file, &sample).unwrap();
    let mut doc = open(&server, &file);
    for words in [" slowly", " and tired"] {
        type_after(&mut doc, "stairs", words);
        put(&server, &doc);
        ok(save(&server, &doc));
        doc = load(&server, &doc);
    }
    let written = fs::read(&file).unwrap();
    assert!(part(&written, "word/footnotes.xml").contains("ninety of them"));
    let body = part(&written, "word/document.xml");
    assert_eq!(body.matches("<w:footnoteReference").count(), 1, "{body}");
    // The first file is still there, untouched.
    assert!(originals(&server).contains(&sample));
    let upload = server.request("POST", "/api/files/upload?name=again.docx", &written);
    let back = ok(upload)["docs"][0].clone();
    assert!(
        text(&back).contains("stairs and tired slowly"),
        "{}",
        text(&back)
    );
}

/// The sample was written by LibreOffice.
#[test]
fn lists_and_links_stay_when_one_sentence_changes() {
    let server = start();
    let file = server.data().join("lists.docx");
    let sample = fs::read(Path::new(SAMPLES).join("lists.docx")).unwrap();
    fs::write(&file, &sample).unwrap();
    let mut doc = open(&server, &file);
    assert_eq!(
        doc["blocks"][4]["list"],
        json!({ "kind": "bullet", "level": 1 })
    );
    assert_eq!(
        doc["blocks"][1]["runs"][1]["link"],
        "https://example.org/guide"
    );
    type_after(&mut doc, "Walk in", " quietly");
    put(&server, &doc);
    ok(save(&server, &doc));
    let written = fs::read(&file).unwrap();
    for name in ["word/numbering.xml", "word/_rels/document.xml.rels"] {
        assert_eq!(part(&written, name), part(&sample, name), "{name}");
    }
    let before = part(&sample, "word/document.xml");
    let after = part(&written, "word/document.xml");
    let changed = before
        .split("</w:p>")
        .zip(after.split("</w:p>"))
        .filter(|(a, b)| a != b)
        .count();
    assert_eq!(changed, 1, "{after}");
}

#[test]
fn what_another_program_wrote_is_taken_over() {
    let server = start();
    let file = server.data().join("notes.md");
    fs::write(&file, "mine").unwrap();
    let doc = open(&server, &file);
    fs::write(&file, "theirs").unwrap();
    let refused = save(&server, &doc);
    assert_eq!(refused.status, 409);
    assert_eq!(refused.json()["code"], "changed_on_disk");
    let path = format!("/api/docs/{}/reload", id(&doc));
    let now = ok(post(&server, &path, json!({})));
    assert_eq!(id(&now["doc"]), id(&doc));
    assert_eq!(text(&now["doc"]), "theirs");
    assert!(now["notes"].to_string().contains("versions"), "{now}");
    // Without a file there is nothing to take over.
    let draft = ok(post(&server, "/api/docs", json!({ "title": "x" })));
    let path = format!("/api/docs/{}/reload", id(&draft));
    assert_ne!(post(&server, &path, json!({})).status, 200);
}

#[test]
fn a_file_that_is_gone_is_not_written_again_unasked() {
    let server = start();
    let path = server.data().join("gone.txt");
    std::fs::write(&path, "words\n").unwrap();
    let doc = open(&server, &path);
    let state = |server: &Server| ok(server.get(&format!("/api/docs/{}/state", id(&doc))));
    assert_eq!(state(&server)["gone"], false);
    std::fs::remove_file(&path).unwrap();
    assert_eq!(state(&server)["gone"], true);
    let refused = save(&server, &doc);
    assert_eq!(refused.status, 400);
    let answer = refused.json();
    assert_eq!(answer["code"], "file_gone");
    assert!(!path.exists());
    let url = format!("/api/docs/{}/save", id(&doc));
    ok(post(&server, &url, json!({ "force": true })));
    assert_eq!(std::fs::read_to_string(&path).unwrap(), "words\n");
}

#[test]
fn a_document_comes_back_from_the_trash_as_it_was() {
    let server = start();
    let file = server.data().join("back.md");
    fs::write(&file, "words").unwrap();
    let doc = open(&server, &file);
    let path = format!("/api/docs/{}", id(&doc));
    ok(server.request("DELETE", &path, b""));
    assert_ne!(server.get(&path).status, 200);
    let back = ok(post(&server, &format!("{path}/untrash"), json!({})));
    assert_eq!((id(&back), &back["home"]), (id(&doc), &doc["home"]));
    assert_eq!(text(&back), "words");
    assert_ne!(
        post(&server, &format!("{path}/untrash"), json!({})).status,
        200
    );
}

#[cfg(target_os = "linux")]
#[test]
fn a_draft_finds_its_place() {
    let server = start();
    let blocks = json!([{ "style": "h1", "runs": [{ "text": "Plan" }] },
        { "style": "p", "runs": [{ "text": "Write ", "b": true }, { "text": "daily." }] }]);
    let doc = ok(post(
        &server,
        "/api/docs",
        json!({ "title": "My: plan", "blocks": blocks, "home": { "kind": "library" } }),
    ));
    assert_eq!(doc["home"], json!({ "kind": "draft" }));
    assert_eq!(listed(&server, &doc)["unsaved"], true);
    let refused = save(&server, &doc);
    assert_eq!(refused.json()["code"], "no_file");

    let save_as = format!("/api/docs/{}/save-as", id(&doc));
    let body = json!({ "format": "markdown" });
    assert_eq!(
        ok(post(&server, &save_as, body.clone())),
        json!({ "cancelled": true })
    );
    // Typed without an ending.
    answer(&server, &server.data().join("plan"));
    let saved = ok(post(&server, &save_as, body));
    assert_eq!(saved["home"]["format"], "markdown");
    assert_eq!(
        fs::read_to_string(server.data().join("plan.md")).unwrap(),
        "# Plan\n\n**Write** daily.\n"
    );
    assert_eq!(listed(&server, &doc)["unsaved"], false);

    let export = format!("/api/docs/{}/export?format=md", id(&doc));
    let first = ok(post(&server, &export, json!({})));
    let second = ok(post(&server, &export, json!({})));
    assert!(first["path"].as_str().unwrap().ends_with("My- plan.md"));
    assert!(second["path"]
        .as_str()
        .unwrap()
        .ends_with("My- plan (2).md"));
    assert_eq!(load(&server, &doc)["home"], saved["home"]);

    let other = ok(post(&server, "/api/docs", json!({ "title": "Other" })));
    let keep = format!("/api/docs/{}/keep", id(&other));
    assert_eq!(
        ok(post(&server, &keep, json!({})))["home"]["kind"],
        "library"
    );
    assert_eq!(listed(&server, &other)["unsaved"], false);
}

/// README: "Saving says when something is left out."
#[test]
fn an_export_says_what_it_leaves_out() {
    let server = start();
    let word = include_bytes!("samples/footnotes.docx");
    let reply = ok(server.request("POST", "/api/files/upload?name=a.docx", word));
    let export = |doc: &Value, format: &str| {
        let path = format!("/api/docs/{}/export?format={format}", id(doc));
        ok(post(&server, &path, json!({})))["notes"].to_string()
    };
    for format in ["markdown", "text"] {
        let notes = export(&reply["docs"][0], format);
        assert!(notes.contains("holds more than the page shows"), "{notes}");
    }
    // A Word file is built on the original, and has it all.
    let notes = export(&reply["docs"][0], "docx");
    assert!(!notes.contains("holds more"), "{notes}");
    // Nothing is left out of a text that never had more.
    let reply = ok(server.request("POST", "/api/files/upload?name=a.txt", b"one"));
    assert_eq!(export(&reply["docs"][0], "markdown"), "[]");
}

#[test]
fn uploaded_files_are_drafts_and_binary_ones_are_refused() {
    let server = start();
    let upload = |name: &str, body: &[u8]| {
        server.request("POST", &format!("/api/files/upload?name={name}"), body)
    };
    let reply = ok(upload("list.txt", b"one\ntwo"));
    assert_eq!(reply["docs"][0]["home"], json!({ "kind": "draft" }));
    assert_eq!(text(&reply["docs"][0]), "one\ntwo");
    assert_eq!(upload("photo.txt", b"\x89PNG\0\0").status, 400);
    assert_eq!(upload("photo.png", b"text").status, 400);
    assert_eq!(upload("broken.docx", b"not a Word file").status, 400);
}

/// One word of an Arabic contract changes: nothing else in the file may.
#[test]
fn one_word_of_an_arabic_contract_changes_only_that_word() {
    let server = start();
    let sample = fs::read("tests/samples/arabic.docx").unwrap();
    let before = part(&sample, "word/document.xml");
    let file = server.data().join("contract.docx");
    for (from, to) in [
        ("المستأجر", "المشتري"),
        ("القاهرة", "الرياض"),
        ("iPhone", "iPad"),
        ("العداد", "المياه"),
        ("التأمين", "الضمان"),
        ("1500", "1750"),
        ("Acme", "Apex"),
    ] {
        fs::write(&file, &sample).unwrap();
        let mut doc = open(&server, &file);
        let blocks = doc["blocks"].as_array_mut().unwrap();
        let run = blocks
            .iter_mut()
            .flat_map(|b| b["runs"].as_array_mut().unwrap())
            .find(|r| r["text"].as_str().unwrap().contains(from))
            .unwrap();
        run["text"] = run["text"].as_str().unwrap().replace(from, to).into();
        put(&server, &doc);
        ok(save(&server, &doc));
        let after = part(&fs::read(&file).unwrap(), "word/document.xml");
        assert_eq!(after, before.replace(from, to), "{from}");
        fs::remove_file(&file).unwrap();
        ok(server.request("DELETE", &format!("/api/docs/{}", id(&doc)), b""));
    }
}

/// A Turkish user's file is searched by Turkish rules.
#[test]
fn a_file_from_outside_takes_the_language_of_the_app() {
    let server = start();
    ok(server.request("PATCH", "/api/settings", br#"{"language":"tr"}"#));
    let file = server.data().join("story.txt");
    fs::write(&file, "IŞIK\n").unwrap();
    assert_eq!(open(&server, &file)["settings"]["lang"], "tr");
    let reply = ok(server.request("POST", "/api/files/upload?name=a.txt", b"one"));
    assert_eq!(reply["docs"][0]["settings"]["lang"], "tr");
    // A longer text without one letter of its own is not Turkish.
    for (name, text, lang) in [
        (
            "en.txt",
            "Nothing in this line is Turkish. ".repeat(10),
            "en",
        ),
        ("tr.txt", "Yağmur yağıyor, dışarı çıkma. ".repeat(10), "tr"),
    ] {
        let path = format!("/api/files/upload?name={name}");
        let reply = ok(server.request("POST", &path, text.as_bytes()));
        assert_eq!(reply["docs"][0]["settings"]["lang"], lang, "{name}");
    }
}

/// `vocalink FILE` while it is running: the running one shows the file.
#[test]
fn a_second_start_hands_its_files_over() {
    let server = start();
    let file = server.data().join("story.txt");
    fs::write(&file, b"Once.\n").unwrap();
    // The second start writes no library: the folder it is given only holds
    // the secret of the running one, and stays that way.
    let other = server.data().join("other");
    fs::create_dir(&other).unwrap();
    fs::copy(server.data().join("data/session"), other.join("session")).unwrap();
    let status = Command::new(BIN)
        .args(["--browser", "--no-open", "--port", &server.port.to_string()])
        .arg("--data")
        .arg(&other)
        .arg("story.txt")
        .current_dir(server.data())
        .status()
        .unwrap();
    assert!(status.success());
    assert_eq!(fs::read_dir(&other).unwrap().count(), 1);
    let docs = ok(server.get("/api/files/pending"))["docs"].clone();
    let doc = ok(server.get(&format!("/api/docs/{}", docs[0].as_str().unwrap())));
    assert_eq!(
        (text(&doc).as_str(), &doc["home"]["kind"]),
        ("Once.", &json!("file"))
    );
    let none = json!({ "docs": [], "notes": [] });
    assert_eq!(ok(server.get("/api/files/pending")), none);

    // Changed by another program and opened again from outside: the page is
    // told where the text it had went.
    fs::write(&file, b"Twice.\n").unwrap();
    let paths = json!([file, server.data().join("none.txt")]);
    ok(post(&server, "/api/files/hand", paths));
    let pending = ok(server.get("/api/files/pending"));
    // What is said of a document stays with it; the rest is said once.
    let about = pending["about"][docs[0].as_str().unwrap()].to_string();
    assert!(about.contains("kept in the versions"), "{pending}");
    let notes = pending["notes"].to_string();
    assert!(!notes.contains("kept in the versions"), "{notes}");
    assert!(notes.contains("none.txt: "), "{notes}");
    // Not in the words of the system.
    assert!(!notes.contains("os error"), "{notes}");
}

#[test]
fn a_word_file_that_cannot_be_built_on_is_left_alone() {
    let server = start();
    // Word's names under another prefix than usual: read, but not rebuilt.
    let ns = "http://schemas.openxmlformats.org/wordprocessingml/2006/main";
    let xml = format!(
        r#"<x:document xmlns:x="{ns}"><x:body><x:p><x:r><x:t>Kept.</x:t></x:r></x:p></x:body></x:document>"#
    );
    let mut zip = zip::ZipWriter::new(Cursor::new(Vec::new()));
    zip.start_file(
        "word/document.xml",
        zip::write::SimpleFileOptions::default(),
    )
    .unwrap();
    std::io::Write::write_all(&mut zip, xml.as_bytes()).unwrap();
    let bytes = zip.finish().unwrap().into_inner();
    let file = server.data().join("odd.docx");
    fs::write(&file, &bytes).unwrap();
    let mut doc = open(&server, &file);
    type_after(&mut doc, "Kept.", " More.");
    put(&server, &doc);

    let refused = |response: Response| {
        assert_eq!(response.status, 400);
        let error = response.json()["error"].to_string();
        assert!(error.contains("Save As"), "{error}");
        assert_eq!(fs::read(&file).unwrap(), bytes);
    };
    refused(save(&server, &doc));
    // Save As needs the dialog.
    #[cfg(target_os = "linux")]
    {
        let save_as = format!("/api/docs/{}/save-as", id(&doc));
        answer(&server, &file);
        refused(post(&server, &save_as, json!({ "format": "docx" })));

        let new = server.data().join("new.docx");
        answer(&server, &new);
        let reply = ok(post(&server, &save_as, json!({ "format": "docx" })));
        assert!(reply["notes"].to_string().contains("plain copy"), "{reply}");
        ok(save(&server, &doc));
    }
}

#[cfg(target_os = "linux")]
#[test]
fn converted_formats_go_both_ways() {
    // Side by side: each mostly waits for the converter. Each has its own server,
    // because the answer of the dialog is one file per server.
    std::thread::scope(|threads| {
        for (id, name) in [
            ("doc", "footnotes.doc"),
            ("odt", "footnotes.odt"),
            ("rtf", "footnotes.rtf"),
            ("html", "lighthouse.html"),
        ] {
            threads.spawn(move || goes_both_ways(id, name));
        }
    });
}

#[cfg(target_os = "linux")]
fn goes_both_ways(id: &str, name: &str) {
    let server = &start();
    let formats = ok(server.get("/api/formats"));
    let format = formats.as_array().unwrap().iter().find(|f| f["id"] == id);
    if format.unwrap()["available"] != true {
        eprintln!("SKIPPED {id}: no converter");
        return;
    }
    let file = server.data().join(name);
    fs::copy(Path::new(SAMPLES).join(name), &file).unwrap();
    let mut doc = open(server, &file);
    assert_eq!(doc["blocks"][0]["style"], "h1", "{id}");
    assert!(
        text(&doc).contains("İzmir believed it: ağaç, ışık."),
        "{id}"
    );
    for words in [" slowly", " and tired"] {
        type_after(&mut doc, "stairs", words);
        put(server, &doc);
        let saved = ok(save(server, &doc));
        assert!(saved["notes"].to_string().contains("may be lost"), "{id}");
        doc = load(server, &doc);
    }
    let written = fs::read(&file).unwrap();
    let upload = server.request("POST", &format!("/api/files/upload?name={name}"), &written);
    let back = ok(upload)["docs"][0].clone();
    assert!(text(&back).contains("stairs and tired slowly"), "{id}");
    assert_eq!(back["blocks"][0]["style"], "h1", "{id}");
}
