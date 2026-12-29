//! What becomes of a change the model asked for. Code drops whatever could
//! spoil the text; what is left is cut to the words that really differ.

use super::{
    notes::{only_variants, Notes},
    rules::Level,
    text::{differences, tokens, words},
    voice,
};
use serde::Deserialize;
use std::{collections::HashSet, ops::Range};

/// One entry of the model's list. The names of the fields are in the order in
/// which they are to be written: a form is written by the alphabet.
#[derive(Debug, Clone, Deserialize)]
pub struct Asked {
    /// The number of the paragraph, from 1.
    pub at: usize,
    pub is: String,
    pub kind: String,
    pub should: String,
    pub why: String,
}

pub const KINDS: [&str; 8] = [
    "spelling",
    "grammar",
    "punctuation",
    "wording",
    "clarity",
    "repetition",
    "consistency",
    "style",
];

/// Longest reason, in characters.
pub const WHY: usize = 120;

/// A change to a paragraph: what stands at `place` becomes `new`.
#[derive(Debug, Clone, PartialEq)]
pub struct Found {
    pub place: Range<usize>,
    pub new: String,
    pub kind: String,
    pub why: String,
}

/// What a change is checked against.
pub struct Against<'a> {
    /// The paragraph, or the part of it that was asked about.
    pub text: &'a str,
    /// The whole text, in lower case.
    pub whole: &'a str,
    pub notes: &'a Notes,
    pub level: Level,
    /// `old` and `new` of what the user did not want.
    pub refused: &'a HashSet<(String, String)>,
}

/// Small words that tell a language from its neighbours.
const SMALL: &[(&str, &[&str])] = &[
    (
        "en",
        &[
            "the", "and", "of", "to", "is", "was", "that", "with", "for", "it",
        ],
    ),
    (
        "de",
        &[
            "der", "die", "das", "und", "ist", "nicht", "ein", "mit", "zu", "den",
        ],
    ),
    (
        "fr",
        &[
            "le", "la", "les", "et", "est", "une", "des", "dans", "que", "pas",
        ],
    ),
    (
        "es",
        &[
            "el", "los", "las", "y", "es", "una", "que", "con", "por", "del",
        ],
    ),
    (
        "tr",
        &[
            "ve", "bir", "bu", "için", "ile", "da", "de", "ama", "çok", "gibi",
        ],
    ),
];

/// The language most of the small words belong to, when it is clear.
fn language(text: &str) -> Option<&'static str> {
    let text = text.to_lowercase();
    let count = |list: &[&str]| tokens(&text).iter().filter(|t| list.contains(t)).count();
    let mut found: Vec<(usize, &str)> = SMALL.iter().map(|(l, list)| (count(list), *l)).collect();
    found.sort_by(|a, b| b.cmp(a));
    (found[0].0 >= 2 && found[0].0 > 2 * found[1].0).then_some(found[0].1)
}

/// The alphabets a text uses, roughly.
fn alphabets(text: &str) -> HashSet<u8> {
    let of = |c: char| match c {
        '\u{0370}'..='\u{03ff}' => 1,
        '\u{0400}'..='\u{04ff}' => 2,
        '\u{0590}'..='\u{05ff}' => 3,
        '\u{0600}'..='\u{06ff}' => 4,
        '\u{0900}'..='\u{0dff}' => 5,
        '\u{3040}'..='\u{9fff}' => 6,
        '\u{ac00}'..='\u{d7af}' => 7,
        _ => 0,
    };
    text.chars().filter(|c| c.is_alphabetic()).map(of).collect()
}

/// Quotation marks and apostrophes of one kind.
fn plain(text: &str) -> String {
    text.chars()
        .map(|c| match c {
            '’' | '‘' | '‚' | '`' | '´' | '‹' | '›' => '\'',
            '“' | '”' | '„' | '«' | '»' => '"',
            '\u{a0}' | '\u{202f}' => ' ',
            c => c,
        })
        .collect()
}

/// Sorted characters of `text` that are among `signs`.
fn signs(text: &str, signs: &str) -> Vec<char> {
    let mut found: Vec<char> = text.chars().filter(|c| signs.contains(*c)).collect();
    found.sort_unstable();
    found
}

/// The numbers of a text, also those of footnote marks.
fn numbers(text: &str) -> Vec<String> {
    let numeric = |c: char| c.is_numeric();
    let mut found: Vec<String> = text
        .split(|c| !numeric(c))
        .filter(|n| !n.is_empty())
        .map(str::to_string)
        .collect();
    found.sort();
    found
}

