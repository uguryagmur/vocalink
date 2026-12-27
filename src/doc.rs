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
    /// Which paragraph of the imported Word file this was.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub src: Option<u32>,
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
    /// Spoken language: "en" or "tr".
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
    pub blocks: Vec<Block>,
    /// The kept copy of the Word file this document came from.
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
