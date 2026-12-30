//! One job: what is kept in `progress.json`, how it goes through the pieces,
//! and what the page is told of it.

use super::{
    check::Found,
    notes::Notes,
    queries::{Query, QUESTION},
    rules::{Ruleset, Strategy},
    settled::{self, Settled},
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

    /// It asks the author something; its new words are the old ones.
    pub fn is_question(&self) -> bool {
        self.kind == QUESTION
    }
}

/// What the pieces are being read for.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Round {
    /// What happens in the text, for the strategies that read first.
    Story,
    Changes,
    /// The pieces that changed, once more.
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
    /// How often the pieces that changed were gone over again, and the last change
    /// before the round that is looked at, and before this one: only what the
    /// round before has changed is read anew.
    #[serde(default)]
    pub again: usize,
    #[serde(default)]
    pub seen: usize,
    #[serde(default)]
    pub round_from: usize,
    /// What the author decided about earlier suggestions for this document.
    #[serde(default)]
    pub settled: Vec<Settled>,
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
        Strategy::House => (9.0, 0.8),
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
    pub fn begin(doc: Doc, wish: Wish, rules: Ruleset, settled: Vec<Settled>) -> Result<Progress> {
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
            round: match wish.strategy.reads_first() {
                true => Round::Story,
                false => Round::Changes,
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
            again: 0,
            seen: 0,
            round_from: 0,
            settled,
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
            (Strategy::House, Round::Story) => 0.2 * part,
            (Strategy::House, Round::Changes) => 0.2 + 0.45 * part,
            (Strategy::House, Round::Again) if self.is_proof() => 0.65 + 0.25 * part,
            // Nobody knows how many rounds follow: each takes half of the rest.
            (Strategy::House, Round::Again) => {
                let before = 0.5f64.powi(self.again.saturating_sub(2) as i32);
                0.9 + 0.1 * (1.0 - before * (1.0 - 0.5 * part))
            }
            (_, Round::Again) => 0.7 + 0.3 * part,
            _ => part,
        }
    }

    pub fn open_changes(&self) -> usize {
        let open = |c: &&Change| c.state == Decision::Open;
        self.changes.iter().filter(open).count()
    }

    fn last(&self) -> usize {
        self.changes.last().map_or(0, |c| c.id)
    }

    /// The changes to a part of a block that were not refused, in order.
    pub fn standing(&self, part: &Part) -> Vec<&Change> {
        let inside = |c: &&Change| {
            c.p == part.block
                && !c.is_question()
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
                id: self.last() + 1,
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

    /// Takes in what the author is asked about a part. Where a change stands in the
    /// words that are asked about, the longest rest of them will do.
    pub fn ask(&mut self, part: &Part, query: Query) {
        let from = query.place.start + part.from;
        let text = &self.texts[part.block];
        let taken = |word: &Range<usize>| {
            let touches =
                |c: &Change| c.p == part.block && c.at <= word.end && word.start <= c.place().end;
            self.changes.iter().any(touches)
        };
        let (mut best, mut run) = (0..0, 0..0);
        let mut at = from;
        for word in text[from..query.place.end + part.from].split_inclusive(char::is_whitespace) {
            let place = at..at + word.trim_end().len();
            at += word.len();
            if taken(&place) {
                run = 0..0;
                continue;
            }
            run = if run.is_empty() {
                place.start
            } else {
                run.start
            }..place.end;
            if run.len() > best.len() {
                best = run.clone();
            }
        }
        // Dealt with in an earlier job.
        if best.is_empty() || settled::decided(self, text, &best, &text[best.clone()]) {
            return;
        }
        let words = text[best.clone()].to_string();
        self.changes.push(Change {
            id: self.last() + 1,
            p: part.block,
            at: best.start,
            old: words.clone(),
            new: words,
            kind: QUESTION.into(),
            why: query.text,
            state: Decision::Open,
        });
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
            // Until a round has changed nothing.
            (strategy, _) if self.again < strategy.rereads() => {
                self.round = Round::Again;
                self.again += 1;
                self.seen = self.round_from;
                self.round_from = self.last();
                self.next_changed();
                if self.next >= self.pieces.len() {
                    self.again -= 1;
                    self.state = State::Done;
                }
            }
            _ => self.state = State::Done,
        }
    }

    /// The first time a publishing house goes over a text again it reads all of it,
    /// as the proofreader who comes after the editor.
    pub fn is_proof(&self) -> bool {
        self.strategy == Strategy::House && self.round == Round::Again && self.again == 1
    }

    pub fn next_changed(&mut self) {
        if self.is_proof() {
            return;
        }
        while let Some(piece) = self.pieces.get(self.next) {
            let new = |c: &&Change| c.id > self.seen;
            if piece.iter().any(|part| self.standing(part).iter().any(new)) {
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
            "round": self.round,
            "again": self.again,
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
