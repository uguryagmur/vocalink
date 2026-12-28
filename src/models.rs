//! The local speech models she can pick from, and their one-time download.

use anyhow::{bail, Context, Result};
use std::{
    collections::HashMap,
    fs,
    io::{Read, Write},
    path::PathBuf,
    sync::{Arc, Mutex},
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

pub struct Models {
    pub dir: PathBuf,
    progress: Arc<Mutex<HashMap<&'static str, Progress>>>,
}

pub fn spec(id: &str) -> Result<&'static ModelSpec> {
    CATALOG
        .iter()
        .find(|m| m.id == id)
        .with_context(|| format!("unknown model {id}"))
}

impl Models {
    pub fn new(dir: PathBuf) -> Models {
        Models {
            dir,
            progress: Default::default(),
        }
    }

    pub fn path(&self, m: &ModelSpec) -> PathBuf {
        self.dir.join(m.file)
    }

    pub fn downloaded(&self, m: &ModelSpec) -> bool {
        fs::metadata(self.path(m)).is_ok_and(|md| md.len() == m.bytes)
    }

    pub fn progress(&self, m: &ModelSpec) -> Option<Progress> {
        self.progress.lock().unwrap().get(m.id).cloned()
    }

    /// Starts a background download unless one is already running.
    pub fn download(&self, id: &str) -> Result<()> {
        let m = spec(id)?;
        {
            let mut p = self.progress.lock().unwrap();
            if matches!(p.get(m.id), Some(Progress::Running(_))) || self.downloaded(m) {
                return Ok(());
            }
            p.insert(m.id, Progress::Running(0));
        }
        let (path, progress) = (self.path(m), self.progress.clone());
        std::thread::spawn(move || {
            let result = fetch(m, &path, &progress);
            let mut p = progress.lock().unwrap();
            match result {
                Ok(()) => p.remove(m.id),
                Err(e) => p.insert(m.id, Progress::Failed(format!("{e:#}"))),
            };
        });
        Ok(())
    }
}

/// Downloads to a `.part` file, resuming an interrupted one.
fn fetch(
    m: &'static ModelSpec,
    path: &std::path::Path,
    progress: &Mutex<HashMap<&'static str, Progress>>,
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
    let mut done = if resumed { have } else { 0 };
    let mut file = fs::OpenOptions::new()
        .create(true)
        .write(true)
        .append(resumed)
        .truncate(!resumed)
        .open(&part)?;
    let mut reader = response.into_reader();
    let mut buf = vec![0u8; 1 << 20];
    loop {
        let n = reader.read(&mut buf).context("download interrupted")?;
        if n == 0 {
            break;
        }
        file.write_all(&buf[..n])?;
        done += n as u64;
        progress
            .lock()
            .unwrap()
            .insert(m.id, Progress::Running(done));
    }
    if done != m.bytes {
        bail!(
            "download incomplete ({done} of {} bytes), try again",
            m.bytes
        );
    }
    file.sync_all()?;
    fs::rename(&part, path)?;
    Ok(())
}
