//! `judge`: whether a doubtful phrase in a dictation was a spoken command
//! ("comma") or part of the story. The model only answers yes or no.

use crate::{engine::Engine, template::Template};
use anyhow::Result;
use llama_cpp_2::token::LlamaToken;
use serde::Deserialize;

/// How much of the text around the phrase the model sees, in characters.
const BEFORE: usize = 160;
const AFTER: usize = 100;

/// How far "yes" must be ahead of "no": a story word that vanishes is worse than
/// a command left as words. Chosen on the tuning sets.
const CLEARLY: f32 = 0.35;

#[derive(Deserialize)]
pub struct Question {
    lang: String,
    before: String,
    phrase: String,
    after: String,
    meaning: String,
}

/// The model compares what was said with how it would be typed. Measured as the
/// best of several designs (experiments/commands/RESULTS.md).
const SYSTEM: &str = "A novelist dictates her book. She sometimes says a formatting \
command aloud, such as \"comma\" or \"new line\", and the speech recogniser writes it \
as words. You see what she said aloud and how a typist would write it if one phrase in \
it was a command. It is a command if the sentence reads correctly once the phrase is \
replaced by the punctuation. It is story if the sentence needs those words to make \
sense. Answer only yes (command) or no (story).";

/// (passage with the phrase in [[brackets]], meaning, answer)
const EXAMPLES_EN: &[(&str, &str, &str)] = &[
    ("After lunch [[comma]] we drove north.", "comma", "yes"),
    ("She forgot the [[comma]] again.", "comma", "no"),
    ("The dog ran home [[period]]", "period", "yes"),
    ("It was a happy [[period]] in our lives.", "period", "no"),
    ("Sales rose in the [[colon]] market.", "colon", "no"),
    ("Remember this [[colon]] trust nobody.", "colon", "yes"),
    (
        "He sighed [[new line]] The clock struck two.",
        "new line",
        "yes",
    ),
    ("They sell a [[new line]] of hats.", "new line", "no"),
    (
        "He locked the door [[period]] / Anna began to cry.",
        "period",
        "yes",
    ),
    (
        "She typed a [[semicolon]] and deleted it.",
        "semicolon",
        "no",
    ),
    (
        "We waited all night, but nobody came [[period]]",
        "period",
        "yes",
    ),
    ("The message ended in a [[dash]].", "dash", "no"),
];
const EXAMPLES_TR: &[(&str, &str, &str)] = &[
    ("Yemekten sonra [[virgül]] yola çıktık.", "comma", "yes"),
    ("Buraya bir [[virgül]] koymalısın.", "comma", "no"),
    ("Köpek eve koştu [[nokta]]", "period", "yes"),
    ("Bu çok önemli bir [[nokta]] bence.", "period", "no"),
    ("Şunu unutma [[iki nokta]] kimseye güvenme.", "colon", "yes"),
    ("Tahtada [[iki nokta]] vardı.", "colon", "no"),
    (
        "İçini çekti [[yeni satır]] Saat ikiyi vurdu.",
        "new line",
        "yes",
    ),
    ("Firma [[yeni satır]] açacak.", "new line", "no"),
    (
        "Kapıyı kilitledi [[nokta]] / Ayşe ağlamaya başladı.",
        "period",
        "yes",
    ),
    ("[[Nokta]] çok küçüktü.", "period", "no"),
    (
        "Bütün gece bekledik, ama kimse gelmedi [[nokta]]",
        "period",
        "yes",
    ),
    ("Duvara [[üç nokta]] çizildi.", "ellipsis", "no"),
];

/// How a command would be typed: the mark, with the space before it if it has one.
fn mark(meaning: &str) -> &'static str {
    match meaning {
        "comma" => ",",
        "period" => ".",
        "colon" => ":",
        "semicolon" => ";",
        "ellipsis" => "…",
        "dash" => " —",
        "hyphen" => "-",
        "question mark" => "?",
        "exclamation mark" => "!",
        "new line" | "new paragraph" => " /",
        "open quote" => " “",
        "close quote" => "”",
        "open parenthesis" => " (",
        "close parenthesis" => ")",
        _ => " ‘",
    }
}

/// The one question, about `phrase` between `before` and `after`.
fn ask_text(before: &str, phrase: &str, after: &str, meaning: &str) -> String {
    let said = format!("{before} {phrase} {after}");
    // The speech model's own punctuation around the phrase would double the mark.
    const PUNCT: [char; 7] = [',', '.', ';', ':', '!', '?', '…'];
    let typed = format!(
        "{}{} {}",
        before.trim_end().trim_end_matches(PUNCT),
        mark(meaning),
        after.trim_start_matches(PUNCT).trim_start()
    );
    format!(
        "She said aloud: {}\nShould the typist write it as: {}",
        said.trim(),
        typed.trim()
    )
}

/// Line and paragraph breaks as `mark` shows them.
fn one_line(text: &str) -> String {
    text.replace(['\n', '\u{2029}'], " / ")
}

/// The fixed start of every prompt in one language.
fn opening(t: &Template, tr: bool) -> String {
    let examples = if tr { EXAMPLES_TR } else { EXAMPLES_EN };
    let examples: Vec<(String, &str)> = examples
        .iter()
        .map(|(passage, meaning, answer)| {
            let (before, rest) = passage.split_once("[[").unwrap_or((passage, ""));
            let (phrase, after) = rest.split_once("]]").unwrap_or((rest, ""));
            let text = ask_text(before.trim_end(), phrase, after.trim_start(), meaning);
            (text, *answer)
        })
        .collect();
    t.opening(SYSTEM, &examples)
}

/// What follows the opening for one question.
fn question(t: &Template, q: &Question) -> String {
    let skip = q.before.chars().count().saturating_sub(BEFORE);
    let before: String = q.before.chars().skip(skip).collect();
    let after: String = q.after.chars().take(AFTER).collect();
    let text = ask_text(&one_line(&before), &q.phrase, &one_line(&after), &q.meaning);
    t.question(&text)
}

pub struct Judge {
    yes: Vec<LlamaToken>,
    no: Vec<LlamaToken>,
}

impl Judge {
    pub fn new(engine: &Engine) -> Result<Judge> {
        Ok(Judge {
            yes: engine.single(&["yes", "Yes"])?,
            no: engine.single(&["no", "No"])?,
        })
    }

    pub fn answer(&self, engine: &mut Engine, q: &Question) -> Result<bool> {
        let at = engine.open(&opening(&engine.template, q.lang == "tr"))?;
        let tokens = engine.tokens(&question(&engine.template, q), false);
        let batch = engine.read(&tokens, at)?;
        let last = batch.n_tokens() as usize - 1;
        Ok(engine.score(last, &self.yes) > engine.score(last, &self.no) + CLEARLY)
    }
}