/// The words with a slash, an at sign or a dot inside: addresses.
fn addresses(text: &str) -> Vec<&str> {
    let address = |w: &&str| w.contains(":/") || w.contains("www.") || w.contains('@');
    text.split_whitespace().filter(address).collect()
}

/// How many words may be changed at once, and how many may be added.
fn room(level: Level) -> (usize, usize) {
    match level {
        Level::Mistakes => (6, 2),
        Level::Light => (25, 4),
        Level::Free => (60, 8),
    }
}

/// The changes `asked` stands for, or why it is dropped.
pub fn check(asked: &Asked, against: &Against) -> Result<Vec<Found>, &'static str> {
    let text = against.text;
    let (is, should) = (asked.is.trim(), asked.should.trim());
    if is.is_empty() {
        return Err("no place");
    }
    let mut places = text.match_indices(is);
    let (Some((at, _)), None) = (places.next(), places.next()) else {
        return Err("not there once");
    };
    let mut parts = differences(is, should);
    // Words far apart are changes of their own when only mistakes are
    // corrected; a sentence that is made clearer is one change.
    let near = |gap: &str| against.level != Level::Mistakes || words(gap) <= 2;
    let mut joined: Vec<(Range<usize>, String)> = Vec::new();
    for (range, new) in parts.drain(..) {
        match joined.last_mut() {
            Some((last, words)) if near(&is[last.end..range.start]) => {
                words.push_str(&is[last.end..range.start]);
                words.push_str(&new);
                last.end = range.end;
            }
            _ => joined.push((range, new)),
        }
    }
    if joined.is_empty() {
        return Err("nothing changes");
    }
    joined
        .into_iter()
        .map(|(range, new)| {
            let (place, new) = whole_words(text, at + range.start..at + range.end, new);
            let new = against.notes.in_variant(&new);
            allowed(&text[place.clone()], &new, against)?;
            if against.level != Level::Mistakes && voice::is_rhythm(text, &place, &new) {
                return Err("a repetition of the author");
            }
            if voice::is_talk(text, &place, &new) {
                return Err("how somebody talks");
            }
            Ok(Found {
                place,
                new,
                kind: KINDS
                    .iter()
                    .find(|k| **k == asked.kind)
                    .unwrap_or(&"wording")
                    .to_string(),
                why: reason(asked.why.trim(), text),
            })
        })
        .collect()
}

/// The reason, unless it is clearly in another language than the text.
fn reason(why: &str, text: &str) -> String {
    let other = language(why).is_some_and(|w| language(text).is_some_and(|t| t != w));
    if other {
        return String::new();
    }
    why.chars().take(WHY).collect()
}

/// The place widened to whole words, so that a reader sees "its" for "it's" and
/// a word with its new comma, and never nothing at all.
fn whole_words(text: &str, place: Range<usize>, new: String) -> (Range<usize>, String) {
    let inside = |c: char| !c.is_whitespace();
    let left = |at: usize| {
        let before = text[..at].trim_end_matches(inside);
        before.len()
    };
    let right = |at: usize| text.len() - text[at..].trim_start_matches(inside).len();
    let old = &text[place.clone()];
    // A word that is taken out with its space leaves nothing to widen.
    if new.is_empty() && old.ends_with(char::is_whitespace) && !old.trim().is_empty() {
        return (place, new);
    }
    let joins = |c: Option<char>| c.is_some_and(inside);
    let mut from = place.start;
    let mut to = place.end;
    let unspaced = |c: char| c as u32 >= 0x3000;
    if joins(text[..from].chars().next_back()) && !old.starts_with(char::is_whitespace) {
        from = left(from);
    }
    if joins(text[to..].chars().next())
        && !old.ends_with(char::is_whitespace)
        && !new.ends_with(char::is_whitespace)
    {
        to = right(to);
    }
    if text[from..to].chars().any(unspaced) {
        // No spaces to stop at.
        (from, to) = (place.start, place.end);
    }
    if from == to {
        // Only new words: the word before them, or after them, is shown again.
        let before = text[..from].trim_end().len();
        let word = text[..before].char_indices().next_back().map(|(i, c)| {
            if unspaced(c) {
                i
            } else {
                left(before)
            }
        });
        match word {
            Some(word) => from = word,
            None => to = right(to + text[to..].len() - text[to..].trim_start().len()),
        }
    }
    let new = format!("{}{new}{}", &text[from..place.start], &text[place.end..to]);
    (from..to, new)
}

