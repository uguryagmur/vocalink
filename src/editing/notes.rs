//! What code can tell about a whole text without a model: the names and how
//! they are spelled, the spelling variant, the quotation marks and dashes. Each
//! question gets only the notes that concern its piece.

use super::text::{tokens, words};
use serde::{Deserialize, Serialize};
use std::{
    collections::{BTreeMap, HashMap, HashSet},
    sync::LazyLock,
};

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Notes {
    /// The most used first.
    pub names: Vec<Name>,
    /// Holds for every piece: spelling variant, quotation marks, dashes.
    pub habits: Vec<String>,
    /// The spelling of an English text, when it is clear.
    pub british: Option<bool>,
    /// `thorough`: what happens, in order.
    pub story: Vec<Told>,
}

/// What happens up to a piece, and after the one before.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Told {
    pub piece: usize,
    pub text: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Name {
    pub name: String,
    pub times: usize,
}

/// More names than this are not kept: the least used go first.
const NAMES: usize = 200;
/// Names told with one question.
const TOLD: usize = 20;

/// British and American spellings that are not also other words, without their
/// endings.
const VARIANTS: &[(&str, &str)] = &[
    ("colour", "color"),
    ("favour", "favor"),
    ("honour", "honor"),
    ("neighbour", "neighbor"),
    ("behaviour", "behavior"),
    ("behavioural", "behavioral"),
    ("harbour", "harbor"),
    ("labour", "labor"),
    ("rumour", "rumor"),
    ("humour", "humor"),
    ("flavour", "flavor"),
    ("centre", "center"),
    ("theatre", "theater"),
    ("kilometre", "kilometer"),
    ("centimetre", "centimeter"),
    ("millimetre", "millimeter"),
    ("litre", "liter"),
    ("grey", "gray"),
    ("travelled", "traveled"),
    ("travelling", "traveling"),
    ("defence", "defense"),
    ("jewellery", "jewelry"),
    ("plough", "plow"),
    ("mould", "mold"),
    ("realise", "realize"),
    ("recognise", "recognize"),
    ("organise", "organize"),
    ("apologise", "apologize"),
    ("analyse", "analyze"),
    ("catalogue", "catalog"),
    ("moustache", "mustache"),
    ("pyjamas", "pajamas"),
];

/// Here the American word is also another one ("a parking meter", "to tire"):
/// they tell nothing about a text and are not put right.
const DOUBTFUL: [(&str, &str); 4] = [
    ("metre", "meter"),
    ("metres", "meters"),
    ("tyre", "tire"),
    ("tyres", "tires"),
];

const PREFIXES: [&str; 8] = ["", "un", "dis", "re", "mis", "over", "multi", "water"];
/// Not "al" (literal), "ous" (humorous), "ary" (honorary), "ist" (humorist):
/// they are the same in both.
const ENDINGS: [&str; 24] = [
    "", "s", "ed", "er", "ers", "ing", "ings", "ish", "y", "able", "ably", "ation", "ations",
    "ational", "ful", "fully", "less", "ly", "ite", "ites", "hood", "hoods", "man", "men",
];

/// From each British form to the American one, and back.
static FORMS: LazyLock<[HashMap<String, String>; 2]> = LazyLock::new(|| {
    let with = |word: &str, ending: &str| match word.strip_suffix('e') {
        Some(stem) if ending.starts_with(['a', 'e', 'i']) => format!("{stem}{ending}"),
        _ => format!("{word}{ending}"),
    };
    let mut forms = [HashMap::new(), HashMap::new()];
    for (british, american) in VARIANTS {
        for ending in ENDINGS {
            let (b, a) = (with(british, ending), with(american, ending));
            forms[1].insert(a.clone(), b.clone());
            forms[0].insert(b, a);
        }
    }
    // Also the plural of "analysis", everywhere.
    forms[0].remove("analyses");
    forms
});

/// The American form of a British word, or the British one of an American word.
fn other_form(word: &str, british: bool) -> Option<String> {
    let forms = &FORMS[usize::from(!british)];
    PREFIXES.iter().find_map(|prefix| {
        let form = forms.get(word.strip_prefix(prefix)?)?;
        Some(format!("{prefix}{form}"))
    })
}

/// Whether two texts differ only in British and American forms of the same words.
pub fn only_variants(old: &str, new: &str) -> bool {
    let (old, new) = (old.to_lowercase(), new.to_lowercase());
    let (a, b) = (tokens(&old), tokens(&new));
    let variant = |a: &str, b: &str| {
        DOUBTFUL.contains(&(a, b)) || other_form(a, true).is_some_and(|other| other == b)
    };
    old != new
        && a.len() == b.len()
        && a.iter()
            .zip(&b)
            .all(|(a, b)| a == b || variant(a, b) || variant(b, a))
}

/// Clearly one and not the other; a text that mixes them has no habit.
fn mostly(a: usize, b: usize) -> bool {
    a >= 2 && a >= 5 * b
}

