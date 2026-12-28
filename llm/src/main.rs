//! `vocalink-judge`: tells whether a doubtful phrase in a dictation was a
//! spoken command ("comma") or part of the story. It only answers yes or no; it
//! never writes text. One JSON object per line on stdin and stdout.
//!
//!     vocalink-judge MODEL.gguf
//!     vocalink-judge --probe

#[path = "../../src/sandbox.rs"]
mod sandbox;

use anyhow::{bail, Context, Result};
use llama_cpp_2::{
    context::{params::LlamaContextParams, LlamaContext},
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

const CONTEXT: u32 = 1024;
/// How much of the text around the phrase the model sees, in characters.
const BEFORE: usize = 160;
const AFTER: usize = 100;

#[derive(Deserialize)]
struct Question {
    lang: String,
    before: String,
    phrase: String,
    after: String,
    meaning: String,
}

const SYSTEM: &str = "A novelist dictates her book. She sometimes says a formatting \
command aloud, such as \"comma\" or \"new line\", and the speech recogniser writes it \
as words. You see a piece of her dictation with one phrase in [[double brackets]]. \
Decide whether she said that phrase as a command to the typist, or as words of her \
story. It is a command if the sentence reads correctly once the phrase is replaced by \
the punctuation. It is story if the sentence needs those words to make sense. \
Answer only yes (command) or no (story).";

/// (passage, meaning, answer)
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

fn variant() -> u32 {
    std::env::var("V")
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(1)
}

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

fn both(passage: &str, meaning: &str) -> String {
    let (a, rest) = passage.split_once("[[").unwrap_or((passage, ""));
    let (p, b) = rest.split_once("]]").unwrap_or((rest, ""));
    let m = mark(meaning);
    let typed = if m.starts_with(' ') {
        format!("{}{m}{b}", a.trim_end())
    } else {
        format!("{}{m}{b}", a.trim_end())
    };
    format!("{}|{}", typed.trim(), format!("{a}{p}{b}").trim())
}

fn ask_text(passage: &str, meaning: &str) -> String {
    let v = variant();
    if v == 1 || v == 4 {
        return format!("Dictation: {passage}\nIs the bracketed phrase the command \"{meaning}\"?");
    }
    let pair = both(passage, meaning);
    let (typed, words) = pair.split_once('|').unwrap();
    let phrase = passage
        .split_once("[[")
        .unwrap()
        .1
        .split_once("]]")
        .unwrap()
        .0;
    match v {
        6 => format!("Which did she mean?\nA: {typed}\nB: {words}"),
        7 => format!("She said aloud: {words}\nShould the typist write it as: {typed}"),
        2 => format!("Dictation: {passage}\nTyped as a command: {typed}\nKept as words: {words}\nDid she mean the command \"{meaning}\"?"),
        3 => format!("Sentence: {words}\nDoes the sentence need the words \"{phrase}\" to make sense?"),
        _ => format!("Without the words: {typed}\nWith the words: {words}\nIs the version without the words the right one?"),
    }
}

/// Keeps the author's text from being read as the model's own turn markers.
fn plain(text: &str) -> String {
    text.replace("<|", "< |").replace("|>", "| >")
}

fn prompt(t: &Template, q: &Question) -> String {
    let examples = if q.lang == "tr" {
        EXAMPLES_TR
    } else {
        EXAMPLES_EN
    };
    let mut out = String::new();
    let v = variant();
    let system = match v {
        6 => "A novelist dictates her book and sometimes says punctuation or layout commands aloud. You see two ways to type what she said. A: the phrase was a command and became punctuation. B: the words belong to her story. Answer only A or B.",
        3 => "You check sentences a novelist dictated. Answer only yes or no. Answer yes if the quoted words belong to the sentence, as a noun, verb or part of a name. Answer no if the sentence is better without them, because they are only the name of a punctuation mark or layout command she said aloud.",
        _ => SYSTEM,
    };
    turn(&mut out, t.system, system);
    for (passage, meaning, answer) in examples {
        let answer = &if v == 3 {
            if *answer == "yes" {
                "no"
            } else {
                "yes"
            }
        } else {
            *answer
        };
        let answer = &if v == 6 {
            if *answer == "yes" {
                "A"
            } else {
                "B"
            }
        } else {
            *answer
        };
        turn(&mut out, t.user, &ask_text(passage, meaning));
        turn(&mut out, t.assistant, answer);
    }
    let skip = q.before.chars().count().saturating_sub(BEFORE);
    let before: String = q.before.chars().skip(skip).collect();
    let after: String = q.after.chars().take(AFTER).collect();
    let passage = format!("{before} [[{}]] {after}", q.phrase);
    turn(
        &mut out,
        t.user,
        &ask_text(&plain(passage.trim()), &plain(&q.meaning)),
    );
    out.push_str(t.answer);
    out
}

struct Judge<'a> {
    model: &'a LlamaModel,
    context: LlamaContext<'a>,
    template: Template,
    yes: Vec<LlamaToken>,
    no: Vec<LlamaToken>,
    /// The tokens already in the context, so the fixed start of the prompt is
    /// only read once.
    held: Vec<LlamaToken>,
}

