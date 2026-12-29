//! No word is lost, and what the user deletes for good is gone: versions,
//! damaged files and the trash.

mod common;

use common::*;
use serde_json::{json, Value};
use std::{
    fs,
    path::{Path, PathBuf},
};
use vocalink::{
    doc::{Block, Doc, Run, FIELDS},
    settings::Settings,
    store::Store,
};

fn block(text: &str) -> Block {
    Block {
        style: "p".into(),
        runs: vec![Run {
            text: text.into(),
            ..Run::default()
        }],
        ..Block::default()
    }
}

fn library(blocks: Vec<Block>) -> (Temp, Store, Doc) {
    let dir = Temp::new();
    let store = Store::open(&dir.0).unwrap();
    let doc = Doc {
        title: "Book".into(),
        blocks,
        ..Doc::default()
    };
    let doc = store.create(doc).unwrap();
    (dir, store, doc)
}

fn stored(dir: &Path, id: &str) -> PathBuf {
    dir.join(format!("docs/{id}.json"))
}

fn version_texts(dir: &Path, store: &Store, id: &str) -> Vec<String> {
    let path = |v| dir.join(format!("versions/{id}/{v}.json"));
    let versions = store.versions(id).unwrap();
    versions
        .iter()
        .map(|v| fs::read_to_string(path(v)).unwrap())
        .collect()
}

#[test]
fn a_save_that_removes_much_makes_a_version_first() {
    let (dir, store, mut doc) = library(vec![block("start")]);
    doc.blocks = (0..900).map(|n| block(&format!("Passage {n}."))).collect();
    doc.rev = store.save(doc.clone()).unwrap();
    // Typing on: the ten minutes are not over.
    doc.blocks.push(block("More."));
    doc.rev = store.save(doc.clone()).unwrap();
    assert_eq!(store.versions(&doc.id).unwrap().len(), 1);
    doc.blocks = vec![block("")];
    store.save(doc.clone()).unwrap();
    let kept = version_texts(&dir.0, &store, &doc.id);
    assert_eq!(kept.len(), 2);
    assert!(kept[0].contains("Passage 899.") && kept[0].contains("More."));
}

/// A chapter grows after its newest version, and then the new paragraphs go one
/// by one, none of which is much.
#[test]
fn deleting_in_portions_makes_a_version_too() {
    let (dir, store, mut doc) = library(vec![block("start")]);
    let old: Vec<Block> = (0..100).map(|_| block(&"old words ".repeat(50))).collect();
    let new = (0..10).map(|n| block(&format!("New {n}. {}", "words ".repeat(80))));
    doc.blocks = old.iter().cloned().chain(new).collect();
    doc.rev = store.save(doc.clone()).unwrap();
    assert_eq!(store.versions(&doc.id).unwrap().len(), 1);
    // Small corrections add up to nothing much.
    for word in ["One", "Two", "Three"] {
        doc.blocks[0].runs[0].text.replace_range(0..3, word);
        doc.rev = store.save(doc.clone()).unwrap();
    }
    assert_eq!(store.versions(&doc.id).unwrap().len(), 1);
    for _ in 0..10 {
        doc.blocks.pop();
        doc.rev = store.save(doc.clone()).unwrap();
    }
    let kept = version_texts(&dir.0, &store, &doc.id);
    // Less than what is much can be missing: the first two that went.
    for n in 0..8 {
        let found = kept.iter().any(|v| v.contains(&format!("New {n}.")));
        assert!(found, "paragraph {n} is in no version");
    }
    // Not one for every save.
    assert!(kept.len() <= 6, "{}", kept.len());
}

/// How long saving a book of 300,000 words takes:
/// `cargo test --release --test trash -- --ignored --nocapture how_long_a_book`.
#[test]
#[ignore = "a measurement"]
fn how_long_a_book_takes_to_save() {
    let sentence = |n| block(&format!("Sentence {n} has with all of its words ten."));
    let (_dir, store, mut doc) = library((0..30_000).map(sentence).collect());
    doc.rev = store.save(doc.clone()).unwrap();
    let mut times: Vec<_> = (0..50)
        .map(|n| {
            doc.blocks[n * 7].runs[0].text.replace_range(0..1, "");
            let start = std::time::Instant::now();
            doc.rev = store.save(doc.clone()).unwrap();
            start.elapsed()
        })
        .collect();
    times.sort();
    println!("a save: {:?}, the slowest {:?}", times[25], times[49]);
}

