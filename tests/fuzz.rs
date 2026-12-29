//! Random edits in the sample Word files: what is saved reads back word for
//! word. And damaged files, which must be refused or opened, never crash. The
//! seeds are fixed, so a failure comes back on the next run.

use std::{
    io::{Cursor, Read as _, Write as _},
    time::{Duration, Instant},
};
use vocalink::{
    doc::{Doc, Run},
    formats::{by_id, Format},
};
use zip::{write::SimpleFileOptions, ZipArchive, ZipWriter};

/// Xorshift: the same numbers on every computer.
struct Random(u64);

impl Random {
    fn below(&mut self, n: usize) -> usize {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        (self.0 % n.max(1) as u64) as usize
    }
}

fn word() -> &'static Format {
    by_id("docx").unwrap()
}

fn package(body: &str) -> Vec<u8> {
    let xml = format!(
        r#"<w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"><w:body>{body}</w:body></w:document>"#
    );
    let mut zip = ZipWriter::new(Cursor::new(Vec::new()));
    zip.start_file("word/document.xml", SimpleFileOptions::default())
        .unwrap();
    zip.write_all(xml.as_bytes()).unwrap();
    zip.finish().unwrap().into_inner()
}

/// The samples, and one with another author's tracked insertions.
fn files() -> Vec<(&'static str, Vec<u8>)> {
    let mut out: Vec<_> = ["arabic.docx", "footnotes.docx", "lists.docx"]
        .into_iter()
        .map(|name| {
            let path = format!("{}/tests/samples/{name}", env!("CARGO_MANIFEST_DIR"));
            (name, std::fs::read(path).unwrap())
        })
        .collect();
    let t = |text: &str| format!(r#"<w:r><w:t xml:space="preserve">{text}</w:t></w:r>"#);
    let ins = |id, text| format!(r#"<w:ins w:id="{id}" w:author="Ann">{}</w:ins>"#, t(text));
    let mark = r#"<w:pPr><w:rPr><w:ins w:id="9" w:author="Ann"/></w:rPr></w:pPr>"#;
    let body = format!(
        "<w:p>{mark}{}{}{}</w:p><w:tbl><w:tr><w:tc><w:p>{}</w:p></w:tc></w:tr></w:tbl><w:p><w:sdt><w:sdtContent>{}</w:sdtContent></w:sdt>{}</w:p>",
        t("The parties agree "),
        ins(1, "to pay the whole sum "),
        t("at once."),
        ins(2, "A cell of theirs."),
        ins(3, "Words of the form. "),
        t("After the box."),
    );
    out.push(("tracked", package(&body)));
    out
}

type Text = Vec<Vec<(char, Run)>>;

fn letters(doc: &Doc) -> Text {
    doc.blocks
        .iter()
        .map(|b| {
            let one = |r: &Run| {
                let format = Run {
                    text: String::new(),
                    ..r.clone()
                };
                r.text.chars().map(move |c| (c, format.clone())).collect()
            };
            b.runs.iter().flat_map(|r| -> Vec<_> { one(r) }).collect()
        })
        .collect()
}

fn set_letters(doc: &mut Doc, b: usize, letters: &[(char, Run)]) {
    let mut runs: Vec<Run> = Vec::new();
    for (c, format) in letters {
        match runs.last_mut() {
            Some(last) if last.same_format(format) => last.text.push(*c),
            _ => runs.push(Run {
                text: c.to_string(),
                ..format.clone()
            }),
        }
    }
    doc.blocks[b].runs = runs;
}

/// One thing a writer does. What is typed is made of q, z and x only.
fn edit(doc: &mut Doc, random: &mut Random) {
    let b = random.below(doc.blocks.len());
    let mut text = letters(doc).swap_remove(b);
    let at = random.below(text.len() + 1);
    let end = (at + 1 + random.below(12)).min(text.len());
    match random.below(8) {
        0 | 1 => {
            let format = text.get(at.saturating_sub(1)).map(|l| l.1.clone());
            let typed = ["qz ", " zq", "x", "qqx zz"][random.below(4)];
            let format = format.unwrap_or_default();
            text.splice(at..at, typed.chars().map(|c| (c, format.clone())));
        }
        2 => {
            text.drain(at.min(end)..end);
        }
        3 => text[at.min(end)..end]
            .iter_mut()
            .for_each(|l| l.1.b = !l.1.b),
        4 => {
            // Enter.
            let mut new = doc.blocks[b].clone();
            new.runs.clear();
            doc.blocks.insert(b + 1, new);
            set_letters(doc, b + 1, &text.split_off(at));
        }
        5 if b + 1 < doc.blocks.len() => {
            text.extend(letters(doc).swap_remove(b + 1));
            doc.blocks.remove(b + 1);
        }
        6 => {
            if let Some(l) = text.iter_mut().skip(at).find(|l| l.0 == ' ') {
                l.0 = '\u{a0}';
            }
        }
        _ => {
            // A new font for everything.
            for run in doc.blocks.iter_mut().flat_map(|b| &mut b.runs) {
                run.font = Some("Arial".into());
            }
            return;
        }
    }
    set_letters(doc, b, &text);
}

/// Each paragraph with words: its characters, and which are bold.
fn seen(doc: &Doc) -> Vec<Vec<(char, bool)>> {
    letters(doc)
        .into_iter()
        .filter(|p| !p.is_empty())
        .map(|p| p.into_iter().map(|(c, f)| (c, f.b)).collect())
        .collect()
}

fn document_xml(file: &[u8]) -> String {
    let mut zip = ZipArchive::new(Cursor::new(file)).unwrap();
    let mut xml = String::new();
    zip.by_name("word/document.xml")
        .unwrap()
        .read_to_string(&mut xml)
        .unwrap();
    xml
}

#[test]
fn random_edits_of_word_files_read_back_word_for_word() {
    let mut random = Random(0x5eed);
    for (name, original) in files() {
        let opened = (word().open)(&original, "t").unwrap().doc;
        let notes = document_xml(&original)
            .matches("footnoteReference ")
            .count();
        for round in 0..ROUNDS {
            let mut doc = opened.clone();
            let mut file = original.clone();
            // Saved twice: the second time over what the first one wrote.
            for save in 0..2 {
                for _ in 0..1 + random.below(5) {
                    edit(&mut doc, &mut random);
                }
                let at = format!("{name}, round {round}, save {save}");
                file = (word().save)(&doc, Some(&file))
                    .unwrap_or_else(|e| panic!("{at}: {e:#}"))
                    .bytes;
                let back = (word().open)(&file, "t").unwrap().doc;
                assert_eq!(seen(&back), seen(&doc), "{at}");
                let xml = document_xml(&file);
                assert_eq!(xml.matches("footnoteReference ").count(), notes, "{at}");
                // Nothing typed is signed by somebody else.
                let parsed = roxmltree::Document::parse(&xml).unwrap();
                let insertions = parsed
                    .descendants()
                    .filter(|n| n.tag_name().name() == "ins");
                for node in insertions.flat_map(|n| n.descendants()) {
                    let typed = node.text().filter(|_| node.tag_name().name() == "t");
                    assert!(
                        !typed.is_some_and(|t| t.contains(['q', 'z', 'x'])),
                        "{at}: {typed:?}"
                    );
                }
                doc = back;
            }
        }
    }
}

const ROUNDS: usize = 3000;

/// Cuts, doubles and overwrites a few stretches.
fn damage(bytes: &mut Vec<u8>, random: &mut Random) {
    const BITS: [&str; 12] = [
        "<",
        ">",
        "/",
        "\"",
        "&",
        "</w:p>",
        "<w:r>",
        "<w:ins>",
        "<!DOCTYPE a>",
        "\0",
        "é",
        "999999999999999999999",
    ];
    for _ in 0..1 + random.below(4) {
        let at = random.below(bytes.len());
        let end = (at + random.below(40)).min(bytes.len());
        match random.below(4) {
            0 => {
                bytes.drain(at..end);
            }
            1 => {
                let copy = bytes[at..end].to_vec();
                bytes.splice(at..at, copy);
            }
            2 => {
                bytes.splice(at..end, BITS[random.below(BITS.len())].bytes());
            }
            _ => bytes.truncate(at.max(bytes.len() / 2)),
        }
    }
}

#[test]
fn damaged_word_files_are_refused_or_opened_and_never_crash() {
    let mut random = Random(0xbad);
    let started = Instant::now();
    for (name, original) in files() {
        let good = (word().open)(&original, "t").unwrap().doc;
        for round in 0..ROUNDS {
            let mut file = original.clone();
            if round % 2 == 0 {
                damage(&mut file, &mut random);
            } else {
                // A sound zip with damaged XML in one part.
                let mut from = ZipArchive::new(Cursor::new(&original)).unwrap();
                let mut to = ZipWriter::new(Cursor::new(Vec::new()));
                let hit = random.below(from.len());
                for i in 0..from.len() {
                    let mut part = from.by_index(i).unwrap();
                    let part_name = part.name().unwrap().into_owned();
                    let mut data = Vec::new();
                    part.read_to_end(&mut data).unwrap();
                    if i == hit || (round % 4 == 1 && part_name == "word/document.xml") {
                        damage(&mut data, &mut random);
                    }
                    to.start_file(part_name, SimpleFileOptions::default())
                        .unwrap();
                    to.write_all(&data).unwrap();
                }
                file = to.finish().unwrap().into_inner();
            }
            let at = Instant::now();
            // Either way is fine; a panic or a hang is not.
            if let Ok(opened) = (word().open)(&file, "t") {
                let _ = (word().save)(&opened.doc, Some(&file));
            }
            let _ = (word().save)(&good, Some(&file));
            assert!(
                at.elapsed() < Duration::from_secs(20),
                "{name}, round {round}"
            );
        }
    }
    assert!(started.elapsed() < Duration::from_secs(300));
}
