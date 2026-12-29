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
    /// Struck through.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub s: bool,
    /// "sub" or "sup".
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub v: Option<String>,
    /// Where it leads; see [`safe_link`].
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub link: Option<String>,
    /// Point size, when it differs from the paragraph style.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub size: Option<f32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub font: Option<String>,
}

impl Run {
    /// Whether the two differ in their text only.
    pub fn same_format(&self, other: &Run) -> bool {
        (self.b, self.i, self.u, self.s, self.size)
            == (other.b, other.i, other.u, other.s, other.size)
            && (&self.v, &self.link, &self.font) == (&other.v, &other.link, &other.font)
    }
}

/// The only links a document holds. Others could open programs or local files.
pub fn safe_link(url: &str) -> bool {
    let Some((scheme, rest)) = url.split_once(':') else {
        return false;
    };
    let known = match scheme.to_ascii_lowercase().as_str() {
        "http" | "https" => rest.starts_with("//"),
        "mailto" => true,
        _ => false,
    };
    known && url.len() <= 2048 && !url.chars().any(char::is_control)
}

/// The deepest list level and the most steps of indent.
pub const DEEPEST_LEVEL: u8 = 8;

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct List {
    /// "bullet" or "number".
    pub kind: String,
    /// 0 to [`DEEPEST_LEVEL`].
    #[serde(default)]
    pub level: u8,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct Block {
    /// One of [`STYLES`].
    pub style: String,
    /// "center", "right" or "justify"; left when absent.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub align: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub list: Option<List>,
    /// Steps of half an inch, 1 to 8; never together with `list`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub indent: Option<u8>,
    /// Line spacing; the document's normal one when absent.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub line: Option<f32>,
    /// The direction the file gives the paragraph, where its letters alone would
    /// not tell. Only for showing: saving goes by the file itself.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rtl: Option<bool>,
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

/// Which of the optional formatting fields this version knows. Raise it with
/// every new one: a stored document with a smaller number never heard of it, so
/// its file must not lose it (`formats::upgrade`).
pub const FIELDS: u8 = 1;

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
    /// [`FIELDS`] of the version that made or last upgraded the document.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub fields: u8,
    /// The kept, untouched copy of the file this document came from.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub original: Option<String>,
}

/// Counts numbered lists, block by block. Numbers are not stored: they start
/// again after a block of level 0 that is not in a numbered list.
#[derive(Default)]
pub struct Count([u32; DEEPEST_LEVEL as usize + 1]);

impl Count {
    /// The number of this block, if it is an item of a numbered list.
    pub fn next(&mut self, list: Option<&List>) -> Option<u32> {
        let (level, numbered) = list.map_or((0, false), |l| {
            (l.level.min(DEEPEST_LEVEL) as usize, l.kind == "number")
        });
        if numbered {
            self.0[level] += 1;
            self.0[level + 1..].fill(0);
            return Some(self.0[level]);
        }
        // Numbers below a shallower item start again, as on the screen
        // (ui/js/editor/lists.js).
        self.0[if level == 0 { 0 } else { level + 1 }..].fill(0);
        None
    }

    /// The number a numbered item at this level would get.
    pub fn coming(&self, level: u8) -> u32 {
        self.0[level.min(DEEPEST_LEVEL) as usize] + 1
    }
}

/// The number of each numbered list item.
pub fn list_numbers(blocks: &[Block]) -> Vec<Option<u32>> {
    let mut count = Count::default();
    blocks.iter().map(|b| count.next(b.list.as_ref())).collect()
}

fn is_zero(n: &u8) -> bool {
    *n == 0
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn older_documents_stay_as_they_were() {
        let old = r#"{"style":"p","runs":[{"text":"a","b":true}]}"#;
        let block: Block = serde_json::from_str(old).unwrap();
        assert_eq!(serde_json::to_string(&block).unwrap(), old);
    }

    #[test]
    fn new_formatting_is_stored_as_the_page_expects() {
        let new = r#"{"style":"p","list":{"kind":"number","level":1},"line":1.15,"runs":[{"text":"a","s":true,"v":"sup","link":"http://localhost/a"}]}"#;
        let block: Block = serde_json::from_str(new).unwrap();
        assert_eq!(serde_json::to_string(&block).unwrap(), new);
        let indented: Block = serde_json::from_str(r#"{"style":"p","indent":2}"#).unwrap();
        assert_eq!(indented.indent, Some(2));
    }

    /// What happens when an old version opens a newer document: it must load.
    #[test]
    fn fields_from_a_newer_version_are_passed_over() {
        let newer = r#"{"title":"t","later":1,"blocks":[{"style":"p","later":{},"runs":[{"text":"a","later":true}]}]}"#;
        let doc: Doc = serde_json::from_str(newer).unwrap();
        assert_eq!((doc.blocks[0].runs[0].text.as_str(), doc.fields), ("a", 0));
        assert!(!serde_json::to_string(&doc).unwrap().contains("fields"));
    }

    /// The page takes the same table (tests/ui/editor.py).
    #[test]
    fn lists_are_numbered_as_on_the_screen() {
        let table = include_str!("../tests/samples/fields.json");
        let table: serde_json::Value = serde_json::from_str(table).unwrap();
        let blocks: Vec<Block> = serde_json::from_value(table["numbered"].clone()).unwrap();
        let numbers: Vec<Option<u32>> = serde_json::from_value(table["numbers"].clone()).unwrap();
        assert_eq!(list_numbers(&blocks), numbers);
    }

    #[test]
    fn only_web_and_mail_addresses_are_links() {
        for url in ["http://localhost/c", "MailTo:a@b.c", "mailto:a@b.c"] {
            assert!(safe_link(url), "{url}");
        }
        for url in [
            "file:/etc/passwd",
            "javascript:alert(1)",
            "#x",
            "htt",
            "ışık:ışık",
        ] {
            assert!(!safe_link(url), "{url}");
        }
    }
}
