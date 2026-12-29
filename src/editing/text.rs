//! The text as the editor sees it: which parts are prose, how it is cut into
//! pieces, and the smallest words in which two versions differ. All places are
//! byte offsets.

use crate::doc::{Doc, Mode};
use serde::{Deserialize, Serialize};
use similar::{capture_diff_slices, Algorithm, DiffTag};
use std::ops::Range;

/// About how much is asked at once, in words.
pub const PIECE: usize = 350;
/// A paragraph longer than this is cut between two sentences.
const LONGEST: usize = 300;

/// Part of a block that is asked about under one number: a whole paragraph, or
/// some sentences of a very long one.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Part {
    pub block: usize,
    pub from: usize,
    pub to: usize,
}

/// Chinese, Japanese and Thai have no spaces between words.
fn unspaced(c: char) -> bool {
    matches!(c, '\u{0e00}'..='\u{0e7f}' | '\u{3040}'..='\u{30ff}' | '\u{3400}'..='\u{9fff}' | '\u{f900}'..='\u{faff}')
}

/// How many words, where two characters of a language without spaces count as
/// one. A word of a hundred letters is not one word to a model.
pub fn words(text: &str) -> usize {
    let dense = text.chars().filter(|&c| unspaced(c)).count();
    let spaced = text.split_whitespace().map(|w| 1 + w.len() / 60).sum();
    (dense / 2).max(spaced)
}

pub fn block_text(block: &crate::doc::Block) -> String {
    block.runs.iter().map(|r| r.text.as_str()).collect()
}

/// The words of each block that may be edited, `false` for the others: code,
/// diagrams, tables, formulas, the head of a Markdown file.
pub fn prose(doc: &Doc) -> Vec<bool> {
    let texts: Vec<String> = doc.blocks.iter().map(block_text).collect();
    let mut out = Vec::with_capacity(texts.len());
    // The mark that closes what is open now.
    let mut open: Option<String> = None;
    for (i, text) in texts.iter().enumerate() {
        let line = text.trim();
        if let Some(end) = &open {
            let fence = end.starts_with(['`', '~']);
            let closed = if fence {
                line.starts_with(end.as_str()) && line.chars().all(|c| end.starts_with(c))
            } else {
                line == end || (end == "---" && line == "...")
            };
            if closed {
                open = None;
            }
            out.push(false);
            continue;
        }
        if doc.mode != Mode::Rich {
            let mark = line.chars().next().unwrap_or(' ');
            let run = line.chars().take_while(|&c| c == mark).count();
            let begins = match mark {
                '`' | '~' if run >= 3 => Some(line[..run].to_string()),
                '$' if line == "$$" => Some("$$".into()),
                '-' if i == 0 && line == "---" => Some("---".into()),
                _ => None,
            };
            if begins.is_some() {
                open = begins;
                out.push(false);
                continue;
            }
        }
        out.push(is_prose(text, doc.mode));
    }
    out
}

fn is_prose(text: &str, mode: Mode) -> bool {
    let line = text.trim();
    let letters = line.chars().filter(|c| c.is_alphabetic()).count();
    let signs = line.chars().filter(|c| "{}<>=;\\|$&+^~".contains(*c));
    if letters < 2 || signs.count() * 8 > letters {
        return false;
    }
    let markup = mode != Mode::Rich
        && (line.starts_with(['|', '<', '\\'])
            || text.starts_with('\t')
            || (text.starts_with("    ") && mode == Mode::Markdown)
            || (line.starts_with('[') && line.contains("]: ")));
    !markup && !line.contains('\t')
}

/// Where a sentence ends: after its mark and the space behind it.
fn sentence_ends(text: &str) -> impl Iterator<Item = usize> + '_ {
    let mut before = ' ';
    text.char_indices().filter_map(move |(i, c)| {
        let end = match before {
            '。' | '！' | '？' => true,
            _ => c.is_whitespace() && ".!?…؟।”»\"".contains(before),
        };
        before = c;
        end.then(|| {
            if c.is_whitespace() {
                i + c.len_utf8()
            } else {
                i
            }
        })
    })
}

/// The first place after `least` words where the text can be cut: after a
/// sentence, else between two words, else anywhere.
fn cut(text: &str, least: usize) -> usize {
    let enough = |&end: &usize| words(&text[..end]) >= least;
    let near = |&end: &usize| words(&text[..end]) <= 2 * least;
    let spaces = || {
        let after = |(i, c): (usize, char)| c.is_whitespace().then(|| i + c.len_utf8());
        text.char_indices().filter_map(after)
    };
    let found = sentence_ends(text).find(enough).filter(near);
    found
        .or_else(|| spaces().find(enough).filter(near))
        .or_else(|| text.char_indices().map(|(i, _)| i).find(enough))
        .unwrap_or(text.len())
}

