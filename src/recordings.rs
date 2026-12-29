//! The recordings, `audio/DOC/N.wav`, N being when each was stored. One whose
//! words are written down is renamed to `N.done.wav`; `N.failed.wav` and
//! `N.empty.wav` say why the others are still here.

use crate::store::{check_id, write_atomic};
use anyhow::{anyhow, ensure, Context, Result};
use std::{
    collections::BTreeMap,
    fs,
    path::{Path, PathBuf},
    sync::{Mutex, MutexGuard},
    time::{Duration, SystemTime, UNIX_EPOCH},
};

/// A recording whose words were never delivered may be the only copy of them,
/// so it stays until the program has run on this many days since it saw it.
const UNDELIVERED: u32 = 30;

/// For each undelivered recording, `"DOC/N": [days seen, the last of them]`.
const SEEN: &str = "seen.json";

/// Where a recording is. The names end what follows the number.
#[derive(Clone, Copy, Debug, PartialEq, serde::Serialize)]
#[serde(rename_all = "lowercase")]
pub enum State {
    Waiting,
    Failed,
    Empty,
    Done,
}

impl State {
    const ALL: [State; 4] = [State::Waiting, State::Failed, State::Empty, State::Done];

    fn suffix(self) -> &'static str {
        match self {
            State::Waiting => ".wav",
            State::Failed => ".failed.wav",
            State::Empty => ".empty.wav",
            State::Done => ".done.wav",
        }
    }
}

/// A recording whose words were not delivered.
pub struct Undelivered {
    pub doc: String,
    pub n: u64,
    pub seconds: f64,
    pub state: State,
}

/// The number and state a file name stands for.
fn named(name: &str) -> Option<(u64, State)> {
    let (n, rest) = name.split_at(name.find('.')?);
    let state = State::ALL.into_iter().find(|s| s.suffix() == rest)?;
    Some((n.parse().ok()?, state))
}

/// The folders below `dir`; links are not followed.
fn folders(dir: &Path) -> Result<Vec<(String, PathBuf)>> {
    let mut found = Vec::new();
    for entry in fs::read_dir(dir)? {
        let entry = entry?;
        if entry.file_type()?.is_dir() {
            let name = entry.file_name().to_string_lossy().into_owned();
            found.push((name, entry.path()));
        }
    }
    Ok(found)
}

/// Makes a rename in `dir` last through a power cut.
fn sync_folder(dir: &Path) -> std::io::Result<()> {
    #[cfg(unix)]
    fs::File::open(dir)?.sync_all()?;
    #[cfg(not(unix))]
    let _ = dir;
    Ok(())
}

pub struct Recordings {
    dir: PathBuf,
    lock: Mutex<()>,
}

impl Recordings {
    /// Those of the data folder `root`.
    pub fn new(root: &Path) -> Recordings {
        Recordings {
            dir: root.join("audio"),
            lock: Mutex::new(()),
        }
    }

    fn lock(&self) -> MutexGuard<'_, ()> {
        self.lock.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn path(&self, doc: &str, n: u64, state: State) -> PathBuf {
        self.dir.join(doc).join(format!("{n}{}", state.suffix()))
    }

    fn found(&self, doc: &str, n: u64) -> Result<State> {
        check_id(doc)?;
        State::ALL
            .into_iter()
            .find(|&s| self.path(doc, n, s).is_file())
            .context("this recording is not there any more")
    }

    /// Keeps a recording, whole and on the disk when this returns.
    pub fn store(&self, doc: &str, wav: &[u8]) -> Result<u64> {
        check_id(doc)?;
        ensure!(wav.starts_with(b"RIFF"), "this is not a recording");
        let dir = self.dir.join(doc);
        let _guard = self.lock();
        let failed = "the recording could not be stored; is the disk full?";
        fs::create_dir_all(&dir).context(failed)?;
        let mut n = u64::try_from(crate::store::now_ms())?;
        while self.found(doc, n).is_ok() {
            n += 1;
        }
        let path = self.path(doc, n, State::Waiting);
        write_atomic(&path, wav)
            .and_then(|()| Ok(sync_folder(&dir)?))
            .and_then(|()| Ok(sync_folder(&self.dir)?))
            .inspect_err(|_| {
                let _ = fs::remove_file(path.with_extension("tmp"));
            })
            .context(failed)?;
        Ok(n)
    }

