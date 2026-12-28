//! The local speech models she can pick from, and their one-time download.

use crate::command_models::COMMAND_MODELS;
use anyhow::{bail, Context, Result};
use std::{
    collections::HashMap,
    fs,
    io::{Read, Write},
    path::{Path, PathBuf},
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc, Mutex,
    },
};

pub struct ModelSpec {
    pub id: &'static str,
    pub name: &'static str,
    /// "owner/name" on huggingface.co.
    pub repo: &'static str,
    pub file: &'static str,
    pub bytes: u64,
    pub langs: &'static [&'static str],
    /// Whether it can be told the names to expect.
    pub names: bool,
    /// A line for the settings screen, e.g. what memory it needs.
    pub note: &'static str,
}

/// All are free and run offline.
pub const CATALOG: [ModelSpec; 6] = [
    ModelSpec {
        id: "whisper-large-v3-turbo",
        name: "Whisper large v3 turbo",
        repo: "handy-computer/whisper-large-v3-turbo-gguf",
        file: "whisper-large-v3-turbo-Q8_0.gguf",
        bytes: 886_381_728,
        langs: &["en", "tr"],
        names: true,
        note: "",
    },
    ModelSpec {
        id: "whisper-large-v3",
        name: "Whisper large v3",
        repo: "handy-computer/whisper-large-v3-gguf",
        file: "whisper-large-v3-Q5_K_M.gguf",
        bytes: 1_161_143_008,
        langs: &["en", "tr"],
        names: true,
        note: "",
    },
    ModelSpec {
        id: "qwen3-asr-1.7b",
        name: "Qwen3-ASR 1.7B",
        repo: "handy-computer/Qwen3-ASR-1.7B-gguf",
        file: "Qwen3-ASR-1.7B-Q8_0.gguf",
        bytes: 2_185_030_624,
        langs: &["en", "tr"],
        names: true,
        note: "",
    },
    ModelSpec {
        id: "cohere-transcribe-2.0",
        name: "Cohere Transcribe 2 (English only)",
        repo: "handy-computer/cohere-transcribe-2.0-gguf",
        file: "cohere-transcribe-2.0-Q8_0.gguf",
        bytes: 2_352_361_856,
        langs: &["en"],
        names: false,
        note: "",
    },
    ModelSpec {
        id: "nemotron-3.5",
        name: "Nemotron 3.5 (fast)",
        repo: "handy-computer/nemotron-3.5-asr-streaming-0.6b-gguf",
        file: "nemotron-3.5-asr-streaming-0.6b-Q8_0.gguf",
        bytes: 751_094_240,
        langs: &["en", "tr"],
        names: true,
        note: "",
    },
    ModelSpec {
        id: "whisper-small",
        name: "Whisper small (light, less accurate)",
        repo: "handy-computer/whisper-small-gguf",
        file: "whisper-small-Q8_0.gguf",
        bytes: 269_751_136,
        langs: &["en", "tr"],
        names: true,
        note: "",
    },
];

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

/// Speech and command models share one id space.
pub fn spec(id: &str) -> Result<&'static ModelSpec> {
    CATALOG
        .iter()
        .chain(COMMAND_MODELS.iter())
        .find(|m| m.id == id)
        .with_context(|| format!("unknown model {id}"))
}

impl Models {
    pub fn new(dir: PathBuf) -> Models {
        Models {
            dir,
            downloads: Default::default(),
        }
    }

    pub fn path(&self, m: &ModelSpec) -> PathBuf {
        self.dir.join(m.file)
    }

    pub fn downloaded(&self, m: &ModelSpec) -> bool {
        fs::metadata(self.path(m)).is_ok_and(|md| md.len() == m.bytes)
    }

    pub fn progress(&self, m: &ModelSpec) -> Option<Progress> {
        let downloads = self.downloads.lock().unwrap();
        downloads.get(m.id).map(|d| d.progress.clone())
    }

