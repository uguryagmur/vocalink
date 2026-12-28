//! The manuscript: a list of styled paragraphs, close to how Word sees a document.

use serde::{Deserialize, Serialize};

pub const STYLES: [&str; 5] = ["title", "h1", "h2", "h3", "p"];

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct Run {
    pub text: String,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub b: bool,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub i: bool,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub u: bool,
    /// Point size, when it differs from the paragraph style.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub size: Option<f32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub font: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct Block {
    /// One of [`STYLES`].
    pub style: String,
    /// "center", "right" or "justify"; left when absent.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub align: Option<String>,
    #[serde(default)]
    pub runs: Vec<Run>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct Settings {
    /// Font and point size of normal text.
    pub font: String,
    pub size: f32,
    /// Key into [`page_twips`].
    pub page: String,
    pub landscape: bool,
    /// Spoken language, a code from `languages.rs`.
    pub lang: String,
    /// Character and place names, comma separated, to help recognition.
    pub names: String,
}

impl Default for Settings {
    fn default() -> Self {
        Settings {
            font: "Times New Roman".into(),
            size: 12.0,
            page: "a4".into(),
            landscape: false,
            lang: "en".into(),
            names: String::new(),
        }
    }
}

/// How a document is edited.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Mode {
    /// Paragraphs with styles, like Word.
    #[default]
    Rich,
    /// One block per line of Markdown source, shown rendered.
    Markdown,
    /// One block per line, shown as it is.
    Text,
}

/// Where a document belongs, which decides what "unsaved" means for it.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "lowercase")]
pub enum Home {
    /// Kept by VocalInk itself: every change is saved at once. Documents from
    /// before there were files have no `home` and belong here.
    #[default]
    Library,
    /// New, and nobody has said yet where it should go.
    Draft,
    /// Edited here, written to this file when the user saves.
    File(FileHome),
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct FileHome {
    pub path: std::path::PathBuf,
    /// Id in `formats::FORMATS`.
    pub format: String,
    /// The document's revision that the file holds.
    pub saved_rev: u64,
    /// Checksum of the file as we last read or wrote it, to notice that
    /// another program changed it.
    pub sum: String,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct Doc {
    #[serde(default)]
    pub id: String,
    pub title: String,
    /// Grows by one on every save; a save based on an older revision is refused.
    #[serde(default)]
    pub rev: u64,
    #[serde(default)]
    pub settings: Settings,
    #[serde(default)]
    pub mode: Mode,
    #[serde(default)]
    pub home: Home,
    #[serde(default)]
    pub blocks: Vec<Block>,
    /// The kept, untouched copy of the file this document came from.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub original: Option<String>,
}

/// Portrait width and height in twips (1/1440 inch).
pub fn page_twips(page: &str) -> (u32, u32) {
    match page {
        "letter" => (12240, 15840),
        "a5" => (8391, 11906),
        "b5" => (9979, 14173),
        "6x9" => (8640, 12960),
        _ => (11906, 16838),
    }
}
