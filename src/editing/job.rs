//! One job: what is kept in `progress.json`, how it goes through the pieces,
//! and what the page is told of it.

use super::{
    check::Found,
    notes::Notes,
    rules::{Ruleset, Strategy},
    text::{self, Part},
};
use crate::{
    doc::Doc,
    hardware,
    models::{self, speeds},
    store::now_ms,
};
use anyhow::{ensure, Result};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::ops::Range;

/// Characters of the text shown with a change on each side.
const NEAR: usize = 40;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum State {
    Waiting,
    Running,
    Paused,
    Done,
    Failed,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Decision {
    Open,
    Accepted,
    Rejected,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Change {
    pub id: usize,
    /// The number of the block when the job began.
    pub p: usize,
    /// The first byte of `old` in that block.
    pub at: usize,
    pub old: String,
    pub new: String,
    pub kind: String,
    pub why: String,
    pub state: Decision,
}

impl Change {
    pub fn place(&self) -> Range<usize> {
        self.at..self.at + self.old.len()
    }
}

/// What the pieces are being read for.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Round {
    /// What happens in the text: `thorough` only.
    Story,
    Changes,
    /// The pieces that changed, once more: `thorough` only.
    Again,
}

/// `progress.json`.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Progress {
    pub doc: String,
    pub title: String,
    /// When it was started: jobs take their turn, and a new job for the same
    /// document is another one.
    pub began: u128,
    pub lang: String,
    pub rules: Ruleset,
    pub strategy: Strategy,
    pub model: String,
    pub wish: String,
    pub state: State,
    pub error: Option<String>,
    /// The blocks as they were when the job began; empty outside its range.
    pub texts: Vec<String>,
    pub pieces: Vec<Vec<Part>>,
    pub round: Round,
    /// The piece that comes next.
    pub next: usize,
    /// Pieces that got no answer, in this round.
    pub skipped: Vec<usize>,
    /// How often the next piece failed. Kept here, so that a restart does not
    /// begin anew with a piece that nothing comes of.
    #[serde(default)]
    pub tries: usize,
    pub notes: Notes,
    pub changes: Vec<Change>,
    /// What the second look did not want: not to be asked again.
    #[serde(default)]
    pub doubted: Vec<Change>,
    /// Time spent on `spent_on` of the work, to tell how much is left.
    pub seconds: f64,
    pub spent_on: f64,
}

#[derive(Debug, Deserialize)]
pub struct Wish {
    #[serde(default)]
    pub ruleset: String,
    pub strategy: Strategy,
    pub model: String,
    #[serde(default)]
    pub wish: String,
    /// Block numbers, the last one included.
    pub from: Option<usize>,
    pub to: Option<usize>,
}

pub fn range(doc: &Doc, from: Option<usize>, to: Option<usize>) -> Range<usize> {
    let end = to.map_or(doc.blocks.len(), |to| to.saturating_add(1));
    let end = end.min(doc.blocks.len());
    from.unwrap_or(0).min(end)..end
}

pub fn count(pieces: &[Vec<Part>], texts: &[String]) -> usize {
    let one = |p: &Part| text::words(&texts[p.block][p.from..p.to]);
    pieces.iter().flatten().map(one).sum()
}

/// How long `words` take, by the speed of the model in words a second. What is
/// read and written lies between a clean text and one full of mistakes
/// (experiments/editing/RESULTS.md); a job that runs tells by its own pace.
pub fn seconds(words: usize, strategy: Strategy, read: f64, write: f64) -> f64 {
    let (reads, writes) = match strategy {
        Strategy::Quick => (1.6, 0.3),
        Strategy::Careful => (2.5, 0.3),
        Strategy::Thorough => (5.0, 0.6),
    };
    words as f64 * (reads / read.max(0.1) + writes / write.max(0.1))
}

/// Where changes are: in the old text and in the new one.
pub type Places = Vec<(Range<usize>, Range<usize>)>;

/// `text` with these changes, which are in order.
pub fn edited(text: &str, from: usize, changes: &[&Change]) -> (String, Places) {
    let (mut out, mut places, mut at) = (String::new(), Vec::new(), 0);
    for change in changes {
        let place = change.at - from..change.at - from + change.old.len();
        out.push_str(&text[at..place.start]);
        let start = out.len();
        out.push_str(&change.new);
        places.push((place.clone(), start..out.len()));
        at = place.end;
    }
    out.push_str(&text[at..]);
    (out, places)
}

