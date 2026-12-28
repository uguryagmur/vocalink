//! Documents on disk. Every write is atomic, older versions are kept and
//! nothing is ever erased: deleting moves a document to `trash/`.
//!
//! A document may belong to a file elsewhere. `originals/` holds what was in
//! that file when it came in (never changed) and, per format, what was last
//! written to it, which the next save builds on.

use crate::{
    doc::{Block, Doc, FileHome, Home},
    fault::{Fault, CHANGED_ON_DISK, CONFLICT, NO_FILE},
    formats::{self, Format, Saved},
};
use anyhow::{anyhow, bail, Context, Result};
use serde::Serialize;
use sha2::{Digest as _, Sha256};
use std::{
    collections::HashMap,
    fs,
    io::{ErrorKind, Read as _, Seek as _, Write},
    path::{Path, PathBuf},
    sync::{Mutex, MutexGuard},
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

const VERSION_EVERY: Duration = Duration::from_secs(10 * 60);

/// A recording whose words were never delivered may be the only copy of them,
/// so it stays this long whatever the setting says.
const UNDELIVERED: u32 = 30;

/// Larger than any book; reading more would only exhaust the memory.
const FILE_LIMIT: u64 = 100 << 20;

/// A recording whose words are on their way to the page.
struct Answered {
    recording: PathBuf,
    /// The words, as `letters` has them.
    words: String,
    at: Instant,
}

/// The longest a save that was made without some words can still be on its way
/// when they have been sent to the page.
const UNDER_WAY: Duration = Duration::from_secs(2);

/// What a text says, without what a page may change on the way: spaces,
/// capitals and punctuation.
fn letters(text: &str) -> String {
    let kept = text.chars().filter(|c| c.is_alphanumeric());
    kept.flat_map(char::to_lowercase).collect()
}

fn letters_of(blocks: &[Block]) -> String {
    let runs = blocks.iter().flat_map(|b| &b.runs);
    letters(&runs.map(|r| r.text.as_str()).collect::<String>())
}

pub struct Store {
    root: PathBuf,
    lock: Mutex<()>,
    /// Held while files elsewhere are read or written, which may take long;
    /// autosave must not wait for that. Taken before `lock`.
    files: Mutex<()>,
    /// Held while recordings are added or cleared away, so that a new one never
    /// loses its folder.
    audio: Mutex<()>,
    /// Recordings whose words were sent to the page, by document, until it has
    /// stored them.
    answered: Mutex<HashMap<String, Vec<Answered>>>,
    /// What the list shows, so that it does not read every book every time;
    /// valid while the document's file has this time and size.
    listed: Mutex<HashMap<PathBuf, (SystemTime, u64, DocInfo)>>,
    pending: Mutex<Pending>,
}

/// What was opened from outside the page and it has not been told yet.
#[derive(Debug, Default, Serialize)]
pub struct Pending {
    pub docs: Vec<String>,
    pub notes: Vec<String>,
}

#[derive(Debug, Clone, Serialize)]
pub struct DocInfo {
    pub id: String,
    pub title: String,
    pub mode: crate::doc::Mode,
    pub home: Home,
    pub unsaved: bool,
    /// Milliseconds since 1970.
    pub modified: u64,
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
    let since = modified.duration_since(UNIX_EPOCH).unwrap_or_default();
    DocInfo {
        id: doc.id,
        title: doc.title,
        mode: doc.mode,
        home: doc.home,
        unsaved,
        modified: since.as_millis() as u64,
    }
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(|e| e.into_inner())
}

fn sum(bytes: &[u8]) -> String {
    Sha256::digest(bytes)
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

/// A regular file of a sensible size: never a pipe that would not end.
fn read_file(path: &Path) -> Result<Vec<u8>> {
    let cannot = || format!("cannot read {}", path.display());
    let meta = fs::metadata(path).with_context(cannot)?;
    if !meta.is_file() || meta.len() > FILE_LIMIT {
        bail!("{} is not a file VocalInk can open", path.display());
    }
    let mut out = Vec::new();
    fs::File::open(path)
        .with_context(cannot)?
        .take(FILE_LIMIT)
        .read_to_end(&mut out)
        .with_context(cannot)?;
    Ok(out)
}

/// Writes a file of the user's so that it is never left half written: a new file
/// next to it, then renamed over it. Permissions and symlinks stay. Where the
/// folder allows no new file, the file is written in place: `keep` is given the
/// old bytes first, and they are put back when the writing fails.
pub fn write_file(path: &Path, data: &[u8], keep: &dyn Fn(&[u8]) -> Result<()>) -> Result<()> {
    let is_link = fs::symlink_metadata(path).is_ok_and(|m| m.is_symlink());
    let target = match is_link {
        true => fs::canonicalize(path)
            .with_context(|| format!("{} points to nothing", path.display()))?,
        false => path.to_path_buf(),
    };
    let cannot = || format!("cannot write {}", path.display());
    let old = fs::metadata(&target).ok();
    if old.as_ref().is_some_and(|m| m.permissions().readonly()) {
        bail!("{} is read-only; use Save As", path.display());
    }
    let tmp = target.with_file_name(format!(".vocalink-{}-{}.tmp", std::process::id(), now_ms()));
    let mut options = fs::OpenOptions::new();
    options.write(true).create_new(true);
    // Nobody else may read it before it has the old file's permissions.
    #[cfg(unix)]
    if old.is_some() {
        std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
    }
    let refused = |e: &std::io::Error| {
        matches!(
            e.kind(),
            ErrorKind::PermissionDenied | ErrorKind::ReadOnlyFilesystem
        )
    };
    let replaced = options.open(&tmp).and_then(|mut file| {
        let done = file.write_all(data).and_then(|()| {
            if let Some(old) = &old {
                file.set_permissions(old.permissions())?;
            }
            file.sync_all()?;
            fs::rename(&tmp, &target)
        });
        if done.is_err() {
            let _ = fs::remove_file(&tmp);
        }
        done
    });
    match replaced {
        Ok(()) => Ok(()),
        Err(e) if refused(&e) && old.is_some() => {
            let before = read_file(&target)?;
            keep(&before)?;
            let mut file = fs::OpenOptions::new()
                .write(true)
                .open(&target)
                .with_context(cannot)?;
            let mut put = |bytes: &[u8]| {
                file.rewind()?;
                file.write_all(bytes)?;
                file.set_len(bytes.len() as u64)?;
                file.sync_all()
            };
            let Err(e) = put(data) else {
                return Ok(());
            };
            let state = match put(&before) {
                Ok(()) => "it is as it was",
                Err(_) => "what was there is kept in the originals folder of VocalInk",
            };
            Err(e).with_context(|| format!("{}; {state}", cannot()))
        }
        Err(e) => Err(e).with_context(cannot),
    }
}

/// For a new file: when the old one cannot be built on, a plain copy.
fn new_copy(format: &Format, doc: &Doc, base: Option<&[u8]>) -> Result<Saved> {
    match (format.save)(doc, base) {
        Err(e) if base.is_some() => {
            eprintln!("a plain copy instead: {e:#}");
            let mut saved = (format.save)(doc, None)?;
            let note = "the original layout could not be reused, so this is a plain copy";
            saved.notes.push(note.into());
            Ok(saved)
        }
        saved => saved,
    }
}

/// Over the user's file: built on what was there, or not at all.
fn over_file(format: &Format, doc: &Doc, base: Option<&[u8]>) -> Result<Saved> {
    (format.save)(doc, base).map_err(|e| {
        if base.is_none() {
            return e;
        }
        eprintln!("not saved over the file: {e:#}");
        anyhow!("saving would lose parts of this file, so it was left as it is; use Save As to write a new one")
    })
}

/// A title as a file name.
pub fn file_name(title: &str) -> String {
    // What Windows refuses is left out everywhere: files travel.
    let name: String = title
        .chars()
        .filter(|&c| c != '?' && c != '*')
        .map(|c| match c {
            '"' => '\'',
            c if "/\\:<>|".contains(c) || c.is_control() => '-',
            c => c,
        })
        .take(100)
        .collect();
    let name = name.trim().trim_start_matches('.');
    let name = name.trim_end_matches(['.', ' ']);
    // Names Windows keeps for devices, with any ending.
    let stem = name.split('.').next().unwrap_or_default().trim_end();
    let stem = stem.to_ascii_uppercase();
    let numbered = stem
        .strip_prefix("COM")
        .or_else(|| stem.strip_prefix("LPT"));
    let device = ["CON", "PRN", "AUX", "NUL"].contains(&stem.as_str())
        || numbered.is_some_and(|n| n.len() == 1 && ('1'..='9').any(|d| n.starts_with(d)));
    match name {
        "" => "Untitled".into(),
        name if device => format!("_{name}"),
        name => name.into(),
    }
}

/// `canonicalize` without the `\\?\` that Windows puts in front: it is shown
/// to the user, and file dialogs do not understand it.
fn real_path(path: &Path) -> std::io::Result<PathBuf> {
    fs::canonicalize(path).map(plain_path)
}

fn plain_path(path: PathBuf) -> PathBuf {
    let Some(text) = path.to_str() else {
        return path;
    };
    let short = match (text.strip_prefix(r"\\?\UNC\"), text.strip_prefix(r"\\?\")) {
        (Some(share), _) => format!(r"\\{share}"),
        (None, Some(rest)) if rest.get(1..2) == Some(":") => rest.to_string(),
        _ => return path,
    };
    // Without the prefix Windows would take these for another name.
    match short.split('\\').any(|p| p.ends_with(['.', ' '])) {
        true => path,
        false => short.into(),
    }
}

/// The ending of a file name, when it is one of the format's.
fn ending(format: &Format, name: &str) -> String {
    let ending = name.rsplit_once('.').map(|e| e.1.to_lowercase());
    ending
        .filter(|e| format.extensions.contains(&e.as_str()))
        .unwrap_or_else(|| format.extensions[0].into())
}

fn title_of(name: &str) -> &str {
    name.rsplit_once('.')
        .map(|n| n.0)
        .filter(|n| !n.is_empty())
        .unwrap_or(name)
}

fn format_of(id: &str) -> Result<&'static Format> {
    let format = formats::by_id(id).context("unknown kind of file")?;
    if let Err(reason) = (format.available)() {
        bail!("{reason}");
    }
    Ok(format)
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
            files: Mutex::new(()),
            audio: Mutex::new(()),
            answered: Mutex::default(),
            listed: Mutex::new(HashMap::new()),
            pending: Mutex::default(),
        })
    }

    fn path(&self, id: &str) -> Result<PathBuf> {
        check_id(id)?;
        Ok(self.root.join("docs").join(format!("{id}.json")))
    }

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
                        continue;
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

    /// Every change to a document's file goes through here.
    fn put(&self, doc: &Doc) -> Result<()> {
        let path = self.path(&doc.id)?;
        write_atomic(&path, &serde_json::to_vec(doc)?)?;
        lock(&self.listed).remove(&path);
        Ok(())
    }

    pub fn load(&self, id: &str) -> Result<Doc> {
        let path = self.path(id)?;
        let doc = read(&path)?;
        if doc.fields >= crate::doc::FIELDS {
            return Ok(doc);
        }
        let _guard = lock(&self.lock);
        self.upgraded(read(&path)?)
    }

    /// A document from an older version takes from its file what that version
    /// could not show. Only under `lock`.
    fn upgraded(&self, mut doc: Doc) -> Result<Doc> {
        if doc.fields >= crate::doc::FIELDS {
            return Ok(doc);
        }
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
            doc.fields = crate::doc::FIELDS;
        }
        for (format, bytes) in files {
            // It stays as it is until its files can be read.
            let fields = doc.fields;
            if formats::upgrade(&mut doc, format, &bytes).is_err() {
                doc.fields = fields;
                return Ok(doc);
            }
        }
        self.put(&doc)?;
        Ok(doc)
    }

    pub fn create(&self, mut doc: Doc) -> Result<Doc> {
        let _guard = self.lock.lock().unwrap_or_else(|e| e.into_inner());
        let mut n = now_ms();
        while self.path(&n.to_string())?.exists() {
            n += 1;
        }
        doc.id = n.to_string();
        doc.rev = 1;
        doc.fields = crate::doc::FIELDS;
        if let Home::File(file) = &mut doc.home {
            file.saved_rev = 1;
        }
        self.put(&doc)?;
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
        // Where it belongs is the server's to say; the page may be behind.
        doc.home = old.home;
        doc.original = old.original;
        // The page does not send it.
        doc.fields = old.fields;
        self.put(&doc)?;
        // Only a change of the text can hold what was said.
        if doc.blocks != old.blocks {
            self.stored(&doc.id, &old.blocks, &doc.blocks);
        }
        Ok(doc.rev)
    }

    /// Marks the recordings whose words are now stored: those the change added,
    /// and those sent so long ago that this save was made with them, however
    /// the page or an instruction has worded them. Not the others: with
    /// dictation going on, a save of one passage passes the next one's answer.
    fn stored(&self, id: &str, old: &[Block], new: &[Block]) {
        let mut answered = lock(&self.answered);
        let Some(waiting) = answered.get_mut(id) else {
            return;
        };
        let (old, new) = (letters_of(old), letters_of(new));
        waiting.retain(|a| {
            let count = |text: &str| text.matches(&a.words).count();
            let there =
                a.words.is_empty() || count(&new) > count(&old) || a.at.elapsed() > UNDER_WAY;
            if there {
                self.delivered(&a.recording);
            }
            !there
        });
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
        doc.home = current.home;
        doc.original = current.original;
        self.put(&doc)?;
        self.upgraded(doc)
    }

    pub fn trash(&self, id: &str) -> Result<()> {
        let _guard = self.lock.lock().unwrap_or_else(|e| e.into_inner());
        let to = self.root.join("trash").join(format!("{id}.json"));
        fs::rename(self.path(id)?, to)?;
        Ok(())
    }

    pub fn untrash(&self, id: &str) -> Result<()> {
        let _guard = lock(&self.lock);
        let to = self.path(id)?;
        anyhow::ensure!(!to.exists(), "this document is not in the trash");
        fs::rename(self.root.join("trash").join(format!("{id}.json")), &to)
            .context("this document is not in the trash")
    }

    /// Keeps a copy of a file exactly as it was; it is never written again.
    pub fn save_original(&self, bytes: &[u8], extension: &str) -> Result<String> {
        let dir = self.root.join("originals");
        let mut n = now_ms();
        loop {
            let path = dir.join(format!("{n}.{extension}"));
            match fs::File::create_new(&path) {
                Ok(mut file) => {
                    file.write_all(bytes)?;
                    file.sync_all()?;
                    return Ok(n.to_string());
                }
                Err(e) if e.kind() == ErrorKind::AlreadyExists => n += 1,
                Err(e) => return Err(e.into()),
            }
        }
    }

    fn last_written(&self, id: &str, format: &Format) -> Result<PathBuf> {
        check_id(id)?;
        let name = format!("{id}.last.{}", format.id);
        Ok(self.root.join("originals").join(name))
    }

    /// The file that saving `doc` in this format builds on, if there is one.
    fn base(&self, doc: &Doc, format: &Format) -> Result<Option<Vec<u8>>> {
        let mut paths = vec![self.last_written(&doc.id, format)?];
        if let Some(original) = &doc.original {
            check_id(original)?;
            let dir = self.root.join("originals");
            paths.extend(
                format
                    .extensions
                    .iter()
                    .map(|e| dir.join(format!("{original}.{e}"))),
            );
        }
        match paths.iter().find(|p| p.is_file()) {
            Some(path) => Ok(Some(read_file(path)?)),
            None => Ok(None),
        }
    }

    /// Changes what the server alone decides about a document.
    fn update(&self, id: &str, change: impl FnOnce(&mut Doc)) -> Result<Doc> {
        let _guard = lock(&self.lock);
        let mut doc = read(&self.path(id)?)?;
        change(&mut doc);
        self.put(&doc)?;
        Ok(doc)
    }

    /// A draft stays in the library.
    pub fn keep(&self, id: &str) -> Result<Home> {
        let doc = self.update(id, |doc| {
            if doc.home == Home::Draft {
                doc.home = Home::Library;
            }
        })?;
        Ok(doc.home)
    }

    /// The document of a file: the one it already has, or a new one.
    pub fn open_file(&self, path: &Path) -> Result<(Doc, Vec<String>)> {
        let path = real_path(path).with_context(|| format!("cannot read {}", path.display()))?;
        let name = path
            .to_str()
            .and_then(|_| path.file_name()?.to_str())
            .context("this file's name is not readable text; please rename it")?;
        let _files = lock(&self.files);
        let bytes = read_file(&path)?;
        let known = self.list()?.into_iter().find_map(|d| match d.home {
            Home::File(f) if f.path == path => Some((d.id, f)),
            _ => None,
        });
        if let Some((id, home)) = known {
            if sum(&bytes) == home.sum {
                return Ok((self.load(&id)?, Vec::new()));
            }
            return self.reload(&id, home, name, &bytes);
        }
        let format = formats::for_file(name)?;
        let opened = (format.open)(&bytes, title_of(name))?;
        let mut doc = opened.doc;
        doc.original = Some(self.save_original(&bytes, &ending(format, name))?);
        doc.home = Home::File(FileHome {
            path: path.clone(),
            format: format.id.into(),
            saved_rev: 0,
            sum: sum(&bytes),
        });
        Ok((self.create(doc)?, opened.notes))
    }

    /// Another program changed the file: its content is the new revision, and
    /// what was here before stays as a version.
    fn reload(
        &self,
        id: &str,
        home: FileHome,
        name: &str,
        bytes: &[u8],
    ) -> Result<(Doc, Vec<String>)> {
        let format = format_of(&home.format)?;
        let opened = (format.open)(bytes, title_of(name))?;
        self.save_original(bytes, &ending(format, name))?;
        write_atomic(&self.last_written(id, format)?, bytes)?;
        let _guard = lock(&self.lock);
        let path = self.path(id)?;
        self.keep_version(id, &path, true)?;
        let mut doc = read(&path)?;
        doc.rev += 1;
        doc.mode = opened.doc.mode;
        doc.blocks = opened.doc.blocks;
        doc.fields = opened.doc.fields;
        // The language and the names are not the file's to say.
        doc.settings = crate::doc::Settings {
            lang: doc.settings.lang,
            names: doc.settings.names,
            ..opened.doc.settings
        };
        doc.home = Home::File(FileHome {
            saved_rev: doc.rev,
            sum: sum(bytes),
            ..home
        });
        self.put(&doc)?;
        let mut notes = opened.notes;
        notes.push(
            "another program changed this file; what you had here is kept in the versions".into(),
        );
        Ok((doc, notes))
    }

    /// A file whose place is not known, as a draft.
    pub fn upload(&self, name: &str, bytes: &[u8]) -> Result<(Doc, Vec<String>)> {
        let format = formats::for_file(name)?;
        let opened = (format.open)(bytes, title_of(name))?;
        let mut doc = opened.doc;
        doc.original = Some(self.save_original(bytes, &ending(format, name))?);
        doc.home = Home::Draft;
        Ok((self.create(doc)?, opened.notes))
    }

    /// Writes the document to its file. Without `force`, not over changes that
    /// another program made.
    pub fn save_file(&self, id: &str, force: bool) -> Result<(Home, Vec<String>)> {
        let _files = lock(&self.files);
        let doc = self.load(id)?;
        let Home::File(home) = &doc.home else {
            return Err(Fault::new(NO_FILE, "this document has no file yet").into());
        };
        let format = format_of(&home.format)?;
        let base = self.base(&doc, format)?;
        let saved = over_file(format, &doc, base.as_deref())?;
        // Gone or moved away: it is simply written again.
        if home.path.exists() {
            let there = read_file(&home.path)?;
            if sum(&there) != home.sum {
                if !force {
                    let message = "another program changed this file";
                    return Err(Fault::new(CHANGED_ON_DISK, message).into());
                }
                let name = home.path.to_string_lossy();
                self.save_original(&there, &ending(format, &name))?;
            }
        }
        let home = self.write_home(&doc, format, home.path.clone(), &saved.bytes)?;
        Ok((home, saved.notes))
    }

    /// Writes the document to a new place, which it then belongs to. The user
    /// has agreed to whatever is there being replaced.
    pub fn save_as(&self, id: &str, format: &str, path: &Path) -> Result<(Home, Vec<String>)> {
        let _files = lock(&self.files);
        let format = format_of(format)?;
        let doc = self.load(id)?;
        let mut path = path.to_path_buf();
        let typed = formats::by_name(&path.to_string_lossy());
        if typed.is_none_or(|f| f.id != format.id) {
            let mut name = path.into_os_string();
            name.push(".");
            name.push(format.extensions[0]);
            path = name.into();
            // The dialog asked about the name as typed, not about this one.
            if path.exists() {
                bail!("{} already exists; choose it to replace it", path.display());
            }
        }
        anyhow::ensure!(path.to_str().is_some(), "please choose another file name");
        let base = self.base(&doc, format)?;
        let own = matches!(&doc.home, Home::File(f)
            if real_path(&path).is_ok_and(|p| p == f.path));
        let saved = match own {
            true => over_file(format, &doc, base.as_deref())?,
            false => new_copy(format, &doc, base.as_deref())?,
        };
        if path.exists() {
            let name = path.to_string_lossy();
            self.save_original(&read_file(&path)?, &ending(format, &name))?;
        }
        let home = self.write_home(&doc, format, path, &saved.bytes)?;
        // A file belongs to one document.
        let Home::File(new) = &home else {
            return Ok((home, saved.notes));
        };
        for other in self.list()? {
            if other.id != id && matches!(&other.home, Home::File(f) if f.path == new.path) {
                self.update(&other.id, |d| d.home = Home::Library)?;
            }
        }
        Ok((home, saved.notes))
    }

    fn write_home(&self, doc: &Doc, format: &Format, path: PathBuf, bytes: &[u8]) -> Result<Home> {
        let extension = ending(format, &path.to_string_lossy());
        write_file(&path, bytes, &|old| {
            self.save_original(old, &extension).map(drop)
        })?;
        write_atomic(&self.last_written(&doc.id, format)?, bytes)?;
        let home = Home::File(FileHome {
            path: real_path(&path)?,
            format: format.id.into(),
            saved_rev: doc.rev,
            sum: sum(bytes),
        });
        Ok(self.update(&doc.id, |d| d.home = home)?.home)
    }

    /// A new file in `dir`; nothing there is ever overwritten.
    pub fn export(&self, id: &str, format: &str, dir: &Path) -> Result<(PathBuf, Vec<String>)> {
        let format = format_of(format)?;
        let doc = self.load(id)?;
        let base = self.base(&doc, format)?;
        let saved = new_copy(format, &doc, base.as_deref())?;
        fs::create_dir_all(dir)?;
        let name = file_name(&doc.title);
        let extension = format.extensions[0];
        for n in 1.. {
            let suffix = if n == 1 {
                String::new()
            } else {
                format!(" ({n})")
            };
            let path = dir.join(format!("{name}{suffix}.{extension}"));
            match fs::File::create_new(&path) {
                Ok(mut file) => {
                    file.write_all(&saved.bytes)?;
                    return Ok((path, saved.notes));
                }
                Err(e) if e.kind() == ErrorKind::AlreadyExists => {}
                Err(e) => return Err(e.into()),
            }
        }
        unreachable!()
    }

    /// Opens files named from outside the page, which then asks for them and
    /// for what there is to say about them.
    pub fn open_pending(&self, paths: &[PathBuf]) {
        for path in paths {
            let opened = self.open_file(path);
            let mut pending = lock(&self.pending);
            match opened {
                Ok((doc, notes)) => {
                    pending.docs.push(doc.id);
                    pending.notes.extend(notes);
                }
                Err(e) => {
                    eprintln!("cannot open {}: {e:#}", path.display());
                    let name = path.file_name().unwrap_or_default().to_string_lossy();
                    pending.notes.push(format!("{name}: {e:#}"));
                }
            }
        }
    }

    /// Each is told once.
    pub fn take_pending(&self) -> Pending {
        std::mem::take(&mut lock(&self.pending))
    }

    /// Keeps the original recording, so no dictation is lost if recognition fails.
    pub fn save_audio(&self, id: &str, wav: &[u8]) -> Result<PathBuf> {
        check_id(id)?;
        let dir = self.root.join("audio").join(id);
        let _guard = lock(&self.audio);
        fs::create_dir_all(&dir)?;
        let mut n = now_ms();
        while dir.join(format!("{n}.wav")).exists() || dir.join(format!("{n}.done.wav")).exists() {
            n += 1;
        }
        let path = dir.join(format!("{n}.wav"));
        fs::write(&path, wav)?;
        Ok(path)
    }

    /// The words of this recording are on their way to the page. It is marked
    /// once a change with them is stored; one that never is stays as long as an
    /// undelivered one.
    pub fn answered(&self, id: &str, recording: PathBuf, words: &str) {
        let mut answered = lock(&self.answered);
        answered.entry(id.to_string()).or_default().push(Answered {
            recording,
            words: letters(words),
            at: Instant::now(),
        });
    }

    /// Nothing of this recording is still needed: it may go soon.
    pub fn delivered(&self, recording: &Path) {
        // Under the old name it is only kept longer.
        if let Err(e) = fs::rename(recording, recording.with_extension("done.wav")) {
            eprintln!("cannot mark {} as written: {e}", recording.display());
        }
    }

    /// Deletes recordings that are old enough: `days` after their words were
    /// delivered, never if 0. Only `.wav` files in the folders of `audio/`, and
    /// folders that are then empty; links are neither followed nor removed.
    pub fn clean_recordings(&self, days: u32, now: SystemTime) -> Result<()> {
        if days == 0 {
            return Ok(());
        }
        let _guard = lock(&self.audio);
        let older = |file: &fs::DirEntry, days: u32| {
            let limit = Duration::from_secs(u64::from(days) * 24 * 60 * 60);
            // A time in the future, after the clock was set back, is not old.
            let age = file.metadata().and_then(|m| m.modified()).ok();
            age.and_then(|t| now.duration_since(t).ok())
                .is_some_and(|age| age > limit)
        };
        let mut failed = None;
        for folder in fs::read_dir(self.root.join("audio"))? {
            let folder = folder?;
            if !folder.file_type()?.is_dir() {
                continue;
            }
            for file in fs::read_dir(folder.path())? {
                let file = file?;
                let name = file.file_name();
                let name = name.to_string_lossy();
                if !file.file_type()?.is_file() || !name.ends_with(".wav") {
                    continue;
                }
                let keep = if name.ends_with(".done.wav") {
                    days
                } else {
                    UNDELIVERED
                };
                if older(&file, keep) {
                    if let Err(e) = fs::remove_file(file.path()) {
                        failed = Some(anyhow!("cannot delete {}: {e}", file.path().display()));
                    }
                }
            }
            // Fails, as it should, when something is left in it.
            let _ = fs::remove_dir(folder.path());
        }
        failed.map_or(Ok(()), Err)
    }
}