fn allowed(old: &str, new: &str, against: &Against) -> Result<(), &'static str> {
    if old == new || plain(old) == plain(new) {
        return Err("nothing changes");
    }
    let (most, more) = room(against.level);
    if words(old).max(words(new)) > most || words(new) > words(old) + words(old) / 3 + more {
        return Err("too large");
    }
    if new.is_empty() && words(old) > 2 && against.level == Level::Mistakes {
        return Err("too large");
    }
    if new.contains(['\n', '\r']) || new.chars().any(char::is_control) {
        return Err("not a line");
    }
    if numbers(old) != numbers(new) {
        return Err("a number");
    }
    if addresses(old) != addresses(new) {
        return Err("a link");
    }
    // Also footnote marks in the text, as they are written in print.
    if signs(old, "*_`#[]<>|~\\^{}=†‡") != signs(new, "*_`#[]<>|~\\^{}=†‡") {
        return Err("a sign of the format");
    }
    // Where one comma may be left out, or could be a semicolon, has changed with
    // the times: a missing one can be a mistake, the author's own is a choice.
    let bare = |text: &str| text.replace([',', ';', ':', ' '], "");
    if against.level != Level::Free
        && bare(old) == bare(new)
        && signs(new, ",").len() < signs(old, ",").len()
        && !old.contains(",,")
    {
        return Err("a comma of the author");
    }
    if signs(new, "—–").len() > signs(old, "—–").len() {
        return Err("a new dash");
    }
    if !alphabets(new).is_subset(&alphabets(against.text)) {
        return Err("another language");
    }
    if words(new) >= 6
        && language(new).is_some_and(|l| language(against.text).is_some_and(|t| t != l))
    {
        return Err("another language");
    }
    if only_variants(old, new) {
        return Err("only another spelling");
    }
    names(old, new, against)?;
    if voice::brings_ai_wording(old, new, against.whole) {
        return Err("AI wording");
    }
    if against
        .refused
        .contains(&(old.to_string(), new.to_string()))
    {
        return Err("refused before");
    }
    Ok(())
}

/// No name of the text may go, and none may come that is not in it.
fn names(old: &str, new: &str, against: &Against) -> Result<(), &'static str> {
    let (before, after) = (tokens(old), tokens(new));
    if before
        .iter()
        .any(|w| against.notes.is_name(w) && !after.contains(w))
    {
        return Err("a name");
    }
    // A capital where the old words had none: a sentence may begin there, but
    // the word has to be known.
    let new_name = after.iter().any(|w| {
        let capital = w.chars().next().is_some_and(char::is_uppercase);
        let lower = w.to_lowercase();
        capital
            && w.chars().count() > 1
            && !before.contains(w)
            && !against.notes.is_name(w)
            && !against.whole.contains(&lower)
            // The same word, repaired: "Novemeber".
            && !before.iter().any(|b| close(&b.to_lowercase(), &lower))
    });
    if new_name {
        return Err("a name");
    }
    Ok(())
}