/// The paragraphs of `blocks`, a very long one in several parts.
fn parts(doc: &Doc, blocks: Range<usize>) -> Vec<Part> {
    let prose = prose(doc);
    let mut out = Vec::new();
    for block in blocks.filter(|&i| prose[i]) {
        let text = block_text(&doc.blocks[block]);
        let mut from = 0;
        while from < text.len() {
            let rest = &text[from..];
            let mut to = text.len();
            if words(rest) > LONGEST {
                // Halves rather than a long part and a crumb.
                to = from + cut(rest, (LONGEST * 2 / 3).min(words(rest) / 2));
            }
            out.push(Part { block, from, to });
            from = to;
        }
    }
    out
}

/// The text cut into pieces, each of a few parts.
pub fn pieces(doc: &Doc, blocks: Range<usize>, size: usize) -> Vec<Vec<Part>> {
    let mut out: Vec<Vec<Part>> = Vec::new();
    let mut count = 0;
    for part in parts(doc, blocks) {
        let n = words(&block_text(&doc.blocks[part.block])[part.from..part.to]);
        match out.last_mut() {
            Some(last) if count + n <= size => last.push(part),
            _ => {
                out.push(vec![part]);
                count = 0;
            }
        }
        count += n;
    }
    out
}

/// A piece in two, when the model has no room for it.
pub fn halve(piece: &[Part], texts: &[String]) -> Option<[Vec<Part>; 2]> {
    if piece.len() > 1 {
        let (a, b) = piece.split_at(piece.len() / 2);
        return Some([a.to_vec(), b.to_vec()]);
    }
    let part = piece.first()?;
    let text = &texts[part.block][part.from..part.to];
    let at = part.from + cut(text, words(text) / 2);
    let halves = [(part.from, at), (at, part.to)];
    let least = |&(from, to): &(usize, usize)| words(&texts[part.block][from..to]) >= 10;
    halves.iter().all(least).then(|| {
        halves.map(|(from, to)| {
            vec![Part {
                block: part.block,
                from,
                to,
            }]
        })
    })
}

/// Words, spaces and each other character by itself.
pub fn tokens(text: &str) -> Vec<&str> {
    let kind = |c: char| match c {
        c if unspaced(c) => 0,
        // The marks of Arabic and Hindi letters belong to the word.
        c if c.is_alphanumeric() || is_mark(c) => 1,
        c if c.is_whitespace() => 2,
        _ => 0,
    };
    let mut out = Vec::new();
    let mut start = 0;
    let mut last = 0;
    for (i, c) in text.char_indices() {
        let now = kind(c);
        if i > start && (now != last || now == 0) {
            out.push(&text[start..i]);
            start = i;
        }
        last = now;
    }
    if start < text.len() {
        out.push(&text[start..]);
    }
    out
}

fn is_mark(c: char) -> bool {
    matches!(c, '\u{0300}'..='\u{036f}' | '\u{0591}'..='\u{05c7}' | '\u{064b}'..='\u{065f}' | '\u{0900}'..='\u{0dff}')
}

/// The places where `new` differs from `old`: what is there, and what comes
/// instead. Two that have only a space between them are one.
pub fn differences(old: &str, new: &str) -> Vec<(Range<usize>, String)> {
    let (a, b) = (tokens(old), tokens(new));
    let mut out: Vec<(Range<usize>, String)> = Vec::new();
    let place = |n: usize| a[..n].iter().map(|t| t.len()).sum::<usize>();
    for op in capture_diff_slices(Algorithm::Myers, &a, &b) {
        if op.tag() == DiffTag::Equal {
            continue;
        }
        let (from, to) = (op.old_range(), op.new_range());
        let (start, end) = (place(from.start), place(from.end));
        let fresh = b[to].concat();
        match out.last_mut() {
            Some((range, words)) if old[range.end..start].trim().is_empty() => {
                words.push_str(&old[range.end..start]);
                words.push_str(&fresh);
                range.end = end;
            }
            _ => out.push((start..end, fresh)),
        }
    }
    out
}

/// Up to `most` characters before `at`, or after it.
pub fn before(text: &str, at: usize, most: usize) -> &str {
    let start = text[..at].char_indices().rev().take(most).last();
    &text[start.map_or(at, |(i, _)| i)..at]
}

pub fn after(text: &str, at: usize, most: usize) -> &str {
    let end = text[at..].char_indices().nth(most);
    &text[at..end.map_or(text.len(), |(i, _)| at + i)]
}

