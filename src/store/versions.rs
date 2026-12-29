//! Older states of a document.

use super::{check_id, lock, now_ms, read, write_atomic, Store, VERSION_EVERY};
use crate::doc::{Doc, FIELDS};
use anyhow::{Context, Result};
use std::{fs, path::Path};

const HOUR: u128 = 60 * 60 * 1000;
const DAY: u128 = 24 * HOUR;

/// Which of the versions (newest first) are one too many: all of the last day
/// stay, then one an hour for a week, one a day for three months and one a week
/// after that. The first and the last always stay.
fn too_many(versions: &[u128], now: u128) -> Vec<u128> {
    let mut kept = std::collections::HashSet::new();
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

impl Store {
    fn version_path(&self, id: &str, version: u128) -> std::path::PathBuf {
        let dir = self.root.join("versions").join(id);
        dir.join(format!("{version}.json"))
    }

    pub(super) fn keep_version(&self, id: &str, current: &Path, force: bool) -> Result<()> {
        let dir = self.root.join("versions").join(id);
        fs::create_dir_all(&dir)?;
        let now = now_ms();
        // One from the future, after the clock was set back, counts as old.
        let newest = self.versions(id)?.into_iter().find(|&v| v <= now);
        if force || now - newest.unwrap_or(0) >= VERSION_EVERY.as_millis() {
            let mut n = now;
            while self.version_path(id, n).exists() {
                n += 1;
            }
            // Never half a copy under the name of a version.
            let data =
                fs::read(current).with_context(|| format!("cannot read {}", current.display()))?;
            write_atomic(&self.version_path(id, n), &data)
                .with_context(|| format!("cannot keep a version in {}", dir.display()))?;
            self.thin(id, now)?;
        }
        Ok(())
    }

    fn thin(&self, id: &str, now: u128) -> Result<()> {
        for version in too_many(&self.versions(id)?, now) {
            let path = self.version_path(id, version);
            // What a newer program wrote may be nowhere else.
            if read(&path).is_ok_and(|doc| doc.fields > FIELDS) {
                continue;
            }
            if let Err(e) = fs::remove_file(&path) {
                eprintln!("cannot delete {}: {e}", path.display());
            }
        }
        Ok(())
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
        self.load(id)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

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
}
