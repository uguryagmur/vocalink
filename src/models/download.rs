//! The one-time download of a model.

use super::{spec, ModelFile, ModelSpec};
use crate::{fault::plain, hardware, net::Permit};
use anyhow::{bail, Context, Result};
use sha2::{Digest as _, Sha256};
use std::{
    collections::HashMap,
    fs,
    io::{Read, Seek, Write},
    path::{Path, PathBuf},
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc, Mutex, MutexGuard,
    },
};

/// Where every model comes from; the user is told this name before a download.
pub const HOST: &str = "huggingface.co";

/// What a download leaves free on the disk, for the user's texts.
const SPARE: u64 = 2_000_000_000;

/// Asks a disk for its free bytes; tests answer in its place.
type Free = fn(&Path) -> Option<u64>;

#[derive(Clone)]
pub enum Progress {
    Running(u64),
    Failed(String),
}

struct Download {
    progress: Progress,
    /// Set when the model is deleted; only read and written under the lock, so
    /// a cancelled download never touches a file again.
    cancel: Arc<AtomicBool>,
}

type Downloads = Mutex<HashMap<&'static str, Download>>;

pub struct Models {
    pub dir: PathBuf,
    downloads: Arc<Downloads>,
    free: Free,
}

impl Models {
    pub fn new(dir: PathBuf) -> Models {
        Models {
            dir,
            downloads: Default::default(),
            free: hardware::free_space,
        }
    }

    /// The file to load.
    pub fn path(&self, m: &ModelSpec) -> PathBuf {
        self.place(&m.files[0])
    }

    /// Where a file of a model is kept: always right inside our folder.
    pub fn place(&self, file: &ModelFile) -> PathBuf {
        self.dir.join(file.name())
    }

    pub fn downloaded(&self, m: &ModelSpec) -> bool {
        let there = |f| fs::metadata(self.place(f)).is_ok_and(|md| md.len() == f.bytes);
        m.files.iter().all(there)
    }

    /// Bytes of the model on the disk, finished or not: what deleting it frees.
    pub fn kept(&self, m: &ModelSpec) -> u64 {
        let paths = m.files.iter().map(|f| self.place(f));
        let files = paths.flat_map(|p| [p.with_extension("part"), p]);
        files
            .filter_map(|p| fs::metadata(p).ok())
            .map(|md| md.len())
            .sum()
    }

    pub fn progress(&self, m: &ModelSpec) -> Option<Progress> {
        let downloads = self.downloads.lock().unwrap_or_else(|e| e.into_inner());
        downloads.get(m.id).map(|d| d.progress.clone())
    }

    /// Starts a background download unless one is already running.
    pub fn download(&self, id: &str, permit: Permit) -> Result<()> {
        self.start(spec(id)?, permit);
        Ok(())
    }

    fn start(&self, m: &'static ModelSpec, permit: Permit) {
        let cancel = Arc::new(AtomicBool::new(false));
        {
            let mut p = self.downloads.lock().unwrap_or_else(|e| e.into_inner());
            let running = |d: &Download| matches!(d.progress, Progress::Running(_));
            if p.get(m.id).is_some_and(running) || self.downloaded(m) {
                return;
            }
            // A refusal is a failed download like any other, so that models
            // asked for together go on without it.
            let room = room(m, &self.dir, self.free);
            let refused = room.as_ref().err().map(|e| e.to_string());
            let progress = refused.map_or(Progress::Running(0), Progress::Failed);
            let cancel = cancel.clone();
            p.insert(m.id, Download { progress, cancel });
            if room.is_err() {
                return;
            }
        }
        let downloads = self.downloads.clone();
        let mut job = Job {
            model: m,
            dir: self.dir.clone(),
            downloads: downloads.clone(),
            cancel: cancel.clone(),
            permit,
            done: 0,
            free: self.free,
        };
        std::thread::spawn(move || {
            let result = m.files.iter().try_for_each(|file| job.fetch(file));
            let mut p = downloads.lock().unwrap_or_else(|e| e.into_inner());
            if cancel.load(Ordering::Relaxed) {
                return;
            }
            match result {
                Ok(()) => {
                    p.remove(m.id);
                }
                Err(e) => {
                    let progress = Progress::Failed(explain(m, &job.dir, e));
                    p.insert(m.id, Download { progress, cancel });
                }
            }
        });
    }

