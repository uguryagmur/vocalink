//! Reading and writing Word (.docx) files.
//!
//! The editor understands paragraphs, headings and basic character formatting.
//! A real manuscript has much more (indents, footnotes, tables, page numbers…),
//! so when a document came from Word, saving builds on that file: everything in
//! it is carried over, untouched paragraphs byte for byte, and only the text
//! she changed is rewritten. The imported file itself is never modified.

use super::{
    layout::{attr, lay_out, list_of, set_list, style_of, Layout, Layouts},
    looks::SCALES,
    markdown::as_rich,
    numbering::{Item, Lists, Numbering, State},
    package::{insert_last, Rels},
    upgrade::carry,
    Format, Opened, Saved,
};
use crate::doc::{page_twips, safe_link, Block, Doc, Mode, Run, Settings, FIELDS};
use anyhow::{Context, Result};
use roxmltree::Node;
use similar::{
    algorithms::{diff_deadline, Capture, Replace},
    capture_diff_slices_deadline, Algorithm, DiffOp, DiffTag,
};
use std::hash::{DefaultHasher, Hash, Hasher};
use std::{
    borrow::Cow,
    collections::{BTreeSet, HashMap, HashSet},
    fmt::Write as _,
    io::{Cursor, Read, Write},
    ops::Range,
    rc::Rc,
    time::{Duration, Instant},
};
use zip::{write::SimpleFileOptions, ZipArchive, ZipWriter};

mod cells;
mod comparing;
mod parts;
mod props;
#[cfg(test)]
mod random;
mod reading;
#[cfg(test)]
mod simulate;
#[cfg(test)]
mod tables;
#[cfg(test)]
mod tests;
mod writing;

use cells::*;
use comparing::*;
use parts::*;
use props::*;
use reading::*;
use writing::*;

pub(super) use comparing::{diff, sound_diff, LONGEST_COMPARISON};
pub(super) use props::Props;
pub use reading::read;
pub(super) use reading::{child, val};

pub const FORMAT: Format = Format {
    id: "docx",
    name: "Word",
    extensions: &["docx"],
    mode: Mode::Rich,
    rich: true,
    available: || Ok(()),
    open: |bytes, title| {
        let (doc, notes) = read(bytes, title)?;
        Ok(Opened { doc, notes })
    },
    save: |doc, original| {
        let (bytes, notes) = write(&as_rich(doc), original)?;
        Ok(Saved { bytes, notes })
    },
};

pub(super) const W: &str = "http://schemas.openxmlformats.org/wordprocessingml/2006/main";

const R: &str = "http://schemas.openxmlformats.org/officeDocument/2006/relationships";

// Far more than any real manuscript has: a few kilobytes of a crafted file
// could otherwise overflow the stack or use up the memory.
/// Elements inside each other. The XML library and the reader below call
/// themselves once for each level.
const DEEPEST: usize = 256;

/// Links, content controls and the like around one another.
const MOST_WRAPS: usize = 16;

/// Characters and kept elements together. Saving takes some 270 bytes for each:
/// 1.3 GB for this many. 300,000 words are 2 million; only a crafted file comes
/// near the limit, and a lower one would refuse very long books.
const MOST_ATOMS: usize = 5_000_000;

const MOST_KEPT: usize = 50_000;

const MOST_PARAGRAPHS: usize = 200_000;

/// Bytes of one run's formatting; it is repeated when the file is written.
const LONGEST_PROPS: usize = 8 << 10;

/// Word allows 31 characters.
const LONGEST_FONT: usize = 64;

/// Addresses of all linked stretches together; each stretch holds a copy.
const MOST_LINKED: usize = 16 << 20;

fn too_deep(xml: &str) -> bool {
    let bytes = xml.as_bytes();
    let after = |from: usize, end: &str| {
        let found = xml[from..].find(end);
        found.map_or(xml.len(), |n| from + n + end.len())
    };
    let (mut i, mut depth) = (0, 0usize);
    while let Some(at) = xml[i..].find('<').map(|n| i + n) {
        let rest = &xml[at..];
        i = if rest.starts_with("<!--") {
            after(at + 4, "-->")
        } else if rest.starts_with("<![CDATA[") {
            after(at + 9, "]]>")
        } else if rest.starts_with("<?") {
            after(at + 2, "?>")
        } else if rest.starts_with("</") {
            depth = depth.saturating_sub(1);
            at + 2
        } else if rest.starts_with("<!") {
            at + 2
        } else {
            // A start tag; `>` may also stand inside an attribute's quotes.
            let (mut end, mut quote) = (at + 1, None);
            while end < bytes.len() {
                match (quote, bytes[end]) {
                    (None, b'>') => break,
                    (None, q @ (b'"' | b'\'')) => quote = Some(q),
                    (Some(q), c) if q == c => quote = None,
                    _ => {}
                }
                end += 1;
            }
            if bytes[end - 1] != b'/' {
                depth += 1;
                if depth > DEEPEST {
                    return true;
                }
            }
            end
        };
    }
    false
}

/// Every XML part of a file is read through here.
pub(super) fn parse_xml(xml: &str) -> Result<roxmltree::Document<'_>> {
    anyhow::ensure!(
        !too_deep(xml),
        "this Word file is nested too deeply; it may be damaged"
    );
    Ok(roxmltree::Document::parse(xml)?)
}

pub(super) fn esc(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for c in s.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            // Other control characters are not allowed in XML at all.
            c if c < ' ' && c != '\t' && c != '\n' => {}
            '\u{fffe}' | '\u{ffff}' => {}
            c => out.push(c),
        }
    }
    out
}

/// The Word file for `doc`, and anything she should know about it. With an
/// `original` it is built on that or not at all: a plain copy in its place
/// would silently lose what the editor does not show.
pub fn write(doc: &Doc, original: Option<&[u8]>) -> Result<(Vec<u8>, Vec<String>)> {
    match original {
        Some(original) => {
            write_over(doc, original).context("the original Word file cannot be built on")
        }
        None => Ok((write_new(doc)?, Vec::new())),
    }
}
