//! `write`: new text for a passage the user asked to change, or text written on
//! request.

use crate::{
    engine::{Engine, Refusal},
    prompts,
};
use anyhow::Result;
use llama_cpp_2::sampling::LlamaSampler;
use serde::Deserialize;
use serde_json::Value;

/// Room for text that was only asked for, in tokens; changed text may also be
/// somewhat longer than it was.
const NEW: usize = 800;
/// Less room than this for new text is not worth a long read.
const LEAST: usize = 100;

#[derive(Deserialize)]
pub struct Question {
    lang: String,
    instruction: String,
    text: String,
    #[serde(default)]
    context: Value,
    /// From the second on, another wording is wanted.
    #[serde(default)]
    attempt: u32,
}

/// The settings the model's maker stored in its file; else those Qwen gives for
/// answering without thinking. A new attempt has a new seed.
fn sampled(engine: &Engine, attempt: u32) -> LlamaSampler {
    let setting = |name: &str, otherwise: f32| {
        let stored = engine
            .model
            .meta_val_str(&format!("general.sampling.{name}"));
        stored
            .ok()
            .and_then(|v| v.parse().ok())
            .unwrap_or(otherwise)
    };
    LlamaSampler::chain_simple([
        LlamaSampler::top_k(setting("top_k", 20.0) as i32),
        LlamaSampler::top_p(setting("top_p", 0.8), 1),
        LlamaSampler::temp(setting("temp", 0.7)),
        LlamaSampler::dist(attempt),
    ])
}

pub fn answer(engine: &mut Engine, q: &Question) -> Result<String> {
    let no_examples: [(&str, &str); 0] = [];
    let opening = engine
        .template
        .opening(prompts::write_system(), &no_examples);
    let user = prompts::write_user(&q.lang, &q.instruction, &q.text, &q.context);
    let tokens = engine.tokens(&engine.template.question(&user), false);
    // Counted before anything is read: changed text needs about as much room as
    // it has, and finding that out by writing takes minutes.
    let long = Refusal::TooLong("the passage is too long");
    let text = engine.tokens(&q.text, false).len();
    let room = if q.text.is_empty() { LEAST } else { text };
    if engine.tokens(&opening, true).len() + tokens.len() + room > engine.size {
        return Err(long.into());
    }
    let at = engine.open(&opening)?;
    let batch = engine.read(&tokens, at)?;
    let mut end = at + tokens.len();
    let most = (2 * text + NEW).min(engine.size - end);
    let mut sampler = if q.attempt > 1 {
        sampled(engine, q.attempt)
    } else {
        LlamaSampler::greedy()
    };
    let text = engine
        .write(batch, &mut end, &mut sampler, most)?
        .ok_or(long)?;
    Ok(text.trim().to_string())
}
