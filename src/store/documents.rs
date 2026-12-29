//! Documents in the library.

use super::{check_id, files::read_file, lock, now_ms, read, write_atomic, Store};
use crate::{
    doc::{Doc, Home, FIELDS},
    fault::{Fault, CONFLICT},
    formats,
};
use anyhow::Result;
use serde::Serialize;
use std::{
    collections::HashMap,
    fs,
    path::Path,
    time::{SystemTime, UNIX_EPOCH},
};

#[derive(Debug, Clone, Serialize)]
pub struct DocInfo {
    pub id: String,
    pub title: String,
    pub mode: crate::doc::Mode,
    pub home: Home,
    pub unsaved: bool,
    /// Milliseconds since 1970.
    pub modified: u64,
    /// The file cannot be read; `versions` says how many older states can.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub damaged: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub versions: Option<usize>,
}

fn millis(time: SystemTime) -> u64 {
    let since = time.duration_since(UNIX_EPOCH).unwrap_or_default();
    since.as_millis() as u64
}

fn info(doc: Doc, modified: SystemTime) -> DocInfo {
    let unsaved = match &doc.home {
        Home::Library => false,
        Home::Draft => doc
            .blocks
            .iter()
            .any(|b| b.runs.iter().any(|r| !r.text.is_empty())),
        Home::File(f) => doc.rev != f.saved_rev,
    };
    DocInfo {
        id: doc.id,
        title: doc.title,
        mode: doc.mode,
        home: doc.home,
        unsaved,
        modified: millis(modified),
        damaged: false,
        versions: None,
    }
}

/// How many letters a save takes out, and of how many: what is between the
/// unchanged beginning and end.
fn taken_out(old: &Doc, new: &Doc) -> (usize, usize) {
    let text = |doc: &Doc| -> Vec<char> {
        let blocks = doc.blocks.iter();
        blocks
            .flat_map(|b| b.runs.iter().flat_map(|r| r.text.chars()).chain(['\n']))
            .collect()
    };
    let (old, new) = (text(old), text(new));
    let same = |a: &mut dyn Iterator<Item = (&char, &char)>| a.take_while(|(a, b)| a == b).count();
    let start = same(&mut old.iter().zip(&new));
    let end = same(&mut old[start..].iter().rev().zip(new[start..].iter().rev()));
    (old.len() - start - end, old.len())
}

/// Whether losing `removed` of `all` characters is a large loss.
pub(super) fn much(removed: usize, all: usize) -> bool {
    removed >= 1000 || (removed >= 100 && removed * 4 >= all)
}

impl Store {
    /// Newest change first.
    pub fn list(&self) -> Result<Vec<DocInfo>> {
        let mut listed = lock(&self.listed);
        let mut out = Vec::new();
        let mut seen = HashMap::new();
        for entry in fs::read_dir(self.root.join("docs"))? {
            let path = entry?.path();
            if path.extension().is_none_or(|e| e != "json") {
                continue;
            }
            let Ok(meta) = fs::metadata(&path) else {
                continue;
            };
            let (time, len) = (meta.modified()?, meta.len());
            let known = listed
                .remove(&path)
                .filter(|(t, l, _)| (*t, *l) == (time, len));
            let entry = match known {
                Some((_, _, info)) => info,
                None => match read(&path) {
                    Ok(doc) => info(doc, time),
                    Err(e) => {
                        eprintln!("unreadable document {}: {e:#}", path.display());
                        match self.damaged(&path, time) {
                            Some(info) => info,
                            None => continue,
                        }
                    }
                },
            };
            out.push(entry.clone());
            seen.insert(path, (time, len, entry));
        }
        *listed = seen;
        out.sort_by(|a, b| (b.modified, &b.id).cmp(&(a.modified, &a.id)));
        Ok(out)
    }

    /// A document that cannot be read is still shown: its versions may.
    fn damaged(&self, path: &Path, time: SystemTime) -> Option<DocInfo> {
        let id = path.file_stem()?.to_str()?;
        let versions = self.readable_versions(id).ok()?.len();
        Some(DocInfo {
            id: id.into(),
            title: String::new(),
            mode: Default::default(),
            home: Home::Library,
            unsaved: false,
            modified: millis(time),
            damaged: true,
            versions: Some(versions),
        })
    }

    /// The stored document, about to be changed. What a newer version of the
    /// program wrote into it would be lost by that, so the file is kept first,
    /// and it no longer claims to know more than this one does. Under `lock`.
    pub(super) fn current(&self, id: &str) -> Result<Doc> {
        let path = self.path(id)?;
        let mut doc = read(&path)?;
        if doc.fields > FIELDS {
            self.keep_version(id, &path, true)?;
            doc.fields = FIELDS;
        }
        Ok(doc)
    }

