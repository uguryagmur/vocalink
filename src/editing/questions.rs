//! What the model is asked, and what comes back.

use super::{
    check::{Asked, Found, KINDS, WHY},
    rules::{Level, Ruleset, Strategy},
    text::{after, around, before},
};
use crate::assistant::{Assistant, Job};
use anyhow::{Context, Result};
use serde::Deserialize;
use serde_json::{json, Value};
use std::path::Path;

/// How far, in both orders, a correction has to be ahead of every other answer.
/// Chosen on experiments/editing/tune.txt with Gemma 4 E4B.
pub const CLEARLY: f64 = 1.0;
/// The same with Qwen4 35B alone, which proposes hardly anything needless: more
/// than this only threw out repairs.
pub const AHEAD: f64 = 0.0;
/// The same for what is no mistake but could be said better. Models are less sure
/// of taste than of mistakes: more than this, and "due to the fact that" stays.
const PLAINLY: f64 = 0.5;
/// Kinds of changes that say something is wrong.
const WRONG: [&str; 3] = ["spelling", "grammar", "punctuation"];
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

/// Whether a change says that something is wrong, not that it could be better.
pub fn says_wrong(kind: &str, level: Level) -> bool {
    level == Level::Mistakes || WRONG.contains(&kind)
}

/// The fixed start of the first question, also shown in `prompt.md`.
/// The rules of the last proof: whatever the book needed before, now only what is
/// wrong is looked for. A ruleset that is as careful already stays.
pub fn proof(rules: &Ruleset) -> Ruleset {
    let mut rules = rules.clone();
    if rules.level != Level::Mistakes {
        rules.text = include_str!("words/proofreading.txt").trim().to_string();
        rules.level = Level::Mistakes;
    }
    rules
}

pub fn brief(rules: &Ruleset, wish: &str, strategy: Strategy) -> String {
    let mut text = rules.text.clone();
    if strategy == Strategy::House {
        text = format!(
            "{}\n\nFor this text:\n{text}",
            include_str!("words/house.txt").trim()
        );
    }
    if !wish.is_empty() {
        text.push_str("\n\nThe author asks this time: ");
        text.push_str(wish);
    }
    include_str!("words/propose.txt")
        .replace("{level}", rules.level.told())
        // Last, so that nothing in the user's own words is replaced.
        .replace("{rules}", &text)
}

/// The first is there in English and in German: after a German one some models
/// give their reasons for an English text in German.
fn examples(lang: &str) -> Vec<(String, String)> {
    let all: Vec<Value> =
        serde_json::from_str(include_str!("words/examples.json")).unwrap_or_default();
    let answer = |e: &Value| json!({ "changes": e["changes"] }).to_string();
    all.iter()
        .enumerate()
        .filter(|(i, e)| match lang {
            "en" => e["lang"] == "en",
            _ => *i > 0,
        })
        .map(|(_, e)| (e["text"].as_str().unwrap_or_default().into(), answer(e)))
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

pub fn question(piece: &Piece) -> String {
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
    pub fn propose(&self, lang: &str, brief: &str, piece: &Piece) -> Result<Vec<Asked>> {
        let question = json!({
            "op": "edit",
            "instruction": brief,
            "examples": examples(lang),
            "text": question(piece),
            "schema": form(piece.paragraphs.len()),
        });
        let mut reply = self.assistant.ask(self.model, question, self.job)?;
        let changes = reply["value"]["changes"].take();
        serde_json::from_value(changes).context("it gave no list of changes")
    }

    /// Whether the change is clearly better. The model sees both versions
    /// without being told which is the author's, in both orders. `clearly`: how far
    /// a correction has to be ahead.
    pub fn agrees(&self, text: &str, change: &Found, level: Level, clearly: f64) -> Result<bool> {
        // Whatever the rules allow, what is called a mistake has to be one.
        let (instruction, examples, margin) = match says_wrong(&change.kind, level) {
            true => (
                include_str!("words/choose_mistakes.txt"),
                include_str!("words/choose_examples.json"),
                clearly,
            ),
            false => (
                include_str!("words/choose_style.txt"),
                include_str!("words/choose_style_examples.json"),
                PLAINLY,
            ),
        };
        let examples: Value = serde_json::from_str(examples)?;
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
        Ok(ahead(first, 1, 0) > margin && ahead(second, 0, 1) > margin)
    }

    /// One or two sentences on what happens in a piece, and with `facts` what
    /// has to stay true in the pieces after it: who, and what.
    pub fn tell(&self, language: &str, text: &str, facts: bool) -> Result<Noted> {
        let mut told = format!(
            "You read a piece of a longer text. \"note\": say in at most thirty words who does \
             what in it, or what it says, as a note for an editor. Only what stands there. \
             Use the names as they are. Write in {language}."
        );
        let mut properties = json!({ "note": { "type": "string", "maxLength": 300 } });
        let mut required = vec!["note"];
        if facts {
            told.push_str(include_str!("words/facts.txt"));
            required.push("facts");
            properties["facts"] = json!({ "type": "array", "maxItems": 8, "items": {
                "type": "object",
                "properties": {
                    "who": { "type": "string", "maxLength": 40 },
                    "fact": { "type": "string", "maxLength": 80 },
                },
                "required": ["who", "fact"],
                "additionalProperties": false,
            } });
        }
        let mut value = self.form(&told, text, properties, &required)?;
        let mut noted: Noted = serde_json::from_value(value.take()).context("it gave no note")?;
        noted.note = noted.note.trim().to_string();
        // Only about somebody the text names, by that name.
        noted.facts.retain(|f| {
            f.who.chars().count() > 2 && !f.fact.trim().is_empty() && text.contains(&f.who)
        });
        Ok(noted)
    }

    /// Notes that follow each other, in fewer words.
    pub fn digest(&self, language: &str, notes: &[&str]) -> Result<String> {
        let told = format!(
            "These are notes on one part of a longer text, in order. \"note\": say in at most \
             forty words what happens in this part, above all what matters for what comes after \
             it. Only what the notes say. Use the names as they are. Write in {language}."
        );
        let properties = json!({ "note": { "type": "string", "maxLength": 400 } });
        let value = self.form(&told, &notes.join("\n"), properties, &["note"])?;
        let note = value["note"].as_str().context("it gave no note")?;
        Ok(note.trim().to_string())
    }

    fn form(&self, told: &str, text: &str, properties: Value, required: &[&str]) -> Result<Value> {
        let question = json!({
            "op": "edit",
            "instruction": told,
            "text": text,
            "schema": {
                "type": "object",
                "properties": properties,
                "required": required,
                "additionalProperties": false,
            },
        });
        let mut reply = self.assistant.ask(self.model, question, self.job)?;
        Ok(reply["value"].take())
    }
}

#[derive(Debug, Deserialize)]
pub struct Noted {
    pub note: String,
    #[serde(default)]
    pub facts: Vec<Known>,
}

#[derive(Debug, Deserialize)]
pub struct Known {
    pub who: String,
    pub fact: String,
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
        let brief = brief(&rules, "Watch the tenses.", Strategy::Careful);
        assert!(brief.contains("Only commas. {level}") && brief.contains("Watch the tenses."));
        assert!(brief.contains(Level::Mistakes.told()) && !brief.contains("{rules}"));
        let house = super::brief(&rules, "", Strategy::House);
        assert!(house.contains("publishing house") && house.contains("Only commas."));
        assert_eq!((examples("en").len(), examples("tr").len()), (3, 3));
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