    /// The file of a recording.
    pub fn file(&self, doc: &str, n: u64) -> Result<PathBuf> {
        let _guard = self.lock();
        Ok(self.path(doc, n, self.found(doc, n)?))
    }

    /// Notes what became of a recording. Under the old name it is only kept
    /// longer, so a failure is no more than said.
    pub fn mark(&self, doc: &str, n: u64, state: State) {
        let _guard = self.lock();
        let Ok(old) = self.found(doc, n) else { return };
        // Delivered stays delivered, whatever a later try says.
        if old == state || old == State::Done {
            return;
        }
        let to = self.path(doc, n, state);
        if let Err(e) = fs::rename(self.path(doc, n, old), &to) {
            eprintln!("cannot rename {}: {e}", to.display());
        } else if state == State::Done {
            // The days it is kept count from now.
            let file = fs::File::options().write(true).open(&to);
            if let Err(e) = file.and_then(|f| f.set_modified(SystemTime::now())) {
                eprintln!("cannot date {}: {e}", to.display());
            }
        }
    }

    pub fn delete(&self, doc: &str, n: u64) -> Result<()> {
        let _guard = self.lock();
        let state = self.found(doc, n)?;
        fs::remove_file(self.path(doc, n, state))?;
        // Fails, as it should, when something is left in it.
        let _ = fs::remove_dir(self.dir.join(doc));
        Ok(())
    }

    /// Those not delivered, the oldest first.
    pub fn undelivered(&self) -> Result<Vec<Undelivered>> {
        let _guard = self.lock();
        let mut list = Vec::new();
        for (doc, folder) in folders(&self.dir)? {
            for file in fs::read_dir(folder)? {
                let file = file?;
                let name = file.file_name();
                let Some((n, state)) = named(&name.to_string_lossy()) else {
                    continue;
                };
                if state == State::Done || !file.file_type()?.is_file() {
                    continue;
                }
                let seconds = hound::WavReader::open(file.path()).map_or(0.0, |w| {
                    f64::from(w.duration()) / f64::from(w.spec().sample_rate.max(1))
                });
                let doc = doc.clone();
                list.push(Undelivered {
                    doc,
                    n,
                    seconds,
                    state,
                });
            }
        }
        list.sort_by_key(|r| r.n);
        Ok(list)
    }

