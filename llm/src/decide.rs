//! `decide`: which of the sentences that were heard are instructions, and which
//! calls they make. The scores of "no call" and "a call" say how sure the model
//! is; a grammar made from the tools forces the calls into shape.

use crate::{
    engine::{Engine, Refusal},
    prompts,
};
use anyhow::{anyhow, Result};
use llama_cpp_2::{
    json_schema_to_grammar,
    sampling::LlamaSampler,
    token::{logit_bias::LlamaLogitBias, LlamaToken},
};
use serde::Deserialize;
use serde_json::{json, Value};

/// How far "a call follows" must be ahead of "the list is empty". A story
/// sentence that is carried out is the worst mistake, one that is offered on a
/// card costs a glance.
#[derive(Clone, Copy, Debug, PartialEq, Deserialize)]
pub struct Margins {
    /// Below this the first question alone settles that it is text.
    first: f32,
    /// Above this, with both questions, it is offered.
    maybe: f32,
    /// Above this it is carried out.
    sure: f32,
}

const fn limits(first: f32, maybe: f32, sure: f32) -> Margins {
    Margins { first, maybe, sure }
}

/// Models differ in how sure they are of themselves: architecture, up to how
/// many billion parameters, margins, and whether it is told of `other_command`
/// among the tools. That makes it surer of the instructions which need it, but may
/// also move the scores of stories: only for a model measured so. The others hear
/// of it after they were scored, so that nothing more of a story is carried out.
/// Chosen on the tuning cases, see
/// experiments/assistant/RESULTS.md.
const MARGINS: &[(&str, f64, Margins, bool)] = &[
    // Stories that sound like orders got up to 5.8, as much as many instructions:
    // it does little by itself and offers the rest.
    ("gemma4", 5.0, limits(-3.0, 0.0, 6.0), false),
    // Such stories got up to 7.2 ("Rule three for young writers: Cut every
    // adverb"), three of four instructions more.
    ("gemma4", 9.0, limits(-3.0, 1.0, 8.0), true),
    // The same, with more room: stories up to 2.9, instructions from 7.5.
    ("gemma4", 30.0, limits(-3.0, 1.0, 5.0), false),
    // Mixes both up between -0.5 and 0.5.
    ("qwen35", 3.0, limits(-4.0, 0.5, 1.0), false),
    // Careful: hardly an instruction gets less than -1, but stories got up to 2.9.
    ("qwen35", 6.0, limits(-3.0, -1.0, 3.0), false),
    // One story of the tuning cases got more than 3, all others less than 0.5.
    ("qwen35", 10.0, limits(-3.0, -1.0, 2.0), false),
    // Very sure of itself, also when wrong: stories up to 6.9, most instructions more.
    ("qwen4exp", f64::MAX, limits(-3.0, 0.0, 7.0), false),
];

/// For a model nobody measured: it offers much and carries out little.
const UNKNOWN: Margins = limits(-3.0, 0.0, 8.0);

fn margins(architecture: &str, parameters: u64) -> (Margins, bool) {
    let billions = parameters as f64 / 1e9;
    MARGINS
        .iter()
        .find(|(name, most, ..)| *name == architecture && billions <= *most)
        .map_or((UNKNOWN, false), |(.., margins, told)| (*margins, *told))
}

/// How much the second question counts beside the first.
const SECOND: f32 = 0.5;

/// A sentence after an instruction is taken as going on with it only when the
/// first question says so by this much. Such a sentence is never carried out on
/// the strength of the one before: "Start a new document. Chapter one."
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
    /// The second step: `tools` are the other functions, one of which is meant.
    #[serde(default)]
    other: bool,
    /// What the first step took for the wish, and what is open and chosen now.
    #[serde(default)]
    what: String,
    #[serde(default)]
    state: String,
    /// For measuring with others than the table's.
    margins: Option<Margins>,
}

pub struct Decide {
    /// The first token of an empty list, and of a list with a call in it.
    none: Vec<LlamaToken>,
    some: Vec<LlamaToken>,
    /// The answers to the second question.
    app: Vec<LlamaToken>,
    book: Vec<LlamaToken>,
    /// The grammars for the tools they were last made from: of the first step and
    /// of the second.
    grammars: [Option<(Value, String)>; 2],
    margins: Margins,
    /// `other_command` is among the tools of the opening.
    told: bool,
}

impl Decide {
    pub fn new(engine: &Engine) -> Result<Decide> {
        let (margins, told) = margins(
            &engine.model.meta_val_str("general.architecture")?,
            engine.model.n_params(),
        );
        Ok(Decide {
            none: engine.single(&["[]", "[]\n"])?,
            some: engine.single(&["[{", "[{\"", "["])?,
            app: engine.single(&["app", "App"])?,
            book: engine.single(&["book", "Book"])?,
            grammars: [None, None],
            margins,
            told,
        })
    }

