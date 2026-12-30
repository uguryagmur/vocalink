//! What the editor remembers of a long text, and how it stays true.
//!
//! A summary of a summary of a summary says less each time and in the end
//! something else. So nothing is ever shortened twice over: the note of every
//! piece is kept, six notes give one digest, six digests one of the next level.
//! Each is made once, from what is right below it, and never changed. What is
//! told before a piece is the fewest of them that cover everything before it: a
//! few hundred words for a book of any length, the nearest pages in most detail.

use super::{notes::Notes, text::words};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet, HashSet};

/// Notes in a digest.
const GROUP: usize = 6;
/// Words of the story told with one question, at most.
const STORY: usize = 500;
/// Facts told with one question, and of one person or thing.
const FACTS: usize = 14;
const OF_ONE: usize = 5;

/// What happens in a piece.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Told {
    pub piece: usize,
    pub text: String,
}

/// `GROUP^level` notes in a few words, beginning with note `first`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Digest {
    pub level: u32,
    pub first: usize,
    pub text: String,
}

/// What a piece says about somebody or something that must stay so.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Fact {
    pub piece: usize,
    pub who: String,
    pub fact: String,
}

impl Notes {
    fn digest(&self, level: u32, first: usize) -> Option<&str> {
        if level == 0 {
            return self.story.get(first).map(|t| t.text.as_str());
        }
        let found = |d: &&Digest| d.level == level && d.first == first;
        self.digests.iter().find(found).map(|d| d.text.as_str())
    }

    /// The next digest that can be made, still empty, and what it is made of.
    pub fn due(&self) -> Option<(Digest, Vec<&str>)> {
        let mut level = 1;
        while GROUP.pow(level) <= self.story.len() {
            let size = GROUP.pow(level);
            for first in (0..=self.story.len() - size).step_by(size) {
                if self.digest(level, first).is_some() {
                    continue;
                }
                let below = (0..GROUP).map(|n| self.digest(level - 1, first + n * size / GROUP));
                let text = String::new();
                // One below that is missing is made before.
                if let Some(below) = below.collect() {
                    return Some((Digest { level, first, text }, below));
                }
            }
            level += 1;
        }
        None
    }

    /// The story so far, before piece `n`.
    pub fn told_before(&self, n: usize) -> String {
        let end = self.story.partition_point(|t| t.piece < n);
        let (mut at, mut out) = (0, Vec::new());
        while at < end {
            let mut level = 0;
            while at % GROUP.pow(level + 1) == 0
                && at + GROUP.pow(level + 1) <= end
                && self.digest(level + 1, at).is_some()
            {
                level += 1;
            }
            out.extend(self.digest(level, at));
            at += GROUP.pow(level);
        }
        // For a small context: the beginning, and what came last.
        while out.len() > 2 && out.iter().map(|t| words(t)).sum::<usize>() > STORY {
            out.remove(1);
        }
        match out.is_empty() {
            true => String::new(),
            false => format!("What happened before: {}", out.join(" ")),
        }
    }

    /// What was said before piece `n` about those who are in it. When it is too
    /// much, what shares words with the piece goes first: a page with gloves needs
    /// to know their colour more than where their owner was born.
    pub fn known(&self, piece: &str, n: usize) -> String {
        let here = stems(piece);
        let mut found: Vec<(usize, &Fact)> = Vec::new();
        for fact in self.facts.iter().filter(|f| f.piece < n) {
            let same = |f: &&(usize, &Fact)| (&f.1.who, &f.1.fact) == (&fact.who, &fact.fact);
            let shared = stems(&fact.fact).intersection(&here).count();
            if (shared > 1 || is_in(&fact.who, piece)) && !found.iter().any(|f| same(&f)) {
                found.push((shared, fact));
            }
        }
        // Of equal ones the first: they are how readers know somebody.
        let mut order: Vec<usize> = (0..found.len()).collect();
        order.sort_by_key(|&i| std::cmp::Reverse(found[i].0));
        let mut kept: Vec<usize> = Vec::new();
        for i in order {
            let who = |k: &&usize| found[**k].1.who == found[i].1.who;
            if kept.len() < FACTS && kept.iter().filter(who).count() < OF_ONE {
                kept.push(i);
            }
        }
        kept.sort_unstable();
        let mut by: Vec<(&str, Vec<&str>)> = Vec::new();
        for fact in kept.into_iter().map(|i| found[i].1) {
            match by.iter_mut().find(|(who, _)| *who == fact.who) {
                Some((_, all)) => all.push(&fact.fact),
                None => by.push((&fact.who, vec![&fact.fact])),
            }
        }
        let lines = by
            .iter()
            .map(|(who, all)| format!("{who}: {}.", all.join("; ")));
        match by.is_empty() {
            true => String::new(),
            false => format!(
                "What the text said earlier: {}",
                lines.collect::<Vec<_>>().join(" ")
            ),
        }
    }
}