#[test]
fn what_a_newer_version_wrote_is_kept_and_not_claimed() {
    let (dir, store, doc) = library(vec![block("a")]);
    let mut newer: Value =
        serde_json::from_slice(&fs::read(stored(&dir.0, &doc.id)).unwrap()).unwrap();
    newer["fields"] = json!(FIELDS + 1);
    newer["blocks"][0]["runs"][0]["glow"] = json!(true);
    fs::write(stored(&dir.0, &doc.id), newer.to_string()).unwrap();
    // A version that is fresh does not stand in for it.
    let versions = dir.0.join("versions").join(&doc.id);
    fs::create_dir_all(&versions).unwrap();
    let now = vocalink::store::now_ms();
    fs::write(
        versions.join(format!("{now}.json")),
        "{\"title\":\"other\"}",
    )
    .unwrap();
    store.save(store.load(&doc.id).unwrap()).unwrap();
    assert_eq!(store.load(&doc.id).unwrap().fields, FIELDS);
    assert!(version_texts(&dir.0, &store, &doc.id)[0].contains("glow"));
}

#[test]
fn a_version_from_the_future_counts_as_old() {
    let (dir, store, doc) = library(vec![block("a")]);
    let versions = dir.0.join("versions").join(&doc.id);
    fs::create_dir_all(&versions).unwrap();
    let ahead = vocalink::store::now_ms() + 3 * 60 * 60 * 1000;
    fs::copy(
        stored(&dir.0, &doc.id),
        versions.join(format!("{ahead}.json")),
    )
    .unwrap();
    store.save(doc.clone()).unwrap();
    assert_eq!(store.versions(&doc.id).unwrap().len(), 2);
}

/// The disk is full while the version is copied. A limit on the size of files
/// stands for that; it holds for a whole process, so the test runs itself again.
#[cfg(target_os = "linux")]
#[test]
fn a_failed_copy_leaves_no_broken_version() {
    if let Ok(folder) = std::env::var("VOCALINK_TEST_FULL") {
        let store = Store::open(Path::new(&folder)).unwrap();
        let mut doc = store.load(&store.list().unwrap()[0].id).unwrap();
        doc.blocks = vec![block("short")];
        store.save(doc).unwrap_err();
        return;
    }
    let (dir, store, doc) = library(vec![block(&"word ".repeat(4000))]);
    let ran = std::process::Command::new("sh")
        .args(["-c", "trap '' XFSZ; ulimit -f 8; exec \"$0\" \"$@\""])
        .arg(std::env::current_exe().unwrap())
        .args(["--exact", "a_failed_copy_leaves_no_broken_version"])
        .env("VOCALINK_TEST_FULL", &dir.0)
        .output()
        .unwrap();
    let said = String::from_utf8_lossy(&ran.stdout);
    assert!(ran.status.success() && said.contains("1 passed"), "{said}");
    assert_eq!(store.versions(&doc.id).unwrap(), Vec::<u128>::new());
    let left = fs::read_dir(dir.0.join("versions").join(&doc.id)).unwrap();
    assert_eq!(left.count(), 0);
}

