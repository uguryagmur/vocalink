//! `vocalink-assistant`: tells whether a doubtful phrase in a dictation was a
//! spoken command ("comma") or part of the story. It only answers yes or no; it
//! never writes text. One JSON object per line on stdin and stdout.
//!
//!     vocalink-assistant MODEL.gguf
//!     vocalink-assistant --probe

#[path = "../../src/sandbox.rs"]
mod sandbox;
#[path = "../../src/threads.rs"]
mod threads;

use anyhow::{anyhow, bail, Context, Result};
use llama_cpp_2::{
    context::{
        params::LlamaContextParams,
        session::{LlamaStateSeqFlags, SeqState},
        LlamaContext,
    },
    llama_backend::LlamaBackend,
    llama_batch::LlamaBatch,
    model::{params::LlamaModelParams, LlamaModel},
    token::LlamaToken,
};
use serde::Deserialize;
use serde_json::json;
use std::{
    io::{BufRead, Write},
    num::NonZeroU32,
};

const CONTEXT: u32 = 2048;
/// How much of the text around the phrase the model sees, in characters.
const BEFORE: usize = 160;
const AFTER: usize = 100;

/// How far "yes" must be ahead of "no": a story word that vanishes is worse than
/// a command left as words. Chosen on the tuning sets.
const CLEARLY: f32 = 0.35;

/// One line from the app.
#[derive(Deserialize)]
#[serde(tag = "op", rename_all = "lowercase")]
enum Request {
    Judge(Question),
}

#[derive(Deserialize)]
struct Question {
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

/// The markers around one turn, by model family.
struct Template {
    system: [&'static str; 2],
    user: [&'static str; 2],
    assistant: [&'static str; 2],
    /// What opens the answer, with any thinking switched off.
    answer: &'static str,
}

fn template(architecture: &str) -> Result<Template> {
    let chatml = |answer| Template {
        system: ["<|im_start|>system\n", "<|im_end|>\n"],
        user: ["<|im_start|>user\n", "<|im_end|>\n"],
        assistant: ["<|im_start|>assistant\n", "<|im_end|>\n"],
        answer,
    };
    Ok(match architecture {
        "qwen35" => chatml("<|im_start|>assistant\n<think>\n\n</think>\n\n"),
        "granite" => chatml("<|im_start|>assistant\n<think></think>"),
        "gemma4" => Template {
            system: ["<|turn>system\n", "<turn|>\n"],
            user: ["<|turn>user\n", "<turn|>\n"],
            assistant: ["<|turn>model\n", "<turn|>\n"],
            answer: "<|turn>model\n",
        },
        other => bail!("this kind of model is not supported: {other}"),
    })
}

fn turn(out: &mut String, marks: [&str; 2], text: &str) {
    out.extend([marks[0], text, marks[1]]);
}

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

/// Keeps the author's text from being read as the model's own turn markers.
fn plain(text: &str) -> String {
    text.replace("<|", "< |").replace("|>", "| >")
}

/// Line and paragraph breaks as `mark` shows them.
fn one_line(text: &str) -> String {
    text.replace(['\n', '\u{2029}'], " / ")
}

/// The fixed start of every prompt in one language, read by the model once.
fn opening(t: &Template, tr: bool) -> String {
    let examples = if tr { EXAMPLES_TR } else { EXAMPLES_EN };
    let mut out = String::new();
    turn(&mut out, t.system, SYSTEM);
    for (passage, meaning, answer) in examples {
        let (before, rest) = passage.split_once("[[").unwrap_or((passage, ""));
        let (phrase, after) = rest.split_once("]]").unwrap_or((rest, ""));
        let text = ask_text(before.trim_end(), phrase, after.trim_start(), meaning);
        turn(&mut out, t.user, &text);
        turn(&mut out, t.assistant, answer);
    }
    out
}

/// What follows the opening for one question.
fn question(t: &Template, q: &Question) -> String {
    let mut out = String::new();
    let skip = q.before.chars().count().saturating_sub(BEFORE);
    let before: String = q.before.chars().skip(skip).collect();
    let after: String = q.after.chars().take(AFTER).collect();
    let text = ask_text(&one_line(&before), &q.phrase, &one_line(&after), &q.meaning);
    turn(&mut out, t.user, &plain(&text));
    out.push_str(t.answer);
    out
}

struct Judge<'a> {
    model: &'a LlamaModel,
    context: LlamaContext<'a>,
    template: Template,
    yes: Vec<LlamaToken>,
    no: Vec<LlamaToken>,
    /// For English and Turkish: the opening's length in tokens and the state
    /// of the model after reading it.
    openings: [Option<(usize, SeqState)>; 2],
}

impl Judge<'_> {
    fn tokens(&self, text: &str, start: bool) -> Vec<LlamaToken> {
        self.model.vocab().tokenize(text.as_bytes(), start, true)
    }

    /// Reads `tokens` into the context from position `at`.
    fn read(&mut self, tokens: &[LlamaToken], at: usize) -> Result<LlamaBatch<'static>> {
        if at + tokens.len() > CONTEXT as usize {
            bail!("the passage is too long");
        }
        let mut batch = LlamaBatch::new(CONTEXT as usize, 1);
        for (i, &token) in tokens.iter().enumerate() {
            batch.add(token, (at + i) as i32, &[0], i + 1 == tokens.len())?;
        }
        self.context.decode(&mut batch)?;
        Ok(batch)
    }