impl Judge<'_> {
    fn answer(&mut self, q: &Question) -> Result<bool> {
        let text = prompt(&self.template, q);
        let tokens = self.model.vocab().tokenize(text.as_bytes(), true, true);
        if tokens.len() > CONTEXT as usize {
            bail!("the passage is too long");
        }
        let mut same = self
            .held
            .iter()
            .zip(&tokens)
            .take_while(|(a, b)| a == b)
            .count()
            .min(tokens.len() - 1);
        // Some kinds of model cannot forget just the end; they start over.
        if same > 0
            && !self
                .context
                .clear_kv_cache_seq(Some(0), Some(same as u32), None)
                .unwrap_or(false)
        {
            same = 0;
        }
        if same == 0 {
            self.context.clear_kv_cache();
        }
        self.held.clear();
        let mut batch = LlamaBatch::new(CONTEXT as usize, 1);
        for (i, &token) in tokens.iter().enumerate().skip(same) {
            batch.add(token, i as i32, &[0], i + 1 == tokens.len())?;
        }
        self.context.decode(&mut batch)?;
        let logits = self.context.get_logits_ith(batch.n_tokens() - 1);
        let best = |ids: &[LlamaToken]| {
            ids.iter()
                .map(|t| logits[t.0 as usize])
                .fold(f32::NEG_INFINITY, f32::max)
        };
        let mut score = if variant() == 6 {
            let a = answers(self.model, &["A"])?;
            let b = answers(self.model, &["B"])?;
            best(&a) - best(&b)
        } else {
            best(&self.yes) - best(&self.no)
        };
        if variant() == 3 {
            score = -score;
        }
        eprintln!("SCORE\t{}\t{}\t{}\t{score}", q.before, q.phrase, q.after);
        let yes = score > 0.0;
        self.held = tokens;
        Ok(yes)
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
    let model = LlamaModel::load_from_file(&backend, path, &LlamaModelParams::default())
        .context("cannot load the model")?;
    let template = template(&model.meta_val_str("general.architecture")?)?;
    let threads = std::thread::available_parallelism().map_or(4, |n| n.get().min(8)) as i32;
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
        held: Vec::new(),
    };
    say(json!({ "ready": true }))?;
    for line in std::io::stdin().lock().lines() {
        let answer = serde_json::from_str::<Question>(&line?)
            .context("bad question")
            .and_then(|q| judge.answer(&q));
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
                .context("usage: vocalink-judge MODEL.gguf | --probe")?,
        )
    });
    if let Err(e) = &result {
        say(json!({ "error": format!("{e:#}") }))?;
    }
    result
}
