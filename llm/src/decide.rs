//! `decide`: which of the sentences that were heard are instructions, and which
//! calls they make. The scores of "no call" and "a call" say how sure the model
//! is; a grammar made from the tools forces the calls into shape.

use crate::{engine::Engine, prompts};
use anyhow::{anyhow, Result};
use llama_cpp_2::{
    json_schema_to_grammar,
    llama_batch::LlamaBatch,
    sampling::LlamaSampler,
    token::{logit_bias::LlamaLogitBias, LlamaToken},
};
use serde::Deserialize;
use serde_json::{json, Value};

/// How far "a call follows" must be ahead of "the list is empty" for a sentence to be carried out, and
/// to be offered: a story sentence that is carried out is the worst mistake.
#[derive(Clone, Copy, Debug, PartialEq, Deserialize)]
pub struct Margins {
    sure: f32,
    maybe: f32,
}

/// Models differ in how sure they are, so each kind has its own margins.
fn margins(architecture: &str, parameters: u64) -> Margins {
    let _ = (architecture, parameters);
    Margins {
        sure: 1.0,
        maybe: 0.0,
    }
}

/// Room for five calls with their texts.
const ANSWER: usize = 600;

#[derive(Deserialize)]
pub struct Question {
    lang: String,
    utterance: String,
    tools: Value,
    #[serde(default)]
    context: Value,
    /// The user made clear that this is an instruction.
    #[serde(default)]
    sure: bool,
    /// For measuring others than [`margins`].
    margins: Option<Margins>,
}

pub struct Decide {
    /// The first token of an empty list, and of a list with a call in it.
    none: Vec<LlamaToken>,
    some: Vec<LlamaToken>,
    /// The grammar for the tools it was last made from.
    grammar: Option<(Value, String)>,
    margins: Margins,
}

/// Where the model is about to answer for a sentence.
struct Place {
    batch: LlamaBatch<'static>,
    /// The next free position.
    at: usize,
}

impl Decide {
    pub fn new(engine: &Engine) -> Result<Decide> {
        Ok(Decide {
            none: engine.single(&["[]", "[]\n"])?,
            some: engine.single(&["[{", "[{\"", "["])?,
            grammar: None,
            margins: margins(
                &engine.model.meta_val_str("general.architecture")?,
                engine.model.n_params(),
            ),
        })
    }

    fn grammar(&mut self, tools: &Value) -> Result<String> {
        if self.grammar.as_ref().is_none_or(|(t, _)| t != tools) {
            let grammar = json_schema_to_grammar(&prompts::calls_schema(tools))
                .map_err(|_| anyhow!("the tools cannot be made into a grammar"))?;
            self.grammar = Some((tools.clone(), grammar));
        }
        let (_, grammar) = self.grammar.as_ref().ok_or_else(|| anyhow!("no grammar"))?;
        Ok(grammar.clone())
    }

    /// Writes calls. `none`: the list may stay empty.
    fn sampler(&self, engine: &Engine, grammar: &str, none: bool) -> Result<LlamaSampler> {
        let grammar = LlamaSampler::grammar(engine.model, grammar, "root")
            .map_err(|_| anyhow!("the tools make a bad grammar"))?;
        let biases: Vec<_> = self
            .none
            .iter()
            .filter(|_| !none)
            .map(|&t| LlamaLogitBias::new(t, f32::NEG_INFINITY))
            .collect();
        Ok(LlamaSampler::chain_simple([
            LlamaSampler::logit_bias(engine.model.vocab().n_tokens(), &biases),
            grammar,
            LlamaSampler::greedy(),
        ]))
    }

    /// Reads the fixed start of the prompt for these tools, so that the first
    /// question does not have to wait for it.
    pub fn prepare(&mut self, engine: &mut Engine, tools: &Value) -> Result<()> {
        self.grammar(tools)?;
        let opening = prompts::decide_system(tools);
        engine.open(&engine.template.opening(&opening, &prompts::examples(tools)))?;
        Ok(())
    }

    fn lead(&self, engine: &Engine, place: usize) -> f32 {
        engine.score(place, &self.some) - engine.score(place, &self.none)
    }

    /// The calls written from `place` on.
    fn calls(
        &self,
        engine: &mut Engine,
        place: &mut Place,
        grammar: &str,
        none: bool,
    ) -> Result<String> {
        let mut sampler = self.sampler(engine, grammar, none)?;
        let batch = std::mem::replace(&mut place.batch, LlamaBatch::new(1, 1));
        let written = engine.write(batch, &mut place.at, &mut sampler, ANSWER)?;
        // An answer that does not end is no answer: the words stay.
        Ok(written.unwrap_or_else(|| prompts::NONE.to_string()))
    }

