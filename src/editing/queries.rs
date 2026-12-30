//! Questions to the author. An editor does not mend what only the author can
//! know: a door that was locked a page ago, a date that cannot be. They are asked
//! about instead, and nothing in the text is changed by it.

use super::questions::{question, Piece, Reader};
use anyhow::{Context, Result};
use serde::Deserialize;
use serde_json::{json, Value};
use std::ops::Range;

/// The kind of a change that is a question: its new words are the old ones.
pub const QUESTION: &str = "question";
/// Characters.
const LONGEST: usize = 220;
/// Questions about one piece: with more, nobody reads them.
const MOST: usize = 2;
/// A question changes nothing in the text, so it is only dropped when the second
/// look is this sure that it is needless (experiments/editing/questions.txt).
const NEEDLESS: f64 = -2.0;

#[derive(Deserialize)]
struct Asked {
    at: usize,
    words: String,
    question: String,
}

pub struct Query {
    /// The paragraph, from 0, and the place in it.
    pub part: usize,
    pub place: Range<usize>,
    pub text: String,
}

impl Reader<'_> {
    pub fn wonder(&self, piece: &Piece, known: &str) -> Result<Vec<Query>> {
        let mut text = question(piece);
        if !known.is_empty() {
            text = format!("{known}\n{text}");
        }
        let count = piece.paragraphs.len();
        let ask = json!({
            "op": "edit",
            "instruction": include_str!("words/wonder.txt"),
            "examples": serde_json::from_str::<Value>(include_str!("words/wonder_examples.json"))?,
            "text": text,
            "schema": {
                "type": "object",
                "properties": { "questions": { "type": "array", "maxItems": MOST, "items": {
                    "type": "object",
                    "properties": {
                        "at": { "type": "integer", "minimum": 1, "maximum": count },
                        "words": { "type": "string", "maxLength": 200 },
                        "question": { "type": "string", "maxLength": LONGEST },
                    },
                    "required": ["at", "words", "question"],
                    "additionalProperties": false,
                } } },
                "required": ["questions"],
                "additionalProperties": false,
            },
        });
        let mut reply = self.assistant.ask(self.model, ask, self.job)?;
        let asked: Vec<Asked> = serde_json::from_value(reply["value"]["questions"].take())
            .context("it gave no list of questions")?;
        let mut out: Vec<Query> = Vec::new();
        for one in asked {
            let Some(query) = placed(&one, &piece.paragraphs) else {
                continue;
            };
            let twice = |q: &Query| q.part == query.part && q.place.start < query.place.end;
            if !out.iter().any(twice) && self.stands(&text, &query, &one.words)? {
                out.push(query);
            }
        }
        Ok(out)
    }

    /// A second look at a question, by somebody who did not ask it.
    fn stands(&self, text: &str, query: &Query, words: &str) -> Result<bool> {
        let ask = json!({
            "op": "choose",
            "instruction": include_str!("words/stands.txt"),
            "examples": serde_json::from_str::<Value>(include_str!("words/stands_examples.json"))?,
            "texts": [format!("{text}\n\nThe question, about “{words}”: {}", query.text)],
            "options": ["A", "B", "C"],
        });
        let reply = self.assistant.ask(self.model, ask, self.job)?;
        let scores: Vec<[f64; 3]> = serde_json::from_value(reply["scores"].clone())
            .context("it gave no answer about a question")?;
        let [[yes, no, unsure]] = scores[..] else {
            anyhow::bail!("it gave no answer about a question");
        };
        Ok(yes - no.max(unsure) > NEEDLESS)
    }
}

/// `None` for one that is about no words of the text, or that asks nothing.
fn placed(asked: &Asked, paragraphs: &[&str]) -> Option<Query> {
    let part = asked.at.checked_sub(1)?;
    let words = asked.words.trim().trim_matches(['“', '”', '"', '…']);
    let mut places = paragraphs.get(part)?.match_indices(words);
    let (at, _) = places.next().filter(|_| !words.is_empty())?;
    let text = asked.question.split_whitespace().collect::<Vec<_>>();
    let text = text.join(" ");
    let asks = text.ends_with(['?', '？', '؟']) && text.chars().count() > 8;
    (places.next().is_none() && asks).then(|| Query {
        part,
        place: at..at + words.len(),
        text,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_question_is_about_words_that_are_there_once() {
        let text = ["Ann shut the blue door.", "The door, the door."];
        let place = |at: usize, words: &str, question: &str| {
            let (words, question) = (words.into(), question.into());
            let asked = Asked {
                at,
                words,
                question,
            };
            placed(&asked, &text).map(|q| (q.part, q.place))
        };
        let why = "The door was red before. Which is it?";
        assert_eq!(place(1, "“blue door”", why), Some((0, 13..22)));
        for (at, words, question) in [
            (2, "door", why),
            (1, "green door", why),
            (3, "Ann", why),
            (0, "Ann", why),
            (1, "", why),
            (1, "blue door", "The door was red before."),
        ] {
            assert_eq!(place(at, words, question), None, "{at} {words}");
        }
    }
}
