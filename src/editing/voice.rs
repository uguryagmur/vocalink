//! What no change may do to a voice: bring in the wording that language models
//! like far more than people do, or correct how somebody talks.

use super::{
    check::close,
    text::{around, tokens},
};
use std::ops::Range;

/// As the words begin, in lower case. A change that brings one the text did not
/// have is dropped, unless it only repairs the author's own word.
const AI_WORDS: &[&str] = &[
    // English: words
    "delv",
    "tapestr",
    "underscor",
    "intricate",
    "intricac",
    "seamless",
    "vibrant",
    "pivotal",
    "crucial",
    "moreover",
    "furthermore",
    "additionally",
    "consequently",
    "notably",
    "ultimately",
    "leverag",
    "robust",
    "foster",
    "showcas",
    "realm",
    "nuanced",
    "elevat",
    "embark",
    "multifaceted",
    "bustling",
    "meticulous",
    "unwavering",
    "poignant",
    "palpable",
    "myriad",
    "plethora",
    "holistic",
    "beacon",
    "comprehensive",
    "enhanc",
    "transformative",
    "streamlin",
    "garner",
    "captivat",
    "indelible",
    "nestled",
    "boasts",
    "ever-evolving",
    "ever-changing",
    "game-chang",
    // English: habits
    "testament to",
    "landscape of",
    "navigate the",
    "in essence",
    "in conclusion",
    "in today's",
    "important to note",
    "worth noting",
    "a sense of",
    "hung in the air",
    "couldn't help but",
    "serves as",
    "served as a",
    "stands as",
    "plays a role",
    "a key role",
    "sheds light",
    "shed light",
    "not only",
    "not just",
    "not merely",
    "more than just",
    // German
    "darüber hinaus",
    "zudem",
    "nahtlos",
    "facettenreich",
    "unerlässlich",
    "maßgeblich",
    "tauch ein",
    "eintauchen",
    "zeugnis von",
    "ganzheitlich",
    "vielschichtig",
    "wegweisend",
    "bahnbrechend",
    "unterstreich",
    "zusammenfassend",
    "eine vielzahl",
    "nicht nur",
    "eine entscheidende rolle",
    "eine wichtige rolle",
    "in der heutigen",
    "wichtig zu beachten",
    // Turkish
    "ayrıca belirtmek",
    "belirtmek gerekir",
    "bununla birlikte",
    "sonuç olarak",
    "derinlemesine",
    "bütüncül",
    "kapsamlı",
    "adeta bir",
    "gözler önüne ser",
    "önemli bir rol",
    "kusursuz bir şekilde",
    "büyüleyici",
    "eşsiz bir",
    "yalnızca bir",
    "günümüz dünyasında",
    // French and Spanish
    "en outre",
    "par ailleurs",
    "incontournable",
    "sans faille",
    "además,",
    "fundamental",
    "sin fisuras",
];

/// Whether `new` brings such wording; `whole` is the text in lower case.
pub fn brings_ai_wording(old: &str, new: &str, whole: &str) -> bool {
    let (old, new) = (old.to_lowercase(), new.to_lowercase());
    let repaired = |found: &str| {
        // "elevater" to "elevator" is the author's word.
        let word = tokens(&new).into_iter().find(|t| t.starts_with(found));
        word.is_some_and(|w| tokens(&old).iter().any(|o| close(o, w)))
    };
    let begins = |word: &str| {
        let starts = |(at, _): (usize, &str)| {
            let before = new[..at].chars().next_back();
            !before.is_some_and(char::is_alphanumeric)
        };
        new.match_indices(word).any(starts)
    };
    AI_WORDS
        .iter()
        .any(|w| begins(w) && !whole.contains(w) && !repaired(w))
}

/// Words that only somebody who talks like that writes down.
const DIALECT: &[&str] = &[
    "ain't", "warn't", "'em", "gonna", "dunno", "reckon", "o'", "y'all", "nowt", "owt", "summat",
    "aye", "afore", "whaur", "ye", "yer", "wi", "tae", "nae", "dinna", "dinnae", "cannae",
    "wasnae", "didnae", "naebody", "sivilize", "innit", "knowed", "allus", "thee", "isch", "nich",
    "nix", "dat", "wat", "ick", "napıyon", "gelcem",
];

/// What is a mistake in print and grammar in a mouth: "we was", "them boots".
const SPOKEN: &[(&str, &str)] = &[
    ("was", "were"),
    ("were", "was"),
    ("don't", "doesn't"),
    ("weren't", "wasn't"),
    ("wasn't", "weren't"),
    ("ain't", "isn't"),
    ("ain't", "aren't"),
    ("ain't", "haven't"),
    ("ain't", "hasn't"),
    ("ain't", "am"),
    ("done", "did"),
    ("done", "have"),
    ("seen", "saw"),
    ("seen", "have"),
    ("come", "came"),
    ("give", "gave"),
    ("knowed", "knew"),
    ("them", "those"),
    ("me", "my"),
    ("what", "that"),
    ("what", "who"),
    ("nothing", "anything"),
    ("no", "any"),
    ("never", "ever"),
    ("nobody", "anybody"),
    ("good", "well"),
    ("is", "are"),
    ("has", "have"),
    ("got", "have"),
    ("like", "as"),
];

