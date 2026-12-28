//! The one-time download of a model.

use super::{spec, ModelFile, ModelSpec};
use crate::net::Permit;
use anyhow::{bail, Context, Result};
use sha2::{Digest as _, Sha256};
use std::{
    collections::HashMap,
    fs,
    io::{Read, Write},
    path::{Path, PathBuf},
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc, Mutex, MutexGuard,
    },
};

/// Where every model comes from; the user is told this name before a download.
pub const HOST: &str = "huggingface.co";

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
}

impl Models {
    pub fn new(dir: PathBuf) -> Models {
        Models {
            dir,
            downloads: Default::default(),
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

    pub fn progress(&self, m: &ModelSpec) -> Option<Progress> {
        let downloads = self.downloads.lock().unwrap();
        downloads.get(m.id).map(|d| d.progress.clone())
    }

    /// Starts a background download unless one is already running.
    pub fn download(&self, id: &str, permit: Permit) -> Result<()> {
        let m = spec(id)?;
        let cancel = Arc::new(AtomicBool::new(false));
        {
            let mut p = self.downloads.lock().unwrap();
            let running = |d: &Download| matches!(d.progress, Progress::Running(_));
            if p.get(m.id).is_some_and(running) || self.downloaded(m) {
                return Ok(());
            }
            let progress = Progress::Running(0);
            let cancel = cancel.clone();
            p.insert(m.id, Download { progress, cancel });
        }
        let downloads = self.downloads.clone();
        let mut job = Job {
            model: m,
            dir: self.dir.clone(),
            downloads: downloads.clone(),
            cancel: cancel.clone(),
            permit,
            done: 0,
        };
        std::thread::spawn(move || {
            let result = m.files.iter().try_for_each(|file| job.fetch(file));
            let mut p = downloads.lock().unwrap();
            if cancel.load(Ordering::Relaxed) {
                return;
            }
            match result {
                Ok(()) => {
                    p.remove(m.id);
                }
                Err(e) => {
                    let progress = Progress::Failed(format!("{e:#}"));
                    p.insert(m.id, Download { progress, cancel });
                }
            }
        });
        Ok(())
    }

    /// Cancels a running download and removes the model and its `.part`.
    pub fn delete(&self, m: &'static ModelSpec) -> Result<()> {
        let mut downloads = self.downloads.lock().unwrap();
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
}

impl Job {
    /// The lock, unless the download has been cancelled.
    fn live(&self) -> Result<MutexGuard<'_, HashMap<&'static str, Download>>> {
        let guard = self.downloads.lock().unwrap();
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
        self.permit.check()?;
        let url = format!(
            "https://{HOST}/{}/resolve/main/{}",
            self.model.repo, file.path
        );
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
        if sha256(&part)? != file.sha256 {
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

fn sha256(path: &Path) -> Result<String> {
    let mut hash = Sha256::new();
    std::io::copy(&mut fs::File::open(path)?, &mut hash)?;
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
        files: &[ModelFile {
            path: "tiny.gguf",
            bytes: 8,
            // Of eight bytes with the value 1.
            sha256: "04abc8821a06e5a30937967d11ad10221cb5ac3b5273e434f1284ee87129a061",
        }],
        languages: Languages::Measured(&[("en", 1.0)]),
        names: false,
        licence: "MIT",
        memory: 8,
        kv: Kv::Fixed,
        note: "",
        retired: false,
        needs_gpu: false,
        from_gb: 0,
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

    #[test]
    fn switching_the_network_off_stops_a_download() {
        let (models, mut job, net) = begin("switch");
        net.set(false);
        assert!(job.receive(&TINY.files[0], &[1u8; 8][..], 0).is_err());
        assert!(!models.downloaded(&TINY));
        fs::remove_dir_all(&models.dir).unwrap();
    }
}