/// Words of earlier lines quoted with one question, and how long one may be.
const QUOTED: usize = 220;
const LINE: usize = 45;

/// What the text itself said earlier about the things in piece `n`, word for word:
/// notes leave out what nobody could know to be important. Looked up are the rarer
/// words of the facts noted for this piece, where they stood first and where last.
/// `texts`: the pieces, each as its paragraphs.
pub fn quotes(texts: &[Vec<&str>], notes: &Notes, n: usize) -> String {
    let own = notes.facts.iter().filter(|f| f.piece == n);
    let own: Vec<String> = own.map(|f| format!("{} {}", f.who, f.fact)).collect();
    let mut lines: Vec<(usize, &str)> = Vec::new();
    for (piece, paragraphs) in texts.iter().enumerate().take(n) {
        let all = paragraphs.iter().flat_map(|p| sentences(p));
        lines.extend(all.map(|line| (piece, line)));
    }
    // Every word of three letters or more: "dog" says much, "the" is too common.
    let short = |text: &str| -> HashSet<String> {
        text.split(|c: char| !c.is_alphanumeric())
            .filter(|w| w.chars().count() > 2)
            .map(|w| w.to_lowercase().chars().take(5).collect())
            .collect()
    };
    let wanted = short(&own.join(" "));
    let mut places: BTreeMap<String, Vec<usize>> = BTreeMap::new();
    for (at, (_, line)) in lines.iter().enumerate() {
        for word in short(line).intersection(&wanted) {
            places.entry(word.clone()).or_default().push(at);
        }
    }
    let common = (lines.len() / 20).max(8);
    let mut places: Vec<Vec<usize>> = places.into_values().collect();
    places.retain(|p| p.len() <= common);
    places.sort_by_key(Vec::len);
    let firsts = places.iter().map(|p| p[0]);
    let lasts = places.iter().map(|p| p[p.len() - 1]);
    let (mut kept, mut size) = (BTreeSet::new(), 0);
    for at in firsts.chain(lasts) {
        // "A pair of gloves. They were red.": a short line brings the next.
        let count = |i: usize| words(lines[i].1);
        let next = (count(at) <= 14 && at + 1 < lines.len()).then_some(at + 1);
        for i in [Some(at), next].into_iter().flatten() {
            if count(i) <= LINE && size + count(i) <= QUOTED && kept.insert(i) {
                size += count(i);
            }
        }
    }
    let mut out = String::new();
    let mut last = None;
    for i in kept {
        out += if last == Some(i - usize::from(i > 0)) && i > 0 {
            " "
        } else {
            "\n- "
        };
        out += lines[i].1;
        last = Some(i);
    }
    match out.is_empty() {
        true => out,
        false => format!("Lines from earlier pages:{out}"),
    }
}

/// Roughly: a quotation that is cut in the wrong place still says the same.
fn sentences(text: &str) -> Vec<&str> {
    let mut out = Vec::new();
    let mut from = 0;
    let mut ended = false;
    for (at, c) in text.char_indices() {
        if ended && c.is_whitespace() {
            out.push(text[from..at].trim());
            from = at;
            ended = false;
        } else if matches!(c, '.' | '!' | '?' | '…' | '。' | '！' | '？') {
            ended = true;
        } else if !matches!(c, '"' | '”' | '’' | '»' | ')') {
            ended = false;
        }
    }
    out.push(text[from..].trim());
    out.retain(|s| !s.is_empty());
    out
}

/// The beginnings of the longer words, so that "glove" and "gloves" are one.
fn stems(text: &str) -> HashSet<String> {
    text.split(|c: char| !c.is_alphanumeric())
        .filter(|w| w.chars().count() > 3)
        .map(|w| w.to_lowercase().chars().take(5).collect())
        .collect()
}

