//! Documents on disk. Every write is atomic, older versions are kept and
//! nothing is ever erased: deleting moves a document to `trash/`.

use crate::{
    doc::Doc,
    fault::{Fault, CONFLICT},
};
use anyhow::{bail, Context, Result};
use serde::Serialize;
use std::{
    fs,
    io::Write,
    path::{Path, PathBuf},
    sync::Mutex,
    time::{Duration, SystemTime, UNIX_EPOCH},
};

const VERSION_EVERY: Duration = Duration::from_secs(10 * 60);

pub struct Store {
    root: PathBuf,
    lock: Mutex<()>,
}

#[derive(Serialize)]
pub struct DocInfo {
    pub id: String,
    pub title: String,
}

pub fn now_ms() -> u128 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis()
}

/// Ids become file names, so only digits are accepted.
fn check_id(id: &str) -> Result<()> {
    if id.is_empty() || !id.bytes().all(|b| b.is_ascii_digit()) {
        bail!("bad id");
    }
    Ok(())
}

/// Writes to a temporary file first, so a crash never leaves half a file.
pub fn write_atomic(path: &Path, data: &[u8]) -> Result<()> {
    let tmp = path.with_extension("tmp");
    let mut f = fs::File::create(&tmp)?;
    f.write_all(data)?;
    f.sync_all()?;
    fs::rename(&tmp, path)?;
    Ok(())
}

impl Store {
    pub fn open(root: &Path) -> Result<Store> {
        fs::create_dir_all(root).with_context(|| format!("cannot create {}", root.display()))?;
        // Other accounts on the computer must not be able to read the books.
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            fs::set_permissions(root, fs::Permissions::from_mode(0o700))?;
        }
        for dir in ["docs", "versions", "audio", "trash", "originals"] {
            fs::create_dir_all(root.join(dir))
                .with_context(|| format!("cannot create {}", root.join(dir).display()))?;
        }
        Ok(Store {
            root: root.to_path_buf(),
            lock: Mutex::new(()),
        })
    }

    fn path(&self, id: &str) -> Result<PathBuf> {
        check_id(id)?;
        Ok(self.root.join("docs").join(format!("{id}.json")))
    }

    pub fn list(&self) -> Result<Vec<DocInfo>> {
        let mut out = Vec::new();
        for entry in fs::read_dir(self.root.join("docs"))? {
            let path = entry?.path();
            if path.extension().is_some_and(|e| e == "json") {
                match read(&path) {
                    Ok(d) => out.push(DocInfo {
                        id: d.id,
                        title: d.title,
                    }),
                    Err(e) => eprintln!("unreadable document {}: {e:#}", path.display()),
                }
            }
        }
        out.sort_by(|a, b| b.id.cmp(&a.id));
        Ok(out)
    }

    pub fn load(&self, id: &str) -> Result<Doc> {
        read(&self.path(id)?)
    }

    pub fn create(&self, mut doc: Doc) -> Result<Doc> {
        let _guard = self.lock.lock().unwrap_or_else(|e| e.into_inner());
        let mut n = now_ms();
        while self.path(&n.to_string())?.exists() {
            n += 1;
        }
        doc.id = n.to_string();
        doc.rev = 1;
        write_atomic(&self.path(&doc.id)?, &serde_json::to_vec(&doc)?)?;
        Ok(doc)
    }

    /// Saves `doc` if it is based on the stored revision; returns the new one.
    pub fn save(&self, doc: Doc) -> Result<u64> {
        let _guard = self.lock.lock().unwrap_or_else(|e| e.into_inner());
        let path = self.path(&doc.id)?;
        let old = read(&path)?;
        if old.rev != doc.rev {
            let message = "the document was changed somewhere else (another window?)";
            return Err(Fault::new(CONFLICT, message).into());
        }
        self.keep_version(&doc.id, &path, false)?;
        let mut doc = doc;
        doc.rev += 1;
        write_atomic(&path, &serde_json::to_vec(&doc)?)?;
        Ok(doc.rev)
    }

    fn keep_version(&self, id: &str, current: &Path, force: bool) -> Result<()> {
        let dir = self.root.join("versions").join(id);
        fs::create_dir_all(&dir)?;
        let newest = self.versions(id)?.first().copied().unwrap_or(0);
        if force || now_ms().saturating_sub(newest) >= VERSION_EVERY.as_millis() {
            let mut n = now_ms();
            while dir.join(format!("{n}.json")).exists() {
                n += 1;
            }
            fs::copy(current, dir.join(format!("{n}.json")))?;
        }
        Ok(())
    }

    /// Version timestamps (ms), newest first.
    pub fn versions(&self, id: &str) -> Result<Vec<u128>> {
        check_id(id)?;
        let dir = self.root.join("versions").join(id);
        let mut out: Vec<u128> = match fs::read_dir(dir) {
            Ok(rd) => rd
                .filter_map(|e| e.ok()?.path().file_stem()?.to_str()?.parse().ok())
                .collect(),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Vec::new(),
            Err(e) => return Err(e.into()),
        };
        out.sort_unstable_by(|a, b| b.cmp(a));
        Ok(out)
    }

    pub fn restore(&self, id: &str, version: u128) -> Result<Doc> {
        let _guard = self.lock.lock().unwrap_or_else(|e| e.into_inner());
        let path = self.path(id)?;
        let mut doc = read(
            &self
                .root
                .join("versions")
                .join(id)
                .join(format!("{version}.json")),
        )?;
        // What is being replaced stays reachable as a version of its own.
        let current = read(&path)?;
        self.keep_version(id, &path, true)?;
        doc.rev = current.rev + 1;
        write_atomic(&path, &serde_json::to_vec(&doc)?)?;
        Ok(doc)
    }

    pub fn trash(&self, id: &str) -> Result<()> {
        let _guard = self.lock.lock().unwrap_or_else(|e| e.into_inner());
        let to = self.root.join("trash").join(format!("{id}.json"));
        fs::rename(self.path(id)?, to)?;
        Ok(())
    }

    /// Keeps the imported Word file, which saving as Word builds on.
    pub fn save_original(&self, docx: &[u8]) -> Result<String> {
        let dir = self.root.join("originals");
        let mut n = now_ms();
        while dir.join(format!("{n}.docx")).exists() {
            n += 1;
        }
        write_atomic(&dir.join(format!("{n}.docx")), docx)?;
        Ok(n.to_string())
    }

    pub fn original(&self, id: &str) -> Result<Vec<u8>> {
        check_id(id)?;
        let path = self.root.join("originals").join(format!("{id}.docx"));
        fs::read(&path).with_context(|| format!("cannot read {}", path.display()))
    }

    /// Keeps the original recording, so no dictation is lost if recognition fails.
    pub fn save_audio(&self, id: &str, wav: &[u8]) -> Result<PathBuf> {
        check_id(id)?;
        let dir = self.root.join("audio").join(id);
        fs::create_dir_all(&dir)?;
        let mut n = now_ms();
        while dir.join(format!("{n}.wav")).exists() {
            n += 1;
        }
        let path = dir.join(format!("{n}.wav"));
        fs::write(&path, wav)?;
        Ok(path)
    }
}