fn read(path: &Path) -> Result<Doc> {
    let data = fs::read(path).with_context(|| format!("cannot read {}", path.display()))?;
    serde_json::from_slice(&data).with_context(|| format!("damaged file {}", path.display()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::doc::Mode;

    /// Documents from before there were files have neither mode nor home.
    #[test]
    fn old_documents_stay_library_documents() {
        let (store, dir) = temp();
        let old = r#"{"id":"1700000000000","title":"Old","rev":7,"settings":{"font":"Times New Roman","size":12.0,"page":"a4","landscape":false,"lang":"en","names":""},"blocks":[{"style":"p","runs":[{"text":"Hello"}]}],"original":"1699999999999"}"#;
        fs::write(dir.join("docs/1700000000000.json"), old).unwrap();
        fs::write(dir.join("originals/1699999999999.docx"), b"word").unwrap();
        let doc = store.load("1700000000000").unwrap();
        assert_eq!((doc.mode, &doc.home), (Mode::Rich, &Home::Library));
        let listed = &store.list().unwrap()[0];
        assert!(!listed.unsaved && listed.title == "Old");
        let base = store.base(&doc, formats::by_id("docx").unwrap()).unwrap();
        assert_eq!(base.as_deref(), Some(&b"word"[..]));
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn an_older_document_is_brought_up_to_date_from_its_file_once() {
        use crate::doc::{Block, List, Run, FIELDS};
        let (store, dir) = temp();
        let word = formats::by_id("docx").unwrap();
        let item = Block {
            style: "p".into(),
            list: Some(List {
                kind: "bullet".into(),
                level: 0,
            }),
            runs: vec![Run {
                text: "item".into(),
                s: true,
                ..Run::default()
            }],
            ..Block::default()
        };
        let file = Doc {
            title: "t".into(),
            blocks: vec![item.clone()],
            ..Doc::default()
        };
        let bytes = (word.save)(&file, None).unwrap().bytes;
        fs::write(dir.join("originals/1699999999999.docx"), bytes).unwrap();
        let old = r#"{"id":"1700000000000","title":"Old","rev":7,"blocks":[{"style":"p","runs":[{"text":"item"}]}],"original":"1699999999999"}"#;
        fs::write(dir.join("docs/1700000000000.json"), old).unwrap();
        let mut doc = store.load("1700000000000").unwrap();
        assert_eq!(
            (doc.blocks.clone(), doc.rev, doc.fields),
            (vec![item], 7, FIELDS)
        );
        // Taken out by the user; the page sends no `fields`.
        doc.blocks[0].list = None;
        doc.fields = 0;
        store.save(doc).unwrap();
        let doc = store.load("1700000000000").unwrap();
        assert_eq!((&doc.blocks[0].list, doc.fields), (&None, FIELDS));
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn an_older_document_saved_as_markdown_still_takes_from_its_word_file() {
        let (store, dir) = temp();
        let word = formats::by_id("docx").unwrap();
        let block = |s| crate::doc::Block {
            style: "p".into(),
            runs: vec![crate::doc::Run {
                text: "item".into(),
                s,
                ..Default::default()
            }],
            ..Default::default()
        };
        let file = Doc {
            title: "t".into(),
            blocks: vec![block(true)],
            ..Doc::default()
        };
        let bytes = (word.save)(&file, None).unwrap().bytes;
        fs::write(dir.join("originals/1699999999999.docx"), bytes).unwrap();
        fs::write(dir.join("originals/1700000000000.last.md"), "item\n").unwrap();
        let old = r#"{"id":"1700000000000","title":"Old","rev":7,"blocks":[{"style":"p","runs":[{"text":"item"}]}],"original":"1699999999999","home":{"kind":"file","path":"/x.md","format":"md","saved_rev":7,"sum":""}}"#;
        fs::write(dir.join("docs/1700000000000.json"), old).unwrap();
        let doc = store.load("1700000000000").unwrap();
        assert_eq!(doc.blocks, [block(true)]);
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn names_and_paths_suit_windows() {
        for (title, name) in [
            ("Who's there?", "Who's there"),
            (r#"a*b "c" <d>|e"#, "ab 'c' -d--e"),
            ("The end...", "The end"),
            ("con", "_con"),
            ("LPT1.old", "_LPT1.old"),
            ("Conrad", "Conrad"),
            ("COM10", "COM10"),
            ("??", "Untitled"),
        ] {
            assert_eq!(file_name(title), name);
        }
        for (long, short) in [
            (r"\\?\C:\Users\a.txt", r"C:\Users\a.txt"),
            (r"\\?\UNC\server\share\a.txt", r"\\server\share\a.txt"),
            (r"\\?\C:\odd.\a.txt", r"\\?\C:\odd.\a.txt"),
            ("/home/a.txt", "/home/a.txt"),
        ] {
            assert_eq!(plain_path(long.into()), Path::new(short));
        }
    }

    #[test]
    fn the_page_cannot_change_where_a_document_belongs() {
        let (store, dir) = temp();
        let mut doc = store
            .create(Doc {
                home: Home::Draft,
                ..Doc::default()
            })
            .unwrap();
        assert!(!store.list().unwrap()[0].unsaved);
        doc.blocks.push(crate::doc::Block {
            style: "p".into(),
            runs: vec![crate::doc::Run {
                text: "x".into(),
                ..Default::default()
            }],
            ..Default::default()
        });
        doc.home = Home::Library;
        doc.original = Some("5".into());
        store.save(doc.clone()).unwrap();
        let stored = store.load(&doc.id).unwrap();
        assert_eq!((stored.home, stored.original), (Home::Draft, Option::None));
        assert!(store.list().unwrap()[0].unsaved);
        fs::remove_dir_all(dir).unwrap();
    }

    #[cfg(unix)]
    #[test]
    fn files_are_replaced_whole_and_stay_what_they_were() {
        use std::os::unix::fs::{symlink, PermissionsExt};
        let (_store, dir) = temp();
        let mode = |p: &Path| fs::metadata(p).unwrap().permissions().mode() & 0o777;
        let set = |p: &Path, m| fs::set_permissions(p, fs::Permissions::from_mode(m)).unwrap();
        let (file, link) = (dir.join("a.txt"), dir.join("link.txt"));
        fs::write(&file, b"old").unwrap();
        set(&file, 0o640);
        symlink(&file, &link).unwrap();
        write_file(&link, b"new", &|_| Ok(())).unwrap();
        assert!(fs::symlink_metadata(&link).unwrap().is_symlink());
        assert_eq!(
            (fs::read(&file).unwrap(), mode(&file)),
            (b"new".to_vec(), 0o640)
        );

        // A folder that takes no new files: written in place.
        let closed = dir.join("closed");
        fs::create_dir(&closed).unwrap();
        let inside = closed.join("b.txt");
        fs::write(&inside, b"a longer old text").unwrap();
        set(&closed, 0o500);
        let kept = std::cell::RefCell::new(Vec::new());
        write_file(&inside, b"short", &|old| {
            *kept.borrow_mut() = old.to_vec();
            Ok(())
        })
        .unwrap();
        assert_eq!(*kept.borrow(), b"a longer old text");
        assert_eq!(fs::read(&inside).unwrap(), b"short");
        set(&closed, 0o700);

        set(&file, 0o440);
        assert!(write_file(&file, b"no", &|_| Ok(())).is_err());
        assert_eq!(fs::read(&file).unwrap(), b"new");
        assert_eq!(
            fs::read_dir(&dir)
                .unwrap()
                .flatten()
                .filter(|e| { e.file_name().to_string_lossy().ends_with(".tmp") })
                .count(),
            0
        );
        fs::remove_dir_all(dir).unwrap();
    }

    /// The disk is full halfway through a write in place. A limit on the size
    /// of files stands for that; it holds for a whole process, so the test
    /// runs itself again with it.
    #[cfg(target_os = "linux")]
    #[test]
    fn a_failed_write_in_place_leaves_the_old_bytes() {
        use std::os::unix::fs::PermissionsExt;
        if let Ok(file) = std::env::var("VOCALINK_TEST_FULL") {
            let error = write_file(Path::new(&file), &[b'n'; 100_000], &|_| Ok(())).unwrap_err();
            assert!(format!("{error:#}").contains("as it was"), "{error:#}");
            return;
        }
        let (_store, dir) = temp();
        let closed = dir.join("closed");
        fs::create_dir(&closed).unwrap();
        let file = closed.join("b.txt");
        fs::write(&file, b"the old words").unwrap();
        fs::set_permissions(&closed, fs::Permissions::from_mode(0o500)).unwrap();
        let ran = std::process::Command::new("sh")
            .args(["-c", "trap '' XFSZ; ulimit -f 8; exec \"$0\" \"$@\""])
            .arg(std::env::current_exe().unwrap())
            .args([
                "--exact",
                "store::tests::a_failed_write_in_place_leaves_the_old_bytes",
            ])
            .env("VOCALINK_TEST_FULL", &file)
            .output()
            .unwrap();
        fs::set_permissions(&closed, fs::Permissions::from_mode(0o700)).unwrap();
        let said = String::from_utf8_lossy(&ran.stdout);
        assert!(ran.status.success() && said.contains("1 passed"), "{said}");
        assert_eq!(fs::read(&file).unwrap(), b"the old words");
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn old_recordings_go_and_nothing_else_does() {
        let (store, dir) = temp();
        let now = SystemTime::now();
        let day = Duration::from_secs(24 * 60 * 60);
        let audio = dir.join("audio");
        let put = |name: &str, days: u32| {
            let path = audio.join(name);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            let file = fs::File::create(&path).unwrap();
            file.set_modified(now - day * days - Duration::from_secs(60))
                .unwrap();
            path
        };
        let gone = |p: &Path| fs::symlink_metadata(p).is_err();
        let done = put("1/10.done.wav", 1);
        let fresh = put("1/11.done.wav", 0);
        // Failed, or from a version that did not rename.
        let failed = put("1/12.wav", 29);
        let old = put("1/13.wav", 30);
        let other = put("1/notes.txt", 400);
        let loose = put("14.wav", 400);
        let alone = put("2/15.done.wav", 8);
        fs::create_dir_all(audio.join("3")).unwrap();
        let outside = dir.join("outside");
        fs::create_dir_all(&outside).unwrap();
        let precious = outside.join("16.done.wav");
        fs::File::create(&precious)
            .unwrap()
            .set_modified(now - day * 400)
            .unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::symlink;
            symlink(&outside, audio.join("4")).unwrap();
            symlink(&precious, audio.join("1/17.done.wav")).unwrap();
        }

        // Never: nothing at all.
        store.clean_recordings(0, now).unwrap();
        assert!(done.exists() && old.exists() && alone.exists());
        // The clock was set back: everything looks as if from the future.
        store.clean_recordings(1, now - day * 1000).unwrap();
        assert!(done.exists() && old.exists() && alone.exists());

        store.clean_recordings(7, now).unwrap();
        assert!(done.exists() && gone(&old) && gone(&alone) && gone(&audio.join("2")));
        store.clean_recordings(1, now).unwrap();
        assert!(gone(&done) && gone(&audio.join("3")));
        assert!(fresh.exists() && failed.exists() && other.exists() && loose.exists());
        assert!(precious.exists());
        #[cfg(unix)]
        assert!(audio.join("4").exists() && !gone(&audio.join("1/17.done.wav")));
        fs::remove_dir_all(dir).unwrap();
    }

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