fn british(text: &str) -> Option<bool> {
    let lower = text.to_lowercase();
    let (mut british, mut american) = (0, 0);
    for word in tokens(&lower) {
        british += usize::from(other_form(word, true).is_some());
        american += usize::from(other_form(word, false).is_some());
    }
    if mostly(british, american) {
        Some(true)
    } else {
        mostly(american, british).then_some(false)
    }
}

fn habits(text: &str, british: Option<bool>) -> Vec<String> {
    let mut out = Vec::new();
    if let Some(british) = british {
        let name = if british { "British" } else { "American" };
        out.push(format!("The spelling is {name}: keep it."));
    }
    let count = |c: char| text.matches(c).count();
    let quotes = [
        ('"', "\"…\""),
        ('“', "“…”"),
        ('„', "„…“"),
        ('«', "«…»"),
        ('»', "»…«"),
    ];
    let used = quotes.iter().max_by_key(|(c, _)| count(*c));
    if let Some((c, shown)) = used.filter(|(c, _)| count(*c) >= 2) {
        // « and » both occur; which comes first tells how they are used.
        let first = text.find(['«', '»']).map(|i| &text[i..]);
        let shown = match c {
            '«' | '»' if first.is_some_and(|t| t.starts_with('»')) => "»…«",
            '«' | '»' => "«…»",
            _ => shown,
        };
        out.push(format!("Quotation marks are written {shown}: keep them."));
    }
    let dashes = [('—', "—"), ('–', "–")];
    if let Some((_, dash)) = dashes.iter().find(|(c, _)| mostly(count(*c), 0)) {
        out.push(format!("The dash is written {dash}: keep it."));
    }
    out
}

/// A word that begins with a capital inside a sentence, more often than not
/// written so. German writes every noun with one: there it needs a neighbour
/// that is one as well, or nothing is said.
fn names(texts: &[&str], lang: &str) -> Vec<Name> {
    let mut inside: HashMap<&str, usize> = HashMap::new();
    let mut all: HashMap<&str, usize> = HashMap::new();
    let mut small: HashSet<String> = HashSet::new();
    for text in texts {
        let mut start = true;
        for token in tokens(text) {
            let Some(first) = token.chars().next() else {
                continue;
            };
            if first.is_alphabetic() {
                if first.is_uppercase() && token.chars().count() > 1 {
                    *all.entry(token).or_default() += 1;
                    if !start {
                        *inside.entry(token).or_default() += 1;
                    }
                } else {
                    small.insert(token.to_string());
                }
                start = false;
            } else if !first.is_whitespace() && !",;'’-".contains(first) {
                // After a full stop, a quotation mark or a colon a capital says
                // nothing.
                start = true;
            }
        }
    }
    let mut out: Vec<Name> = inside
        .into_iter()
        .filter(|(name, times)| *times >= 2 && !small.contains(&name.to_lowercase()))
        .map(|(name, _)| Name {
            name: name.to_string(),
            times: all[name],
        })
        .collect();
    if lang == "de" {
        out.clear();
    }
    out.sort_by(|a, b| b.times.cmp(&a.times).then(a.name.cmp(&b.name)));
    out.truncate(NAMES);
    out
}

impl Notes {
    /// `given`: the names the author listed in the settings of the document.
    pub fn read(texts: &[&str], lang: &str, given: &str) -> Notes {
        let whole = texts.join("\n");
        let mut names = names(texts, lang);
        for name in given.split(',').map(str::trim).filter(|n| !n.is_empty()) {
            names.retain(|n| n.name != name);
            let times = whole.matches(name).count().max(1);
            names.insert(
                0,
                Name {
                    name: name.into(),
                    times,
                },
            );
        }
        names.truncate(NAMES);
        let british = british(&whole).filter(|_| lang == "en");
        Notes {
            habits: habits(&whole, british),
            british,
            names,
            story: Vec::new(),
        }
    }

    /// New words in the spelling of the text: "neighborhod" becomes
    /// "neighbourhood" where colours are colours.
    pub fn in_variant(&self, new: &str) -> String {
        let Some(british) = self.british else {
            return new.to_string();
        };
        let kept = |word: &str| other_form(word, !british).unwrap_or_else(|| word.to_string());
        tokens(new).into_iter().map(kept).collect()
    }

    /// Whether this word is a name of the text.
    pub fn is_name(&self, word: &str) -> bool {
        let part = |n: &Name| n.name == word || n.name.split_whitespace().any(|w| w == word);
        self.names.iter().any(part)
    }

    /// What concerns a piece, as lines for the model.
    pub fn told(&self, piece: &str) -> String {
        let mut out: Vec<String> = Vec::new();
        let here = |n: &&Name| piece.contains(&n.name);
        let names: Vec<&str> = self
            .names
            .iter()
            .filter(here)
            .take(TOLD)
            .map(|n| n.name.as_str())
            .collect();
        if !names.is_empty() {
            out.push(format!(
                "Names, spelled as the author wants them: {}.",
                names.join(", ")
            ));
        }
        out.extend(self.habits.iter().cloned());
        out.join("\n")
    }

