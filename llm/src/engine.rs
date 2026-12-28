//! The loaded model: reading prompts, keeping the state after their fixed
//! starts, and writing answers.

use crate::template::{template, Template};
use anyhow::{bail, Context, Result};
use llama_cpp_2::{
    context::{
        params::{KvCacheType, LlamaContextParams},
        session::{LlamaStateSeqFlags, SeqState},
        LlamaContext,
    },
    llama_backend::LlamaBackend,
    llama_batch::LlamaBatch,
    model::LlamaModel,
    sampling::LlamaSampler,
    token::LlamaToken,
};
use std::num::NonZeroU32;

pub const CONTEXT: u32 = 4096;

/// Judging in two languages, deciding and writing.
const OPENINGS: usize = 4;

struct Opening {
    text: String,
    /// In tokens.
    length: usize,
    state: SeqState,
}

pub struct Engine<'a> {
    pub model: &'a LlamaModel,
    pub context: LlamaContext<'a>,
    pub template: Template,
    openings: Vec<Opening>,
}

impl<'a> Engine<'a> {
    /// `q8`: keep the model's working memory in 8 bits.
    pub fn new(backend: &LlamaBackend, model: &'a LlamaModel, q8: bool) -> Result<Engine<'a>> {
        let own = model
            .meta_val_str("tokenizer.chat_template")
            .unwrap_or_default();
        let template = template(&model.meta_val_str("general.architecture")?, &own)?;
        let threads = crate::threads::for_ai();
        let kv = if q8 {
            KvCacheType::Q8_0
        } else {
            KvCacheType::F16
        };
        let params = LlamaContextParams::default()
            .with_n_ctx(NonZeroU32::new(CONTEXT))
            .with_n_batch(CONTEXT)
            .with_n_threads(threads)
            .with_n_threads_batch(threads)
            .with_type_k(kv)
            .with_type_v(kv)
            // Models with a sliding window only need that much of the cache.
            .with_swa_full(false);
        let context = model.new_context(backend, params)?;
        Ok(Engine {
            model,
            context,
            template,
            openings: Vec::new(),
        })
    }

    pub fn tokens(&self, text: &str, start: bool) -> Vec<LlamaToken> {
        self.model.vocab().tokenize(text.as_bytes(), start, true)
    }

    /// Reads `tokens` into the context from position `at`; the last one is
    /// scored.
    pub fn read(&mut self, tokens: &[LlamaToken], at: usize) -> Result<LlamaBatch<'static>> {
        self.read_at(tokens, at, &[tokens.len().saturating_sub(1)])
    }

    /// The same, scoring what follows each of `places`.
    pub fn read_at(
        &mut self,
        tokens: &[LlamaToken],
        at: usize,
        places: &[usize],
    ) -> Result<LlamaBatch<'static>> {
        if at + tokens.len() > CONTEXT as usize {
            bail!("the passage is too long");
        }
        let mut batch = LlamaBatch::new(CONTEXT as usize, 1);
        for (i, &token) in tokens.iter().enumerate() {
            batch.add(token, (at + i) as i32, &[0], places.contains(&i))?;
        }
        self.context.decode(&mut batch)?;
        Ok(batch)
    }

    /// Leaves the context holding just `text`; returns its length in tokens. It
    /// is read once and its state restored afterwards: saving and restoring
    /// works for every kind of model, also those that cannot forget only the
    /// end of what they read.
    pub fn open(&mut self, text: &str) -> Result<usize> {
        self.context.clear_kv_cache();
        if let Some(o) = self.openings.iter().find(|o| o.text == text) {
            self.context.state_seq_set(&o.state, 0)?;
            return Ok(o.length);
        }
        let tokens = self.tokens(text, true);
        self.read(&tokens, 0)?;
        let state = self.context.state_seq_get(0, LlamaStateSeqFlags::empty())?;
        // The page's tools changed often enough to fill the list: drop the oldest.
        if self.openings.len() == OPENINGS {
            self.openings.remove(0);
        }
        self.openings.push(Opening {
            text: text.to_string(),
            length: tokens.len(),
            state,
        });
        Ok(tokens.len())
    }

    /// The ways a model may write `words` as a single token.
    pub fn single(&self, words: &[&str]) -> Result<Vec<LlamaToken>> {
        let ids: Vec<LlamaToken> = words
            .iter()
            .filter_map(
                |w| match self.model.vocab().tokenize(w.as_bytes(), false, false)[..] {
                    [one] => Some(one),
                    _ => None,
                },
            )
            .collect();
        ids.first()
            .with_context(|| format!("this model has no single word for {}", words[0]))?;
        Ok(ids)
    }

    /// The highest score any of `ids` has after token `place` of the last batch.
    pub fn score(&self, place: usize, ids: &[LlamaToken]) -> f32 {
        let logits = self.context.get_logits_ith(place as i32);
        ids.iter()
            .map(|t| logits[t.0 as usize])
            .fold(f32::NEG_INFINITY, f32::max)
    }

    /// Writes on from `batch`, whose first free position is `at`, until the
    /// model ends its turn; `at` moves on. `None` when it did not within `most` tokens: half an
    /// answer is never used.
    pub fn write(
        &mut self,
        mut batch: LlamaBatch,
        at: &mut usize,
        sampler: &mut LlamaSampler,
        most: usize,
    ) -> Result<Option<String>> {
        let mut out = Vec::new();
        for _ in 0..most {
            let token = sampler.sample(&self.context, batch.n_tokens() - 1);
            if self.model.vocab().is_eog(token) {
                return Ok(Some(String::from_utf8_lossy(&out).into_owned()));
            }
            out.extend(self.model.vocab().token_to_piece(token, false, None));
            if *at >= CONTEXT as usize {
                break;
            }
            batch.clear();
            batch.add(token, *at as i32, &[0], true)?;
            self.context.decode(&mut batch)?;
            *at += 1;
        }
        Ok(None)
    }
}
