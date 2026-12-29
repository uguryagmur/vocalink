//! File formats. Each lives in a file of its own and is one entry in
//! [`FORMATS`]; nothing else in the program knows about any format. Adding one:
//! AGENTS.md, "Adding a file format".

mod convert;
pub mod docx;
mod layout;
mod looks;
mod markdown;
mod numbering;
mod package;
mod text;
mod upgrade;

use crate::doc::{Doc, Mode, FIELDS};
use anyhow::{bail, Result};

/// A file turned into a document, and what the user should know about it.
pub struct Opened {
    pub doc: Doc,
    pub notes: Vec<String>,
}

/// A document turned into a file, and what was lost on the way.
pub struct Saved {
    pub bytes: Vec<u8>,
    pub notes: Vec<String>,
}

pub struct Format {
    /// Short and stable: it is stored in documents.
    pub id: &'static str,
    pub name: &'static str,
    /// Without the dot, the usual one first.
    pub extensions: &'static [&'static str],
    /// How such a file is edited.
    pub mode: Mode,
    /// Whether "save as" offers it for a document with styles: not where it
    /// would only be the same bare text as a plain text file.
    pub rich: bool,
    /// Why this computer cannot handle it, if it cannot.
    pub available: fn() -> Result<(), &'static str>,
    /// The file's content and a title for the document.
    pub open: fn(&[u8], &str) -> Result<Opened>,
    /// The document, whatever its mode, and the file it came from if it was
    /// opened from this same format.
    pub save: fn(&Doc, Option<&[u8]>) -> Result<Saved>,
}

pub const FORMATS: &[Format] = &[
    docx::FORMAT,
    markdown::FORMAT,
    text::PLAIN,
    text::MANUSCRIPT,
    text::SUBTITLES,
    text::TABLE,
    text::DATA,
    convert::DOC,
    convert::ODT,
    convert::RTF,
    convert::HTML,
];

/// Brings a document stored by an older version up to date: the formatting that
/// version could not show is taken from the document's file.
pub fn upgrade(doc: &mut Doc, format: &Format, original: &[u8]) -> Result<()> {
    if doc.mode == Mode::Rich {
        let file = (format.open)(original, &doc.title)?.doc;
        anyhow::ensure!(
            upgrade::carry(&mut doc.blocks, &file.blocks),
            "comparing with the file took too long"
        );
    }
    doc.fields = FIELDS;
    Ok(())
}

pub fn by_id(id: &str) -> Option<&'static Format> {
    FORMATS.iter().find(|f| f.id == id)
}

/// By the ending of a file name.
pub fn by_name(name: &str) -> Option<&'static Format> {
    let ending = name.rsplit_once('.')?.1.to_lowercase();
    FORMATS
        .iter()
        .find(|f| f.extensions.contains(&ending.as_str()))
}

