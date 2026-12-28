//! `write`: new text for a passage the user asked to change, or text written on
//! request.

use crate::{
    engine::{Engine, CONTEXT},
    prompts,
};
use anyhow::{Context, Result};
use llama_cpp_2::sampling::LlamaSampler;
use serde::Deserialize;
use serde_json::Value;

/// Room for text that was only asked for, in tokens; changed text may also be
/// somewhat longer than it was.
const NEW: usize = 800;

#[derive(Deserialize)]
pub struct Question {
    lang: String,
    instruction: String,
    text: String,
    #[serde(default)]
    context: Value,
}

pub fn answer(engine: &mut Engine, q: &Question) -> Result<String> {
    let no_examples: [(&str, &str); 0] = [];
    let opening = engine
        .template
        .opening(prompts::write_system(), &no_examples);
    let at = engine.open(&opening)?;
    let user = prompts::write_user(&q.lang, &q.instruction, &q.text, &q.context);
    let tokens = engine.tokens(&engine.template.question(&user), false);
    let batch = engine.read(&tokens, at)?;
    let mut end = at + tokens.len();
    let most = (2 * engine.tokens(&q.text, false).len() + NEW).min(CONTEXT as usize - end);
    let mut sampler = LlamaSampler::greedy();
    let text = engine
        .write(batch, &mut end, &mut sampler, most)?
        .context("the passage is too long")?;
    Ok(text.trim().to_string())
}