/// Whether one word may be the other, misspelled.
pub fn close(a: &str, b: &str) -> bool {
    let (a, b): (Vec<char>, Vec<char>) = (a.chars().collect(), b.chars().collect());
    let mut row: Vec<usize> = (0..=b.len()).collect();
    for (i, x) in a.iter().enumerate() {
        let mut corner = row[0];
        row[0] = i + 1;
        for (j, y) in b.iter().enumerate() {
            let change = corner + usize::from(x != y);
            corner = row[j + 1];
            row[j + 1] = change.min(corner + 1).min(row[j] + 1);
        }
    }
    row[b.len()] <= (a.len().max(b.len()) / 3).max(1)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn asked(is: &str, should: &str) -> Asked {
        Asked {
            at: 1,
            is: is.into(),
            kind: "grammar".into(),
            should: should.into(),
            why: "w".repeat(200),
        }
    }

    const TEXT: &str = "Agnes dont know the the way to 14 Hill Road, said Agnes; see *here* or www.a.org/x at 9. It was good and it was good. He wore a gray coat.";

    fn run(level: Level, is: &str, should: &str) -> Result<Vec<(String, String)>, &'static str> {
        let notes = Notes::read(&[TEXT, "And so Agnes went, and Agnes came."], "en", "");
        let refused = HashSet::from([("coat.".to_string(), "coat!".to_string())]);
        let whole = TEXT.to_lowercase();
        let against = Against {
            text: TEXT,
            whole: &whole,
            notes: &notes,
            level,
            refused: &refused,
        };
        let found = check(&asked(is, should), &against)?;
        assert!(found.iter().all(|f| f.why.len() == WHY));
        Ok(found
            .into_iter()
            .map(|f| (TEXT[f.place].to_string(), f.new))
            .collect())
    }

    #[test]
    fn what_is_left_is_the_words_that_differ() {
        let one = |is, should| run(Level::Mistakes, is, should).unwrap();
        let pair = |a: &str, b: &str| (a.to_string(), b.to_string());
        assert_eq!(
            one("Agnes dont know the", "Agnes doesn't know the"),
            [pair("dont", "doesn't")]
        );
        assert_eq!(one("know the the way", "know the way"), [pair("the ", "")]);
        // A new comma is shown with its word.
        assert_eq!(
            one("good and it was", "good, and it was"),
            [pair("good", "good,")]
        );
        // Two mistakes far from each other can be decided one by one.
        let two = one(
            "It was good and it was good. He wore",
            "It is good and it was good. He wears",
        );
        assert_eq!(two.len(), 2);
        let whole = run(
            Level::Light,
            "Agnes dont know the the way",
            "Agnes doesn't know the way",
        );
        assert_eq!(whole.unwrap().len(), 1);
    }

    #[test]
    fn what_could_spoil_the_text_is_dropped() {
        for (is, should, why) in [
            ("nowhere", "somewhere", "not there once"),
            ("it was good", "it was fine", "nothing"),
            ("It was good", "It was good", "nothing changes"),
            ("14 Hill Road", "15 Hill Road", "a number"),
            ("said Agnes; see", "said Anna; see", "a name"),
            ("said Agnes; see", "said she; see", "a name"),
            ("He wore", "Marcus wore", "a name"),
            ("see *here* or", "see here or", "a sign of the format"),
            ("www.a.org/x at", "www.a.org/y at", "a link"),
            ("wore a gray", "wore a grey", "only another spelling"),
            ("good and it", "good — and it", "a new dash"),
            ("a gray coat.", "a vibrant gray coat.", "AI wording"),
            ("wore a gray", "wore a серый", "another language"),
            ("gray coat.", "gray coat!", "refused before"),
            (
                "He wore a gray coat.",
                "He was wearing a coat that was gray and long.",
                "too large",
            ),
        ] {
            let found = run(Level::Mistakes, is, should);
            if why == "nothing" {
                // "it was good" stands there once, "It was good" is another.
                assert!(found.is_ok());
            } else {
                assert_eq!(found, Err(why), "{is} -> {should}");
            }
        }
        let german = "He wore a gray coat.";
        assert_eq!(
            run(
                Level::Free,
                german,
                "Er trug den Mantel und der ist nicht grau."
            ),
            Err("another language")
        );
    }

    #[test]
    fn the_authors_commas_and_repetitions_stay() {
        let text = "He knew, that she lied, he left. Everyone looked up, and everyone looked sad. It was the the end.";
        let run = |level, is: &str, should: &str| {
            let against = Against {
                text,
                whole: &text.to_lowercase(),
                notes: &Notes::default(),
                level,
                refused: &HashSet::new(),
            };
            check(&asked(is, should), &against).map(|f| f.len())
        };
        let comma = Err("a comma of the author");
        assert_eq!(run(Level::Mistakes, "He knew, that", "He knew that"), comma);
        assert_eq!(run(Level::Light, "she lied, he", "she lied; he"), comma);
        assert_eq!(
            run(Level::Mistakes, "lied, he left", "lied, he, left"),
            Ok(1)
        );
        let shorter = ("up, and everyone looked sad", "up, sad");
        let kept = Err("a repetition of the author");
        assert_eq!(run(Level::Light, shorter.0, shorter.1), kept);
        assert_eq!(run(Level::Light, "was the the end", "was the end"), Ok(1));
    }

    #[test]
    fn a_reason_in_another_language_is_left_out() {
        let text = "It was the end of the road, and she knew that it was.";
        let german = "Es ist das Pronomen und nicht der Artikel.";
        assert_eq!(reason(german, text), "");
        assert_eq!(reason("The end is near.", text), "The end is near.");
    }

    #[test]
    fn a_misspelled_word_is_close_to_the_right_one() {
        assert!(close("novemeber", "november") && !close("no", "yes"));
        assert!(!close("house", "garden"));
    }
}
