//! The loaded model: reading prompts, keeping the state after their fixed
//! starts, and writing answers.

use crate::template::{template, Template};
use anyhow::{Context, Result};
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
use serde_json::{json, Value};
use std::{
    num::NonZeroU32,
    sync::{
        atomic::{AtomicU64, Ordering},
        Arc,
    },
    time::{Duration, Instant},
};

/// The context unless `--context` says otherwise.
pub const CONTEXT: u32 = 4096;

/// Fixed starts that are kept. Long ones that can take turns: deciding (two
/// questions), its second step, judging in one language, AI Editing (its brief and
/// two second looks). That is one more than there is room for, on purpose: each
/// takes 25 to 60 MB with Gemma 4 E4B and 80 to 125 MB with Qwen4. When all are
/// in use, the one unused for longest is read again.
const OPENINGS: usize = 6;

/// Shorter starts are read again each time (rewriting, a note for the editor):
/// that takes a second, and with Qwen4 keeping even the shortest takes 68 MB.
const KEPT_FROM: usize = 200;

/// Tokens read in one go: a cancel is heard between two of these.
const BATCH: usize = 256;

/// Fewer tokens than this say nothing about the speed.
const READ_ENOUGH: usize = 64;
const WRITE_ENOUGH: usize = 16;

/// What `{"op":"measure"}` spends on each of reading and writing.
const MEASURE: Duration = Duration::from_secs(4);

/// A question that was not answered, while the model stays usable.
#[derive(Debug)]
pub enum Refusal {
    Cancelled,
    TooLong(&'static str),
    Other(&'static str),
}

impl std::fmt::Display for Refusal {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        f.write_str(match self {
            Refusal::Cancelled => "cancelled",
            Refusal::TooLong(why) | Refusal::Other(why) => why,
        })
    }
}

impl std::error::Error for Refusal {}

/// The last values used, the least recently used first.
struct Recent<T>(Vec<(String, T)>);

impl<T> Recent<T> {
    fn get(&mut self, key: &str) -> Option<&T> {
        let i = self.0.iter().position(|(k, _)| k == key)?;
        let entry = self.0.remove(i);
        self.0.push(entry);
        self.0.last().map(|(_, value)| value)
    }

    /// Keeps the value of a start of so many tokens, when that is worth it.
    fn put(&mut self, key: &str, tokens: usize, value: impl FnOnce() -> Result<T>) -> Result<()> {
        if tokens < KEPT_FROM {
            return Ok(());
        }
        let value = value()?;
        if self.0.len() == OPENINGS {
            self.0.remove(0);
        }
        self.0.push((key.to_string(), value));
        Ok(())
    }
}

/// Tokens and the time they took.
#[derive(Default)]
struct Pace(usize, Duration);

impl Pace {
    fn add(&mut self, tokens: usize, since: Instant) {
        self.0 += tokens;
        self.1 += since.elapsed();
    }

    fn per_second(&self, enough: usize) -> Option<f64> {
        (self.0 >= enough).then(|| (self.0 as f64 / self.1.as_secs_f64() * 10.0).round() / 10.0)
    }
}

struct Opening {
    /// In tokens.
    length: usize,
    state: SeqState,
}

pub struct Engine<'a> {
    pub model: &'a LlamaModel,
    pub context: LlamaContext<'a>,
    pub template: Template,
    openings: Recent<Opening>,
    /// How many tokens fit.
    pub size: usize,
    /// Questions up to this number are cancelled; set by the reader of stdin.
    cancelled: Arc<AtomicU64>,
    question: u64,
    read: Pace,
    written: Pace,
}

