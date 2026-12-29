//! Files that are only text: one block per line, the exact characters. What a
//! block cannot hold (the encoding, the byte order mark, how each line ends) is
//! read again from the kept file when saving, so that a file nobody edited comes
//! back byte for byte.

use super::{docx::sound_diff, markdown, Format, Opened, Saved};
use crate::doc::{list_numbers, Block, Doc, Mode, Run, DEEPEST_LEVEL, FIELDS};
use anyhow::{bail, Result};
use similar::DiffTag;
use std::time::{Duration, Instant};

const fn plain(
    id: &'static str,
    name: &'static str,
    extensions: &'static [&'static str],
    rich: bool,
) -> Format {
    Format {
        id,
        name,
        extensions,
        mode: Mode::Text,
        rich,
        available: || Ok(()),
        open: |bytes, title| {
            Ok(Opened {
                doc: document(bytes, title, Mode::Text)?,
                notes: guessed(bytes),
            })
        },
        save: |doc, original| {
            let (lines, notes) = lines_of(doc);
            Ok(write(&lines, original, notes))
        },
    }
}

pub const PLAIN: Format = plain("text", "Plain text", &["txt", "text", "log"], true);
pub const MANUSCRIPT: Format = plain(
    "manuscript",
    "LaTeX, Org, AsciiDoc or Fountain",
    &["tex", "org", "rst", "adoc", "fountain"],
    false,
);
pub const SUBTITLES: Format = plain("subtitles", "Subtitles", &["srt", "vtt"], false);
pub const TABLE: Format = plain("table", "Table", &["csv", "tsv"], false);
pub const DATA: Format = plain(
    "data",
    "Data or settings",
    &["json", "yaml", "yml", "toml", "ini", "cfg", "xml"],
    false,
);

/// What to say when the encoding had to be guessed: Russian or Greek letters,
/// say, come out as nonsense, and the user should hear why.
pub(super) fn guessed(bytes: &[u8]) -> Vec<String> {
    let guess = matches!(decode(bytes), Ok((_, Encoding::Windows { .. })));
    let note = "This file is not UTF-8 text, so its letters were guessed. If some look wrong, do not save it: make it UTF-8 in the program it came from and open it again.";
    guess.then(|| note.to_string()).into_iter().collect()
}

/// What Windows-1252 has at 0x80–0x9F. The five bytes it leaves free stand for
/// themselves, so that every byte comes back.
const HIGH: [char; 32] = [
    '€', '\u{81}', '‚', 'ƒ', '„', '…', '†', '‡', 'ˆ', '‰', 'Š', '‹', 'Œ', '\u{8d}', 'Ž', '\u{8f}',
    '\u{90}', '‘', '’', '“', '”', '•', '–', '—', '˜', '™', 'š', '›', 'œ', '\u{9d}', 'ž', 'Ÿ',
];
/// Where Windows-1254 (Turkish) differs from it.
const TURKISH: [(u8, char); 8] = [
    (0x8e, '\u{8e}'),
    (0x9e, '\u{9e}'),
    (0xd0, 'Ğ'),
    (0xdd, 'İ'),
    (0xde, 'Ş'),
    (0xf0, 'ğ'),
    (0xfd, 'ı'),
    (0xfe, 'ş'),
];

#[derive(Clone, Copy, PartialEq)]
enum Encoding {
    Utf8 { bom: bool },
    Utf16 { big: bool },
    Windows { turkish: bool },
}

fn windows_char(byte: u8, turkish: bool) -> char {
    let special = TURKISH.iter().find(|(b, _)| turkish && *b == byte);
    match (special, byte) {
        (Some(&(_, c)), _) => c,
        (None, 0x80..=0x9f) => HIGH[usize::from(byte - 0x80)],
        (None, _) => char::from(byte),
    }
}

fn decode(bytes: &[u8]) -> Result<(String, Encoding)> {
    let refuse = "this does not look like a text file, so it was not opened";
    let (text, encoding) = if let [a @ (0xfe | 0xff), b @ (0xfe | 0xff), rest @ ..] = bytes {
        let big = (*a, *b) == (0xfe, 0xff);
        if a == b || rest.len() % 2 != 0 {
            bail!(refuse);
        }
        let units = rest.as_chunks::<2>().0.iter().map(|&pair| {
            if big {
                u16::from_be_bytes(pair)
            } else {
                u16::from_le_bytes(pair)
            }
        });
        let Ok(text) = char::decode_utf16(units).collect::<Result<String, _>>() else {
            bail!(refuse);
        };
        (text, Encoding::Utf16 { big })
    } else {
        let bom = bytes.starts_with(b"\xef\xbb\xbf");
        let rest = &bytes[if bom { 3 } else { 0 }..];
        match std::str::from_utf8(rest) {
            Ok(text) => (text.to_string(), Encoding::Utf8 { bom }),
            Err(_) => {
                // Bytes that are Turkish letters there and rare ones elsewhere.
                let turkish = bytes
                    .iter()
                    .any(|&b| b >= 0xd0 && TURKISH.iter().any(|t| t.0 == b));
                let text = bytes.iter().map(|&b| windows_char(b, turkish)).collect();
                (text, Encoding::Windows { turkish })
            }
        }
    };
    let strange = |c: &char| *c < ' ' && !"\t\n\r\u{b}\u{c}\u{1b}".contains(*c);
    let odd = text.chars().filter(strange).count();
    if text.contains('\0') || odd * 100 > text.len() {
        bail!(refuse);
    }
    Ok((text, encoding))
}