    fn grammar(&mut self, tools: &Value, other: bool) -> Result<String> {
        let kept = &mut self.grammars[usize::from(other)];
        if kept.as_ref().is_none_or(|(t, _)| t != tools) {
            let grammar = json_schema_to_grammar(&prompts::calls_schema(tools))
                .map_err(|_| Refusal::Other("the tools cannot be made into a grammar"))?;
            *kept = Some((tools.clone(), grammar));
        }
        let (_, grammar) = kept.as_ref().ok_or_else(|| anyhow!("no grammar"))?;
        Ok(grammar.clone())
    }

    /// The fixed start of the first question.
    fn opening(&self, engine: &Engine, tools: &Value) -> String {
        let shown = if self.told {
            tools.clone()
        } else {
            prompts::without_other(tools)
        };
        engine
            .template
            .opening(&prompts::decide_system(&shown), &prompts::examples(&shown))
    }

    /// Writes at least one call.
    fn sampler(&self, engine: &Engine, grammar: &str) -> Result<LlamaSampler> {
        let grammar = LlamaSampler::grammar(engine.model, grammar, "root")
            .map_err(|_| Refusal::Other("the tools make a bad grammar"))?;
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
        self.grammar(tools, false)?;
        engine.open(&second_opening(engine))?;
        engine.open(&self.opening(engine, tools))?;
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
        if start + tokens.len() > engine.size && sentences.len() > 1 {
            // A long passage is read in halves.
            let (first, rest) = sentences.split_at(sentences.len() / 2);
            let mut leads = self.leads(engine, opening, first, q)?;
            leads.extend(self.leads(engine, opening, rest, q)?);
            return Ok(leads);
        }
        let mut leads = Vec::with_capacity(places.len());
        engine.read_at(&tokens, start, &places, |engine, p| {
            leads.push(engine.score(p, &self.some) - engine.score(p, &self.none));
        })?;
        Ok(leads)
    }

    /// The second question, without the tools: how far "app" is ahead of "book".
    fn second(&self, engine: &mut Engine, words: &str) -> Result<f32> {
        let start = engine.open(&second_opening(engine))?;
        let user = prompts::second_user(words);
        let tokens = engine.tokens(&engine.template.question(&user), false);
        let batch = engine.read(&tokens, start)?;
        let last = batch.n_tokens() as usize - 1;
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
        if !self.told {
            user.push_str(&prompts::also(&q.tools));
        }
        self.write(engine, opening, &user, q)
    }

    /// The calls written in answer to `user`.
    fn write(
        &mut self,
        engine: &mut Engine,
        opening: &str,
        user: &str,
        q: &Question,
    ) -> Result<Value> {
        let grammar = self.grammar(&q.tools, q.other)?;
        let tokens = engine.tokens(&engine.template.question(user), false);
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
        if q.other {
            let words = q.utterance.trim();
            let system = prompts::other_system(&q.tools);
            let opening = engine
                .template
                .opening(&system, &prompts::other_examples(&q.tools));
            let user = prompts::other_user(&q.lang, words, &q.what, &q.state);
            let calls = self.write(engine, &opening, &user, q)?;
            return Ok(json!({ "parts": [{ "heard": words, "calls": calls }] }));
        }
        // Made first: a grammar that cannot be built must not cost a long read.
        self.grammar(&q.tools, false)?;
        let opening = self.opening(engine, &q.tools);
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
        let scores = scores(&leads, limits, |from, to| {
            self.second(engine, &sentences[from..=to].join(" "))
        })?;
        let mut parts = Vec::new();
        for (from, to, score) in runs(&scores, limits) {
            let said = prompts::joined(&sentences[from..=to]);
            let Some(score) = score else {
                parts.push(json!({ "text": said }));
                continue;
            };
            let words = sentences[from..=to].join(" ");
            let before = sentences[..from].join(" ");
            let calls = self.calls(engine, &opening, &words, &before, q)?;
            parts.push(if score > limits.sure {
                json!({ "heard": said, "calls": calls, "score": score })
            } else {
                json!({ "text": said, "maybe": calls, "score": score })
            });
        }
        Ok(json!({ "parts": parts, "leads": leads, "scores": scores }))
    }
}

