//! The two questions of the editor (`src/editing/` in the app). `edit`: a list
//! of changes, forced into shape by a grammar. `choose`: which of a few answers
//! the model would give, as scores, without writing anything.
//!
//! Every piece of a long text asks the same, so the fixed start is kept.

use crate::engine::{Engine, Refusal};
use anyhow::{ensure, Context, Result};
use llama_cpp_2::{json_schema_to_grammar, sampling::LlamaSampler};
use serde::Deserialize;
use serde_json::Value;

/// Room for a list of changes, in tokens.
const ANSWER: usize = 1500;
/// Less room than this is not worth a long read.
const LEAST: usize = 200;

#[derive(Deserialize)]
pub struct Edit {
    instruction: String,
    #[serde(default)]
    examples: Vec<(String, String)>,
    text: String,
    schema: Value,
}

pub fn edit(engine: &mut Engine, q: &Edit) -> Result<Value> {
    // Made first: a grammar that cannot be built must not cost a long read.
    let grammar = json_schema_to_grammar(&q.schema.to_string())
        .map_err(|_| Refusal::Other("the form cannot be made into a grammar"))?;
    let grammar = LlamaSampler::grammar(engine.model, &grammar, "root")
        .map_err(|_| Refusal::Other("the form makes a bad grammar"))?;
    let mut sampler = LlamaSampler::chain_simple([grammar, LlamaSampler::greedy()]);
    let opening = engine.template.opening(&q.instruction, &q.examples);
    let tokens = engine.tokens(&engine.template.question(&q.text), false);
    let long = Refusal::TooLong("this piece of the text is too long");
    if engine.tokens(&opening, true).len() + tokens.len() + LEAST > engine.size {
        return Err(long.into());
    }
    let at = engine.open(&opening)?;
    let batch = engine.read(&tokens, at)?;
    let mut end = at + tokens.len();
    let most = ANSWER.min(engine.size - end);
    let answer = engine
        .write(batch, &mut end, &mut sampler, most)?
        .ok_or(long)?;
    serde_json::from_str(&answer).context("the answer was not complete")
}

#[derive(Deserialize)]
pub struct Choice {
    instruction: String,
    #[serde(default)]
    examples: Vec<(String, String)>,
    texts: Vec<String>,
    /// Each a single token, such as "A".
    options: Vec<String>,
}

/// For each text, how likely each option is: natural logarithms, together 1.
pub fn choose(engine: &mut Engine, q: &Choice) -> Result<Vec<Vec<f32>>> {
    ensure!(
        !q.options.is_empty(),
        Refusal::Other("there is nothing to choose from")
    );
    let options = q
        .options
        .iter()
        .map(|o| engine.single(&[o]))
        .collect::<Result<Vec<_>>>()
        .map_err(|_| Refusal::Other("this model has no single word for an option"))?;
    let opening = engine.template.opening(&q.instruction, &q.examples);
    q.texts
        .iter()
        .map(|text| {
            let at = engine.open(&opening)?;
            let tokens = engine.tokens(&engine.template.question(text), false);
            let batch = engine.read(&tokens, at)?;
            let last = batch.n_tokens() as usize - 1;
            let scores: Vec<f32> = options.iter().map(|o| engine.score(last, o)).collect();
            Ok(shares(&scores))
        })
        .collect()
}

fn shares(scores: &[f32]) -> Vec<f32> {
    let top = scores.iter().copied().fold(f32::NEG_INFINITY, f32::max);
    let sum: f32 = scores.iter().map(|s| (s - top).exp()).sum();
    scores.iter().map(|s| s - top - sum.ln()).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scores_become_shares() {
        let found = shares(&[100.0, 100.0, -900.0]);
        assert!((found[0] - 0.5_f32.ln()).abs() < 1e-5 && found[1] == found[0]);
        assert!(found[2] < -500.0);
    }
}
