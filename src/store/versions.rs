//! Older states of a document.

use super::{check_id, documents::much, lock, now_ms, read, write_atomic, Store, VERSION_EVERY};
use crate::doc::{Doc, FIELDS};
use anyhow::{Context, Result};
use std::{
    collections::{HashMap, HashSet},
    fs,
    path::Path,
    time::{Duration, Instant},
};

const HOUR: u128 = 60 * 60 * 1000;
const DAY: u128 = 24 * HOUR;

/// A save waits no longer than this for thinning; what is left has its turn
/// after the next version.
const THINNING: Duration = Duration::from_millis(500);

/// A version may go at the end of its day, week and quarter, each time beside
/// another one.
const STEPS: usize = 3;

/// Which of the versions (newest first) are one too many: all of the last day
/// stay, then one an hour for a week, one a day for three months and one a week
/// after that. The first and the last always stay; `thin` keeps more.
fn too_many(versions: &[u128], now: u128) -> Vec<u128> {
    let mut kept = HashSet::new();
    let inner = versions.len().saturating_sub(1);
    let spare = |&v: &u128| {
        let age = now.saturating_sub(v);
        let span = match age {
            a if a <= DAY => return false,
            a if a <= 7 * DAY => HOUR,
            a if a <= 90 * DAY => DAY,
            _ => 7 * DAY,
        };
        // The newest of its hour, day or week.
        !kept.insert((span, v / span))
    };
    let mut out: Vec<u128> = versions.iter().copied().filter(spare).collect();
    out.retain(|v| Some(v) != versions.first() && Some(v) != versions.get(inner));
    out
}

/// What thinning compares of a version.
struct Told {
    fields: u8,
    /// Each sentence, and how often it is there.
    sentences: HashMap<String, usize>,
}

impl Told {
    fn of(doc: &Doc) -> Told {
        let mut sentences = HashMap::new();
        for block in &doc.blocks {
            let text: String = block.runs.iter().map(|r| r.text.as_str()).collect();
            for sentence in text.split_inclusive(['.', '!', '?', '…', '。', '\n']) {
                *sentences.entry(sentence.trim().to_string()).or_default() += 1;
            }
        }
        Told {
            fields: doc.fields,
            sentences,
        }
    }

    /// Whether much of it is not in `newer`, counted in whole sentences: edits
    /// far apart count for what they touch, and moved text is not missed. The
    /// losses of all steps together stay below what is much.
    fn holds_more(&self, newer: &Told) -> bool {
        let (mut all, mut gone) = (0, 0);
        for (sentence, &times) in &self.sentences {
            let there = newer.sentences.get(sentence).copied().unwrap_or(0);
            let length = sentence.chars().count();
            all += length * times;
            gone += length * times.saturating_sub(there);
        }
        much(STEPS * gone, all)
    }
}

impl Store {
    fn version_path(&self, id: &str, version: u128) -> std::path::PathBuf {
        let dir = self.root.join("versions").join(id);
        dir.join(format!("{version}.json"))
    }

    /// Whether one was made: then `thin` is due, once `lock` is free.
    pub(super) fn keep_version(&self, id: &str, current: &Path, force: bool) -> Result<bool> {
        let dir = self.root.join("versions").join(id);
        fs::create_dir_all(&dir)?;
        let now = now_ms();
        // One from the future, after the clock was set back, counts as old.
        let newest = self.versions(id)?.into_iter().find(|&v| v <= now);
        let due = force || now - newest.unwrap_or(0) >= VERSION_EVERY.as_millis();
        if due {
            let mut n = now;
            while self.version_path(id, n).exists() {
                n += 1;
            }
            // Never half a copy under the name of a version.
            let data =
                fs::read(current).with_context(|| format!("cannot read {}", current.display()))?;
            write_atomic(&self.version_path(id, n), &data)
                .with_context(|| format!("cannot keep a version in {}", dir.display()))?;
            lock(&self.removed).remove(id);
        }
        Ok(due)
    }

    /// Removes those that are one too many by their age, except where the user
    /// may miss something: a version stays when sentences of it, together much,
    /// are not in the next newer version that is kept.
    ///
    /// Reading them takes seconds, and saving must not wait for that: `lock` is
    /// taken only to delete.
    pub(super) fn thin(&self, id: &str) {
        // Begun elsewhere each time, so that a long history is gone through also
        // when the program is never open for long.
        let place = now_ms() as usize;
        if let Err(e) = self.thin_until(id, place, Instant::now() + THINNING) {
            eprintln!("cannot thin the versions of {id}: {e:#}");
        }
    }

