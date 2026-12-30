//! What the author decided about suggestions in earlier rounds of editing. Each
//! time a text is edited anew, a model would change it a little more, also the
//! words it wrote itself, until the author's voice is gone. So what was refused
//! is not suggested again, and what was accepted is not worked over a second
//! time. Kept beside the document's jobs and deleted with the document.

use super::job::{Change, Decision, Progress};
use super::questions::says_wrong;
use super::rules::Level;
use crate::store::write_atomic;
use anyhow::Result;
use serde::{Deserialize, Serialize};
use std::{collections::HashSet, fs, ops::Range, path::Path};

const FILE: &str = "settled.json";
/// The oldest go first.
const MOST: usize = 5000;
/// Fewer words than this could stand anywhere by chance.
const OWN: usize = 3;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Settled {
    pub old: String,
    pub new: String,
    pub accepted: bool,
    /// The words on both sides. "an" for "a" was right before "apple" and says
    /// nothing about the next one.
    #[serde(default)]
    pub before: String,
    #[serde(default)]
    pub after: String,
}

/// The two words next to a place, on each side.
fn sides(text: &str, place: &Range<usize>) -> (String, String) {
    let split = |c: char| !c.is_alphanumeric();
    let left = text[..place.start].rsplit(split).filter(|w| !w.is_empty());
    let right = text[place.end..].split(split).filter(|w| !w.is_empty());
    let mut left: Vec<&str> = left.take(2).collect();
    left.reverse();
    (left.join(" "), right.take(2).collect::<Vec<_>>().join(" "))
}

fn of(job: &Progress, change: &Change) -> Settled {
    let (before, after) = sides(&job.texts[change.p], &change.place());
    Settled {
        old: change.old.clone(),
        new: change.new.clone(),
        accepted: change.state == Decision::Accepted,
        before,
        after,
    }
}

/// None, when they cannot be read: only a convenience is lost.
pub fn read(dir: &Path) -> Vec<Settled> {
    let data = fs::read(dir.join(FILE)).unwrap_or_default();
    serde_json::from_slice(&data).unwrap_or_default()
}

pub fn is_there(dir: &Path) -> bool {
    dir.join(FILE).is_file()
}

/// Adds what was decided in a job that ends. What is open again after Undo is no
/// longer decided.
pub fn add(dir: &Path, job: &Progress) -> Result<()> {
    let mut all = read(dir);
    let known = all.clone();
    let now: Vec<Settled> = job.changes.iter().map(|c| of(job, c)).collect();
    let one = |s: &Settled| {
        let words = [&s.old, &s.new, &s.before, &s.after];
        words.map(String::clone)
    };
    let here: HashSet<_> = now.iter().map(one).collect();
    all.retain(|s| !here.contains(&one(s)));
    let decided = job.changes.iter().zip(now);
    all.extend(decided.filter_map(|(c, s)| (c.state != Decision::Open).then_some(s)));
    all.drain(..all.len().saturating_sub(MOST));
    if all == known {
        return Ok(());
    }
    fs::create_dir_all(dir)?;
    write_atomic(&dir.join(FILE), &serde_json::to_vec(&all)?)
}

/// What was refused in this job must not be suggested again in it.
pub fn refused(job: &Progress) -> HashSet<(String, String)> {
    let here = |c: &&Change| c.state == Decision::Rejected && !c.is_question();
    let now = job.changes.iter().filter(here);
    now.map(|c| (c.old.clone(), c.new.clone())).collect()
}

/// Whether the author decided this at this place in an earlier job: refused it, or
/// accepted the way there. The place is known by the words on one of its sides,
/// because the other may have been edited.
pub fn decided(job: &Progress, text: &str, place: &Range<usize>, new: &str) -> bool {
    let old = &text[place.clone()];
    let same = |s: &&Settled| match s.accepted {
        true => (s.new.as_str(), s.old.as_str()) == (old, new),
        false => (s.old.as_str(), s.new.as_str()) == (old, new),
    };
    let mut earlier = job.settled.iter().filter(same).peekable();
    if earlier.peek().is_none() {
        return false;
    }
    let (before, after) = sides(text, place);
    let side = |a: &str, b: &str| !a.is_empty() && a == b;
    earlier.any(|s| {
        side(&s.before, &before)
            || side(&s.after, &after)
            || (&s.before, &s.after) == (&before, &after)
    })
}

/// Whether a change of taste would work over words that were accepted before. A
/// mistake is mended wherever it is.
pub fn worked_over(job: &Progress, text: &str, change: &super::check::Found, level: Level) -> bool {
    if says_wrong(&change.kind, level) {
        return false;
    }
    let own = |s: &&super::settled::Settled| s.accepted && super::text::words(&s.new) >= OWN;
    job.settled.iter().filter(own).any(|s| {
        text.match_indices(s.new.trim())
            .any(|(at, new)| at < change.place.end && change.place.start < at + new.len())
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_words_at_its_sides_say_where_it_was() {
        let at = |text: &str, word: &str| {
            let at = text.find(word).unwrap();
            at..at + word.len()
        };
        let text = "She ate a apple today, he said.";
        let place = at(text, "a apple").start..at(text, "a apple").start + 1;
        assert_eq!(
            sides(text, &place),
            ("She ate".to_string(), "apple today".to_string())
        );
        // At the edges of a text there is nothing, which is no panic either.
        assert_eq!(sides("a", &(0..1)), (String::new(), String::new()));
        assert_eq!(sides("«é» a", &at("«é» a", "a")).0, "é");
    }
}
