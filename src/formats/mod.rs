//! File formats. Each lives in a file of its own and is one entry in
//! [`FORMATS`]; nothing else in the program knows about any format. Adding one:
//! AGENTS.md, "Adding a file format".

mod convert;
pub mod docx;
mod looks;
mod markdown;
mod text;

use crate::doc::{Doc, Mode};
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
    use crate::doc::{Block, Run};

    fn block(style: &str, runs: &[(&str, bool, bool)]) -> Block {
        let run = |&(text, b, i): &(&str, bool, bool)| Run {
            text: text.into(),
            b,
            i,
            ..Run::default()
        };
        Block {
            style: style.into(),
            align: None,
            runs: runs.iter().map(run).collect(),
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