impl<'a> Engine<'a> {
    /// `q8`: keep the model's working memory in 8 bits.
    pub fn new(
        backend: &LlamaBackend,
        model: &'a LlamaModel,
        q8: bool,
        size: u32,
        cancelled: Arc<AtomicU64>,
    ) -> Result<Engine<'a>> {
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
            .with_n_ctx(NonZeroU32::new(size))
            .with_n_batch(BATCH as u32)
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
            openings: Recent(Vec::new()),
            size: size as usize,
            cancelled,
            question: 0,
            read: Pace::default(),
            written: Pace::default(),
        })
    }

    /// The question with this number, counted from 1, is being answered now.
    pub fn take(&mut self, question: u64) {
        self.question = question;
        self.read = Pace::default();
        self.written = Pace::default();
    }

    /// An error when the question in hand was cancelled.
    pub fn check(&self) -> Result<()> {
        if self.cancelled.load(Ordering::Relaxed) >= self.question {
            return Err(Refusal::Cancelled.into());
        }
        Ok(())
    }

    /// Tokens per second in this question, when there were enough to tell.
    pub fn speed(&self) -> Option<Value> {
        let read = self.read.per_second(READ_ENOUGH);
        let write = self.written.per_second(WRITE_ENOUGH);
        (read.is_some() || write.is_some()).then(|| json!({ "read": read, "write": write }))
    }

    /// How fast this computer reads and writes with this model, tried out.
    pub fn measure(&mut self) -> Result<Value> {
        let tokens = self.tokens(
            &"The rain had stopped, and the road was empty. ".repeat(60),
            true,
        );
        let tokens = &tokens[..tokens.len().min(BATCH * 2).min(self.size / 2)];
        let began = Instant::now();
        let mut batch = loop {
            self.context.clear_kv_cache();
            let batch = self.read(tokens, 0)?;
            if began.elapsed() >= MEASURE {
                break batch;
            }
        };
        let mut sampler = LlamaSampler::greedy();
        let began = Instant::now();
        for at in tokens.len()..self.size {
            self.check()?;
            let start = Instant::now();
            let token = sampler.sample(&self.context, batch.n_tokens() - 1);
            batch.clear();
            batch.add(token, at as i32, &[0], true)?;
            self.context.decode(&mut batch)?;
            self.written.add(1, start);
            if began.elapsed() >= MEASURE {
                break;
            }
        }
        Ok(json!({
            "read": self.read.per_second(1),
            "write": self.written.per_second(1),
        }))
    }

    pub fn tokens(&self, text: &str, start: bool) -> Vec<LlamaToken> {
        self.model.vocab().tokenize(text.as_bytes(), start, true)
    }

    /// Reads `tokens` into the context from position `at`; the last one is
    /// scored. Returns the batch that ends with it.
    pub fn read(&mut self, tokens: &[LlamaToken], at: usize) -> Result<LlamaBatch<'static>> {
        let last = tokens.len().saturating_sub(1);
        self.read_at(tokens, at, &[last], |_, _| {})
    }

    /// The same, scoring what follows each of `places` (in rising order).
    /// `seen` gets each with its index in the batch, while the scores are there.
    pub fn read_at(
        &mut self,
        tokens: &[LlamaToken],
        at: usize,
        places: &[usize],
        mut seen: impl FnMut(&Self, usize),
    ) -> Result<LlamaBatch<'static>> {
        if at + tokens.len() > self.size {
            return Err(Refusal::TooLong("the passage is too long").into());
        }
        let mut batch = LlamaBatch::new(BATCH, 1);
        for (n, piece) in tokens.chunks(BATCH).enumerate() {
            self.check()?;
            let from = n * BATCH;
            batch.clear();
            for (i, &token) in piece.iter().enumerate() {
                let scored = places.contains(&(from + i));
                batch.add(token, (at + from + i) as i32, &[0], scored)?;
            }
            let start = Instant::now();
            self.context.decode(&mut batch)?;
            self.read.add(piece.len(), start);
            for &place in places {
                if (from..from + piece.len()).contains(&place) {
                    seen(self, place - from);
                }
            }
        }
        Ok(batch)
    }

    /// Leaves the context holding just `text`; returns its length in tokens. It
    /// is read once and its state restored afterwards: saving and restoring
    /// works for every kind of model, also those that cannot forget only the
    /// end of what they read.
    pub fn open(&mut self, text: &str) -> Result<usize> {
        self.context.clear_kv_cache();
        if let Some(o) = self.openings.get(text) {
            self.context.state_seq_set(&o.state, 0)?;
            return Ok(o.length);
        }
        let tokens = self.tokens(text, true);
        self.read(&tokens, 0)?;
        let length = tokens.len();
        self.openings.put(text, length, || {
            let state = self.context.state_seq_get(0, LlamaStateSeqFlags::empty())?;
            Ok(Opening { length, state })
        })?;
        Ok(length)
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
        let logits = self.context.logits_ith(place as i32);
        ids.iter()
            .map(|t| logits[t.0 as usize])
            .fold(f32::NEG_INFINITY, f32::max)
    }

    /// How probable `next` is after token `place` of the last batch, as a natural
    /// logarithm.
    pub fn probability(&self, place: usize, next: LlamaToken) -> f64 {
        let logits = self.context.logits_ith(place as i32);
        let top = logits.iter().copied().fold(f32::NEG_INFINITY, f32::max);
        let sum: f64 = logits.iter().map(|s| f64::from(s - top).exp()).sum();
        f64::from(logits[next.0 as usize] - top) - sum.ln()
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
            self.check()?;
            let start = Instant::now();
            let token = sampler.sample(&self.context, batch.n_tokens() - 1);
            if self.model.vocab().is_eog(token) {
                return Ok(Some(String::from_utf8_lossy(&out).into_owned()));
            }
            out.extend(self.model.vocab().token_to_piece(token, false, None));
            if *at >= self.size {
                break;
            }
            batch.clear();
            batch.add(token, *at as i32, &[0], true)?;
            self.context.decode(&mut batch)?;
            self.written.add(1, start);
            *at += 1;
        }
        Ok(None)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_tools_are_read_once_whatever_else_is_asked_between() {
        let mut recent = Recent(Vec::new());
        let mut read = Vec::new();
        // Preparing, a doubtful comma and an instruction with its second step;
        // then AI Editing and a rewrite, and the next instruction. The lengths
        // are those of Gemma 4 E4B. The forms of diagrams are not kept.
        let instruction = [("decide", 2161), ("second", 452), ("decide", 2161)];
        let editing = [("edit", 823), ("mistakes", 534), ("style", 596)];
        let said = [("second", 452), ("decide", 2161), ("judge", 574)]
            .into_iter()
            .chain(instruction)
            .chain([("other", 2308), ("note", 55)])
            .chain(editing)
            .chain([("write", 71)])
            .chain(editing)
            .chain(instruction)
            .chain(editing);
        for (key, tokens) in said {
            if recent.get(key).is_none() {
                read.push(key);
                recent.put(key, tokens, || Ok(())).unwrap();
            }
        }
        assert_eq!(
            read,
            ["second", "decide", "judge", "other", "note", "edit", "mistakes", "style", "write",]
        );
        // The least recently used goes, not the oldest.
        recent.put("new", 500, || Ok(())).unwrap();
        assert!(recent.get("decide").is_some() && recent.get("other").is_none());
    }
}
