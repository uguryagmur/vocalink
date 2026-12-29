//! Which models suit a computer and a language.

use super::{ModelSpec, Purpose, CATALOG};
use crate::hardware::{Hardware, GB};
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
    /// Only without the recommended partner, or with little room left for the
    /// system's file cache.
    Tight,
    TooBig,
}

pub fn fit(model: &ModelSpec, hardware: &Hardware, partner: Option<&ModelSpec>) -> Fit {
    let (own, all) = (model.own, model.memory());
    let alone = share(hardware, own, all);
    if alone == Fit::TooBig || (model.needs_gpu && hardware.gpu.is_empty()) {
        return Fit::TooBig;
    }
    match partner {
        None => alone,
        Some(p) => match share(hardware, own + p.own, all + p.memory()) {
            Fit::Good => Fit::Good,
            _ => Fit::Tight,
        },
    }
}

/// How models that hold `own` bytes and need `all` with their file pages fit. A
/// graphics chip needs all of it in its share. The processor can do with less:
/// what is held in half of the memory, and the file pages, which the system can
/// take back, in up to three quarters with it, or a little more, tightly.
fn share(hardware: &Hardware, own: u64, all: u64) -> Fit {
    let fits = |yes| if yes { Fit::Good } else { Fit::TooBig };
    if !hardware.gpu.is_empty() {
        return fits(all <= hardware.budget);
    }
    if own > hardware.budget || all > hardware.memory / 100 * 85 {
        Fit::TooBig
    } else if all > hardware.memory / 4 * 3 {
        Fit::Tight
    } else {
        Fit::Good
    }
}

/// Why a model that does not fit beside `partner` is not offered, in one line.
pub fn reason(model: &ModelSpec, hardware: &Hardware, partner: Option<&ModelSpec>) -> String {
    if model.needs_gpu && hardware.gpu.is_empty() {
        return "needs a graphics chip".into();
    }
    let own = model.own + partner.map_or(0, |p| p.own);
    let all = model.memory() + partner.map_or(0, ModelSpec::memory);
    // The smallest memory with room for both.
    let needed = match hardware.gpu.is_empty() {
        true => (own * 2).max(all.div_ceil(3) * 4),
        false if all.div_ceil(2) * 3 <= 36 * GB => all.div_ceil(2) * 3,
        false => all.div_ceil(3) * 4,
    };
    let has = hardware.size_gb();
    let with = match (partner, model.purpose) {
        (None, _) => "",
        (_, Purpose::Speech) => " with the assistant",
        (_, Purpose::Assistant) => " with the speech model",
    };
    // What the system keeps back must not make it "needs 16, has 16".
    let needed = needed.div_ceil(GB).max(has + 1);
    format!("needs about {needed} GB of memory{with}; this computer has {has}")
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
            .min_by_key(|&i| models[i].memory())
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
    let light = speech.iter().find(|m| m.memory() <= LIGHT);
    let speech = match light {
        Some(light) if size < ROOMY_GB => Some(*light),
        _ => speech.first().copied(),
    };
    let assistant = suitable(Purpose::Assistant, lang, hardware)
        .into_iter()
        .find(|m| {
            let from = if hardware.gpu.is_empty() {
                m.from_gb_cpu
            } else {
                m.from_gb
            };
            from <= size && fit(m, hardware, speech) == Fit::Good
        });
    (speech, assistant)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::languages::LANGUAGES;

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
            (32, [COHERE, WHISPER, GIGA, QWEN_ASR], "qwen4-35b-a3b"),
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
        let has = |gb, id| offered(gb).iter().any(|m| m.id == id);
        // Qwen4 was measured on a processor: about 2 seconds. It holds little,
        // so a 24 GB computer may choose it too.
        assert!(has(24, "qwen4-35b-a3b") && !has(16, "qwen4-35b-a3b"));
        assert!(!has(128, "gemma-4-26b-a4b"));
    }

    /// The owner's computer: sold with 32 GB, 4 of them for the graphics chip.
    #[test]
    fn a_computer_that_holds_little_of_a_big_model_may_run_it() {
        let cpu = |bytes| Hardware::new(bytes, "x86".into(), 8, None, String::new());
        for owner in [
            cpu(29_028_519_936).with_reserved(4 * GB),
            cpu(29_028_519_936),
        ] {
            for lang in ["en", "tr", "ru", "hi"] {
                assert_eq!(pair(lang, &owner).1, "qwen4-35b-a3b", "{lang}");
            }
        }
        let four = super::super::spec("qwen4-35b-a3b").unwrap();
        let cohere = super::super::spec(COHERE).ok();
        // Both held: 3.9 GB; with the file pages 17.5 GB: at most 3/4 is good, 85 % tight.
        let sized = |all: u64| cpu(all);
        assert_eq!(fit(four, &sized(23_400_000_000), cohere), Fit::Good);
        assert_eq!(fit(four, &sized(20_600_000_000), cohere), Fit::Tight);
        assert_eq!(fit(four, &sized(18_000_000_000), None), Fit::Tight);
        assert_eq!(fit(four, &sized(17_000_000_000), None), Fit::TooBig);
        // A Mac needs all of it in the graphics chip's share: a choice, not the first.
        assert_eq!(fit(four, &mac(32), cohere), Fit::Good);
        assert_eq!(pair("en", &mac(32)).1, "gemma-4-e4b");
        assert_eq!(
            reason(four, &linux(16), cohere),
            "needs about 22 GB of memory with the speech model; this computer has 16"
        );
        assert_eq!(
            reason(four, &mac(16), None),
            "needs about 21 GB of memory; this computer has 16"
        );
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
        assert_eq!(fit(nine, &mac(16), Some(cohere)), Fit::Good);
        assert_eq!(fit(nine, &mac(12), Some(cohere)), Fit::Tight);
        assert_eq!(fit(nine, &mac(8), Some(cohere)), Fit::TooBig);
        let big = spec("gemma-4-26b-a4b");
        assert_eq!(fit(big, &linux(128), None), Fit::TooBig);
    }
}
