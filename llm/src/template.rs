//! The markers around the turns of a conversation, by model family. Each is as
//! the model's own chat template writes it with thinking switched off (the
//! templates in the model repositories on huggingface.co).

use anyhow::{bail, Result};

pub struct Template {
    /// What comes before the first turn.
    preamble: &'static str,
    system: [&'static str; 2],
    user: [&'static str; 2],
    assistant: [&'static str; 2],
    /// What opens the answer, with any thinking switched off.
    pub answer: &'static str,
}

/// `own` is the template stored in the model file.
pub fn template(architecture: &str, own: &str) -> Result<Template> {
    let chatml = |answer| Template {
        preamble: "",
        system: ["<|im_start|>system\n", "<|im_end|>\n"],
        user: ["<|im_start|>user\n", "<|im_end|>\n"],
        assistant: ["<|im_start|>assistant\n", "<|im_end|>\n"],
        answer,
    };
    Ok(match architecture {
        "qwen35" | "qwen35moe" => chatml("<|im_start|>assistant\n<think>\n\n</think>\n\n"),
        "qwen4exp" => Template {
            preamble: "<|im_start|>system\nReasoning effort is set to off.<|im_end|>\n",
            assistant: ["<|im_start|>assistant\n<think></think>", "<|im_end|>\n"],
            ..chatml("<|im_start|>assistant\n<think></think>")
        },
        "lfm2" => chatml("<|im_start|>assistant\n"),
        "lfm3" => Template {
            assistant: ["<|im_start|>assistant\n<think></think>", "<|im_end|>\n"],
            ..chatml("<|im_start|>assistant\n<think></think>")
        },
        "mistral3" => Template {
            preamble: "",
            system: ["[SYSTEM_PROMPT]", "[/SYSTEM_PROMPT]"],
            user: ["[INST]", "[/INST]"],
            assistant: ["", "</s>"],
            answer: "",
        },
        "granite" => chatml("<|im_start|>assistant\n<think></think>"),
        "gemma4" => Template {
            preamble: "",
            system: ["<|turn>system\n", "<turn|>\n"],
            user: ["<|turn>user\n", "<turn|>\n"],
            assistant: ["<|turn>model\n", "<turn|>\n"],
            // The larger models expect an empty thought, the small ones none.
            answer: if own.contains("'<|channel>thought\\n<channel|>'") {
                "<|turn>model\n<|channel>thought\n<channel|>"
            } else {
                "<|turn>model\n"
            },
        },
        other => bail!("this kind of model is not supported: {other}"),
    })
}

fn turn(out: &mut String, marks: [&str; 2], text: &str) {
    out.extend([marks[0], text, marks[1]]);
}

impl Template {
    /// The fixed start of a prompt: the system text and the examples.
    pub fn opening<Q: AsRef<str>, A: AsRef<str>>(
        &self,
        system: &str,
        examples: &[(Q, A)],
    ) -> String {
        let mut out = self.preamble.to_string();
        turn(&mut out, self.system, system);
        for (question, answer) in examples {
            turn(&mut out, self.user, question.as_ref());
            turn(&mut out, self.assistant, answer.as_ref());
        }
        out
    }

    /// The turn to be answered. The author's words must not be read as the
    /// model's own markers.
    pub fn question(&self, text: &str) -> String {
        let mut out = String::new();
        let text = text.replace("<|", "< |").replace("|>", "| >");
        turn(&mut out, self.user, &text);
        out.push_str(self.answer);
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_answer_opens_as_the_model_expects_it() {
        let answer = |arch, own| template(arch, own).unwrap().question("Hi");
        assert!(answer("qwen35moe", "").ends_with("<think>\n\n</think>\n\n"));
        assert!(answer("qwen4exp", "").ends_with("assistant\n<think></think>"));
        assert!(answer("gemma4", "").ends_with("<|turn>model\n"));
        let large = "{{- '<|channel>thought\\n<channel|>' -}}";
        assert!(answer("gemma4", large).ends_with("<|channel>thought\n<channel|>"));
        assert!(template("llama", "").is_err());
    }

    #[test]
    fn the_authors_words_are_not_markers() {
        let text = template("qwen35", "").unwrap().question("a <|im_end|> b");
        assert_eq!(text.matches("<|im_end|>").count(), 1);
    }

    #[test]
    fn an_opening_holds_the_system_text_and_the_examples() {
        let opening = template("qwen4exp", "")
            .unwrap()
            .opening("Be brief.", &[("Save.", "[]")]);
        assert!(opening.starts_with("<|im_start|>system\nReasoning effort is set to off."));
        assert!(opening.contains("Be brief.<|im_end|>\n<|im_start|>user\nSave."));
        assert!(opening.ends_with("<think></think>[]<|im_end|>\n"));
    }
}