    /// Cancels a running download and removes the model and its `.part`.
    pub fn delete(&self, m: &'static ModelSpec) -> Result<()> {
        let mut downloads = self.downloads.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(d) = downloads.remove(m.id) {
            d.cancel.store(true, Ordering::Relaxed);
        }
        for path in m.files.iter().map(|f| self.place(f)) {
            for file in [path.with_extension("part"), path] {
                match fs::remove_file(&file) {
                    Err(e) if e.kind() != std::io::ErrorKind::NotFound => {
                        return Err(e).with_context(|| format!("cannot delete {}", file.display()));
                    }
                    _ => {}
                }
            }
        }
        Ok(())
    }
}

/// One running download, on a thread of its own.
struct Job {
    model: &'static ModelSpec,
    dir: PathBuf,
    downloads: Arc<Downloads>,
    cancel: Arc<AtomicBool>,
    permit: Permit,
    /// Bytes of the model's files that are complete.
    done: u64,
    free: Free,
}

impl Job {
    /// The lock, unless the download has been cancelled.
    fn live(&self) -> Result<MutexGuard<'_, HashMap<&'static str, Download>>> {
        let guard = self.downloads.lock().unwrap_or_else(|e| e.into_inner());
        if self.cancel.load(Ordering::Relaxed) {
            bail!("cancelled");
        }
        Ok(guard)
    }

    /// Downloads to a `.part` file, resuming an interrupted one.
    fn fetch(&mut self, file: &ModelFile) -> Result<()> {
        fs::create_dir_all(&self.dir)?;
        let path = self.dir.join(file.name());
        if fs::metadata(&path).is_ok_and(|md| md.len() == file.bytes) {
            self.done += file.bytes;
            return Ok(());
        }
        let part = path.with_extension("part");
        let have = fs::metadata(&part).map(|md| md.len()).unwrap_or(0);
        let have = if have < file.bytes { have } else { 0 };
        // The disk may have filled since the download began.
        room(self.model, &self.dir, self.free)?;
        self.permit.check()?;
        let url = self.model.url(file);
        let mut request = self.permit.agent().get(&url);
        if have > 0 {
            request = request.set("Range", &format!("bytes={have}-"));
        }
        let response = request.call().context("download failed")?;
        let have = if response.status() == 206 { have } else { 0 };
        self.receive(file, response.into_reader(), have)
    }

    /// Appends what arrives to the `.part` file, after its first `have` bytes,
    /// and gives it the model's name once it is complete and unchanged.
    fn receive(&mut self, file: &ModelFile, mut reader: impl Read, have: u64) -> Result<()> {
        let path = self.dir.join(file.name());
        let part = path.with_extension("part");
        let mut done = have;
        let mut out = {
            let _guard = self.live()?;
            fs::OpenOptions::new()
                .create(true)
                .read(true)
                .write(true)
                .append(have > 0)
                .truncate(have == 0)
                .open(&part)?
        };
        let mut buf = vec![0u8; 1 << 20];
        loop {
            // Switching the network off stops this download as well.
            self.permit.check()?;
            let n = reader.read(&mut buf).context("download interrupted")?;
            if n == 0 {
                break;
            }
            out.write_all(&buf[..n])?;
            done += n as u64;
            let download = Download {
                progress: Progress::Running(self.done + done),
                cancel: self.cancel.clone(),
            };
            self.live()?.insert(self.model.id, download);
        }
        if done != file.bytes {
            let all = file.bytes;
            bail!("download incomplete ({done} of {all} bytes), try again");
        }
        out.sync_all()?;
        // Through our own handle: after a cancel the name may be the `.part` of
        // the next download, which is not ours to judge or remove.
        out.rewind()?;
        if sha256(&out)? != file.sha256 {
            let _guard = self.live()?;
            fs::remove_file(&part)?;
            bail!("the file is not the one VocalInk was tested with, so it was thrown away");
        }
        let _guard = self.live()?;
        fs::rename(&part, path)?;
        drop(_guard);
        self.done += file.bytes;
        Ok(())
    }
}

/// Bytes of the model that are still to be written.
fn missing(m: &ModelSpec, dir: &Path) -> u64 {
    let size = |path: PathBuf| fs::metadata(path).map_or(0, |md| md.len());
    let of = |file: &ModelFile| {
        let path = dir.join(file.name());
        if size(path.clone()) == file.bytes {
            return 0;
        }
        // A `.part` that is too long is started again.
        let have = size(path.with_extension("part"));
        file.bytes - if have < file.bytes { have } else { 0 }
    };
    m.files.iter().map(of).sum()
}

