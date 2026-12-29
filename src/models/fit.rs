//! Which models suit a computer and a language.

use super::{ModelSpec, Purpose, CATALOG};
use crate::hardware::Hardware;
use serde::Serialize;

/// Speech models whose error rates differ by less than this count as equal:
/// that is within the noise of the measurement.
const SAME: f32 = 0.3;
/// Below this size of computer the recommended speech model is a light one.
const ROOMY_GB: u64 = 16;
/// What counts as a light speech model.
const LIGHT: u64 = 1_500_000_000;

/// Whether a model and the recommended one of the other purpose fit together.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Fit {
    Good,
    /// Only without the recommended partner.
    Tight,
    TooBig,
}

pub fn fit(model: &ModelSpec, hardware: &Hardware, partner: Option<&ModelSpec>) -> Fit {
    if model.memory > hardware.budget || (model.needs_gpu && hardware.gpu.is_empty()) {
        Fit::TooBig
    } else if model.memory + partner.map_or(0, |p| p.memory) > hardware.budget {
        Fit::Tight
    } else {
        Fit::Good
    }
}

/// The models worth showing: still offered, knowing the language and fitting in
/// memory. Best first.
pub fn suitable(purpose: Purpose, lang: &str, hardware: &Hardware) -> Vec<&'static ModelSpec> {
    let found = CATALOG.iter().filter(|m| {
        m.purpose == purpose && !m.retired && m.knows(lang) && fit(m, hardware, None) != Fit::TooBig
    });
    match purpose {
        // The catalog lists them by what they can do.
        Purpose::Assistant => found.collect(),
        Purpose::Speech => ranked(found.collect(), lang),
    }
}