/// `None` when the encoding cannot hold a character.
fn encode(text: &str, encoding: Encoding) -> Option<Vec<u8>> {
    Some(match encoding {
        Encoding::Utf8 { bom } => {
            let mark: &[u8] = if bom { b"\xef\xbb\xbf" } else { b"" };
            [mark, text.as_bytes()].concat()
        }
        Encoding::Utf16 { big } => std::iter::once(0xfeff)
            .chain(text.encode_utf16())
            .flat_map(|u| {
                if big {
                    u.to_be_bytes()
                } else {
                    u.to_le_bytes()
                }
            })
            .collect(),
        Encoding::Windows { turkish } => text
            .chars()
            .map(|c| match c.is_ascii() {
                true => Some(c as u8),
                false => (0x80..=0xff).find(|&b| windows_char(b, turkish) == c),
            })
            .collect::<Option<_>>()?,
    })
}

/// Each line with the characters that end it; the last may have none.
fn split(mut text: &str) -> Vec<(&str, &str)> {
    let mut lines = Vec::new();
    while !text.is_empty() {
        let at = text.find(['\r', '\n']).unwrap_or(text.len());
        let (line, rest) = text.split_at(at);
        let end = if rest.starts_with("\r\n") {
            2
        } else {
            rest.len().min(1)
        };
        lines.push((line, &rest[..end]));
        text = &rest[end..];
    }
    lines
}

pub(super) fn line_block(line: &str) -> Block {
    let run = (!line.is_empty()).then(|| Run {
        text: line.into(),
        ..Run::default()
    });
    Block {
        style: "p".into(),
        runs: run.into_iter().collect(),
        ..Block::default()
    }
}

/// A file as a document of one block per line.
pub(super) fn document(bytes: &[u8], title: &str, mode: Mode) -> Result<Doc> {
    let (text, _) = decode(bytes)?;
    let mut blocks: Vec<Block> = split(&text).iter().map(|l| line_block(l.0)).collect();
    if blocks.is_empty() {
        blocks.push(line_block(""));
    }
    Ok(Doc {
        title: title.into(),
        mode,
        blocks,
        fields: FIELDS,
        ..Doc::default()
    })
}

pub(super) fn text_of(block: &Block) -> String {
    block.runs.iter().map(|r| r.text.as_str()).collect()
}

fn with_addresses(runs: &[Run]) -> String {
    let mut out = String::new();
    let mut words = 0;
    for (i, run) in runs.iter().enumerate() {
        out.push_str(&run.text);
        let Some(url) = &run.link else {
            words = out.len();
            continue;
        };
        if runs
            .get(i + 1)
            .is_none_or(|next| next.link.as_ref() != Some(url))
        {
            let shown = &out[words..];
            if shown != url && url.strip_prefix("mailto:") != Some(shown) {
                out.push_str(&format!(" ({url})"));
            }
            words = out.len();
        }
    }
    out
}

/// The lines of a text file made from a document of any mode.
fn lines_of(doc: &Doc) -> (Vec<String>, Vec<String>) {
    let numbers = list_numbers(&doc.blocks);
    let lines = doc
        .blocks
        .iter()
        .zip(numbers)
        .flat_map(|(b, number)| {
            // What would disappear without styles is written out: the marks of a
            // list and the addresses of links.
            let marker = b.list.as_ref().map_or(String::new(), |l| {
                let indent = "    ".repeat(l.level.min(DEEPEST_LEVEL).into());
                let mark = number.map_or("- ".into(), |n| format!("{n}. "));
                indent + &mark
            });
            let text = marker + &with_addresses(&b.runs);
            text.split('\n').map(String::from).collect::<Vec<_>>()
        })
        .collect();
    let mut notes = Vec::new();
    if doc.mode == Mode::Rich && markdown::has_formatting(doc) {
        notes.push("Plain text cannot keep headings, bold or other formatting.".into());
    }
    (lines, notes)
}