    /// The story so far, before piece `n`, for `thorough`.
    pub fn told_before(&self, n: usize) -> String {
        let so_far: Vec<&str> = self
            .story
            .iter()
            .filter(|t| t.piece < n)
            .map(|t| t.text.as_str())
            .collect();
        match so_far.is_empty() {
            true => String::new(),
            false => format!("What happened before: {}", so_far.join(" ")),
        }
    }

    /// The older half of the story, when all of it is longer than `most`
    /// words: it has to become shorter.
    pub fn too_long(&self, most: usize) -> Option<&[Told]> {
        let all: usize = self.story.iter().map(|t| words(&t.text)).sum();
        (all > most && self.story.len() > 1).then(|| &self.story[..self.story.len().div_ceil(2)])
    }

    /// `short` in the place of the first `count` entries.
    pub fn shorten(&mut self, count: usize, short: String) {
        let old: Vec<Told> = self.story.drain(..count).collect();
        if let Some(last) = old.last() {
            let piece = last.piece;
            self.story.insert(0, Told { piece, text: short });
        }
    }

    /// As the user could read it in `memory.md`.
    pub fn markdown(&self) -> String {
        let mut out = String::from("# Notes for this text\n");
        for habit in &self.habits {
            out += &format!("\n- {habit}");
        }
        if !self.names.is_empty() {
            out += "\n\n## Names\n";
            let by: BTreeMap<&str, usize> = self
                .names
                .iter()
                .map(|n| (n.name.as_str(), n.times))
                .collect();
            for (name, times) in by {
                out += &format!("\n- {name} ({times})");
            }
        }
        if !self.story.is_empty() {
            out += "\n\n## What happens\n";
            for part in &self.story {
                out += &format!("\n- {}", part.text);
            }
        }
        out + "\n"
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn code_finds_names_and_habits() {
        let text = "“The colour is grey,” said Tomasz. She looked at Agnes. The clock had stopped — again — and Agnes laughed. “Go home,” said Tomasz to Agnes. But nobody went. He asked But no.";
        let notes = Notes::read(&[text], "en", "Halloran");
        let names: Vec<&str> = notes.names.iter().map(|n| n.name.as_str()).collect();
        assert_eq!(names, ["Halloran", "Agnes", "Tomasz"]);
        assert!(notes.is_name("Agnes") && !notes.is_name("But"));
        assert_eq!(notes.habits.len(), 3, "{:?}", notes.habits);
        assert!(notes.habits[0].contains("British") && notes.habits[1].contains("“…”"));
        assert!(
            notes.told("Agnes left.").contains("Agnes.")
                && !notes.told("Agnes left.").contains("Tomasz")
        );
        assert!(notes.markdown().contains("- Agnes (3)"));
        assert!(Notes::read(&["»Ja«, sagte er. »Nein.«"], "de", "").habits[0].contains("»…«"));
        assert_eq!(
            Notes::read(&["Das Haus. Im Haus. Am Haus."], "de", "").names,
            []
        );
    }

    #[test]
    fn a_variant_is_no_mistake() {
        assert!(only_variants("colours", "colors") && only_variants("organizing", "organising"));
        let british = Notes::read(&["The colour of the harbour."], "en", "");
        assert_eq!(british.in_variant("neighborhood"), "neighbourhood");
        assert_eq!(british.in_variant("catalogue"), "catalogue");
        assert_eq!(Notes::default().in_variant("neighbor"), "neighbor");
        assert!(!only_variants("colr", "color") && !only_variants("grey", "great"));
    }

    #[test]
    fn a_variant_inside_another_word_is_none() {
        let british = Notes::read(&["The colour of the harbour."], "en", "");
        for word in [
            "entire",
            "literally",
            "laboratory",
            "tired",
            "literal",
            "stingray",
            "parking meter",
        ] {
            assert_eq!(british.in_variant(word), word);
        }
        assert_eq!(
            british.in_variant("They realized its unfavorable, moldy centers."),
            "They realised its unfavourable, mouldy centres."
        );
        let american = Notes::read(&["The color of the harbor."], "en", "");
        for word in ["two analyses", "catalog", "humorous"] {
            assert_eq!(american.in_variant(word), word);
        }
        assert_eq!(american.in_variant("dishonoured"), "dishonored");
        let spelling = |text: &str| Notes::read(&[text], "en", "").british;
        assert_eq!(spelling("He was tired. The entire house was tired."), None);
        assert_eq!(spelling("They organised the catalogue."), Some(true));
        assert_eq!(spelling("They organized the catalog."), Some(false));
        // A mistake is not another spelling, whatever is in the word.
        assert!(!only_variants("litrally", "literally"));
        assert!(only_variants("ten metres", "ten meters"));
        assert!(!only_variants("the colour", "colour"));
    }
}