    /// Every change to a document's file goes through here.
    pub(super) fn put(&self, doc: &Doc) -> Result<()> {
        let path = self.path(&doc.id)?;
        write_atomic(&path, &serde_json::to_vec(doc)?)?;
        lock(&self.listed).remove(&path);
        Ok(())
    }

    pub fn load(&self, id: &str) -> Result<Doc> {
        let path = self.path(id)?;
        let doc = read(&path)?;
        if doc.fields >= FIELDS || lock(&self.not_upgraded).contains(id) {
            return Ok(doc);
        }
        // A converter may take minutes: nothing else waits for it, and what it
        // made counts only if the document is still the one it was given.
        let Some(upgraded) = self.upgraded(doc.clone())? else {
            // Nor does every look at it wait for a converter that fails.
            lock(&self.not_upgraded).insert(id.into());
            return Ok(doc);
        };
        let _guard = lock(&self.lock);
        let now = read(&path)?;
        if (now.rev, now.fields) != (doc.rev, doc.fields) {
            return Ok(now);
        }
        self.put(&upgraded)?;
        Ok(upgraded)
    }

    /// A document from an older version takes from its file what that version
    /// could not show; `None` while its files cannot be read.
    fn upgraded(&self, mut doc: Doc) -> Result<Option<Doc>> {
        let own = match &doc.home {
            Home::File(file) => formats::by_id(&file.format),
            _ => None,
        };
        let others = formats::FORMATS.iter().filter(|_| own.is_none());
        let mut files = Vec::new();
        for format in own.into_iter().chain(others) {
            if let Some(bytes) = self.base(&doc, format)? {
                files.push((format, bytes));
                break;
            }
        }
        // The file it came from may hold more than the one it was saved as
        // since, and a later export can still build on it.
        if let (Some(own), Some(original)) = (own, &doc.original) {
            check_id(original)?;
            let dir = self.root.join("originals");
            for format in formats::FORMATS.iter().filter(|f| f.id != own.id) {
                let names = format.extensions.iter();
                let mut paths = names.map(|e| dir.join(format!("{original}.{e}")));
                if let Some(path) = paths.find(|p| p.is_file()) {
                    files.push((format, read_file(&path)?));
                }
            }
        }
        if files.is_empty() {
            doc.fields = FIELDS;
        }
        for (format, bytes) in files {
            // It stays as it is until its files can be read.
            if formats::upgrade(&mut doc, format, &bytes).is_err() {
                return Ok(None);
            }
        }
        Ok(Some(doc))
    }

    pub fn create(&self, mut doc: Doc) -> Result<Doc> {
        let _guard = self.lock.lock().unwrap_or_else(|e| e.into_inner());
        let mut n = now_ms();
        while self.path(&n.to_string())?.exists() {
            n += 1;
        }
        doc.id = n.to_string();
        doc.rev = 1;
        doc.fields = FIELDS;
        if let Home::File(file) = &mut doc.home {
            file.saved_rev = 1;
        }
        self.put(&doc)?;
        Ok(doc)
    }

    /// Saves `doc` if it is based on the stored revision; returns the new one.
    pub fn save(&self, doc: Doc) -> Result<u64> {
        let guard = lock(&self.lock);
        let path = self.path(&doc.id)?;
        if read(&path)?.rev != doc.rev {
            let message = "the document was changed somewhere else (another window?)";
            return Err(Fault::new(CONFLICT, message).into());
        }
        let old = self.current(&doc.id)?;
        // A state from which much was removed is worth a version of its own,
        // however new the last one is. Small losses add up: what was written
        // since that version and deleted in portions is nowhere else.
        let (gone, all) = taken_out(&old, &doc);
        let before = lock(&self.removed).get(&doc.id).copied().unwrap_or(0);
        let force = much(before + gone, before + all);
        let kept = self.keep_version(&doc.id, &path, force)?;
        if !kept {
            lock(&self.removed).insert(doc.id.clone(), before + gone);
        }
        let mut doc = doc;
        doc.rev += 1;
        // Where it belongs is the server's to say; the page may be behind.
        doc.home = old.home;
        doc.original = old.original;
        // The page does not send it.
        doc.fields = old.fields;
        self.put(&doc)?;
        drop(guard);
        if kept {
            self.thin(&doc.id);
        }
        Ok(doc.rev)
    }

    /// Changes what the server alone decides about a document.
    pub(super) fn update(&self, id: &str, change: impl FnOnce(&mut Doc)) -> Result<Doc> {
        let _guard = lock(&self.lock);
        let mut doc = self.current(id)?;
        change(&mut doc);
        self.put(&doc)?;
        Ok(doc)
    }

    /// A draft stays in the library.
    pub fn keep(&self, id: &str) -> Result<Home> {
        let doc = self.update(id, |doc| {
            let gone = matches!(&doc.home, Home::File(f) if !f.path.exists());
            if gone || doc.home == Home::Draft {
                doc.home = Home::Library;
            }
        })?;
        Ok(doc.home)
    }
}