/// Whether a piece is about `who`: "Morag Bell" is Morag as well, and a "brown
/// dog" may be the white one of this page.
fn is_in(who: &str, piece: &str) -> bool {
    let split = |s: &str| -> Vec<String> {
        let words = s.split(|c: char| !c.is_alphanumeric());
        words.filter(|w| !w.is_empty()).map(Into::into).collect()
    };
    let (who, piece) = (split(who), split(piece));
    let named = |w: &&String| w.chars().count() > 2 && w.starts_with(char::is_uppercase);
    let mut parts: Vec<&String> = who.iter().filter(named).collect();
    if parts.is_empty() {
        parts.extend(who.last());
    }
    parts.iter().any(|p| piece.contains(p))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn notes(count: usize) -> Notes {
        let mut notes = Notes::default();
        for piece in 0..count {
            let text = format!("n{piece}");
            notes.story.push(Told { piece, text });
            while let Some((mut digest, below)) = notes.due() {
                assert_eq!(below.len(), GROUP);
                digest.text = format!("d{}.{}", digest.level, digest.first);
                notes.digests.push(digest);
            }
        }
        notes
    }

    #[test]
    fn a_book_of_any_length_is_told_in_a_few_notes() {
        let notes = notes(1000);
        for n in 0..=1000 {
            let told = notes.told_before(n);
            assert!(told.split(' ').count() <= 3 + 4 * GROUP, "{n}: {told}");
        }
        assert_eq!(notes.told_before(0), "");
        assert_eq!(notes.told_before(3), "What happened before: n0 n1 n2");
        assert_eq!(notes.told_before(8), "What happened before: d1.0 n6 n7");
        assert_eq!(
            notes.told_before(6 * 36 + 36 + 7),
            "What happened before: d3.0 d2.216 d1.252 n258"
        );
        // Every digest is made once.
        let mut all: Vec<_> = notes.digests.iter().map(|d| (d.level, d.first)).collect();
        all.sort_unstable();
        all.dedup();
        assert_eq!(
            (all.len(), notes.digests.len()),
            (166 + 27 + 4, 166 + 27 + 4)
        );
    }

    #[test]
    fn a_missing_note_or_digest_leaves_no_hole() {
        let mut notes = notes(12);
        // A piece without an answer has no note.
        notes.story.remove(3);
        assert!(notes.told_before(5).ends_with("n0 n1 n2 n4"));
        notes.digests.clear();
        assert!(notes.told_before(12).ends_with("n9 n10 n11"));
        let (digest, below) = notes.due().unwrap();
        assert_eq!((digest.level, digest.first, below[3]), (1, 0, "n4"));
    }

    #[test]
    fn earlier_lines_are_quoted_for_what_is_in_a_piece() {
        let mut notes = Notes::default();
        let (who, fact) = ("gloves".to_string(), "green, in her pocket".to_string());
        let piece = 2;
        notes.facts.push(Fact { piece, who, fact });
        let texts = vec![
            vec!["He was tired. “There was a pair of gloves in it.” They were red. Then he left."],
            vec!["Nothing. The end of it, and nobody came."],
            vec!["The green gloves were in her pocket."],
        ];
        assert_eq!(
            quotes(&texts, &notes, 2),
            "Lines from earlier pages:\n- “There was a pair of gloves in it.” They were red."
        );
        assert_eq!(quotes(&texts, &notes, 1), "");
        // However long the book, it stays short.
        let page = "The gloves lay there, and it was a Monday like all the others. ".repeat(6);
        let long: Vec<Vec<&str>> = (0..500).map(|_| vec![page.as_str()]).collect();
        assert!(words(&quotes(&long, &notes, 400)) < QUOTED + 10);
    }

    #[test]
    fn only_what_concerns_a_piece_is_told() {
        let mut notes = Notes::default();
        let add = |notes: &mut Notes, piece, who: &str, fact: &str| {
            let (who, fact) = (who.to_string(), fact.to_string());
            notes.facts.push(Fact { piece, who, fact });
        };
        add(&mut notes, 0, "Ann", "has green eyes");
        add(&mut notes, 0, "Tom", "is a doctor");
        for piece in 1..9 {
            add(&mut notes, piece, "Ann", &format!("fact {piece}"));
            add(&mut notes, piece, "Ann", "has green eyes");
        }
        let known = notes.known("Ann went home.", 8);
        assert_eq!(
            known,
            "What the text said earlier: Ann: has green eyes; fact 1; fact 2; fact 3; fact 4."
        );
        // What the piece is about goes first, however late it was said.
        add(&mut notes, 7, "Ann", "lost her blue gloves");
        let known = notes.known("Ann put on the red gloves, his gloves.", 8);
        assert!(known.contains("lost her blue gloves"), "{known}");
        assert_eq!(notes.known("Nobody went.", 8), "");
        assert_eq!(notes.known("Tom went.", 0), "");
        assert!(is_in("Morag Bell", "“Morag,” he said") && is_in("brown dog", "a white dog."));
        assert!(!is_in("Morag Bell", "the bell rang") && !is_in("brown dog", "brown"));
    }
}
