//! `likely`: which of a few ways to go on from a text reads most like one that
//! somebody wrote. Nothing is asked and nothing is written: the model only says
//! how probable each way is, so there is no answer that could be wrong in form.
//! Used where dictation pauses: a new sentence, or the same one going on?

use crate::engine::{Engine, Refusal};
use anyhow::{ensure, Result};
use llama_cpp_2::context::session::LlamaStateSeqFlags;
use serde::Deserialize;

#[derive(Deserialize)]
pub struct Question {
    before: String,
    options: Vec<String>,
}

/// For each option the natural logarithm of its probability after `before`.
pub fn answer(engine: &mut Engine, q: &Question) -> Result<Vec<f64>> {
    ensure!(
        (2..=8).contains(&q.options.len()) && q.options.iter().all(|o| !o.is_empty()),
        Refusal::Other("there is nothing to choose from")
    );
    // Cut into tokens as a whole: a space or a full stop at the seam may belong
    // to the word before it.
    let all: Vec<_> = q
        .options
        .iter()
        .map(|o| engine.tokens(&format!("{}{o}", q.before), true))
        .collect();
    let first = &all[0];
    let same = |n: usize| all.iter().all(|t| t.get(n) == first.get(n));
    let shared = (0..first.len()).take_while(|&n| same(n)).count();
    ensure!(
        shared > 0 && all.iter().all(|t| t.len() > shared),
        Refusal::Other("the ways to go on do not differ")
    );
    engine.context.clear_kv_cache();
    // All but the last, which every option reads again to be scored after it.
    let start = shared - 1;
    let state = match start {
        0 => None,
        _ => {
            engine.read(&first[..start], 0)?;
            Some(
                engine
                    .context
                    .state_seq_get(0, LlamaStateSeqFlags::empty())?,
            )
        }
    };
    let mut out = Vec::new();
    for (n, tokens) in all.iter().enumerate() {
        if n > 0 {
            engine.context.clear_kv_cache();
            if let Some(state) = &state {
                engine.context.state_seq_set(state, 0)?;
            }
        }
        let rest = &tokens[start..];
        let places: Vec<usize> = (0..rest.len() - 1).collect();
        let (mut sum, mut at) = (0.0, 0);
        engine.read_at(&rest[..rest.len() - 1], start, &places, |engine, place| {
            at += 1;
            sum += engine.probability(place, rest[at]);
        })?;
        out.push(sum);
    }
    Ok(out)
}