    /// Asks about `parts` together: the lead and the calls of each.
    ///
    /// "[]" is put after every sentence that is not decided yet, because that
    /// is nearly always the answer, and one reading then does for the whole
    /// passage. Where a call is ahead instead, the model writes it, and the
    /// sentences after it are read again.
    fn ask(
        &self,
        engine: &mut Engine,
        opening: &str,
        parts: &[&str],
        q: &Question,
        grammar: &str,
        maybe: f32,
    ) -> Result<Vec<(f32, String)>> {
        let mut user = prompts::decide_user(&q.lang, parts, &q.context);
        if q.sure {
            user.push_str(prompts::SURE);
        }
        let question = engine.tokens(&engine.template.question(&user), false);
        let count = parts.len();
        let mut done: Vec<(f32, String)> = Vec::new();
        let mut start = engine.open(opening)?;
        let mut tokens = question.clone();
        while done.len() < count {
            let mut places = Vec::new();
            for i in done.len()..count {
                let mut line = prompts::number(i, count);
                if i > done.len() {
                    line.insert_str(0, prompts::NONE);
                }
                tokens.extend(engine.tokens(&line, false));
                places.push(tokens.len() - 1);
            }
            let batch = engine.read_at(&tokens, start, &places)?;
            let mut place = Place {
                batch,
                at: start + tokens.len(),
            };
            let first = done.len();
            for i in first..count {
                let lead = self.lead(engine, places[i - first]);
                if lead <= maybe {
                    done.push((lead, prompts::NONE.to_string()));
                    continue;
                }
                if i + 1 < count {
                    // Back to where the answer for this sentence starts.
                    let mut back = question.clone();
                    let answers: String = done
                        .iter()
                        .enumerate()
                        .map(|(i, (_, calls))| prompts::number(i, count) + calls)
                        .collect();
                    let answers = answers + &prompts::number(i, count);
                    back.extend(engine.tokens(&answers, false));
                    let at = engine.open(opening)?;
                    place.batch = engine.read(&back, at)?;
                    place.at = at + back.len();
                }
                let calls = self.calls(engine, &mut place, grammar, q.sure)?;
                done.push((lead, calls));
                break;
            }
            start = place.at;
            tokens.clear();
        }
        Ok(done)
    }

    /// `{"parts": [...]}` as the page gets them, each instruction with `lead`,
    /// how far a call was ahead of none.
    pub fn answer(&mut self, engine: &mut Engine, q: &Question) -> Result<Value> {
        // Made first: a grammar that cannot be built must not cost a long read.
        let grammar = self.grammar(&q.tools)?;
        let limits = q.margins.unwrap_or(self.margins);
        let system = prompts::decide_system(&q.tools);
        let opening = engine
            .template
            .opening(&system, &prompts::examples(&q.tools));
        let read = |calls: &str| -> Value {
            serde_json::from_str(calls).unwrap_or_else(|_| json!([]))
        };
        if q.sure {
            let whole = [q.utterance.trim()];
            let all = f32::NEG_INFINITY;
            let found = self.ask(engine, &opening, &whole, q, &grammar, all)?;
            return Ok(json!({ "parts": [
                { "heard": whole[0], "calls": read(&found[0].1), "lead": found[0].0 }
            ] }));
        }
        let sentences = prompts::sentences(&q.utterance);
        if sentences.is_empty() {
            return Ok(json!({ "parts": [], "leads": [] }));
        }
        let found = self.ask(engine, &opening, &sentences, q, &grammar, limits.maybe)?;
        let mut parts = Vec::new();
        let mut from = 0;
        while from < sentences.len() {
            let is_call = |i: usize| found[i].0 > limits.maybe;
            let to = (from..sentences.len())
                .take_while(|&i| is_call(i) == is_call(from))
                .last()
                .unwrap_or(from);
            let words = sentences[from..=to].join(" ");
            let (mut lead, mut calls) = found[from].clone();
            if is_call(from) && to > from {
                // "Delete the last sentence. No, the last two." is one wish.
                (lead, calls) = self
                    .ask(engine, &opening, &[&words], q, &grammar, limits.maybe)?
                    .remove(0);
            }
            parts.push(if lead <= limits.maybe {
                json!({ "text": words })
            } else if lead > limits.sure {
                json!({ "heard": words, "calls": read(&calls), "lead": lead })
            } else {
                json!({ "text": words, "maybe": read(&calls), "lead": lead })
            });
            from = to + 1;
        }
        let leads: Vec<f32> = found.iter().map(|(lead, _)| *lead).collect();
        Ok(json!({ "parts": parts, "leads": leads }))
    }
}