/// Where a place in the edited text was before; `None` when it touches a change.
pub fn placed_back(
    place: &Range<usize>,
    places: &[(Range<usize>, Range<usize>)],
) -> Option<Range<usize>> {
    let mut shift = 0isize;
    for (old, new) in places {
        if place.end < new.start {
            break;
        }
        if place.start <= new.end {
            return None;
        }
        shift = old.end as isize - new.end as isize;
    }
    let back = |at: usize| at.checked_add_signed(shift);
    Some(back(place.start)?..back(place.end)?)
}

impl Progress {
    pub fn begin(doc: Doc, wish: Wish, rules: Ruleset) -> Result<Progress> {
        let blocks = range(&doc, wish.from, wish.to);
        let pieces = text::pieces(&doc, blocks.clone(), text::PIECE);
        ensure!(!pieces.is_empty(), "there is nothing to edit in this text");
        let all: Vec<String> = doc.blocks.iter().map(text::block_text).collect();
        let prose: Vec<&str> = text::prose(&doc)
            .iter()
            .zip(&all)
            .filter(|(p, _)| **p)
            .map(|(_, t)| t.as_str())
            .collect();
        // Of the whole text, also when a part of it is edited.
        let notes = Notes::read(&prose, &doc.settings.lang, &doc.settings.names);
        let inside = |(i, t): (usize, String)| {
            if blocks.contains(&i) {
                t
            } else {
                String::new()
            }
        };
        Ok(Progress {
            title: doc.title,
            doc: doc.id,
            began: now_ms(),
            lang: doc.settings.lang,
            rules,
            round: match wish.strategy {
                Strategy::Thorough => Round::Story,
                _ => Round::Changes,
            },
            strategy: wish.strategy,
            model: wish.model,
            wish: wish.wish.trim().to_string(),
            state: State::Waiting,
            error: None,
            texts: all.into_iter().enumerate().map(inside).collect(),
            pieces,
            next: 0,
            skipped: Vec::new(),
            tries: 0,
            notes,
            changes: Vec::new(),
            doubted: Vec::new(),
            seconds: 0.0,
            spent_on: 0.0,
        })
    }

    /// The share of the work that is behind us.
    pub fn share(&self) -> f64 {
        if self.state == State::Done {
            return 1.0;
        }
        let piece = |i: usize| count(&self.pieces[i..=i], &self.texts) as f64;
        let all: f64 = (0..self.pieces.len()).map(piece).sum();
        let read: f64 = (0..self.next.min(self.pieces.len())).map(piece).sum();
        let part = read / all.max(1.0);
        match (self.strategy, self.round) {
            (Strategy::Thorough, Round::Story) => 0.15 * part,
            (Strategy::Thorough, Round::Changes) => 0.15 + 0.55 * part,
            (_, Round::Again) => 0.7 + 0.3 * part,
            _ => part,
        }
    }

    pub fn open_changes(&self) -> usize {
        let open = |c: &&Change| c.state == Decision::Open;
        self.changes.iter().filter(open).count()
    }

    /// The changes to a part of a block that were not refused, in order.
    pub fn standing(&self, part: &Part) -> Vec<&Change> {
        let inside = |c: &&Change| {
            c.p == part.block
                && c.at >= part.from
                && c.place().end <= part.to
                && c.state != Decision::Rejected
        };
        let mut found: Vec<&Change> = self.changes.iter().filter(inside).collect();
        found.sort_by_key(|c| c.at);
        found
    }

    pub fn edited(&self, part: &Part) -> (String, Places) {
        let text = &self.texts[part.block][part.from..part.to];
        edited(text, part.from, &self.standing(part))
    }

    /// Takes in what was found in a part, in places of that part. Two changes
    /// that touch could not be decided one by one: the first one stays. `false`:
    /// the second look did not want it.
    pub fn add(&mut self, part: &Part, found: Vec<(Found, bool)>) {
        for (one, wanted) in found {
            let place = one.place.start + part.from..one.place.end + part.from;
            let touches =
                |c: &Change| c.p == part.block && c.at <= place.end && place.start <= c.place().end;
            if self.changes.iter().any(touches) {
                continue;
            }
            let change = Change {
                id: self.changes.last().map_or(1, |c| c.id + 1),
                p: part.block,
                at: place.start,
                old: self.texts[part.block][place].to_string(),
                new: one.new,
                kind: one.kind,
                why: one.why,
                state: Decision::Open,
            };
            let list = if wanted {
                &mut self.changes
            } else {
                &mut self.doubted
            };
            list.push(change);
        }
    }

