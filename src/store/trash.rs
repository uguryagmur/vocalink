//! What was deleted. The program never empties it by itself.

use super::{check_id, lock, read, sync_folder, Store};
use anyhow::{anyhow, ensure, Context, Result};
use serde::Serialize;
use std::{
    fs,
    io::ErrorKind,
    path::{Path, PathBuf},
    time::{SystemTime, UNIX_EPOCH},
};

#[derive(Debug, Serialize)]
pub struct Trashed {
    pub id: String,
    pub title: String,
    pub words: usize,
    /// Milliseconds since 1970.
    pub deleted: u64,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub damaged: bool,
    /// For a damaged one, how many of its versions open.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub versions: Option<usize>,
}

const NOT_THERE: &str = "this document is not in the trash";

/// Removes a file or a folder; that there is none is as good.
fn remove(path: &Path) -> Result<()> {
    let removed = match fs::symlink_metadata(path) {
        Ok(meta) if meta.is_dir() => fs::remove_dir_all(path),
        Ok(_) => fs::remove_file(path),
        Err(e) => Err(e),
    };
    match removed {
        Err(e) if e.kind() != ErrorKind::NotFound => {
            Err(e).with_context(|| format!("cannot delete {}", path.display()))
        }
        _ => Ok(()),
    }
}

/// The files of a folder; a folder that is not there has none.
fn entries(dir: &Path) -> Result<Vec<PathBuf>> {
    match fs::read_dir(dir) {
        Ok(found) => found.map(|e| Ok(e?.path())).collect(),
        Err(e) if e.kind() == ErrorKind::NotFound => Ok(Vec::new()),
        Err(e) => Err(e.into()),
    }
}

fn name(path: &Path) -> &str {
    path.file_name()
        .and_then(|n| n.to_str())
        .unwrap_or_default()
}

impl Store {
    /// Where AI Editing keeps its jobs, each in a folder named by the document.
    pub fn editing(&self) -> PathBuf {
        self.root.join("editing")
    }

    /// Whether the document is in the library, not in the trash.
    pub fn has(&self, id: &str) -> bool {
        self.path(id).is_ok_and(|p| p.is_file())
    }

    fn trashed_path(&self, id: &str) -> Result<PathBuf> {
        check_id(id)?;
        Ok(self.root.join("trash").join(format!("{id}.json")))
    }

    pub fn trash(&self, id: &str) -> Result<()> {
        let _guard = lock(&self.lock);
        let (from, to) = (self.path(id)?, self.trashed_path(id)?);
        // A moved file keeps its time: it is to say when it was deleted.
        if let Ok(file) = fs::File::options().write(true).open(&from) {
            let _ = file.set_modified(SystemTime::now());
        }
        fs::rename(&from, &to)?;
        sync_folder(&to);
        sync_folder(&from);
        Ok(())
    }

    pub fn untrash(&self, id: &str) -> Result<()> {
        let _guard = lock(&self.lock);
        let (from, to) = (self.trashed_path(id)?, self.path(id)?);
        ensure!(!to.exists(), NOT_THERE);
        fs::rename(&from, &to).context(NOT_THERE)?;
        sync_folder(&to);
        sync_folder(&from);
        Ok(())
    }

    /// Last deleted first.
    pub fn trashed(&self) -> Result<Vec<Trashed>> {
        let mut out = Vec::new();
        for path in entries(&self.root.join("trash"))? {
            let Some(id) = name(&path).strip_suffix(".json") else {
                continue;
            };
            if check_id(id).is_err() {
                continue;
            }
            let time = fs::metadata(&path).and_then(|m| m.modified()).ok();
            let since = time.and_then(|t| t.duration_since(UNIX_EPOCH).ok());
            let doc = read(&path);
            let damaged = doc.is_err();
            let versions = match damaged {
                true => Some(self.readable_versions(id)?.len()),
                false => None,
            };
            let doc = doc.unwrap_or_default();
            let words = |b: &crate::doc::Block| {
                let text: String = b.runs.iter().map(|r| r.text.as_str()).collect();
                text.split_whitespace().count()
            };
            out.push(Trashed {
                id: id.into(),
                words: doc.blocks.iter().map(words).sum(),
                title: doc.title,
                deleted: since.unwrap_or_default().as_millis() as u64,
                damaged,
                versions,
            });
        }
        out.sort_by(|a, b| (b.deleted, &b.id).cmp(&(a.deleted, &a.id)));
        Ok(out)
    }

    /// Delete for good: the document, its versions, the copies of its files, its
    /// recordings and what the assistant suggested for it. The document leaves the trash last, so that what failed
    /// can be tried again.
    pub fn forget(&self, id: &str) -> Result<()> {
        // Nobody is writing a copy of its file meanwhile.
        let _files = lock(&self.files);
        let _guard = lock(&self.lock);
        let trashed = self.trashed_path(id)?;
        ensure!(trashed.is_file() && !self.path(id)?.exists(), NOT_THERE);
        let versions = self.root.join("versions").join(id);
        let originals = self.root.join("originals");
        // A damaged document may still name its original in a version.
        let came_from = read(&trashed).ok().and_then(|d| d.original).or_else(|| {
            let found = entries(&versions).ok()?;
            found.iter().find_map(|p| read(p).ok()?.original)
        });
        let came_from = came_from.filter(|o| check_id(o).is_ok() && !self.shared(id, o));
        for path in entries(&originals)? {
            let (stem, rest) = name(&path).split_once('.').unwrap_or_default();
            // Its own copies start with its number; the untouched original
            // has a number of its own.
            let own = stem == id && (rest.starts_with("last.") || rest.starts_with("kept-"));
            if own || came_from.as_deref() == Some(stem) {
                remove(&path)?;
            }
        }
        remove(&versions)?;
        // Nobody dictates into a document in the trash.
        remove(&self.root.join("audio").join(id))?;
        remove(&self.editing().join(id))?;
        remove(&self.root.join("docs").join(format!("{id}.tmp")))?;
        remove(&trashed)?;
        lock(&self.removed).remove(id);
        lock(&self.not_upgraded).remove(id);
        sync_folder(&trashed);
        Ok(())
    }

    /// Whether another document came from this original. A damaged one is
    /// searched as it is, with its versions.
    fn shared(&self, id: &str, original: &str) -> bool {
        let named = format!("\"original\":\"{original}\"");
        let names = |path: &PathBuf| {
            // What cannot be looked into might.
            fs::read(path).map_or(true, |data| {
                data.windows(named.len()).any(|w| w == named.as_bytes())
            })
        };
        ["docs", "trash"].iter().any(|dir| {
            let Ok(found) = entries(&self.root.join(dir)) else {
                return true;
            };
            found.iter().any(|path| {
                let other = name(path).strip_suffix(".json").filter(|&o| o != id);
                let Some(other) = other else {
                    return false;
                };
                match read(path) {
                    Ok(doc) => doc.original.as_deref() == Some(original),
                    Err(_) => {
                        let versions = self.root.join("versions").join(other);
                        names(path) || entries(&versions).map_or(true, |v| v.iter().any(names))
                    }
                }
            })
        })
    }

    /// Deletes for good all that is in the trash.
    pub fn empty_trash(&self) -> Result<()> {
        let mut failed = None;
        for one in self.trashed()? {
            if let Err(e) = self.forget(&one.id) {
                failed = Some(anyhow!(e));
            }
        }
        failed.map_or(Ok(()), Err)
    }
}
