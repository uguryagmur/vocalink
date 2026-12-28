//! The languages of the app. Adding one: AGENTS.md, "Adding a language".

use serde::Serialize;

#[derive(Debug, Clone, Copy, PartialEq, Serialize)]
pub struct Language {
    /// Two letters (ISO 639-1); also what the speech models are told. All of
    /// them take these codes as they are (checked in their files).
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

/// Those for which a model is wrong in at most one word of ten (FLEURS), the
/// most used few first.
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
        code: "es",
        name: "Spanish",
        native: "Español",
        locale: "es-ES",
        espeak: "es",
        rtl: false,
    },
    Language {
        code: "fr",
        name: "French",
        native: "Français",
        locale: "fr-FR",
        espeak: "fr-fr",
        rtl: false,
    },
    Language {
        code: "de",
        name: "German",
        native: "Deutsch",
        locale: "de-DE",
        espeak: "de",
        rtl: false,
    },
    Language {
        code: "it",
        name: "Italian",
        native: "Italiano",
        locale: "it-IT",
        espeak: "it",
        rtl: false,
    },
    Language {
        code: "pt",
        name: "Portuguese",
        native: "Português",
        locale: "pt-BR",
        espeak: "pt-br",
        rtl: false,
    },
    Language {
        code: "nl",
        name: "Dutch",
        native: "Nederlands",
        locale: "nl-NL",
        espeak: "nl",
        rtl: false,
    },
    Language {
        code: "pl",
        name: "Polish",
        native: "Polski",
        locale: "pl-PL",
        espeak: "pl",
        rtl: false,
    },
    Language {
        code: "ru",
        name: "Russian",
        native: "Русский",
        locale: "ru-RU",
        espeak: "ru",
        rtl: false,
    },
    Language {
        code: "uk",
        name: "Ukrainian",
        native: "Українська",
        locale: "uk-UA",
        espeak: "uk",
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
    Language {
        code: "ar",
        name: "Arabic",
        native: "العربية",
        locale: "ar-SA",
        espeak: "ar",
        rtl: true,
    },
    Language {
        code: "hi",
        name: "Hindi",
        native: "हिन्दी",
        locale: "hi-IN",
        espeak: "hi",
        rtl: false,
    },
    Language {
        code: "ja",
        name: "Japanese",
        native: "日本語",
        locale: "ja-JP",
        espeak: "ja",
        rtl: false,
    },
    Language {
        code: "ko",
        name: "Korean",
        native: "한국어",
        locale: "ko-KR",
        espeak: "ko",
        rtl: false,
    },
    Language {
        code: "zh",
        name: "Chinese",
        native: "中文",
        locale: "zh-CN",
        espeak: "cmn",
        rtl: false,
    },
    Language {
        code: "vi",
        name: "Vietnamese",
        native: "Tiếng Việt",
        locale: "vi-VN",
        espeak: "vi",
        rtl: false,
    },
    Language {
        code: "el",
        name: "Greek",
        native: "Ελληνικά",
        locale: "el-GR",
        espeak: "el",
        rtl: false,
    },
    Language {
        code: "sv",
        name: "Swedish",
        native: "Svenska",
        locale: "sv-SE",
        espeak: "sv",
        rtl: false,
    },
    Language {
        code: "no",
        name: "Norwegian",
        native: "Norsk",
        locale: "nb-NO",
        espeak: "nb",
        rtl: false,
    },
    Language {
        code: "fi",
        name: "Finnish",
        native: "Suomi",
        locale: "fi-FI",
        espeak: "fi",
        rtl: false,
    },
    Language {
        code: "cs",
        name: "Czech",
        native: "Čeština",
        locale: "cs-CZ",
        espeak: "cs",
        rtl: false,
    },
    Language {
        code: "ro",
        name: "Romanian",
        native: "Română",
        locale: "ro-RO",
        espeak: "ro",
        rtl: false,
    },
    Language {
        code: "id",
        name: "Indonesian",
        native: "Bahasa Indonesia",
        locale: "id-ID",
        espeak: "id",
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn codes_are_unique_and_match_their_locale() {
        for language in LANGUAGES {
            assert_eq!(get(language.code), language);
            // Apple and macOS know Norwegian as Bokmål.
            let code = if language.code == "no" {
                "nb"
            } else {
                language.code
            };
            assert!(language.locale.starts_with(&format!("{code}-")), "{code}");
            assert_eq!(language.rtl, language.code == "ar");
        }
        assert_eq!(get("xx").code, "en");
    }
}