/// The sentences around a place, as far as `most` characters each way.
pub fn around(text: &str, place: &Range<usize>, most: usize) -> Range<usize> {
    let left = before(text, place.start, most);
    let mut from = place.start - left.len();
    if from > 0 {
        // A cut sentence at the start would look like a mistake.
        from += sentence_ends(left)
            .next()
            .or_else(|| left.find(' ').map(|i| i + 1))
            .unwrap_or(0);
    }
    let right = after(text, place.end, most);
    let mut to = place.end + right.len();
    if to < text.len() {
        let end = sentence_ends(right).last().or_else(|| right.rfind(' '));
        to = place.end + end.unwrap_or(right.len());
    }
    from..to
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::doc::{Block, Run};

    fn doc(mode: Mode, lines: &[&str]) -> Doc {
        let block = |text: &&str| Block {
            style: "p".into(),
            runs: vec![Run {
                text: text.to_string(),
                ..Run::default()
            }],
            ..Block::default()
        };
        Doc {
            mode,
            blocks: lines.iter().map(block).collect(),
            ..Doc::default()
        }
    }

    #[test]
    fn only_prose_is_edited() {
        let lines = [
            "---",
            "title: The house",
            "---",
            "# The house by the sea",
            "It was *empty*, and [cold](www.example.org/a).",
            "| Name | Age |",
            "```mermaid",
            "graph TD; the house --> the sea",
            "```",
            "~~~~",
            "```",
            "still code",
            "~~~~",
            "    let x = 1;",
            "$$",
            "a plus b",
            "$$",
            "<div class=\"note\">",
            "42",
            "",
            "- He left.",
        ];
        let found = prose(&doc(Mode::Markdown, &lines));
        let edited: Vec<&str> = lines
            .iter()
            .zip(found)
            .filter(|(_, p)| *p)
            .map(|(l, _)| *l)
            .collect();
        assert_eq!(edited, [lines[3], lines[4], lines[20]]);
        // In a Word document the same signs are what somebody wrote.
        assert!(prose(&doc(Mode::Rich, &["--- he said nothing"]))[0]);
        assert!(!prose(&doc(Mode::Text, &["for (i = 0; i < n; i++) { a[i] = b; }"]))[0]);
    }

    #[test]
    fn a_very_long_paragraph_is_cut_between_sentences() {
        let long = "The rain had stopped, and the road was empty. ".repeat(560);
        let doc = doc(Mode::Rich, &["Short.", long.trim(), "End."]);
        let found = pieces(&doc, 0..3, PIECE);
        let all: Vec<&Part> = found.iter().flatten().collect();
        assert!(found.len() > 12);
        let mut at = 0;
        for part in all.iter().filter(|p| p.block == 1) {
            assert_eq!(part.from, at);
            assert!(long[part.from..part.to].starts_with("The rain"));
            assert!(words(&long[part.from..part.to]) <= LONGEST);
            at = part.to;
        }
        assert_eq!(at, long.trim().len());
        // Without sentences and without spaces it still comes to an end.
        for text in ["word ".repeat(5000), "永".repeat(5000), "x".repeat(50_000)] {
            let texts = vec![text.clone()];
            let doc = super::tests::doc(Mode::Rich, &[&text]);
            let found = pieces(&doc, 0..1, PIECE);
            let sizes = found.iter().flatten().map(|p| words(&text[p.from..p.to]));
            assert!(sizes.max().unwrap() <= LONGEST);
            assert!(halve(&found[0], &texts).is_some());
        }
    }

    #[test]
    fn only_the_words_that_differ_are_changed() {
        let old = "He dont know, does he?";
        let new = "He doesn't know, does he?";
        assert_eq!(differences(old, new), [(3..7, "doesn't".to_string())]);
        let two = differences("a the the cat sat dwon", "a the cat sat down");
        assert_eq!(two.len(), 2);
        assert_eq!(two[1], (18..22, "down".to_string()));
        // An Arabic word with its marks is one word.
        assert_eq!(tokens("كَتَبَ الولد").len(), 3);
        assert_eq!(differences("same", "same"), []);
    }

    #[test]
    fn a_place_is_shown_with_its_sentences() {
        let text = "One is here. Two is hare. Three is far away. Four.";
        let at = text.find("hare").unwrap();
        let shown = around(text, &(at..at + 4), 21);
        assert_eq!(
            &text[shown],
            "One is here. Two is hare. Three is far away. "
        );
        let shown = around(text, &(at..at + 4), 12);
        assert_eq!(&text[shown], "Two is hare. ");
        assert_eq!(before("çok iyi", 4, 2), "ok");
        assert_eq!(after("çok iyi", 5, 40), "iyi");
    }
}