    /// Deletes recordings that are old enough: `days` after their words were
    /// delivered, never if 0. One that was not delivered goes when the program
    /// has seen it on [`UNDELIVERED`] days, however the clock jumps. Only
    /// `.wav` and `.tmp` files in the folders of `audio/`, and folders that are
    /// then empty; links are neither followed nor removed.
    pub fn clean(&self, days: u32, now: SystemTime) -> Result<()> {
        if days == 0 {
            return Ok(());
        }
        let _guard = self.lock();
        let age_limit = Duration::from_secs(u64::from(days) * 24 * 60 * 60);
        let today = now.duration_since(UNIX_EPOCH)?.as_secs() / (24 * 60 * 60);
        let before: BTreeMap<String, (u32, u64)> = fs::read(self.dir.join(SEEN))
            .ok()
            .and_then(|b| serde_json::from_slice(&b).ok())
            .unwrap_or_default();
        let mut seen = BTreeMap::new();
        let mut failed = None;
        for (doc, folder) in folders(&self.dir)? {
            for file in fs::read_dir(&folder)? {
                let file = file?;
                let name = file.file_name().to_string_lossy().into_owned();
                let ours = name.ends_with(".wav") || name.ends_with(".tmp");
                if !file.file_type()?.is_file() || !ours {
                    continue;
                }
                let old = if name.ends_with(".done.wav") {
                    // A time in the future, after the clock was set back, is
                    // not old.
                    let age = file.metadata().and_then(|m| m.modified()).ok();
                    age.and_then(|t| now.duration_since(t).ok())
                        .is_some_and(|age| age > age_limit)
                } else {
                    let key = format!("{doc}/{name}");
                    let key = named(&name).map_or(key, |(n, _)| format!("{doc}/{n}"));
                    let (mut count, last) = before.get(&key).copied().unwrap_or((0, u64::MAX));
                    count += u32::from(last != today);
                    seen.insert(key, (count, today));
                    count > UNDELIVERED
                };
                if old {
                    if let Err(e) = fs::remove_file(file.path()) {
                        failed = Some(anyhow!("cannot delete {}: {e}", file.path().display()));
                    }
                }
            }
            // Fails, as it should, when something is left in it.
            let _ = fs::remove_dir(folder);
        }
        if seen != before {
            write_atomic(&self.dir.join(SEEN), &serde_json::to_vec(&seen)?)?;
        }
        failed.map_or(Ok(()), Err)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn old_recordings_go_and_the_clock_cannot_hurry_an_undelivered_one() {
        let root = std::env::temp_dir().join(format!("vocalink-rec-{}", std::process::id()));
        let audio = root.join("audio");
        let outside = root.join("outside");
        fs::create_dir_all(audio.join("1")).unwrap();
        fs::create_dir_all(audio.join("2")).unwrap();
        fs::create_dir_all(&outside).unwrap();
        let day = Duration::from_secs(24 * 60 * 60);
        let now = SystemTime::now();
        let put = |name: &str, days: u32| {
            let path = audio.join(name);
            fs::write(&path, b"RIFF").unwrap();
            let file = fs::File::options().write(true).open(&path).unwrap();
            file.set_modified(now - day * days).unwrap();
            path
        };
        let done = put("1/10.done.wav", 2);
        let fresh = put("1/11.done.wav", 0);
        // Recorded while the clock was years behind.
        let failed = put("1/12.failed.wav", 4000);
        let loose = put("14.wav", 400);
        let alone = put("2/15.done.wav", 8);
        let precious = outside.join("16.done.wav");
        fs::write(&precious, b"mine").unwrap();
        #[cfg(unix)]
        std::os::unix::fs::symlink(&outside, audio.join("4")).unwrap();
        let rec = Recordings::new(&root);
        rec.clean(0, now).unwrap();
        assert!(done.exists() && alone.exists());
        rec.clean(7, now).unwrap();
        assert!(done.exists() && !alone.exists() && !audio.join("2").exists());
        rec.clean(1, now).unwrap();
        assert!(!done.exists() && fresh.exists() && loose.exists() && precious.exists());
        // Years pass at once, and then 29 more days of running: it stays.
        for later in 0..30u32 {
            rec.clean(1, now + day * (4000 + later / 2 * 2)).unwrap();
        }
        assert!(failed.exists(), "seen on 16 days");
        for later in 0..14u32 {
            rec.clean(1, now + day * (5000 + later)).unwrap();
        }
        assert!(failed.exists(), "seen on 30 days");
        rec.clean(1, now + day * 6000).unwrap();
        assert!(!failed.exists());
        assert!(precious.exists() && loose.exists());
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn a_recording_is_listed_until_it_is_delivered() {
        let root = std::env::temp_dir().join(format!("vocalink-list-{}", std::process::id()));
        let rec = Recordings::new(&root);
        assert!(rec.store("1", b"junk").is_err() && rec.store("..", b"RIFF").is_err());
        let (a, b) = (
            rec.store("1", b"RIFF").unwrap(),
            rec.store("1", b"RIFF").unwrap(),
        );
        assert_ne!(a, b);
        rec.mark("1", a, State::Failed);
        let states = || -> Vec<(u64, State)> {
            let list = rec.undelivered().unwrap();
            list.iter().map(|r| (r.n, r.state)).collect()
        };
        assert_eq!(states(), [(a, State::Failed), (b, State::Waiting)]);
        rec.mark("1", a, State::Done);
        rec.mark("1", a, State::Empty);
        assert_eq!(states(), [(b, State::Waiting)]);
        assert!(rec.file("1", a).unwrap().ends_with(format!("{a}.done.wav")));
        rec.delete("1", a).unwrap();
        rec.delete("1", b).unwrap();
        assert!(rec.file("1", a).is_err() && !root.join("audio/1").exists());
        fs::remove_dir_all(root).unwrap();
    }
}