    /// Starts a background download unless one is already running.
    pub fn download(&self, id: &str) -> Result<()> {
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
        let (path, downloads) = (self.path(m), self.downloads.clone());
        std::thread::spawn(move || {
            let result = fetch(m, &path, &downloads, &cancel);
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
        // Nothing outside the models folder, whatever a catalog entry says.
        if Path::new(m.file).file_name() != Some(m.file.as_ref()) {
            bail!("bad file name for {}", m.id);
        }
        let mut downloads = self.downloads.lock().unwrap();
        if let Some(d) = downloads.remove(m.id) {
            d.cancel.store(true, Ordering::Relaxed);
        }
        let path = self.path(m);
        for file in [path.with_extension("part"), path] {
            match fs::remove_file(&file) {
                Err(e) if e.kind() != std::io::ErrorKind::NotFound => {
                    return Err(e).with_context(|| format!("cannot delete {}", file.display()));
                }
                _ => {}
            }
        }
        Ok(())
    }
}

/// The lock, unless the download has been cancelled.
fn live<'a>(
    downloads: &'a Downloads,
    cancel: &AtomicBool,
) -> Result<std::sync::MutexGuard<'a, HashMap<&'static str, Download>>> {
    let guard = downloads.lock().unwrap();
    if cancel.load(Ordering::Relaxed) {
        bail!("cancelled");
    }
    Ok(guard)
}

/// Downloads to a `.part` file, resuming an interrupted one.
fn fetch(
    m: &'static ModelSpec,
    path: &Path,
    downloads: &Downloads,
    cancel: &Arc<AtomicBool>,
) -> Result<()> {
    fs::create_dir_all(path.parent().context("no parent")?)?;
    let part = path.with_extension("part");
    let have = fs::metadata(&part).map(|md| md.len()).unwrap_or(0);
    let have = if have < m.bytes { have } else { 0 };
    let url = format!("https://huggingface.co/{}/resolve/main/{}", m.repo, m.file);
    let agent = ureq::AgentBuilder::new()
        .timeout_connect(std::time::Duration::from_secs(30))
        .timeout_read(std::time::Duration::from_secs(60))
        .build();
    let mut request = agent.get(&url);
    if have > 0 {
        request = request.set("Range", &format!("bytes={have}-"));
    }
    let response = request.call().context("download failed")?;
    let resumed = response.status() == 206;
    let have = if resumed { have } else { 0 };
    receive(m, response.into_reader(), have, path, downloads, cancel)
}

/// Appends what arrives to the `.part` file, after its first `have` bytes, and
/// gives it the model's name once it is complete.
fn receive(
    m: &'static ModelSpec,
    mut reader: impl Read,
    have: u64,
    path: &Path,
    downloads: &Downloads,
    cancel: &Arc<AtomicBool>,
) -> Result<()> {
    let part = path.with_extension("part");
    let mut done = have;
    let mut file = {
        let _guard = live(downloads, cancel)?;
        fs::OpenOptions::new()
            .create(true)
            .write(true)
            .append(have > 0)
            .truncate(have == 0)
            .open(&part)?
    };
    let mut buf = vec![0u8; 1 << 20];
    loop {
        let n = reader.read(&mut buf).context("download interrupted")?;
        if n == 0 {
            break;
        }
        file.write_all(&buf[..n])?;
        done += n as u64;
        let download = Download {
            progress: Progress::Running(done),
            cancel: cancel.clone(),
        };
        live(downloads, cancel)?.insert(m.id, download);
    }
    if done != m.bytes {
        bail!(
            "download incomplete ({done} of {} bytes), try again",
            m.bytes
        );
    }
    file.sync_all()?;
    let _guard = live(downloads, cancel)?;
    fs::rename(&part, path)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    const TINY: ModelSpec = ModelSpec {
        id: "tiny",
        name: "Tiny",
        repo: "none/none",
        file: "tiny.gguf",
        bytes: 8,
        langs: &["en"],
        names: false,
        note: "",
    };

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
        let dir = std::env::temp_dir().join(format!("vocalink-models-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        let models = Models::new(dir.clone());
        let cancel = Arc::new(AtomicBool::new(false));
        models.downloads.lock().unwrap().insert(
            TINY.id,
            Download {
                progress: Progress::Running(0),
                cancel: cancel.clone(),
            },
        );
        let reader = DeleteMidway(&models, 0);
        let path = models.path(&TINY);
        let result = receive(&TINY, reader, 0, &path, &models.downloads, &cancel);
        assert!(result.is_err());
        assert!(models.progress(&TINY).is_none());
        assert_eq!(fs::read_dir(&dir).unwrap().count(), 0);
        fs::remove_dir_all(dir).unwrap();
    }
}