/// Thinning, which 0.2.0's histories get too, keeps what a person may miss.
#[test]
fn thinning_keeps_the_versions_from_which_much_was_removed() {
    const HOUR: u128 = 60 * 60 * 1000;
    let (dir, store, doc) = library(vec![block("a")]);
    let versions = dir.0.join("versions").join(&doc.id);
    fs::create_dir_all(&versions).unwrap();
    // All in one week-long span, long ago: by age only the newest would stay.
    let week = (vocalink::store::now_ms() / (7 * 24 * HOUR) - 30) * 7 * 24 * HOUR;
    let chapter: Vec<Block> = (0..40)
        .map(|n| block(&format!("Sentence {n} of the lost chapter.")))
        .collect();
    let mut typos = chapter.clone();
    typos[0] = block("Sentense 0 of the lost chapter.");
    typos[39] = block("Sentense 39 of the lost chapter.");
    let states = [
        vec![block("first")],
        typos,
        chapter,
        vec![block("short")],
        vec![block("short, and more")],
        vec![block("the last")],
    ];
    for (n, blocks) in states.into_iter().enumerate() {
        let state = Doc {
            blocks,
            ..doc.clone()
        };
        let path = versions.join(format!("{}.json", week + n as u128 * HOUR));
        fs::write(path, serde_json::to_string(&state).unwrap()).unwrap();
    }
    store.save(doc.clone()).unwrap();
    let left = store.versions(&doc.id).unwrap();
    let kept: Vec<u128> = left.iter().skip(1).map(|v| (v - week) / HOUR).collect();
    // The chapter stays; the typos before it and the small steps go.
    assert_eq!(kept, [5, 2, 0]);
}

/// How long a save takes that thins, and how long another one waits meanwhile:
/// `cargo test --release --test trash -- --ignored --nocapture how_long`. It
/// writes 700 MB to the temporary folder.
#[test]
#[ignore = "a measurement"]
fn how_long_a_long_history_takes() {
    let (dir, store, doc) = library(vec![block("a")]);
    let other = store.create(Doc::default()).unwrap();
    let versions = dir.0.join("versions").join(&doc.id);
    fs::create_dir_all(&versions).unwrap();
    let now = vocalink::store::now_ms();
    // 100,000 words; every second version lost much of the one before.
    for n in 0..1000 {
        let from = n / 2 * 30;
        let state = Doc {
            blocks: (from..from + 10_000)
                .map(|n| block(&format!("Sentence {n} has with all of its words ten.")))
                .collect(),
            ..doc.clone()
        };
        let at = now - (25 * 60 + n as u128 * 20) * 60 * 1000;
        let path = versions.join(format!("{at}.json"));
        fs::write(path, serde_json::to_string(&state).unwrap()).unwrap();
    }
    let mut waited = std::time::Duration::ZERO;
    let start = std::time::Instant::now();
    std::thread::scope(|scope| {
        let saving = scope.spawn(|| {
            store.save(doc.clone()).unwrap();
            start.elapsed()
        });
        let mut other = other;
        while !saving.is_finished() {
            let start = std::time::Instant::now();
            other.rev = store.save(other.clone()).unwrap();
            waited = waited.max(start.elapsed());
            // As typing does: the lock is free now and then.
            std::thread::sleep(std::time::Duration::from_millis(50));
        }
        println!(
            "the save: {:?}, another one: {waited:?}",
            saving.join().unwrap()
        );
    });
    println!("left: {}", store.versions(&doc.id).unwrap().len());
}

/// The disk is full while the export is written.
#[cfg(target_os = "linux")]
#[test]
fn a_failed_export_leaves_no_half_file() {
    if let Ok(folder) = std::env::var("VOCALINK_TEST_FULL_EXPORT") {
        let store = Store::open(Path::new(&folder)).unwrap();
        let id = store.list().unwrap()[0].id.clone();
        let out = Path::new(&folder).join("out");
        store.export(&id, "text", &out).unwrap_err();
        return;
    }
    let (dir, _store, _) = library(vec![block(&"word ".repeat(4000))]);
    let ran = std::process::Command::new("sh")
        .args(["-c", "trap '' XFSZ; ulimit -f 8; exec \"$0\" \"$@\""])
        .arg(std::env::current_exe().unwrap())
        .args(["--exact", "a_failed_export_leaves_no_half_file"])
        .env("VOCALINK_TEST_FULL_EXPORT", &dir.0)
        .output()
        .unwrap();
    let said = String::from_utf8_lossy(&ran.stdout);
    assert!(ran.status.success() && said.contains("1 passed"), "{said}");
    assert_eq!(fs::read_dir(dir.0.join("out")).unwrap().count(), 0);
}