/// By error rate; among about equal ones the smaller first.
fn ranked(mut models: Vec<&'static ModelSpec>, lang: &str) -> Vec<&'static ModelSpec> {
    let rate = |m: &ModelSpec| m.error_rate(lang).unwrap_or(f32::MAX);
    let mut ranked = Vec::with_capacity(models.len());
    while !models.is_empty() {
        let best = models.iter().map(|m| rate(m)).fold(f32::MAX, f32::min);
        let next = (0..models.len())
            // The margin keeps 4.33 - 4.03 from counting as under 0.3.
            .filter(|&i| rate(models[i]) - best < SAME - 0.001)
            .min_by_key(|&i| models[i].memory)
            .unwrap_or(0);
        ranked.push(models.remove(next));
    }
    ranked
}

/// The pair to suggest: both fit in memory together. Speech comes first, then
/// the best assistant that the computer's size allows beside it.
pub fn recommended(
    lang: &str,
    hardware: &Hardware,
) -> (Option<&'static ModelSpec>, Option<&'static ModelSpec>) {
    let size = hardware.size_gb();
    let speech = suitable(Purpose::Speech, lang, hardware);
    let light = speech.iter().find(|m| m.memory <= LIGHT);
    let speech = match light {
        Some(light) if size < ROOMY_GB => Some(*light),
        _ => speech.first().copied(),
    };
    let assistant = suitable(Purpose::Assistant, lang, hardware)
        .into_iter()
        .find(|m| m.from_gb <= size && fit(m, hardware, speech) == Fit::Good);
    (speech, assistant)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{hardware::GB, languages::LANGUAGES};

    fn mac(gb: u64) -> Hardware {
        Hardware::new(gb * GB, "Apple".into(), 8, Some(4), "Apple".into())
    }

    /// Linux keeps a little of the memory back.
    fn linux(gb: u64) -> Hardware {
        let memory = gb * GB / 100 * 96;
        Hardware::new(memory, "x86".into(), 8, None, String::new())
    }

    fn pair(lang: &str, hardware: &Hardware) -> (&'static str, &'static str) {
        let (speech, assistant) = recommended(lang, hardware);
        (
            speech.map_or("-", |m| m.id),
            assistant.map_or("-", |m| m.id),
        )
    }

    const COHERE: &str = "cohere-transcribe-2.0";
    const NANO: &str = "cohere-transcribe-2.0-nano";
    const GIGA: &str = "gigaam-multilingual-v2";
    const TURBO: &str = "whisper-large-v3-turbo";
    const WHISPER: &str = "whisper-large-v3";
    const QWEN_ASR: &str = "qwen3-asr-1.7b";

    #[test]
    fn the_recommendation_for_each_computer() {
        let table = [
            (8, [NANO, TURBO, GIGA, QWEN_ASR], "gemma-4-e2b"),
            (16, [COHERE, WHISPER, GIGA, QWEN_ASR], "gemma-4-e4b"),
            (24, [COHERE, WHISPER, GIGA, QWEN_ASR], "gemma-4-e4b"),
            (32, [COHERE, WHISPER, GIGA, QWEN_ASR], "gemma-4-e4b"),
            (48, [COHERE, WHISPER, GIGA, QWEN_ASR], "qwen4-35b-a3b"),
            (64, [COHERE, WHISPER, GIGA, QWEN_ASR], "qwen4-35b-a3b"),
            (128, [COHERE, WHISPER, GIGA, QWEN_ASR], "qwen4-35b-a3b"),
        ];
        for (gb, speech, assistant) in table {
            for (lang, speech) in ["en", "tr", "ru", "hi"].into_iter().zip(speech) {
                let found = pair(lang, &mac(gb));
                println!("Mac {gb} GB {lang}: {} + {}", found.0, found.1);
                assert_eq!(found, (speech, assistant), "{gb} GB, {lang}");
            }
        }
    }

    #[test]
    fn without_a_graphics_chip_only_what_is_quick() {
        let table = [
            (8, [NANO, TURBO, GIGA, QWEN_ASR], "gemma-4-e2b"),
            (16, [COHERE, WHISPER, GIGA, QWEN_ASR], "gemma-4-e4b"),
            (24, [COHERE, WHISPER, GIGA, QWEN_ASR], "gemma-4-e4b"),
            (32, [COHERE, WHISPER, GIGA, QWEN_ASR], "gemma-4-e4b"),
            (48, [COHERE, WHISPER, GIGA, QWEN_ASR], "qwen4-35b-a3b"),
            (64, [COHERE, WHISPER, GIGA, QWEN_ASR], "qwen4-35b-a3b"),
            (128, [COHERE, WHISPER, GIGA, QWEN_ASR], "qwen4-35b-a3b"),
        ];
        for (gb, speech, assistant) in table {
            for (lang, speech) in ["en", "tr", "ru", "hi"].into_iter().zip(speech) {
                let found = pair(lang, &linux(gb));
                println!("Linux {gb} GB {lang}: {} + {}", found.0, found.1);
                // Hindi's only speech model leaves no room beside it on 8 GB.
                let assistant = if (gb, lang) == (8, "hi") {
                    "-"
                } else {
                    assistant
                };
                assert_eq!(found, (speech, assistant), "{gb} GB, {lang}");
            }
        }
        let offered = |gb| suitable(Purpose::Assistant, "en", &linux(gb));
        let big = |gb| offered(gb).into_iter().filter(|m| m.from_gb > 24);
        // Qwen4 was measured on a processor: about 2 seconds.
        assert!(big(128).map(|m| m.id).eq(["qwen4-35b-a3b"]));
        // On 32 GB there is room for it, but not for the best speech model too.
        let (four, cohere) = (big(32).next().unwrap(), super::super::spec(COHERE).ok());
        assert_eq!(fit(four, &linux(32), cohere), Fit::Tight);
        assert_eq!(big(24).count(), 0);
    }

    #[test]
    fn about_equal_speech_models_go_smallest_first() {
        let ids = |lang| -> Vec<_> {
            suitable(Purpose::Speech, lang, &mac(64))
                .iter()
                .map(|m| (m.id, m.error_rate(lang).unwrap()))
                .collect()
        };
        for language in LANGUAGES {
            let list = ids(language.code);
            println!("{}: {list:?}", language.code);
            // Never behind a model that is clearly less accurate.
            for (i, (id, rate)) in list.iter().enumerate() {
                assert!(list[..i].iter().all(|(_, r)| r - rate < SAME), "{id}");
            }
        }
        // Italian: the nano is 0.26 behind the best and far smaller.
        assert_eq!(ids("it")[0].0, NANO);
    }

    #[test]
    fn every_language_has_a_good_speech_model_and_no_bad_one() {
        for language in LANGUAGES {
            assert!(
                !suitable(Purpose::Speech, language.code, &linux(8)).is_empty(),
                "{}",
                language.code
            );
        }
        for model in CATALOG.iter().filter(|m| !m.retired) {
            if let super::super::Languages::Measured(rates) = model.languages {
                for (lang, rate) in rates {
                    assert!(*rate <= 10.0, "{} {lang}", model.id);
                    assert!(LANGUAGES.iter().any(|l| l.code == *lang), "{lang}");
                }
            }
        }
    }

    #[test]
    fn fit_is_about_the_partner() {
        let spec = |id| super::super::spec(id).unwrap();
        let (cohere, nine) = (spec(COHERE), spec("qwen3.5-9b"));
        assert_eq!(fit(nine, &mac(24), Some(cohere)), Fit::Good);
        assert_eq!(fit(nine, &mac(16), Some(cohere)), Fit::Tight);
        assert_eq!(fit(nine, &mac(8), Some(cohere)), Fit::TooBig);
        let big = spec("gemma-4-26b-a4b");
        assert_eq!(fit(big, &linux(128), None), Fit::TooBig);
    }
}
