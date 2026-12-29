//! `fill`: a form filled in from a text. A grammar made from the form's JSON
//! schema forces the answer into shape.

use crate::engine::{Engine, Refusal};
use anyhow::{Context, Result};
use llama_cpp_2::{json_schema_to_grammar, sampling::LlamaSampler};
use serde::Deserialize;
use serde_json::Value;

/// Room for a filled form, in tokens.
const ANSWER: usize = 1500;
/// Less room than this is not worth a long read.
const LEAST: usize = 100;

#[derive(Deserialize)]
pub struct Question {
    instruction: String,
    text: String,
    schema: Value,
}

pub fn answer(engine: &mut Engine, q: &Question) -> Result<Value> {
    // Made first: a grammar that cannot be built must not cost a long read.
    let grammar = json_schema_to_grammar(&q.schema.to_string())
        .map_err(|_| Refusal::Other("the form cannot be made into a grammar"))?;
    let grammar = LlamaSampler::grammar(engine.model, &grammar, "root")
        .map_err(|_| Refusal::Other("the form makes a bad grammar"))?;
    let mut sampler = LlamaSampler::chain_simple([grammar, LlamaSampler::greedy()]);
    let no_examples: [(&str, &str); 0] = [];
    let opening = engine.template.opening(&q.instruction, &no_examples);
    let opening = engine.tokens(&opening, true);
    let user = format!("Text:\n{}", q.text);
    let tokens = engine.tokens(&engine.template.question(&user), false);
    let long = Refusal::TooLong("the text has too much in it; choose a shorter passage");
    let at = opening.len();
    let mut end = at + tokens.len();
    if end + LEAST > engine.size {
        return Err(long.into());
    }
    // Not kept: a form's instruction is short, and would push out the tools.
    engine.context.clear_kv_cache();
    engine.read(&opening, 0)?;
    let batch = engine.read(&tokens, at)?;
    let most = ANSWER.min(engine.size - end);
    let answer = engine
        .write(batch, &mut end, &mut sampler, most)?
        .ok_or(long)?;
    serde_json::from_str(&answer).context("the answer was not complete")
}