/// The format to open a file with. A name without an ending (README, notes) is
/// tried as text, which refuses what is not.
pub fn for_file(name: &str) -> Result<&'static Format> {
    let found = match name.contains('.') {
        true => by_name(name),
        false => Some(&text::PLAIN),
    };
    let Some(format) = found else {
        bail!("VocalInk cannot open this kind of file: {name}");
    };
    if let Err(reason) = (format.available)() {
        bail!("{reason}");
    }
    Ok(format)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::doc::{Block, List, Run};

    fn block(style: &str, runs: &[(&str, bool, bool)]) -> Block {
        let run = |&(text, b, i): &(&str, bool, bool)| Run {
            text: text.into(),
            b,
            i,
            ..Run::default()
        };
        Block {
            style: style.into(),
            runs: runs.iter().map(run).collect(),
            ..Block::default()
        }
    }

    fn sample(mode: Mode) -> Doc {
        let line = |text: &str| match text {
            "" => block("p", &[]),
            text => block("p", &[(text, false, false)]),
        };
        let blocks = match mode {
            Mode::Rich => vec![
                block("h1", &[("Chapter One", false, false)]),
                block("h2", &[("Morning", false, false)]),
                block(
                    "p",
                    &[
                        ("It was ", false, false),
                        ("very", true, false),
                        (" ", false, false),
                        ("cold", false, true),
                        (" in İstanbul, ağaç.", false, false),
                    ],
                ),
            ],
            Mode::Markdown => ["# Chapter", "", "**bold** and *italic*, ışık"]
                .map(line)
                .to_vec(),
            Mode::Text => ["first line", "", "\tsecond ş ğ — “quoted”"]
                .map(line)
                .to_vec(),
        };
        Doc {
            title: "t".into(),
            mode,
            blocks,
            ..Doc::default()
        }
    }

    /// A block's style and its characters with bold and italic.
    type Seen = (String, Vec<(char, bool, bool)>);

    /// Text, and for rich documents what the reader sees of headings, bold and
    /// italic. Fonts and sizes differ between programs.
    fn seen(doc: &Doc) -> Vec<Seen> {
        doc.blocks
            .iter()
            .filter(|b| doc.mode != Mode::Rich || b.runs.iter().any(|r| !r.text.is_empty()))
            .map(|b| {
                let heading = b.style != "p";
                let chars = b.runs.iter().flat_map(|r| {
                    // A heading is bold anyway; some programs spell that out.
                    r.text.chars().map(move |c| (c, r.b && !heading, r.i))
                });
                (b.style.clone(), chars.collect())
            })
            .collect()
    }

    #[test]
    fn every_available_format_keeps_what_it_was_given() {
        // Side by side: a converted format mostly waits for the other program.
        std::thread::scope(|threads| {
            for format in FORMATS {
                threads.spawn(|| keeps_what_it_was_given(format));
            }
        });
    }

    fn keeps_what_it_was_given(format: &Format) {
        if let Err(why) = (format.available)() {
            eprintln!("SKIPPED {}: {why}", format.id);
            return;
        }
        let id = format.id;
        let doc = sample(format.mode);
        let saved = (format.save)(&doc, None).unwrap_or_else(|e| panic!("{id}: {e:#}"));
        let back = (format.open)(&saved.bytes, "t").unwrap().doc;
        assert_eq!(back.mode, format.mode, "{id}");
        assert_eq!(seen(&back), seen(&doc), "{id}");
        // And again, building on the file just written.
        let again = (format.save)(&back, Some(&saved.bytes)).unwrap();
        let third = (format.open)(&again.bytes, "t").unwrap().doc;
        assert_eq!(seen(&third), seen(&doc), "{id} saved twice");

        let empty = Doc {
            mode: format.mode,
            ..Doc::default()
        };
        let saved = (format.save)(&empty, None).unwrap();
        let back = (format.open)(&saved.bytes, "t").unwrap().doc;
        let text: String = back
            .blocks
            .iter()
            .flat_map(|b| b.runs.iter().map(|r| r.text.as_str()))
            .collect();
        assert_eq!(text, "", "{id}: empty document");

        let garbage = [0u8, 159, 146, 150, 0, 1, 2, 3, 255, 0, 7];
        assert!((format.open)(&garbage, "t").is_err(), "{id}: garbage");
    }

    /// Every kind of the newer formatting.
    fn formatted() -> Doc {
        let run = |text: &str| Run {
            text: text.into(),
            ..Run::default()
        };
        let plain = |runs| Block {
            style: "p".into(),
            runs,
            ..Block::default()
        };
        let item = |kind: &str, level, text: &str| Block {
            list: Some(List {
                kind: kind.into(),
                level,
            }),
            ..plain(vec![run(text)])
        };
        let marked = vec![
            run("a "),
            Run {
                s: true,
                ..run("struck")
            },
            run(" H"),
            Run {
                v: Some("sub".into()),
                ..run("2")
            },
            run(" x"),
            Run {
                v: Some("sup".into()),
                ..run("3")
            },
            run(" "),
            Run {
                link: Some("http://localhost/a/c".into()),
                ..run("link")
            },
        ];
        Doc {
            title: "t".into(),
            fields: FIELDS,
            blocks: vec![
                plain(marked),
                item("bullet", 0, "one"),
                item("bullet", 1, "two"),
                item("number", 0, "three"),
                item("number", 1, "four"),
                item("number", 0, "five"),
                plain(vec![run("plain")]),
                item("number", 0, "again"),
                Block {
                    indent: Some(2),
                    ..plain(vec![run("indented")])
                },
                Block {
                    line: Some(2.0),
                    ..plain(vec![run("double")])
                },
            ],
            ..Doc::default()
        }
    }

    /// Lists, indents, double spacing and the marks of each character.
    fn layout(doc: &Doc) -> Vec<String> {
        doc.blocks
            .iter()
            .map(|b| {
                let chars: String = b
                    .runs
                    .iter()
                    .flat_map(|r| {
                        let marks = format!(
                            "{}{}{}",
                            if r.s { "s" } else { "" },
                            r.v.as_deref().unwrap_or(""),
                            r.link.as_deref().unwrap_or("")
                        );
                        r.text.chars().map(move |c| format!("{c}{marks} "))
                    })
                    .collect();
                let double = b.line.filter(|&l| l > 1.9);
                format!("{:?} {:?} {double:?} {chars}", b.list, b.indent)
            })
            .collect()
    }

    #[test]
    fn newer_formatting_survives_every_rich_format() {
        std::thread::scope(|threads| {
            for format in FORMATS.iter().filter(|f| f.mode == Mode::Rich) {
                threads.spawn(move || {
                    if let Err(why) = (format.available)() {
                        eprintln!("SKIPPED {}: {why}", format.id);
                        return;
                    }
                    // What textutil carries of this is not known.
                    if cfg!(target_os = "macos") && format.id != "docx" {
                        return;
                    }
                    let doc = formatted();
                    let saved = (format.save)(&doc, None).unwrap();
                    let back = (format.open)(&saved.bytes, "t").unwrap().doc;
                    assert_eq!(layout(&back), layout(&doc), "{}", format.id);
                    let again = (format.save)(&back, Some(&saved.bytes)).unwrap();
                    let third = (format.open)(&again.bytes, "t").unwrap().doc;
                    assert_eq!(layout(&third), layout(&doc), "{} saved twice", format.id);
                });
            }
        });
    }

    #[test]
    fn plain_text_keeps_list_marks_and_addresses() {
        let saved = (text::PLAIN.save)(&formatted(), None).unwrap();
        assert_eq!(
            String::from_utf8(saved.bytes).unwrap(),
            "a struck H2 x3 link (http://localhost/a/c)\n- one\n    - two\n1. three\n    1. four\n2. five\nplain\n1. again\nindented\ndouble\n"
        );
    }

    #[test]
    fn markdown_keeps_lists_links_and_marks() {
        let doc = formatted();
        let saved = (markdown::FORMAT.save)(&doc, None).unwrap();
        let text = String::from_utf8(saved.bytes.clone()).unwrap();
        assert!(
            text.starts_with("a ~~struck~~ H<sub>2</sub> x<sup>3</sup> [link](http://localhost/a/c)\n\n- one\n    - two\n1. three\n    1. four\n2. five\n\nplain\n\n1. again\n"),
            "{text}"
        );
        let opened = (markdown::FORMAT.open)(&saved.bytes, "t").unwrap().doc;
        let back = markdown::as_rich(&opened);
        let without_layout = |d: &Doc| {
            let mut d = d.clone();
            d.blocks
                .iter_mut()
                .for_each(|b| (b.indent, b.line) = (None, None));
            layout(&d)
        };
        assert_eq!(without_layout(&back), without_layout(&doc));
    }

    #[test]
    fn an_older_document_gets_what_its_file_has() {
        let doc = formatted();
        let word = (docx::FORMAT.save)(&doc, None).unwrap().bytes;
        // As an older version stored it, then one paragraph changed.
        let mut old = doc.clone();
        old.fields = 0;
        for block in &mut old.blocks {
            (block.list, block.indent, block.line) = (None, None, None);
            for run in &mut block.runs {
                (run.s, run.v, run.link) = (false, None, None);
            }
        }
        old.blocks[0].runs = vec![Run {
            text: "a struck H2 x3 new link".into(),
            b: true,
            ..Run::default()
        }];
        upgrade(&mut old, &docx::FORMAT, &word).unwrap();
        assert_eq!(old.fields, FIELDS);
        assert_eq!(layout(&old)[1..], layout(&doc)[1..]);
        let first = &old.blocks[0].runs;
        assert!(first.iter().all(|r| r.b));
        assert!(first.iter().any(|r| r.text == "struck" && r.s));
        assert!(first.iter().any(|r| r.text == "link" && r.link.is_some()));
    }

    #[test]
    fn formats_are_told_apart() {
        for (i, f) in FORMATS.iter().enumerate() {
            for other in &FORMATS[i + 1..] {
                assert_ne!(f.id, other.id);
                assert!(!f.extensions.iter().any(|e| other.extensions.contains(e)));
            }
        }
        assert_eq!(by_name("A Book.DOCX").unwrap().id, "docx");
        assert_eq!(for_file("README").unwrap().id, "text");
        assert!(for_file("photo.jpg").is_err());
    }
}
