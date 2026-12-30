//! What the editor is told: the rulesets, which the user can change, and the
//! strategies. A ruleset is written like a brief for a human editor.

use crate::store::write_atomic;
use anyhow::{bail, ensure, Context, Result};
use serde::{Deserialize, Serialize};
use std::{
    fs,
    io::ErrorKind,
    path::{Path, PathBuf},
    sync::Mutex,
};

/// How far a change may go.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Level {
    /// Only what is wrong.
    Mistakes,
    /// Also clumsy sentences.
    Light,
    /// Also order and rhythm inside a paragraph.
    Free,
}

impl Level {
    /// As the model is told.
    pub fn told(self) -> &'static str {
        match self {
            Level::Mistakes => "only what is wrong. A sentence that is correct stays as it is, also when you would write it differently.",
            Level::Light => "what is wrong, and a sentence that is clumsy or hard to understand, with as few new words as possible. A sentence that is clear and correct stays as it is, also when you would write it differently.",
            Level::Free => "what is wrong, what is clumsy, and the order and rhythm of the words inside a paragraph where that clearly helps the reader. Use the author's own words. Good sentences stay as they are.",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Strategy {
    Quick,
    Careful,
    Thorough,
    /// As a publishing house does it, for whole books.
    House,
}

impl Strategy {
    pub const ALL: [Strategy; 4] = [
        Strategy::Careful,
        Strategy::Quick,
        Strategy::Thorough,
        Strategy::House,
    ];

    /// The only model it works with: a smaller one loses its way in a book.
    pub fn needs(self) -> Option<&'static str> {
        (self == Strategy::House).then_some("qwen4-35b-a3b")
    }

    /// Whether it reads everything first and notes what happens.
    pub fn reads_first(self) -> bool {
        matches!(self, Strategy::Thorough | Strategy::House)
    }

    /// How often the pieces that changed are gone over again, at most.
    pub fn rereads(self) -> usize {
        match self {
            Strategy::Thorough => 1,
            Strategy::House => 3,
            _ => 0,
        }
    }

    pub fn id(self) -> &'static str {
        match self {
            Strategy::Quick => "quick",
            Strategy::Careful => "careful",
            Strategy::Thorough => "thorough",
            Strategy::House => "house",
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            Strategy::Quick => "Quick",
            Strategy::Careful => "Careful (recommended)",
            Strategy::Thorough => "Thorough",
            Strategy::House => "Publishing house",
        }
    }

