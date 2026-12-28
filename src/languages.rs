//! The languages of the app. Adding one: AGENTS.md, "Adding a language".

use serde::Serialize;

#[derive(Debug, Clone, Copy, PartialEq, Serialize)]
pub struct Language {
    /// Two letters (ISO 639-1); also what the speech models are told.
    pub code: &'static str,
    pub name: &'static str,
    /// Its name in the language itself.
    pub native: &'static str,
    /// For Apple's dictation, e.g. "en-US".
    pub locale: &'static str,
    /// The voice of espeak-ng.
    pub espeak: &'static str,
    /// Written from right to left.
    pub rtl: bool,
}

pub const LANGUAGES: &[Language] = &[
    Language {
        code: "en",
        name: "English",
        native: "English",
        locale: "en-US",
        espeak: "en",
        rtl: false,
    },
    Language {
        code: "tr",
        name: "Turkish",
        native: "Türkçe",
        locale: "tr-TR",
        espeak: "tr",
        rtl: false,
    },
];

/// The language with this code, or English.
pub fn get(code: &str) -> &'static Language {
    LANGUAGES
        .iter()
        .find(|l| l.code == code)
        .unwrap_or(&LANGUAGES[0])
}
