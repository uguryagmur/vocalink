//! What the model is asked, and what comes back.

use super::{
    check::{Asked, Found, KINDS, WHY},
    rules::{Level, Ruleset},
    text::{after, around, before},
};
use crate::assistant::{Assistant, Job};
use anyhow::{Context, Result};
use serde_json::{json, Value};
use std::path::Path;

/// How far, in both orders, the changed version has to be ahead of every other
/// answer. Chosen on experiments/editing/tune.txt.
const CLEARLY: f64 = 1.0;
/// Characters shown on each side of a change at the second look.
const SHOWN: usize = 250;
/// Characters of the text before a piece.
const BEFORE: usize = 400;

/// The model and the piece of work it is asked for.
pub struct Reader<'a> {
    pub assistant: &'a Assistant,
    pub model: &'a Path,
    pub job: &'a Job,
}

/// A piece with what the model has to know about it.
pub struct Piece<'a> {
    /// In English: "German".
    pub language: &'a str,
    pub notes: String,
    /// What happens before it, for `thorough`.
    pub story: String,
    /// The end of the text before it.
    pub before: &'a str,
    pub paragraphs: Vec<&'a str>,
}

/// The fixed start of the first question, also shown in `prompt.md`.
pub fn brief(rules: &Ruleset, wish: &str) -> String {
    let mut text = rules.text.clone();
    if !wish.is_empty() {
        text.push_str("\n\nThe author asks this time: ");
        text.push_str(wish);
    }
    include_str!("words/propose.txt")
        .replace("{level}", rules.level.told())
        // Last, so that nothing in the user's own words is replaced.
        .replace("{rules}", &text)
}

fn examples() -> Vec<(String, String)> {
    let all: Vec<Value> =
        serde_json::from_str(include_str!("words/examples.json")).unwrap_or_default();
    let answer = |e: &Value| json!({ "changes": e["changes"] }).to_string();
    all.iter()
        .map(|e| (e["text"].as_str().unwrap_or_default().into(), answer(e)))
        .collect()
}

fn form(paragraphs: usize) -> Value {
    let text = |most: usize| json!({ "type": "string", "maxLength": most });
    let change = json!({
        "at": { "type": "integer", "minimum": 1, "maximum": paragraphs },
        "is": text(400),
        "kind": { "enum": KINDS },
        "should": text(400),
        "why": text(WHY),
    });
    json!({
        "type": "object",
        "properties": { "changes": { "type": "array", "maxItems": 20, "items": {
            "type": "object", "properties": change, "additionalProperties": false,
            "required": ["at", "is", "kind", "should", "why"],
        } } },
        "required": ["changes"],
        "additionalProperties": false,
    })
}

fn question(piece: &Piece) -> String {
    let mut out = format!("Language: {0}. Write each \"why\" in {0}.", piece.language);
    for part in [&piece.notes, &piece.story] {
        if !part.is_empty() {
            out.push('\n');
            out.push_str(part);
        }
    }
    let end = before(piece.before, piece.before.len(), BEFORE);
    if !end.trim().is_empty() {
        out.push_str("\nThe text before this, only so that you understand it: …");
        out.push_str(end.trim());
    }
    for (i, paragraph) in piece.paragraphs.iter().enumerate() {
        out.push_str(&format!("\n\n[{}] {}", i + 1, paragraph.trim()));
    }
    out
}