/// Both questions together, for each sentence. `second(from, to)` asks the second
/// one about these sentences: not at all for what the first took for text, so
/// that plain dictation costs one reading. A sentence that goes on with an
/// instruction and is not sure by itself is asked about with it too, and is at
/// most offered: it may be the story's next line.
fn scores(
    leads: &[f32],
    limits: Margins,
    mut second: impl FnMut(usize, usize) -> Result<f32>,
) -> Result<Vec<f32>> {
    let mut scores: Vec<f32> = Vec::with_capacity(leads.len());
    for (i, &lead) in leads.iter().enumerate() {
        // "Delete the last sentence. No, the last two." is one wish.
        let follows = i > 0 && scores[i - 1] > limits.maybe && lead > CORRECTION;
        if lead < limits.first {
            scores.push(f32::NEG_INFINITY);
            continue;
        }
        let mut score = lead + SECOND * second(i, i)?;
        if follows && score <= limits.sure {
            score = (lead + SECOND * second(i - 1, i)?).min(limits.sure);
        }
        scores.push(score);
    }
    Ok(scores)
}

/// Neighbouring sentences of the same kind, as (first, last, score): no score for
/// text, else the lowest, because what is carried out is all of them.
fn runs(scores: &[f32], limits: Margins) -> Vec<(usize, usize, Option<f32>)> {
    let mut runs: Vec<(usize, usize, Option<f32>)> = Vec::new();
    for (i, &score) in scores.iter().enumerate() {
        let score = (score > limits.maybe).then_some(score);
        match (runs.last_mut(), score) {
            (Some((_, to, None)), None) => *to = i,
            (Some((_, to, Some(lowest))), Some(score)) => {
                *to = i;
                *lowest = lowest.min(score);
            }
            _ => runs.push((i, i, score)),
        }
    }
    runs
}

/// The fixed start of the second question.
fn second_opening(engine: &Engine) -> String {
    engine
        .template
        .opening(prompts::SECOND, &prompts::second_examples())
}

#[cfg(test)]
mod tests {
    use super::*;
    use anyhow::bail;

    const LIMITS: Margins = limits(-3.0, 0.0, 2.0);

    #[test]
    fn the_second_question_is_asked_at_most_once_for_a_sentence() {
        let mut asked = Vec::new();
        let leads = [-9.0, 4.0, 3.0, -4.0, 0.5];
        let found = scores(&leads, LIMITS, |from, to| {
            asked.push((from, to));
            Ok(2.0)
        });
        let story = f32::NEG_INFINITY;
        assert_eq!(found.unwrap(), [story, 5.0, 4.0, story, 1.5]);
        // The third goes on with the second and is sure by itself.
        assert_eq!(asked, [(1, 1), (2, 2), (4, 4)]);
        // Plain dictation, however long: never.
        let plain = scores(&[-9.0; 80], LIMITS, |_, _| bail!("asked"));
        assert_eq!(plain.unwrap().len(), 80);
    }

    #[test]
    fn a_sentence_that_only_follows_an_instruction_is_at_most_offered() {
        // "Start a new document. Chapter one.": alone the second is book text.
        let found = scores(&[14.0, 1.2], LIMITS, |from, to| {
            Ok(match (from, to) {
                (0, 0) => 8.0,
                (1, 1) => -4.0,
                _ => 12.0,
            })
        })
        .unwrap();
        assert_eq!(found, [18.0, LIMITS.sure]);
        // So the whole run is offered and nothing is carried out.
        assert_eq!(runs(&found, LIMITS), [(0, 1, Some(LIMITS.sure))]);
    }

    #[test]
    fn every_sentence_is_in_exactly_one_part() {
        for scores in [
            vec![-9.0, -1.0, 5.0, 1.0, -9.0],
            vec![5.0],
            vec![0.0, 0.0],
            vec![1.0, -9.0, 1.0, -9.0],
        ] {
            let runs = runs(&scores, LIMITS);
            let covered: Vec<usize> = runs.iter().flat_map(|(a, b, _)| *a..=*b).collect();
            assert_eq!(covered, (0..scores.len()).collect::<Vec<_>>());
        }
        // One doubtful sentence makes the whole run doubtful.
        let found = runs(&[-9.0, 5.0, 1.0], LIMITS);
        assert_eq!(found, [(0, 0, None), (1, 2, Some(1.0))]);
    }

    #[test]
    fn each_model_has_its_margins() {
        for (_, _, m, _) in MARGINS {
            assert!(m.first <= m.maybe && m.maybe <= m.sure, "{m:?}");
        }
        assert_ne!(
            margins("gemma4", 4_600_000_000),
            margins("gemma4", 7_500_000_000)
        );
        assert_eq!(margins("gemma4", 90_000_000_000), (UNKNOWN, false));
        assert_eq!(margins("other", 1), (UNKNOWN, false));
    }
}
