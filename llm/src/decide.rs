//! `decide`: whether what was heard is an instruction, and which calls it makes.
//! A grammar made from the tools forces the answer into shape.

use crate::{engine::Engine, prompts};
use anyhow::{anyhow, Result};
use llama_cpp_2::{
    json_schema_to_grammar,
    sampling::LlamaSampler,
    token::{logit_bias::LlamaLogitBias, LlamaToken},
};
use serde::Deserialize;
use serde_json::{json, Value};

/// How far "a call follows" must be ahead of "the list ends here": a story
/// sentence that is carried out is the worst mistake. Models differ in how sure
/// they are, so each kind has its own, the lowest that carried out no story
/// sentence of the tuning set (experiments/assistant/RESULTS.md).
fn clearly(architecture: &str, parameters: u64) -> f32 {
    match architecture {
        "gemma4" => 5.2,
        // The small Qwen models lean towards dictation by themselves.
        "qwen35" if parameters < 3_000_000_000 => 0.0,
        _ => 1.0,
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
    /// For measuring other margins than [`clearly`].
    margin: Option<f32>,
}

pub struct Decide {
    /// The first token of an empty list, and of a list with a call in it.
    none: Vec<LlamaToken>,
    some: Vec<LlamaToken>,
    /// The grammar for the tools it was last made from.
    grammar: Option<(Value, String)>,
    clearly: f32,
}

impl Decide {
    pub fn new(engine: &Engine) -> Result<Decide> {
        Ok(Decide {
            none: engine.single(&["[]"])?,
            some: engine.single(&["[{", "[{\"", "["])?,
            grammar: None,
            clearly: clearly(
                &engine.model.meta_val_str("general.architecture")?,
                engine.model.n_params(),
            ),
        })
    }

    fn grammar(&mut self, engine: &Engine, tools: &Value) -> Result<LlamaSampler> {
        if self.grammar.as_ref().is_none_or(|(t, _)| t != tools) {
            let grammar = json_schema_to_grammar(&prompts::calls_schema(tools))
                .map_err(|_| anyhow!("the tools cannot be made into a grammar"))?;
            self.grammar = Some((tools.clone(), grammar));
        }
        let (_, grammar) = self.grammar.as_ref().ok_or_else(|| anyhow!("no grammar"))?;
        let grammar = LlamaSampler::grammar(engine.model, grammar, "root")
            .map_err(|_| anyhow!("the tools make a bad grammar"))?;
        // The choice between no call and some is made on the scores below.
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

    /// Reads the fixed start of the prompt for these tools, so that the first
    /// question does not have to wait for it.
    pub fn prepare(&mut self, engine: &mut Engine, tools: &Value) -> Result<()> {
        self.grammar(engine, tools)?;
        let opening = prompts::decide_system(tools);
        engine.open(&engine.template.opening(&opening, &prompts::examples(tools)))?;
        Ok(())
    }

    /// `{"calls": [...], "lead": how far a call was ahead of none}`.
    pub fn answer(&mut self, engine: &mut Engine, q: &Question) -> Result<Value> {
        // Made first: a grammar that cannot be built must not cost a long read.
        let mut sampler = self.grammar(engine, &q.tools)?;
        let system = prompts::decide_system(&q.tools);
        let examples = prompts::examples(&q.tools);
        let at = engine.open(&engine.template.opening(&system, &examples))?;
        let text = prompts::decide_user(&q.lang, &q.utterance, &q.context);
        let tokens = engine.tokens(&engine.template.question(&text), false);
        let batch = engine.read(&tokens, at)?;
        let lead = engine.score(&batch, &self.some) - engine.score(&batch, &self.none);
        let mut calls = json!([]);
        if lead > q.margin.unwrap_or(self.clearly) {
            let end = at + tokens.len();
            // An answer that does not end is no answer: the words stay.
            if let Some(answer) = engine.write(batch, end, &mut sampler, ANSWER)? {
                calls = serde_json::from_str(&answer).unwrap_or(calls);
            }
        }
        Ok(json!({ "calls": calls, "lead": lead }))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_tools_make_a_grammar_that_names_the_tool_first() {
        let tools: Value =
            serde_json::from_str(include_str!("../../experiments/assistant/tools.json")).unwrap();
        let grammar = json_schema_to_grammar(&prompts::calls_schema(&tools)).unwrap();
        assert!(grammar.contains("root ::= \"[\""), "{grammar}");
        for name in ["delete", "compose", "set_language"] {
            assert!(grammar.contains(name), "{name}");
        }
        // Each call is written as its name, then its arguments.
        let call = grammar
            .lines()
            .find(|l| l.starts_with("item-0 ::="))
            .unwrap();
        assert!(
            call.find("tool-kv").unwrap() < call.find("args-kv").unwrap(),
            "{call}"
        );
    }

    #[test]
    fn each_kind_of_model_has_its_margin() {
        assert_eq!(clearly("qwen35", 1_900_000_000), 0.0);
        assert_eq!(clearly("qwen35", 4_200_000_000), 1.0);
        assert_eq!(clearly("gemma4", 4_400_000_000), 5.2);
    }
}