    /// `place`: which of the versions that stay by their age it begins at. What
    /// is thinned does not depend on it, because each is compared only with the
    /// next newer one that stays.
    fn thin_until(&self, id: &str, place: usize, end: Instant) -> Result<()> {
        let all = self.versions(id)?;
        let spare: HashSet<u128> = too_many(&all, now_ms()).into_iter().collect();
        let stay: Vec<usize> = (0..all.len())
            .filter(|&n| n == 0 || !spare.contains(&all[n]))
            .collect();
        if stay.is_empty() {
            return Ok(());
        }
        let start = stay[place % stay.len()];
        for part in [&all[start..], &all[..=start]] {
            if !self.thin_part(id, part, &spare, end)? {
                break;
            }
        }
        Ok(())
    }

    /// The first of `all` stays. False when it could not go through all.
    fn thin_part(
        &self,
        id: &str,
        all: &[u128],
        spare: &HashSet<u128>,
        end: Instant,
    ) -> Result<bool> {
        let told = |v| read(&self.version_path(id, v)).ok().map(|d| Told::of(&d));
        // What was read of `newer`, if it was.
        let (mut newer, mut known) = (all[0], None);
        for &version in &all[1..] {
            // Versions never change: what has to stay is read once, not at
            // every save.
            let pair = (id.to_string(), version, newer);
            if !spare.contains(&version) || lock(&self.held).contains(&pair) {
                (newer, known) = (version, None);
                continue;
            }
            if Instant::now() >= end {
                return Ok(false);
            }
            let old = told(version);
            known = known.or_else(|| told(newer));
            // What cannot be read cannot be judged, and what a newer program
            // wrote may be nowhere else.
            let holds = match (&old, &known) {
                (Some(old), Some(new)) => old.fields > FIELDS || old.holds_more(new),
                _ => true,
            };
            if holds {
                lock(&self.held).insert(pair);
                (newer, known) = (version, old);
            } else if !self.remove_beside(id, version, newer)? {
                return Ok(false);
            }
        }
        Ok(true)
    }

    /// Deletes a version that was read without `lock`, if all is still as it
    /// was: the one that stands for it is there, and so is the document, which
    /// may be in the trash by now. False when it is not.
    fn remove_beside(&self, id: &str, version: u128, newer: u128) -> Result<bool> {
        let _guard = lock(&self.lock);
        if !self.has(id) || !self.version_path(id, newer).is_file() {
            return Ok(false);
        }
        let path = self.version_path(id, version);
        if let Err(e) = fs::remove_file(&path) {
            eprintln!("cannot delete {}: {e}", path.display());
        }
        Ok(true)
    }

    /// Version timestamps (ms), newest first.
    pub fn versions(&self, id: &str) -> Result<Vec<u128>> {
        check_id(id)?;
        let dir = self.root.join("versions").join(id);
        let mut out: Vec<u128> = match fs::read_dir(dir) {
            Ok(rd) => rd
                .filter_map(|e| {
                    let path = e.ok()?.path();
                    path.extension().filter(|&e| e == "json")?;
                    path.file_stem()?.to_str()?.parse().ok()
                })
                .collect(),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Vec::new(),
            Err(e) => return Err(e.into()),
        };
        out.sort_unstable_by(|a, b| b.cmp(a));
        Ok(out)
    }

    /// Those of `versions` that open.
    pub(super) fn readable_versions(&self, id: &str) -> Result<Vec<u128>> {
        let mut out = self.versions(id)?;
        out.retain(|&v| read(&self.version_path(id, v)).is_ok());
        Ok(out)
    }

    /// The versions to offer: for a damaged document only those that open, so
    /// that the first of them brings it back.
    pub fn offered_versions(&self, id: &str) -> Result<Vec<u128>> {
        let path = self.path(id)?;
        match path.exists() && read(&path).is_err() {
            true => self.readable_versions(id),
            false => self.versions(id),
        }
    }