#[test]
fn the_trash_says_which_documents_are_damaged() {
    let (dir, store, mut doc) = library(vec![block("a")]);
    doc.rev = store.save(doc.clone()).unwrap();
    store.trash(&doc.id).unwrap();
    let whole = serde_json::to_value(store.trashed().unwrap()).unwrap();
    assert!(whole[0].get("damaged").is_none(), "{whole}");
    fs::write(dir.0.join(format!("trash/{}.json", doc.id)), "{").unwrap();
    let listed = serde_json::to_value(store.trashed().unwrap()).unwrap();
    assert_eq!(listed[0]["damaged"], json!(true));
    assert_eq!(listed[0]["versions"], json!(1));
}

#[test]
fn a_damaged_document_is_listed_and_comes_back_from_a_version() {
    let (dir, store, mut doc) = library(vec![block("first")]);
    doc.blocks = vec![block("second")];
    store.save(doc.clone()).unwrap();
    let cut = b"{\"title\":\"Bo";
    fs::write(stored(&dir.0, &doc.id), cut).unwrap();
    // The newest version is damaged too: it is not offered.
    let versions = dir.0.join("versions").join(&doc.id);
    let later = vocalink::store::now_ms() + 1;
    fs::write(versions.join(format!("{later}.json")), cut).unwrap();

    let listed = serde_json::to_value(store.list().unwrap()).unwrap();
    assert_eq!(listed[0]["id"], doc.id);
    assert_eq!(listed[0]["title"], "");
    assert_eq!(listed[0]["damaged"], true);
    assert_eq!(listed[0]["versions"], 1);
    let offered = store.offered_versions(&doc.id).unwrap();
    let back = store.restore(&doc.id, offered[0]).unwrap();
    assert_eq!(back.blocks, [block("first")]);
    assert!(store.list().unwrap()[0].title == "Book");
    let aside = fs::read_dir(versions).unwrap().flatten().any(|e| {
        e.path().extension().is_some_and(|x| x == "damaged") && fs::read(e.path()).unwrap() == cut
    });
    assert!(aside);
}

#[test]
fn damaged_settings_are_set_aside_not_overwritten() {
    let dir = Temp::new();
    let damaged = "{\"phrases\":[{\"say\":\"my address\"";
    fs::write(dir.0.join("settings.json"), damaged).unwrap();
    let settings = Settings::open(&dir.0);
    settings.change(|v| v.setup_done = true).unwrap();
    let kept = fs::read_dir(&dir.0).unwrap().flatten().find(|e| {
        e.file_name()
            .to_string_lossy()
            .starts_with("settings.damaged-")
    });
    assert_eq!(fs::read_to_string(kept.unwrap().path()).unwrap(), damaged);
}

/// Every file below `dir` that holds `word`.
fn holding(dir: &Path, word: &str) -> Vec<PathBuf> {
    let mut out = Vec::new();
    for entry in fs::read_dir(dir).unwrap() {
        let path = entry.unwrap().path();
        if path.is_dir() {
            out.extend(holding(&path, word));
        } else if fs::read(&path)
            .unwrap()
            .windows(word.len())
            .any(|w| w == word.as_bytes())
        {
            out.push(path);
        }
    }
    out
}

