//! Documents on disk. Every write is atomic, older versions are kept and the
//! program erases no document by itself: deleting moves it to `trash/`, and only
//! the user removes it from there for good.
//!
//! A document may belong to a file elsewhere. `originals/` holds what was in
//! that file when it came in (never changed) and, per format, what was last
//! written to it, which the next save builds on.

use crate::doc::Doc;
use anyhow::{bail, Context, Result};
use serde::Serialize;
use std::{
    collections::{BTreeMap, HashMap, HashSet},
    fs,
    io::Write,
    path::{Path, PathBuf},
    sync::{Mutex, MutexGuard},
    time::{Duration, SystemTime, UNIX_EPOCH},
};

const VERSION_EVERY: Duration = Duration::from_secs(10 * 60);

/// Larger than any book; reading more would only exhaust the memory.
const FILE_LIMIT: u64 = 100 << 20;

/// Saving to a file that is not there any more.
const FILE_GONE: &str = "file_gone";

pub struct Store {
    root: PathBuf,
    lock: Mutex<()>,
    /// Held while files elsewhere are read or written, which may take long;
    /// autosave must not wait for that. Taken before `lock`.
    files: Mutex<()>,
    /// What the list shows, so that it does not read every book every time;
    /// valid while the document's file has this time and size.
    listed: Mutex<HashMap<PathBuf, (SystemTime, u64, DocInfo)>>,
    pending: Mutex<Pending>,
    /// Versions that thinning found it has to keep, each with the newer one it
    /// was compared with.
    held: Mutex<HashSet<(String, u128, u128)>>,
    /// Letters removed from a document by small saves since its newest version.
    removed: Mutex<HashMap<String, usize>>,
    /// Documents whose original could not be read again for new formatting; not
    /// tried again before the next start.
    not_upgraded: Mutex<HashSet<String>>,
}

/// What was opened from outside the page and it has not been told yet.
#[derive(Debug, Default, Serialize)]
pub struct Pending {
    pub docs: Vec<String>,
    /// What did not open.
    pub notes: Vec<String>,
    /// What is to be said of a document, by its id.
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub about: BTreeMap<String, Vec<String>>,
}

mod documents;
mod files;
mod trash;
mod versions;

pub use documents::DocInfo;
pub use files::{file_name, write_file};
pub use trash::Trashed;

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(|e| e.into_inner())
}

pub fn now_ms() -> u128 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis()
}

/// Ids become file names, so only digits are accepted.
pub(crate) fn check_id(id: &str) -> Result<()> {
    if id.is_empty() || !id.bytes().all(|b| b.is_ascii_digit()) {
        bail!("bad id");
    }
    Ok(())
}

/// Writes to a temporary file first, so a crash never leaves half a file.
pub fn write_atomic(path: &Path, data: &[u8]) -> Result<()> {
    let tmp = path.with_extension("tmp");
    let write = || {
        let mut f = fs::File::create(&tmp)?;
        f.write_all(data)?;
        f.sync_all()?;
        fs::rename(&tmp, path)
    };
    if let Err(e) = write() {
        let _ = fs::remove_file(&tmp);
        return Err(e.into());
    }
    sync_folder(path);
    Ok(())
}

/// A rename is safe from a power cut only once its folder is on disk.
pub(crate) fn sync_folder(file: &Path) {
    // Windows cannot open a folder this way; some file systems refuse to sync one.
    #[cfg(unix)]
    if let Some(Ok(folder)) = file.parent().map(fs::File::open) {
        let _ = folder.sync_all();
    }
    #[cfg(not(unix))]
    let _ = file;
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
            listed: Mutex::new(HashMap::new()),
            pending: Mutex::default(),
            held: Mutex::default(),
            removed: Mutex::default(),
            not_upgraded: Mutex::default(),
        })
    }

    fn path(&self, id: &str) -> Result<PathBuf> {
        check_id(id)?;
        Ok(self.root.join("docs").join(format!("{id}.json")))
    }

    /// Each is told once.
    pub fn take_pending(&self) -> Pending {
        std::mem::take(&mut lock(&self.pending))
    }
}

fn read(path: &Path) -> Result<Doc> {
    let data = fs::read(path).with_context(|| format!("cannot read {}", path.display()))?;
    serde_json::from_slice(&data).with_context(|| format!("damaged file {}", path.display()))
}

#[cfg(test)]
mod tests {
    use super::files::plain_path;
    use super::*;
    use crate::{
        doc::{Doc, Home, Mode},
        fault::{Fault, CONFLICT},
        formats,
    };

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