fn read(path: &Path) -> Result<Doc> {
    let data = fs::read(path).with_context(|| format!("cannot read {}", path.display()))?;
    serde_json::from_slice(&data).with_context(|| format!("damaged file {}", path.display()))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp() -> (Store, PathBuf) {
        let dir = std::env::temp_dir().join(format!(
            "vocalink-test-{}-{:?}",
            now_ms(),
            std::thread::current().id()
        ));
        (Store::open(&dir).unwrap(), dir)
    }

    #[test]
    fn stale_save_is_refused_and_restore_is_reversible() {
        let (store, dir) = temp();
        let mut doc = store
            .create(Doc {
                title: "one".into(),
                ..Doc::default()
            })
            .unwrap();
        let stale = doc.clone();
        doc.title = "two".into();
        doc.rev = store.save(doc.clone()).unwrap();
        let refused = store.save(stale).unwrap_err();
        assert_eq!(refused.downcast_ref::<Fault>().unwrap().code, CONFLICT);
        assert_eq!(store.load(&doc.id).unwrap().title, "two");

        let first = *store.versions(&doc.id).unwrap().last().unwrap();
        assert_eq!(store.restore(&doc.id, first).unwrap().title, "one");
        let newest = store.versions(&doc.id).unwrap()[0];
        assert_eq!(store.restore(&doc.id, newest).unwrap().title, "two");

        assert!(store.load("../etc").is_err());
        fs::remove_dir_all(dir).unwrap();
    }
}
