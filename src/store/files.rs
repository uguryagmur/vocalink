//! Files elsewhere: reading, writing, and the copies kept of them.

use super::{check_id, lock, now_ms, sync_folder, write_atomic, Store, FILE_GONE, FILE_LIMIT};
use crate::{
    doc::{Block, Doc, FileHome, Home},
    fault::{plain, Fault, CHANGED_ON_DISK, NO_FILE},
    formats::{self, Format, Saved},
    settings::Settings,
};
use anyhow::{anyhow, bail, Context, Result};
use sha2::{Digest as _, Sha256};
use std::{
    fs,
    io::{ErrorKind, Read as _, Seek as _, Write},
    path::{Path, PathBuf},
};

/// The app's language, unless the text speaks against it: Turkish of some length
/// has letters of its own, and without them its rules would miss "In" for "in".
fn file_language<'a>(app: &'a str, blocks: &[Block]) -> &'a str {
    let letters = || {
        blocks
            .iter()
            .flat_map(|b| &b.runs)
            .flat_map(|r| r.text.chars())
    };
    let long = letters().filter(|c| c.is_alphabetic()).count() >= 200;
    if app == "tr" && long && !letters().any(|c| "ıİğşĞŞ".contains(c)) {
        "en"
    } else {
        app
    }
}

fn sum(bytes: &[u8]) -> String {
    Sha256::digest(bytes)
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

/// A regular file of a sensible size: never a pipe that would not end.
pub(super) fn read_file(path: &Path) -> Result<Vec<u8>> {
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
            fs::rename(&tmp, &target)?;
            sync_folder(&target);
            Ok(())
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

pub(super) fn plain_path(path: PathBuf) -> PathBuf {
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

impl Store {
    /// A copy of what was in a document's file, named after the document so
    /// that "Delete for good" finds it.
    fn keep_copy(&self, id: &str, bytes: &[u8], extension: &str) -> Result<()> {
        let dir = self.root.join("originals");
        let mut n = now_ms();
        let path = loop {
            let path = dir.join(format!("{id}.kept-{n}.{extension}"));
            if !path.exists() {
                break path;
            }
            n += 1;
        };
        write_atomic(&path, bytes)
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
    pub(super) fn base(&self, doc: &Doc, format: &Format) -> Result<Option<Vec<u8>>> {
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

    /// Adds what a copy that is not built on the original leaves out.
    fn note_left_out(&self, doc: &Doc, base: Option<&[u8]>, saved: &mut Saved) {
        if base.is_none() && self.original_holds_more(doc) {
            saved.notes.push(
                "The file this document came from holds more than the page shows. This copy has only what the page shows; the original file is unchanged."
                    .into(),
            );
        }
    }

    /// Whether something was said about the file this document came from when it
    /// was opened: comments, footnotes and the like stay behind in it.
    fn original_holds_more(&self, doc: &Doc) -> bool {
        let Some(original) = doc.original.as_deref().filter(|id| check_id(id).is_ok()) else {
            return false;
        };
        let dir = self.root.join("originals");
        formats::FORMATS.iter().any(|format| {
            format.extensions.iter().any(|ending| {
                read_file(&dir.join(format!("{original}.{ending}")))
                    .and_then(|bytes| (format.open)(&bytes, ""))
                    .is_ok_and(|opened| !opened.notes.is_empty())
            })
        })
    }

    /// A file does not say its language: it is taken for the app's.
    fn in_app_language(&self, mut doc: Doc) -> Doc {
        let lang = Settings::open(&self.root).get().language;
        if !lang.is_empty() {
            doc.settings.lang = file_language(&lang, &doc.blocks).into();
        }
        doc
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
        let mut doc = self.in_app_language(opened.doc);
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
        self.keep_copy(id, bytes, &ending(format, name))?;
        write_atomic(&self.last_written(id, format)?, bytes)?;
        let _guard = lock(&self.lock);
        let path = self.path(id)?;
        self.keep_version(id, &path, true)?;
        let mut doc = self.current(id)?;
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
        let mut doc = self.in_app_language(opened.doc);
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
        // Deleted or moved away: whoever did that may not want it back.
        if !force && !home.path.exists() {
            let message =
                "The file is gone. Save it again, save it somewhere else, or keep it in VocalInk.";
            return Err(Fault::new(FILE_GONE, message).into());
        }
        if home.path.exists() {
            let there = read_file(&home.path)?;
            if sum(&there) != home.sum {
                if !force {
                    let message = "another program changed this file";
                    return Err(Fault::new(CHANGED_ON_DISK, message).into());
                }
                let name = home.path.to_string_lossy();
                self.keep_copy(id, &there, &ending(format, &name))?;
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
        let mut saved = match own {
            true => over_file(format, &doc, base.as_deref())?,
            false => new_copy(format, &doc, base.as_deref())?,
        };
        self.note_left_out(&doc, base.as_deref(), &mut saved);
        if path.exists() {
            let name = path.to_string_lossy();
            let (there, ending) = (read_file(&path)?, ending(format, &name));
            // Another file is not this document's to delete later.
            match own {
                true => self.keep_copy(id, &there, &ending)?,
                false => drop(self.save_original(&there, &ending)?),
            }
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
            self.keep_copy(&doc.id, old, &extension)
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
        let mut saved = new_copy(format, &doc, base.as_deref())?;
        self.note_left_out(&doc, base.as_deref(), &mut saved);
        fs::create_dir_all(dir)?;
        let name = file_name(&doc.title);
        let extension = format.extensions[0];
        // Written whole before it gets its name: a full disk leaves no half file.
        let tmp = dir.join(format!(".vocalink-{}-{}.tmp", std::process::id(), now_ms()));
        let written = fs::File::create_new(&tmp).and_then(|mut file| {
            file.write_all(&saved.bytes)?;
            file.sync_all()
        });
        if let Err(e) = written {
            let _ = fs::remove_file(&tmp);
            return Err(e).with_context(|| format!("cannot write into {}", dir.display()));
        }
        for n in 1.. {
            let suffix = if n == 1 {
                String::new()
            } else {
                format!(" ({n})")
            };
            let path = dir.join(format!("{name}{suffix}.{extension}"));
            // The empty file only takes the name, so nothing is written over.
            match fs::File::create_new(&path).map(drop) {
                Ok(()) => {
                    if let Err(e) = fs::rename(&tmp, &path) {
                        let _ = fs::remove_file(&path);
                        let _ = fs::remove_file(&tmp);
                        return Err(e.into());
                    }
                    sync_folder(&path);
                    return Ok((path, saved.notes));
                }
                Err(e) if e.kind() == ErrorKind::AlreadyExists => {}
                Err(e) => {
                    let _ = fs::remove_file(&tmp);
                    return Err(e.into());
                }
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
                    if !notes.is_empty() {
                        pending
                            .about
                            .entry(doc.id.clone())
                            .or_default()
                            .extend(notes);
                    }
                    pending.docs.push(doc.id);
                }
                Err(e) => {
                    eprintln!("cannot open {}: {e:#}", path.display());
                    let name = path.file_name().unwrap_or_default().to_string_lossy();
                    pending.notes.push(format!("{name}: {:#}", plain(e)));
                }
            }
        }
    }
}