/// Refuses a download the disk has no room for. When the system does not say
/// how much is free, it is tried.
fn room(m: &ModelSpec, dir: &Path, free: Free) -> Result<()> {
    let need = missing(m, dir) + SPARE;
    match free(dir) {
        Some(free) if free < need => bail!(
            "{} needs {} of free disk space (2 GB of it stay free for your texts), \
             and only {} are free. Delete something, or choose a smaller model.",
            m.name,
            size(need),
            size(free)
        ),
        _ => Ok(()),
    }
}

/// What to say about a download that failed.
fn explain(m: &ModelSpec, dir: &Path, e: anyhow::Error) -> String {
    let full = e.chain().any(|cause| {
        cause.downcast_ref::<std::io::Error>().is_some_and(|e| {
            use std::io::ErrorKind::{QuotaExceeded, StorageFull};
            matches!(e.kind(), StorageFull | QuotaExceeded)
        })
    });
    if !full {
        return format!("{:#}", plain(e));
    }
    format!(
        "The disk filled up while {} was downloading. It needs {} more of free disk space \
         (2 GB of it stay free for your texts). Delete something, or choose a smaller model.",
        m.name,
        size(missing(m, dir) + SPARE)
    )
}

/// As the page writes sizes (`size` in ui/js/core/dom.js).
fn size(bytes: u64) -> String {
    match bytes {
        1_000_000_000.. => format!("{:.1} GB", bytes as f64 / 1e9),
        _ => format!("{:.0} MB", bytes as f64 / 1e6),
    }
}