    /// What it may honestly say about itself: experiments/editing/RESULTS.md.
    pub fn about(self) -> &'static str {
        match self {
            Strategy::Quick => "Reads the text once and shows every mistake it thinks it sees; only changes of wording are looked at twice. In our tests it found up to a fifth more mistakes than Careful, with more than twice as many needless changes.",
            Strategy::Careful => "Looks at every change twice, the second time without knowing which version is yours, and drops what is no clear improvement. It misses mistakes: in our tests more than a third with Qwen4 35B, more than half with Gemma 4 E4B, and in Turkish nearly all with Gemma 4 E4B.",
            Strategy::Thorough => "First notes what happens in the text, then works like Careful, and goes over the pieces that changed once more. Takes longer; in our one small test it found no more than Careful.",
            Strategy::House => "For a whole book. Reads all of it first and keeps notes on the story, the people and the spelling. Then it edits piece by piece with these notes, asks you about contradictions instead of changing them, proofreads everything once more, and goes over what changed until nothing more is found. Takes the longest: a novel needs several nights on a computer without a graphics chip.",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Ruleset {
    pub id: String,
    pub name: String,
    pub about: String,
    pub text: String,
    pub level: Level,
}

/// A ruleset as the page sees it.
#[derive(Debug, Clone, Serialize)]
pub struct Shown {
    #[serde(flatten)]
    pub rules: Ruleset,
    /// Came with the app.
    pub shipped: bool,
    /// Came with the app, and the user changed it.
    pub changed: bool,
}

/// What the user sends; what is missing stays as it is.
#[derive(Debug, Default, Deserialize)]
#[serde(default)]
pub struct Patch {
    pub id: Option<String>,
    pub name: Option<String>,
    pub about: Option<String>,
    pub text: Option<String>,
    pub level: Option<Level>,
}

/// Characters.
const TEXT: usize = 4000;
const NAME: usize = 60;
const ABOUT: usize = 200;
/// Rulesets of the user's own.
const MOST: usize = 100;

struct Given {
    id: &'static str,
    name: &'static str,
    about: &'static str,
    level: Level,
    text: &'static str,
}

const SHIPPED: &[Given] = &[
    Given {
        id: "proofreading",
        name: "Proofreading",
        about: "Only mistakes: spelling, grammar, punctuation, missing and doubled words.",
        level: Level::Mistakes,
        text: include_str!("words/proofreading.txt"),
    },
    Given {
        id: "article",
        name: "Article",
        about: "For newspapers, magazines and blogs: mistakes, and sentences that are hard to follow.",
        level: Level::Light,
        text: include_str!("words/article.txt"),
    },
    Given {
        id: "fiction",
        name: "Fiction",
        about: "Mistakes and slips of continuity. Your voice and your characters' voices are left alone.",
        level: Level::Mistakes,
        text: include_str!("words/fiction.txt"),
    },
    Given {
        id: "nonfiction",
        name: "Non-fiction",
        about: "For books and reports: mistakes, unclear references, and terms that change their name.",
        level: Level::Light,
        text: include_str!("words/nonfiction.txt"),
    },
    Given {
        id: "letters",
        name: "Letters and e-mail",
        about: "Mistakes, and sentences the reader could misunderstand. The tone stays yours.",
        level: Level::Light,
        text: include_str!("words/letters.txt"),
    },
    Given {
        id: "plain",
        name: "Plain language",
        about: "Shorter sentences and everyday words, for readers in a hurry. Changes the most.",
        level: Level::Free,
        text: include_str!("words/plain.txt"),
    },
    Given {
        id: "line",
        name: "Fiction, last edit before print",
        about: "Mistakes, and sentences in which a reader would stumble. For a novel that is finished.",
        level: Level::Light,
        text: include_str!("words/line.txt"),
    },
    Given {
        id: "legal",
        name: "Legal text",
        about: "Only mistakes whose correction cannot change what is agreed. Terms of law are left alone.",
        level: Level::Mistakes,
        text: include_str!("words/legal.txt"),
    },
];

impl Given {
    fn rules(&self) -> Ruleset {
        Ruleset {
            id: self.id.into(),
            name: self.name.into(),
            about: self.about.into(),
            text: self.text.trim().into(),
            level: self.level,
        }
    }
}

fn shipped(id: &str) -> Option<Ruleset> {
    SHIPPED.iter().find(|g| g.id == id).map(Given::rules)
}

/// The user's rulesets, and shipped ones the user changed, in `rulesets.json`.
pub struct Rulesets {
    file: PathBuf,
    lock: Mutex<()>,
}

fn show(rules: Ruleset) -> Shown {
    let given = shipped(&rules.id);
    Shown {
        shipped: given.is_some(),
        changed: given.is_some_and(|g| g != rules),
        rules,
    }
}

impl Rulesets {
    pub fn new(data: &Path) -> Rulesets {
        Rulesets {
            file: data.join("rulesets.json"),
            lock: Mutex::new(()),
        }
    }

    fn own(&self) -> Result<Vec<Ruleset>> {
        match fs::read(&self.file) {
            Ok(data) => serde_json::from_slice(&data).context(
                "the file with your rulesets (rulesets.json in the data folder) is damaged",
            ),
            Err(e) if e.kind() == ErrorKind::NotFound => Ok(Vec::new()),
            Err(e) => Err(e).context("cannot read your rulesets"),
        }
    }

    fn write(&self, own: &[Ruleset]) -> Result<()> {
        write_atomic(&self.file, &serde_json::to_vec_pretty(own)?)
            .context("cannot save your rulesets")
    }

    /// The shipped ones first. A damaged file does not take those away, and is
    /// never written over.
    pub fn all(&self) -> Vec<Shown> {
        let own = self.own().unwrap_or_else(|e| {
            eprintln!("{e:#}");
            Vec::new()
        });
        let changed = |given: Ruleset| {
            own.iter()
                .find(|o| o.id == given.id)
                .cloned()
                .unwrap_or(given)
        };
        let first = SHIPPED.iter().map(|g| changed(g.rules()));
        let others = own.iter().filter(|o| shipped(&o.id).is_none()).cloned();
        first.chain(others).map(show).collect()
    }

    pub fn get(&self, id: &str) -> Result<Ruleset> {
        let found = self.all().into_iter().find(|s| s.rules.id == id);
        Ok(found.context("this ruleset is not there any more")?.rules)
    }

    /// A new one, or one that was deleted and comes back under its `id`.
    pub fn create(&self, patch: Patch) -> Result<Shown> {
        let _guard = self.lock.lock().unwrap_or_else(|e| e.into_inner());
        let mut own = self.own()?;
        ensure!(
            own.len() < MOST,
            "there is room for {MOST} rulesets; delete one first"
        );
        let id = match patch.id.clone() {
            Some(id) => {
                let fine = |c: char| c.is_ascii_lowercase() || c.is_ascii_digit();
                ensure!(
                    !id.is_empty() && id.len() <= 40 && id.chars().all(fine),
                    "bad id"
                );
                own.retain(|o| o.id != id || shipped(&o.id).is_none());
                ensure!(
                    own.iter().all(|o| o.id != id),
                    "this ruleset is there already"
                );
                id
            }
            None => {
                let mut n = crate::store::now_ms();
                while own.iter().any(|o| o.id == format!("own{n}")) {
                    n += 1;
                }
                format!("own{n}")
            }
        };
        let rules = Ruleset {
            id,
            name: String::new(),
            about: String::new(),
            text: String::new(),
            level: Level::Mistakes,
        };
        let rules = changed(rules, patch)?;
        own.push(rules.clone());
        self.write(&own)?;
        Ok(show(rules))
    }

    pub fn change(&self, id: &str, patch: Patch) -> Result<Shown> {
        let _guard = self.lock.lock().unwrap_or_else(|e| e.into_inner());
        let mut own = self.own()?;
        let at = own.iter().position(|o| o.id == id);
        let old = at.map(|i| own[i].clone()).or_else(|| shipped(id));
        let rules = changed(old.context("this ruleset is not there any more")?, patch)?;
        match at {
            Some(i) => own[i] = rules.clone(),
            None => own.push(rules.clone()),
        }
        self.write(&own)?;
        Ok(show(rules))
    }

    /// Returns the deleted one, so that it can come back; for a shipped one,
    /// what it is now: as it was shipped.
    pub fn delete(&self, id: &str) -> Result<Shown> {
        let _guard = self.lock.lock().unwrap_or_else(|e| e.into_inner());
        let mut own = self.own()?;
        let deleted = own.iter().position(|o| o.id == id).map(|i| own.remove(i));
        if deleted.is_some() {
            self.write(&own)?;
        }
        match shipped(id).or(deleted) {
            Some(rules) => Ok(show(rules)),
            None => bail!("this ruleset is not there any more"),
        }
    }
}

fn changed(mut rules: Ruleset, patch: Patch) -> Result<Ruleset> {
    let trimmed = |new: Option<String>, old: String| new.map_or(old, |n| n.trim().to_string());
    rules.name = trimmed(patch.name, rules.name);
    rules.about = trimmed(patch.about, rules.about);
    rules.text = trimmed(patch.text, rules.text);
    rules.level = patch.level.unwrap_or(rules.level);
    let long = |text: &str| text.chars().count();
    ensure!(!rules.name.is_empty(), "give the ruleset a name");
    ensure!(
        !rules.text.is_empty(),
        "write down what the editor should do"
    );
    ensure!(
        long(&rules.name) <= NAME,
        "the name can have {NAME} characters at most"
    );
    ensure!(
        long(&rules.about) <= ABOUT,
        "the description can have {ABOUT} characters at most"
    );
    ensure!(
        long(&rules.text) <= TEXT,
        "the rules can have {TEXT} characters at most"
    );
    Ok(rules)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_shipped_ruleset_can_be_changed_and_put_back() {
        let dir = std::env::temp_dir().join(format!("vocalink-rules-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        let rules = Rulesets::new(&dir);
        let before = rules.get("fiction").unwrap();
        assert_eq!(rules.all().len(), SHIPPED.len());
        for shown in rules.all() {
            assert!(shown.shipped && !shown.changed);
            let text = &shown.rules.text;
            assert!(text.len() > 200 && text.chars().count() <= TEXT);
        }
        let patch = |name: &str| Patch {
            name: Some(name.into()),
            ..Patch::default()
        };
        let shown = rules.change("fiction", patch("Mine")).unwrap();
        assert!(shown.shipped && shown.changed && shown.rules.text == before.text);
        assert_eq!(rules.all()[2].rules.name, "Mine");
        assert_eq!(rules.delete("fiction").unwrap().rules, before);
        assert_eq!(rules.get("fiction").unwrap(), before);

        assert!(rules.create(patch("No text")).is_err());
        let own = Patch {
            text: Some("Only commas.".into()),
            level: Some(Level::Light),
            ..patch("Commas")
        };
        let own = rules.create(own).unwrap().rules;
        let gone = rules.delete(&own.id).unwrap().rules;
        assert!(rules.get(&own.id).is_err() && rules.delete(&own.id).is_err());
        let back: Patch = serde_json::from_value(serde_json::to_value(&gone).unwrap()).unwrap();
        assert_eq!(rules.create(back).unwrap().rules, own);
        let long = Patch {
            text: Some("x".repeat(TEXT + 1)),
            ..Patch::default()
        };
        assert!(rules.change(&own.id, long).is_err());
        // A damaged file is not written over.
        fs::write(&rules.file, "[{").unwrap();
        assert_eq!(rules.all().len(), SHIPPED.len());
        assert!(rules.change("fiction", patch("x")).is_err());
        assert_eq!(fs::read_to_string(&rules.file).unwrap(), "[{");
        fs::remove_dir_all(dir).unwrap();
    }
}