    pub fn restore(&self, id: &str, version: u128) -> Result<Doc> {
        let guard = lock(&self.lock);
        let path = self.path(id)?;
        let mut doc = read(&self.version_path(id, version))?;
        let damaged = path.exists() && read(&path).is_err();
        if damaged {
            // The damaged file may still be of use to somebody: set aside.
            let data = fs::read(&path)?;
            let dir = self.root.join("versions").join(id);
            write_atomic(&dir.join(format!("{}.damaged", now_ms())), &data)?;
            doc.rev += 1;
        } else {
            // What is being replaced stays reachable as a version of its own.
            let current = self.current(id)?;
            self.keep_version(id, &path, true)?;
            doc.rev = current.rev + 1;
            doc.home = current.home;
            doc.original = current.original;
        }
        doc.fields = doc.fields.min(FIELDS);
        self.put(&doc)?;
        drop(guard);
        self.thin(id);
        self.load(id)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::doc::Block;
    use std::ops::Range;

    #[test]
    fn versions_are_thinned_but_never_the_first_or_the_last() {
        let now = 1000 * 7 * DAY;
        let mut all: Vec<u128> = (0..200 * 24 * 2)
            .map(|half| now - half * HOUR / 2)
            .collect();
        let first = *all.last().unwrap();
        let gone = too_many(&all, now);
        all.retain(|v| !gone.contains(v));
        let count = |from: u128, to: u128| {
            let age = |v: &&u128| (from..to).contains(&(now - **v));
            all.iter().filter(age).count() as u128
        };
        assert_eq!(count(0, DAY + 1), 49);
        assert!((143..=146).contains(&count(DAY + 1, 7 * DAY)));
        assert!((83..=85).contains(&count(7 * DAY + 1, 90 * DAY)));
        assert!((15..=18).contains(&count(90 * DAY + 1, 200 * DAY)));
        assert!(all.contains(&now) && all.contains(&first));
        // Once thinned, nothing more goes.
        assert_eq!(too_many(&all, now), Vec::<u128>::new());
        assert_eq!(too_many(&[first + 1, first], now + 999 * DAY).len(), 0);
    }

    fn library(name: &str) -> (Store, std::path::PathBuf, Doc) {
        let dir = std::env::temp_dir().join(format!("vocalink-{name}-{}", now_ms()));
        let store = Store::open(&dir).unwrap();
        let doc = store.create(Doc::default()).unwrap();
        fs::create_dir_all(dir.join("versions").join(&doc.id)).unwrap();
        (store, dir, doc)
    }

    fn with_text(doc: &Doc, sentences: Range<usize>) -> Doc {
        let block = |n| Block {
            style: "p".into(),
            runs: vec![crate::doc::Run {
                text: format!("Sentence {n} of a long history, which is kept."),
                ..Default::default()
            }],
            ..Block::default()
        };
        Doc {
            blocks: sentences.map(block).collect(),
            ..doc.clone()
        }
    }

    fn write(store: &Store, doc: &Doc, version: u128) {
        let path = store.version_path(&doc.id, version);
        fs::write(path, serde_json::to_vec(doc).unwrap()).unwrap();
    }

    #[test]
    fn old_versions_are_read_while_others_save_and_judged_again() {
        let (store, dir, doc) = library("thin");
        // One hour, long ago: the newest of it, one that says the same, one
        // with much that is gone, and the first of all.
        let day = (now_ms() / DAY - 3) * DAY;
        let texts = [0..9, 0..99, 0..50, 0..50];
        for (n, text) in texts.into_iter().enumerate() {
            write(&store, &with_text(&doc, text), day + n as u128);
        }
        write(&store, &doc, now_ms());
        let far = Instant::now() + Duration::from_secs(60);
        std::thread::scope(|scope| {
            let guard = lock(&store.lock);
            let thinning = scope.spawn(|| store.thin_until(&doc.id, 0, far).unwrap());
            // It goes on to `day + 2`, which could go, and has to wait there.
            std::thread::sleep(Duration::from_millis(300));
            assert!(!thinning.is_finished());
            // The one that stands for it is gone meanwhile.
            fs::remove_file(store.version_path(&doc.id, day + 3)).unwrap();
            drop(guard);
        });
        let left = store.versions(&doc.id).unwrap();
        assert_eq!(left[1..], [day + 2, day + 1, day]);
        // Now nothing stands in the way of judging them, but it is in the trash.
        store.trash(&doc.id).unwrap();
        write(&store, &with_text(&doc, 0..50), day + 3);
        store.thin_until(&doc.id, 0, far).unwrap();
        assert_eq!(store.versions(&doc.id).unwrap().len(), 5);
        store.untrash(&doc.id).unwrap();
        store.thin_until(&doc.id, 0, far).unwrap();
        assert_eq!(
            store.versions(&doc.id).unwrap()[1..],
            [day + 3, day + 1, day]
        );
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn every_beginning_thins_the_same() {
        let left = |place| {
            let (store, dir, doc) = library(&format!("begin-{place}"));
            // Two days, each with an hour of versions, some with more text.
            for day in [3, 5] {
                let hour = (now_ms() / DAY - day) * DAY;
                for (n, end) in [50, 50, 99, 50, 50, 99, 99].into_iter().enumerate() {
                    write(&store, &with_text(&doc, 0..end), hour + n as u128);
                }
            }
            write(&store, &doc, DAY);
            // No time at all: nothing is judged, wherever it begins.
            store.thin_until(&doc.id, place, Instant::now()).unwrap();
            assert_eq!(store.versions(&doc.id).unwrap().len(), 15);
            let far = Instant::now() + Duration::from_secs(60);
            store.thin_until(&doc.id, place, far).unwrap();
            let left = store.versions(&doc.id).unwrap();
            fs::remove_dir_all(dir).unwrap();
            left
        };
        let first = left(0);
        assert!(first.len() < 15);
        for place in 1..7 {
            assert_eq!(left(place), first, "{place}");
        }
    }

    #[test]
    fn losses_of_the_steps_do_not_add_up() {
        let doc = Doc::default();
        // 1,000 letters or more are much: three times 500 would be lost.
        let told = |from: usize| Told::of(&with_text(&doc, from..from + 2000));
        assert!(told(0).holds_more(&told(11)));
        assert!(!told(0).holds_more(&told(5)));
    }
}