#[test]
fn deleting_for_good_leaves_no_trace_of_the_text() {
    let server = Server::start();
    let data = server.data().join("data");
    let ok = |method: &str, path: &str, body: &str| {
        let r = server.request(method, path, body.as_bytes());
        let said = String::from_utf8_lossy(&r.body).into_owned();
        assert_eq!(r.status, 200, "{method} {path}: {said}");
        r.json()
    };
    // A file of the user's, changed here and by another program.
    let file = server.data().join("client.txt");
    fs::write(&file, "SECRET one").unwrap();
    ok("POST", "/api/files/hand", &json!([file]).to_string());
    let id = ok("GET", "/api/docs", "")[0]["id"]
        .as_str()
        .unwrap()
        .to_string();
    let doc = format!("/api/docs/{id}");
    fs::write(&file, "SECRET two").unwrap();
    ok("POST", &format!("{doc}/reload"), "");
    ok("POST", &format!("{doc}/save"), "");
    fs::write(&file, "SECRET three").unwrap();
    ok("POST", &format!("{doc}/save"), "{\"force\":true}");
    fs::create_dir_all(data.join("audio").join(&id)).unwrap();
    fs::write(data.join(format!("audio/{id}/1.wav")), "SECRET sound").unwrap();
    // Another document from the same original keeps it.
    let mut copy = ok("GET", &doc, "");
    copy["blocks"] = json!([{ "style": "p", "runs": [{ "text": "other words" }] }]);
    let original = copy["original"].as_str().unwrap().to_string();
    let copy = ok("POST", "/api/docs", &copy.to_string());
    let copy = copy["id"].as_str().unwrap();

    // Only what is in the trash.
    let r = server.request("DELETE", &format!("/api/trash/{id}"), b"");
    assert_eq!(r.status, 400);
    ok("DELETE", &doc, "");
    let trash = ok("GET", "/api/trash", "");
    assert_eq!(trash[0]["id"], json!(id));
    assert_eq!(trash[0]["title"], "client");
    assert_eq!(trash[0]["words"], 2);
    assert!(trash[0]["deleted"].as_u64().unwrap() > 1_700_000_000_000);
    assert_eq!(ok("DELETE", &format!("/api/trash/{id}"), ""), json!({}));
    let original = data.join(format!("originals/{original}.txt"));
    assert_eq!(holding(&data, "SECRET"), std::slice::from_ref(&original));

    ok("DELETE", &format!("/api/docs/{copy}"), "");
    ok("DELETE", "/api/trash", "");
    assert_eq!(ok("GET", "/api/trash", ""), json!([]));
    assert_eq!(holding(&data, "SECRET"), Vec::<PathBuf>::new());
    assert!(!original.exists());
    assert!(fs::read_to_string(&file).unwrap().contains("SECRET"));
}

/// A converter may take minutes; writing goes on meanwhile.
#[cfg(target_os = "linux")]
#[test]
fn a_slow_converter_holds_up_no_other_document() {
    use std::{
        os::unix::fs::PermissionsExt,
        time::{Duration, Instant},
    };
    let tools = Temp::new();
    let soffice = tools.0.join("soffice");
    let started = tools.0.join("started");
    let script = format!(
        "#!/bin/sh\necho >> '{}'\n/bin/sleep 5\nexit 1\n",
        started.display()
    );
    fs::write(&soffice, script).unwrap();
    fs::set_permissions(&soffice, fs::Permissions::from_mode(0o700)).unwrap();
    let path = format!("{}:{}", tools.0.display(), std::env::var("PATH").unwrap());
    let server = Server::start_with(&[("PATH", &path)]);
    let data = server.data().join("data");
    fs::write(data.join("originals/5.odt"), "PK").unwrap();
    let old = r#"{"id":"7","title":"Old","rev":1,"blocks":[],"original":"5"}"#;
    fs::write(data.join("docs/7.json"), old).unwrap();
    let doc = json!({ "title": "t", "blocks": [] });
    let doc = server
        .request("POST", "/api/docs", doc.to_string().as_bytes())
        .json();
    let save = format!("/api/docs/{}", doc["id"].as_str().unwrap());
    std::thread::scope(|scope| {
        let slow = scope.spawn(|| server.get("/api/docs/7"));
        let since = Instant::now();
        while !started.exists() {
            assert!(
                since.elapsed() < Duration::from_secs(20),
                "no converter ran"
            );
            std::thread::sleep(Duration::from_millis(10));
        }
        let since = Instant::now();
        let saved = server.request("PUT", &save, doc.to_string().as_bytes());
        assert_eq!(saved.status, 200);
        assert!(since.elapsed() < Duration::from_secs(3));
        assert_eq!(slow.join().unwrap().status, 200);
    });
    // It could not be read again, and is not tried at every look at the document.
    let tried = fs::read_to_string(&started).unwrap();
    assert_eq!(server.get("/api/docs/7").status, 200);
    assert_eq!(server.get("/api/docs/7/state").status, 200);
    assert_eq!(fs::read_to_string(&started).unwrap(), tried);
}