    /// On to the next piece, and after the last one to the next round.
    pub fn advance(&mut self) {
        self.next += 1;
        if self.round == Round::Again {
            self.next_changed();
        }
        if self.next < self.pieces.len() {
            return;
        }
        self.next = 0;
        match (self.strategy, self.round) {
            (_, Round::Story) => {
                // An unread note is no loss to the text.
                self.skipped.clear();
                self.round = Round::Changes;
            }
            (Strategy::Thorough, Round::Changes) => {
                self.round = Round::Again;
                self.next_changed();
                if self.next >= self.pieces.len() {
                    self.state = State::Done;
                }
            }
            _ => self.state = State::Done,
        }
    }

    pub fn next_changed(&mut self) {
        while let Some(piece) = self.pieces.get(self.next) {
            if piece.iter().any(|part| !self.standing(part).is_empty()) {
                break;
            }
            self.next += 1;
        }
    }

    /// What the page is told.
    pub fn shown(&self, after: usize) -> Value {
        let share = self.share();
        let words = count(&self.pieces, &self.texts);
        let left = (self.spent_on > 0.0).then(|| self.seconds / self.spent_on * (1.0 - share));
        let left = left
            .or_else(|| expected(&self.model, &self.lang, words, self.strategy).map(|(s, _)| s));
        let unread: Vec<Vec<Part>> = self
            .skipped
            .iter()
            .map(|&i| self.pieces[i].clone())
            .collect();
        let notes = (!unread.is_empty() && self.round != Round::Story).then(|| {
            let from = unread[0][0].block + 1;
            format!(
                "The assistant gave no answer for {} words, first in paragraph {from}. They were not checked.",
                count(&unread, &self.texts)
            )
        });
        let changes: Vec<Value> = self
            .changes
            .iter()
            .filter(|c| c.id > after)
            .map(|c| {
                let block = &self.texts[c.p];
                json!({
                    "id": c.id, "p": c.p, "old": c.old, "new": c.new,
                    "before": text::before(block, c.at, NEAR),
                    "after": text::after(block, c.place().end, NEAR),
                    "kind": c.kind, "why": c.why, "state": c.state,
                })
            })
            .collect();
        json!({
            "state": self.state,
            "began": self.began as u64,
            "ruleset": self.rules.id,
            "strategy": self.strategy,
            "model": self.model,
            "words": words,
            "done": (words as f64 * share).round() as usize,
            "seconds_left": match self.state {
                State::Done => Some(0),
                _ => left.map(|s| s.ceil() as u64),
            },
            "notes": notes.into_iter().collect::<Vec<_>>(),
            "error": self.error,
            "changes": changes,
        })
    }
}

/// Seconds for `words`, and whether the speed was measured on this computer.
pub fn expected(model: &str, lang: &str, words: usize, strategy: Strategy) -> Option<(f64, bool)> {
    let speed = speeds::of(models::spec(model).ok()?, hardware::get(), lang);
    Some((
        seconds(words, strategy, speed.read?, speed.write?),
        speed.measured,
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn places_in_the_edited_text_are_found_in_the_old_one() {
        let change = |at: usize, old: &str, new: &str| Change {
            id: 1,
            p: 0,
            at,
            old: old.into(),
            new: new.into(),
            kind: "spelling".into(),
            why: String::new(),
            state: Decision::Open,
        };
        // The part begins at 10.
        let text = "a teh cat sat on teh mat today";
        let (first, second) = (change(12, "teh", "the big"), change(27, "teh ", ""));
        let (now, places) = edited(text, 10, &[&first, &second]);
        assert_eq!(now, "a the big cat sat on mat today");
        let back = |word: &str| {
            let at = now.find(word).unwrap();
            placed_back(&(at..at + word.len()), &places).map(|r| &text[r])
        };
        assert_eq!(back("sat"), Some("sat"));
        assert_eq!(back("today"), Some("today"));
        // What was changed, and what touches it, stays as it is.
        assert_eq!((back("big"), back("mat")), (None, None));
    }
}