impl Reader<'_> {
    /// The changes the model wants in a piece.
    pub fn propose(&self, brief: &str, piece: &Piece) -> Result<Vec<Asked>> {
        let question = json!({
            "op": "edit",
            "instruction": brief,
            "examples": examples(),
            "text": question(piece),
            "schema": form(piece.paragraphs.len()),
        });
        let mut reply = self.assistant.ask(self.model, question, self.job)?;
        let changes = reply["value"]["changes"].take();
        serde_json::from_value(changes).context("it gave no list of changes")
    }

    /// Whether the change is clearly better. The model sees both versions
    /// without being told which is the author's, in both orders.
    pub fn agrees(&self, text: &str, change: &Found, level: Level) -> Result<bool> {
        let instruction = match level {
            Level::Mistakes => include_str!("words/choose_mistakes.txt"),
            Level::Light | Level::Free => include_str!("words/choose_style.txt"),
        };
        let examples: Value = serde_json::from_str(include_str!("words/choose_examples.json"))?;
        let old = &text[change.place.clone()];
        let shown = around(text, &change.place, SHOWN);
        let (left, right) = (
            &text[shown.start..change.place.start],
            &text[change.place.end..shown.end],
        );
        let near = |words: &str| {
            let start = last_words(left, 3);
            format!("“{start}{words}{}”", first_words(right, 3))
        };
        let versus = |a: &str, b: &str| {
            format!(
                "A: {left}{a}{right}\n\nB: {left}{b}{right}\n\nThe difference: A has {}, B has {}.",
                near(a),
                near(b)
            )
        };
        let question = json!({
            "op": "choose",
            "instruction": instruction,
            "examples": examples,
            "texts": [versus(old, &change.new), versus(&change.new, old)],
            "options": ["A", "B", "C"],
        });
        let reply = self.assistant.ask(self.model, question, self.job)?;
        let scores: Vec<[f64; 3]> = serde_json::from_value(reply["scores"].clone())
            .context("it gave no answer about a change")?;
        let [first, second] = scores[..] else {
            anyhow::bail!("it gave no answer about a change");
        };
        let ahead = |s: [f64; 3], new: usize, old: usize| s[new] - s[old].max(s[2]);
        Ok(ahead(first, 1, 0) > CLEARLY && ahead(second, 0, 1) > CLEARLY)
    }

    /// One or two sentences on what happens in a piece, for `thorough`.
    pub fn tell(&self, language: &str, text: &str) -> Result<String> {
        let question = json!({
            "op": "edit",
            "instruction": format!(
                "You read a piece of a longer text. Say in at most thirty words who does what \
                 in it, or what it says, as a note for an editor. Only what stands there. \
                 Use the names as they are. Write in {language}."
            ),
            "text": text,
            "schema": {
                "type": "object",
                "properties": { "note": { "type": "string", "maxLength": 300 } },
                "required": ["note"],
                "additionalProperties": false,
            },
        });
        let reply = self.assistant.ask(self.model, question, self.job)?;
        let note = reply["value"]["note"].as_str();
        Ok(note.context("it gave no note")?.trim().to_string())
    }
}

fn last_words(text: &str, count: usize) -> &str {
    let spaces = text.trim_end().match_indices(' ').rev().nth(count - 1);
    let start = spaces.map_or(0, |(i, _)| i + 1);
    // Languages without spaces.
    before(&text[start..], text.len() - start, 60)
}

fn first_words(text: &str, count: usize) -> &str {
    let skip = text.len() - text.trim_start().len();
    let spaces = text
        .match_indices(' ')
        .filter(|(i, _)| *i >= skip)
        .nth(count - 1);
    after(&text[..spaces.map_or(text.len(), |(i, _)| i)], 0, 60)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_brief_holds_the_rules_and_the_wish() {
        let rules = Ruleset {
            id: "x".into(),
            name: "x".into(),
            about: String::new(),
            text: "Only commas. {level}".into(),
            level: Level::Mistakes,
        };
        let brief = brief(&rules, "Watch the tenses.");
        assert!(brief.contains("Only commas. {level}") && brief.contains("Watch the tenses."));
        assert!(brief.contains(Level::Mistakes.told()) && !brief.contains("{rules}"));
        assert_eq!(examples().len(), 3);
    }

    #[test]
    fn a_question_shows_numbered_paragraphs() {
        let piece = Piece {
            language: "English",
            notes: "Names: Ann.".into(),
            story: String::new(),
            before: "It began.",
            paragraphs: vec!["One. ", "Two."],
        };
        let text = question(&piece);
        assert!(
            text.starts_with("Language: English. Write each \"why\" in English.\nNames: Ann.\n")
        );
        assert!(text.ends_with("It began.\n\n[1] One.\n\n[2] Two."));
        assert_eq!(
            (last_words("a b c d", 3), first_words(" b c d", 3)),
            ("b c d", " b c d")
        );
    }
}