/// Words with their apostrophes, in lower case.
fn heard(text: &str) -> Vec<String> {
    let text = text.to_lowercase().replace(['’', '‘'], "'");
    let word = |c: char| c.is_alphanumeric() || c == '\'';
    text.split(|c| !word(c))
        .filter(|w| !w.is_empty())
        .map(str::to_string)
        .collect()
}

fn is_dialect(word: &str) -> bool {
    // Scots: wouldnae, cannae.
    DIALECT.contains(&word) || word.ends_with("dnae") || word.ends_with("nnae")
}

/// How often a text writes down how somebody talks.
fn dialect(text: &str) -> usize {
    let known = |w: &&String| is_dialect(w);
    heard(text).iter().filter(known).count()
}

/// The words of the speech around a place, without its marks.
fn speech<'a>(text: &'a str, place: &Range<usize>) -> Option<&'a str> {
    let mut open: Option<usize> = None;
    for (i, c) in text.char_indices() {
        match (c, open) {
            // „ and » begin in German what “ and « end.
            ('"' | '“' | '„' | '«' | '»', None) => open = Some(i + c.len_utf8()),
            ('"' | '”' | '“' | '«' | '»', Some(from)) => {
                if from <= place.start && place.end <= i {
                    return Some(&text[from..i]);
                }
                open = None;
            }
            _ => {}
        }
    }
    // A speech that goes on in the next paragraph has no second mark.
    open.filter(|from| *from <= place.start)
        .map(|from| &text[from..])
}

/// Whether a change corrects how somebody talks: in a speech, or anywhere when
/// a narrator talks like that. A misspelled word is still one.
pub fn is_talk(text: &str, place: &Range<usize>, new: &str) -> bool {
    let teller = dialect(text) >= 3;
    let said = speech(text, place);
    if !teller && said.is_none() {
        return false;
    }
    let (old, new) = (heard(&text[place.clone()]), heard(new));
    let (gone, come): (Vec<&String>, Vec<&String>) = (
        old.iter().filter(|w| !new.contains(w)).collect(),
        new.iter().filter(|w| !old.contains(w)).collect(),
    );
    gone.iter().any(|w| is_dialect(w))
        || SPOKEN
            .iter()
            .any(|(is, should)| gone.iter().any(|w| w == is) && come.iter().any(|w| w == should))
}

/// Whether a change only takes away words that stand a second time nearby, not
/// one right after the other: that is rhythm more often than a slip.
pub fn is_rhythm(text: &str, place: &Range<usize>, new: &str) -> bool {
    let old = heard(&text[place.clone()]);
    let left = heard(new);
    let gone: Vec<&String> = old.iter().filter(|w| !left.contains(w)).collect();
    let near = around(text, place, 200);
    let mut others = heard(&text[near.start..place.start]);
    others.extend(heard(&text[place.end..near.end]));
    let small = |w: &str| w.chars().count() <= 3;
    let real: Vec<&&String> = gone.iter().filter(|w| !small(w)).collect();
    !real.is_empty() && real.iter().all(|w| others.contains(w))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn talk_is_left_as_it_is_said() {
        let talk = |text: &str, is: &str, new: &str| {
            let at = text.find(is).unwrap();
            is_talk(text, &(at..at + is.len()), new)
        };
        assert!(talk("“It were on the side,” he said.", "were", "was"));
        assert!(talk("„Ick weiß dat nich“, sagte er.", "dat", "das"));
        assert!(talk("\"Give me them boots.", "them", "those"));
        // The narrator of a novel in dialect.
        let told = "It warn't no use, I reckon, and we was tired, and it ain't over.";
        assert!(talk(told, "was", "were"));
        assert!(talk("\"She'd know whaur it was.\"", "whaur", "where"));
        assert!(talk("\"She wouldnae look.\"", "wouldnae", "would not"));
        // The same words where nobody speaks, and a slip in a speech.
        assert!(!talk("He came. “Yes.” It were on the side.", "were", "was"));
        assert!(!talk("“I know teh way,” he said.", "teh", "the"));
        assert!(!talk("“Who have taken it?” he said.", "have", "has"));
    }

    #[test]
    fn the_wording_of_models_is_known() {
        let brings = |old: &str, new: &str| brings_ai_wording(old, new, "a plain text, crucial");
        assert!(brings("a busy town", "a bustling town"));
        assert!(brings("Und er", "Zudem er") && brings("Ama bu", "Bununla birlikte bu"));
        assert!(brings("a sign of", "a testament to"));
        // The text has it, it is the author's own word, or part of another one.
        assert!(!brings("key", "crucial") && !brings("the elevater", "the elevator"));
        assert!(!brings("it", "seams") && !brings("x", "unfostered"));
    }
}