/// The file for these lines, in the way `original` was written.
pub(super) fn write(lines: &[String], original: Option<&[u8]>, mut notes: Vec<String>) -> Saved {
    let (text, mut encoding) = original
        .and_then(|bytes| decode(bytes).ok())
        .unwrap_or((String::new(), Encoding::Utf8 { bom: false }));
    let old = split(&text);
    let mut endings = vec![""; lines.len()];
    let before: Vec<&str> = old.iter().map(|l| l.0).collect();
    let after: Vec<&str> = lines.iter().map(String::as_str).collect();
    let deadline = Instant::now() + Duration::from_secs(2);
    // Without sound steps every line ends the usual way.
    for op in sound_diff(&before, &after, deadline).unwrap_or_default() {
        if op.tag() != DiffTag::Delete {
            for (i, j) in op.old_range().zip(op.new_range()) {
                endings[j] = old[i].1;
            }
        }
    }
    let count = |e: &str| old.iter().filter(|l| l.1 == e).count();
    let usual = ["\n", "\r\n", "\r"]
        .into_iter()
        .rev()
        .max_by_key(|e| count(e))
        .filter(|e| count(e) > 0)
        .unwrap_or("\n");
    // A new file ends its last line; an old one stays as it was.
    let ended = old.last().is_none_or(|l| !l.1.is_empty());
    let mut out = String::new();
    // One empty line in an empty file is still an empty file.
    let nothing = old.is_empty() && after == [""];
    for (i, line) in after.iter().enumerate().filter(|_| !nothing) {
        out.push_str(line);
        let ending = if endings[i].is_empty() {
            usual
        } else {
            endings[i]
        };
        if ended || i + 1 < after.len() {
            out.push_str(ending);
        }
    }
    let bytes = encode(&out, encoding).unwrap_or_else(|| {
        encoding = Encoding::Utf8 { bom: false };
        notes.push(
            "the file's old text encoding cannot hold some characters, so it is now UTF-8".into(),
        );
        out.into_bytes()
    });
    Saved { bytes, notes }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn again(bytes: &[u8]) -> Vec<u8> {
        let doc = document(bytes, "t", Mode::Text).unwrap();
        (PLAIN.save)(&doc, Some(bytes)).unwrap().bytes
    }

    fn utf16(text: &str, big: bool) -> Vec<u8> {
        encode(text, Encoding::Utf16 { big }).unwrap()
    }

    #[test]
    fn a_guessed_encoding_is_told() {
        let opened = |bytes| (PLAIN.open)(bytes, "t").unwrap().notes;
        assert!(opened(b"\xcf\xf0\xe8\xe2\xe5\xf2")[0].contains("guessed"));
        assert!(opened("Привет".as_bytes()).is_empty());
        let markdown = (markdown::FORMAT.open)(b"caf\xe9", "t").unwrap();
        assert_eq!(markdown.notes.len(), 1);
    }

    #[test]
    fn an_unedited_file_comes_back_byte_for_byte() {
        let cases: &[&[u8]] = &[
            b"",
            b"\n",
            b"\n\n",
            b"one",
            b"one\n",
            b"one\r\ntwo\r\n",
            b"one\r\ntwo\nthree\rfour",
            b"\xef\xbb\xbf",
            b"\xef\xbb\xbfbom\r\n",
            b"caf\xe9 \x80 \x81 \x8d\r\n",
            // Turkish in Windows-1254.
            b"I\xfe\xfdk \xddzmir\x92de ya\xf0mur\n",
            &utf16("ışık 😀\r\nno end", false),
            &utf16("ışık\n", true),
            b"form\x0cfeed and\ttab  \n",
        ];
        for bytes in cases {
            assert_eq!(again(bytes), *bytes, "{:?}", String::from_utf8_lossy(bytes));
        }
    }

    #[test]
    fn edits_keep_the_way_the_file_was_written() {
        let file = b"\xddlk\r\nikinci\r\nson";
        let mut doc = document(file, "t", Mode::Text).unwrap();
        assert_eq!(text_of(&doc.blocks[0]), "İlk");
        doc.blocks.insert(1, line_block("yeni ğ"));
        doc.blocks.push(line_block("en son"));
        let saved = (PLAIN.save)(&doc, Some(file)).unwrap();
        assert_eq!(
            saved.bytes,
            b"\xddlk\r\nyeni \xf0\r\nikinci\r\nson\r\nen son"
        );
        assert!(saved.notes.is_empty());

        doc.blocks.push(line_block("漢"));
        let saved = (PLAIN.save)(&doc, Some(file)).unwrap();
        assert!(saved.notes[0].contains("UTF-8"), "{:?}", saved.notes);
        assert!(String::from_utf8(saved.bytes).unwrap().ends_with("\r\n漢"));
    }

    #[test]
    fn binary_files_are_refused() {
        for bytes in [&b"PK\x03\x04\0\0"[..], b"\x01\x02\x03abc", b"\xff\xfe\x00"] {
            let error = document(bytes, "t", Mode::Text).unwrap_err();
            assert!(error.to_string().contains("text file"), "{error}");
        }
    }
}
