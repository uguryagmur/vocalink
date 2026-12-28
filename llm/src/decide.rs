//! `decide`: which of the sentences that were heard are instructions, and which
//! calls they make. The scores of "no call" and "a call" say how sure the model
//! is; a grammar made from the tools forces the calls into shape.

use crate::{engine::Engine, prompts};
use anyhow::{anyhow, Result};
use llama_cpp_2::{
    json_schema_to_grammar,
    sampling::LlamaSampler,
    token::{logit_bias::LlamaLogitBias, LlamaToken},
};
use serde::Deserialize;
use serde_json::{json, Value};

/// How far "a call follows" must be ahead of "the list is empty" for a sentence to be carried out, and
/// to be offered: a story sentence that is carried out is the worst mistake.
#[derive(Clone, Copy, Debug, PartialEq, Deserialize)]
pub struct Margins {
    /// Below this the first question alone settles that it is text.
    first: f32,
    maybe: f32,
    sure: f32,
}

/// Models differ in how sure they are, so each kind has its own margins.
fn margins(architecture: &str, parameters: u64) -> Margins {
    let _ = (architecture, parameters);
    Margins {
        first: -3.0,
        maybe: 0.0,
        sure: 1.0,
    }
}

/// How much the second question counts beside the first.
const SECOND: f32 = 0.5;

/// A sentence after an instruction is taken as going on with it only when the
/// first question says so by this much.
const CORRECTION: f32 = 1.0;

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
    /// The answers to the second question.
    app: Vec<LlamaToken>,
    book: Vec<LlamaToken>,
    /// The grammar for the tools it was last made from.
    grammar: Option<(Value, String)>,
    margins: Margins,
}

