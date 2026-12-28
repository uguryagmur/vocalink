//! File formats. Each lives in a file of its own and is one entry in
//! [`FORMATS`]; nothing else in the program knows about any format. Adding one:
//! AGENTS.md, "Adding a file format".

pub mod docx;

use crate::doc::{Doc, Mode};
use anyhow::Result;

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

pub const FORMATS: &[Format] = &[docx::FORMAT];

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