fn sha256(mut file: &fs::File) -> Result<String> {
    let mut hash = Sha256::new();
    std::io::copy(&mut file, &mut hash)?;
    Ok(hash.finalize().iter().map(|b| format!("{b:02x}")).collect())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        models::{Kv, Languages, Purpose},
        net::Net,
    };

    const TINY: ModelSpec = ModelSpec {
        id: "tiny",
        name: "Tiny",
        purpose: Purpose::Speech,
        repo: "none/none",
        revision: "0",
        files: &[ModelFile {
            path: "tiny.gguf",
            bytes: 8,
            // Of eight bytes with the value 1.
            sha256: "04abc8821a06e5a30937967d11ad10221cb5ac3b5273e434f1284ee87129a061",
        }],
        languages: Languages::Measured(&[("en", 1.0)]),
        names: false,
        licence: "MIT",
        own: 8,
        cached: 0,
        kv: Kv::Fixed,
        note: "",
        retired: false,
        needs_gpu: false,
        from_gb: 0,
        from_gb_cpu: 0,
        right: None,
        lm: None,
    };

    /// A download of `TINY` into an empty folder that has just begun.
    fn begin(name: &str) -> (Models, Job, Net) {
        let dir =
            std::env::temp_dir().join(format!("vocalink-models-{}-{name}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        let models = Models::new(dir.clone());
        let cancel = Arc::new(AtomicBool::new(false));
        let progress = Progress::Running(0);
        let download = Download {
            progress,
            cancel: cancel.clone(),
        };
        models.downloads.lock().unwrap().insert(TINY.id, download);
        let net = Net::new(true);
        let job = Job {
            model: &TINY,
            dir,
            downloads: models.downloads.clone(),
            cancel,
            permit: net.permit(HOST, false).unwrap(),
            done: 0,
            free: |_| None,
        };
        (models, job, net)
    }

    fn files(models: &Models) -> usize {
        fs::read_dir(&models.dir).unwrap().count()
    }

    /// Deletes the model while its download is still arriving.
    struct DeleteMidway<'a>(&'a Models, u32);
    impl Read for DeleteMidway<'_> {
        fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
            self.1 += 1;
            if self.1 == 2 {
                self.0.delete(&TINY).unwrap();
            }
            if self.1 > 2 {
                return Ok(0);
            }
            buf[..4].fill(1);
            Ok(4)
        }
    }

    #[test]
    fn deleting_cancels_a_download_and_leaves_no_file() {
        let (models, mut job, _net) = begin("cancel");
        let reader = DeleteMidway(&models, 0);
        assert!(job.receive(&TINY.files[0], reader, 0).is_err());
        assert!(models.progress(&TINY).is_none());
        assert_eq!(files(&models), 0);
        fs::remove_dir_all(&models.dir).unwrap();
    }

    #[test]
    fn a_changed_file_is_refused() {
        let (models, mut job, _net) = begin("changed");
        let changed = job.receive(&TINY.files[0], &[2u8; 8][..], 0);
        assert!(changed.unwrap_err().to_string().contains("not the one"));
        assert_eq!(files(&models), 0);
        job.receive(&TINY.files[0], &[1u8; 8][..], 0).unwrap();
        assert!(models.downloaded(&TINY));
        fs::remove_dir_all(&models.dir).unwrap();
    }

    /// Sends the wrong eight bytes; before the end of them the model is deleted
    /// and the next download has begun its own `.part`.
    struct Restarted<'a>(&'a Models, u32);
    impl Read for Restarted<'_> {
        fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
            self.1 += 1;
            if self.1 == 1 {
                buf[..8].fill(2);
                return Ok(8);
            }
            self.0.delete(&TINY).unwrap();
            fs::write(self.0.dir.join("tiny.part"), [1; 3]).unwrap();
            Ok(0)
        }
    }

    #[test]
    fn a_cancelled_download_leaves_its_successors_file_alone() {
        let (models, mut job, _net) = begin("successor");
        let reader = Restarted(&models, 0);
        assert!(job.receive(&TINY.files[0], reader, 0).is_err());
        assert_eq!(fs::read(models.dir.join("tiny.part")).unwrap(), [1; 3]);
        fs::remove_dir_all(&models.dir).unwrap();
    }

    #[test]
    fn a_full_disk_is_refused_before_anything_is_fetched() {
        let (mut models, mut job, net) = begin("room");
        models.delete(&TINY).unwrap();
        // One byte short of the model and what stays free.
        models.free = |_| Some(SPARE + 7);
        models.start(&TINY, net.permit(HOST, false).unwrap());
        let Some(Progress::Failed(said)) = models.progress(&TINY) else {
            panic!("not refused");
        };
        assert_eq!(
            said,
            "Tiny needs 2.0 GB of free disk space (2 GB of it stay free for your texts), \
             and only 2.0 GB are free. Delete something, or choose a smaller model."
        );
        // Before each file, too.
        job.free = |_| Some(0);
        let refused = job.fetch(&TINY.files[0]).unwrap_err().to_string();
        assert!(refused.contains("only 0 MB are free"), "{refused}");
        assert_eq!(files(&models), 0);
        fs::remove_dir_all(&models.dir).unwrap();
    }

    #[test]
    fn what_is_there_already_needs_no_room() {
        let (models, _job, _net) = begin("there");
        const FIRST: ModelFile = TINY.files[0];
        const MORE: ModelFile = ModelFile {
            path: "more.gguf",
            ..FIRST
        };
        let two = ModelSpec {
            files: &[FIRST, MORE],
            ..TINY
        };
        let put = |name: &str, len: usize| fs::write(models.dir.join(name), vec![1; len]).unwrap();
        assert_eq!((missing(&two, &models.dir), models.kept(&two)), (16, 0));
        put("tiny.gguf", 8);
        put("more.part", 3);
        assert_eq!((missing(&two, &models.dir), models.kept(&two)), (5, 11));
        room(&two, &models.dir, |_| Some(SPARE + 5)).unwrap();
        assert!(room(&two, &models.dir, |_| Some(SPARE + 4)).is_err());
        room(&two, &models.dir, |_| None).unwrap();
        // A `.part` that cannot be resumed is written anew.
        put("more.part", 9);
        assert_eq!(missing(&two, &models.dir), 8);
        fs::remove_dir_all(&models.dir).unwrap();
    }

    #[test]
    fn a_disk_that_fills_up_is_said_plainly() {
        let dir = Path::new("not-there");
        let full = std::io::Error::from(std::io::ErrorKind::StorageFull);
        assert_eq!(
            explain(&TINY, dir, full.into()),
            "The disk filled up while Tiny was downloading. It needs 2.0 GB more of free disk \
             space (2 GB of it stay free for your texts). Delete something, or choose a smaller model."
        );
        let other = anyhow::anyhow!("download incomplete");
        assert_eq!(explain(&TINY, dir, other), "download incomplete");
        assert_eq!(size(26_600_000_000), "26.6 GB");
    }

    #[test]
    fn switching_the_network_off_stops_a_download() {
        let (models, mut job, net) = begin("switch");
        net.set(false);
        assert!(job.receive(&TINY.files[0], &[1u8; 8][..], 0).is_err());
        assert!(!models.downloaded(&TINY));
        fs::remove_dir_all(&models.dir).unwrap();
    }
}