impl Decide {
    pub fn new(engine: &Engine) -> Result<Decide> {
        Ok(Decide {
            none: engine.single(&["[]", "[]\n"])?,
            some: engine.single(&["[{", "[{\"", "["])?,
            app: engine.single(&["app", "App"])?,
            book: engine.single(&["book", "Book"])?,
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

    /// Writes at least one call.
    fn sampler(&self, engine: &Engine, grammar: &str) -> Result<LlamaSampler> {
        let grammar = LlamaSampler::grammar(engine.model, grammar, "root")
            .map_err(|_| anyhow!("the tools make a bad grammar"))?;
        let biases: Vec<_> = self
            .none
            .iter()
            .map(|&t| LlamaLogitBias::new(t, f32::NEG_INFINITY))
            .collect();
        Ok(LlamaSampler::chain_simple([
            LlamaSampler::logit_bias(engine.model.vocab().n_tokens(), &biases),
            grammar,
            LlamaSampler::greedy(),
        ]))
    }

    /// Reads the fixed starts of both questions, so that the first passage does
    /// not have to wait for it.
    pub fn prepare(&mut self, engine: &mut Engine, tools: &Value) -> Result<()> {
        self.grammar(tools)?;
        engine.open(&second_opening(engine))?;
        engine.open(&decide_opening(engine, tools))?;
        Ok(())
    }

    /// How far "a call" is ahead of "no call" for each of `sentences`, read
    /// together. "[]" is put after each, because that is nearly always the
    /// answer: one reading then does for the whole passage.
    fn leads(
        &self,
        engine: &mut Engine,
        opening: &str,
        sentences: &[&str],
        q: &Question,
    ) -> Result<Vec<f32>> {
        let user = prompts::decide_user(&q.lang, sentences, &q.context);
        let mut tokens = engine.tokens(&engine.template.question(&user), false);
        let mut places = Vec::new();
        for i in 0..sentences.len() {
            let mut line = prompts::number(i, sentences.len());
            if i > 0 {
                line.insert_str(0, prompts::NONE);
            }
            tokens.extend(engine.tokens(&line, false));
            places.push(tokens.len() - 1);
        }
        let start = engine.open(opening)?;
        engine.read_at(&tokens, start, &places)?;
        Ok(places
            .iter()
            .map(|&p| engine.score(p, &self.some) - engine.score(p, &self.none))
            .collect())
    }

    /// The second question, without the tools: how far "app" is ahead of "book".
    fn second(&self, engine: &mut Engine, words: &str) -> Result<f32> {
        let start = engine.open(&second_opening(engine))?;
        let user = prompts::second_user(words);
        let tokens = engine.tokens(&engine.template.question(&user), false);
        engine.read(&tokens, start)?;
        let last = tokens.len() - 1;
        Ok(engine.score(last, &self.app) - engine.score(last, &self.book))
    }

    /// The calls that `words` ask for. `before`: what was said just before.
    fn calls(
        &mut self,
        engine: &mut Engine,
        opening: &str,
        words: &str,
        before: &str,
        q: &Question,
    ) -> Result<Value> {
        let grammar = self.grammar(&q.tools)?;
        let mut context = q.context.clone();
        if !before.is_empty() {
            let text = context["before"].as_str().unwrap_or_default();
            let text = format!("{} {before}", text.trim_end());
            if !context.is_object() {
                context = json!({});
            }
            context["before"] = json!(text);
        }
        let mut user = prompts::decide_user(&q.lang, &[words], &context);
        if q.sure {
            user.push_str(prompts::SURE);
        }
        let tokens = engine.tokens(&engine.template.question(&user), false);
        let mut at = engine.open(opening)?;
        let batch = engine.read(&tokens, at)?;
        at += tokens.len();
        let mut sampler = self.sampler(engine, &grammar)?;
        // An answer that does not end is no answer: the words stay.
        let calls = engine.write(batch, &mut at, &mut sampler, ANSWER)?;
        Ok(calls
            .and_then(|calls| serde_json::from_str(&calls).ok())
            .unwrap_or_else(|| json!([])))
    }

    /// `{"parts": [...]}` as the page gets them, each instruction with `score`,
    /// how sure the model was.
    pub fn answer(&mut self, engine: &mut Engine, q: &Question) -> Result<Value> {
        // Made first: a grammar that cannot be built must not cost a long read.
        self.grammar(&q.tools)?;
        let opening = decide_opening(engine, &q.tools);
        if q.sure {
            let words = q.utterance.trim();
            let calls = self.calls(engine, &opening, words, "", q)?;
            return Ok(json!({ "parts": [{ "heard": words, "calls": calls }] }));
        }
        let sentences = prompts::sentences(&q.utterance);
        if sentences.is_empty() {
            return Ok(json!({ "parts": [], "scores": [] }));
        }
        let limits = q.margins.unwrap_or(self.margins);
        let leads = self.leads(engine, &opening, &sentences, q)?;
        let mut scores: Vec<f32> = Vec::new();
        for (i, &lead) in leads.iter().enumerate() {
            let follows = i > 0 && scores[i - 1] > limits.maybe && lead > CORRECTION;
            scores.push(if lead < limits.first {
                f32::NEG_INFINITY
            } else if follows {
                // "Delete the last sentence. No, the last two." is one wish.
                let both = format!("{} {}", sentences[i - 1], sentences[i]);
                lead + SECOND * self.second(engine, &both)?
            } else {
                lead + SECOND * self.second(engine, sentences[i])?
            });
        }
        let mut parts = Vec::new();
        let mut from = 0;
        while from < sentences.len() {
            let is_call = |i: usize| scores[i] > limits.maybe;
            let to = (from..sentences.len())
                .take_while(|&i| is_call(i) == is_call(from))
                .last()
                .unwrap_or(from);
            let words = sentences[from..=to].join(" ");
            let score = scores[from..=to].iter().copied().fold(f32::INFINITY, f32::min);
            parts.push(if !is_call(from) {
                json!({ "text": words })
            } else {
                let calls = self.calls(engine, &opening, &words, &sentences[..from].join(" "), q)?;
                if score > limits.sure {
                    json!({ "heard": words, "calls": calls, "score": score })
                } else {
                    json!({ "text": words, "maybe": calls, "score": score })
                }
            });
            from = to + 1;
        }
        Ok(json!({ "parts": parts, "leads": leads, "scores": scores }))
    }
}

/// The fixed starts of the two questions.
fn decide_opening(engine: &Engine, tools: &Value) -> String {
    engine
        .template
        .opening(&prompts::decide_system(tools), &prompts::examples(tools))
}

fn second_opening(engine: &Engine) -> String {
    engine
        .template
        .opening(prompts::SECOND, &prompts::second_examples())
}