    /// Leaves the context holding just the opening; returns its length. Saving
    /// and restoring works for every kind of model, also those that cannot
    /// forget only the end of what they read.
    fn open(&mut self, tr: bool) -> Result<usize> {
        self.context.clear_kv_cache();
        if let Some((length, state)) = &self.openings[usize::from(tr)] {
            self.context.state_seq_set(state, 0)?;
            return Ok(*length);
        }
        let tokens = self.tokens(&opening(&self.template, tr), true);
        self.read(&tokens, 0)?;
        let state = self.context.state_seq_get(0, LlamaStateSeqFlags::empty())?;
        self.openings[usize::from(tr)] = Some((tokens.len(), state));
        Ok(tokens.len())
    }

    fn answer(&mut self, q: &Question) -> Result<bool> {
        let at = self.open(q.lang == "tr")?;
        let tokens = self.tokens(&question(&self.template, q), false);
        let batch = self.read(&tokens, at)?;
        let logits = self.context.get_logits_ith(batch.n_tokens() - 1);
        let best = |ids: &[LlamaToken]| {
            ids.iter()
                .map(|t| logits[t.0 as usize])
                .fold(f32::NEG_INFINITY, f32::max)
        };
        Ok(best(&self.yes) > best(&self.no) + CLEARLY)
    }
}

/// The ways a model may write the word as a single token.
fn answers(model: &LlamaModel, words: &[&str]) -> Result<Vec<LlamaToken>> {
    let ids: Vec<LlamaToken> = words
        .iter()
        .filter_map(
            |w| match model.vocab().tokenize(w.as_bytes(), false, false)[..] {
                [one] => Some(one),
                _ => None,
            },
        )
        .collect();
    if ids.is_empty() {
        bail!("this model has no single word for {}", words[0]);
    }
    Ok(ids)
}

fn say(value: serde_json::Value) -> Result<()> {
    let mut out = std::io::stdout().lock();
    writeln!(out, "{value}")?;
    out.flush()?;
    Ok(())
}

fn serve(path: &str) -> Result<()> {
    if !std::path::Path::new(path).is_file() {
        bail!("no model file at {path}");
    }
    let mut backend = LlamaBackend::init()?;
    backend.void_logs();
    let model = LlamaModel::load_from_file(
        &backend,
        path,
        &LlamaModelParams::default().with_n_gpu_layers(999),
    )
    .context("cannot load the model")?;
    let template = template(&model.meta_val_str("general.architecture")?)?;
    let threads = threads::for_ai();
    let params = LlamaContextParams::default()
        .with_n_ctx(NonZeroU32::new(CONTEXT))
        .with_n_batch(CONTEXT)
        .with_n_threads(threads)
        .with_n_threads_batch(threads);
    let context = model.new_context(&backend, params)?;
    let mut judge = Judge {
        yes: answers(&model, &["yes", "Yes"])?,
        no: answers(&model, &["no", "No"])?,
        model: &model,
        context,
        template,
        openings: [None, None],
    };
    // Read the fixed part of both prompts now: on a slow computer that takes
    // longer than one question may.
    for tr in [false, true] {
        judge.open(tr)?;
    }
    say(json!({ "ready": true }))?;
    for line in std::io::stdin().lock().lines() {
        // The parser's own message could quote the author's words.
        let answer = serde_json::from_str::<Request>(&line?)
            .map_err(|_| anyhow!("bad question"))
            .and_then(|Request::Judge(q)| judge.answer(&q));
        say(match answer {
            Ok(command) => json!({ "command": command }),
            Err(e) => json!({ "error": format!("{e:#}") }),
        })?;
    }
    Ok(())
}

fn main() -> Result<()> {
    // First of all: nothing is loaded while this process could still reach out.
    let cut = sandbox::cut_network();
    let arg = std::env::args().nth(1);
    if arg.as_deref() == Some("--probe") {
        cut?;
        sandbox::prove_no_network()?;
        println!("blocked");
        return Ok(());
    }
    let result = cut.and_then(|()| {
        serve(
            arg.as_deref()
                .context("usage: vocalink-assistant MODEL.gguf | --probe")?,
        )
    });
    if let Err(e) = &result {
        say(json!({ "error": format!("{e:#}") }))?;
    }
    result
}
