//! Speech to text. Two engines: a local model (transcribe.cpp) and, on a Mac,
//! Apple's own dictation through a small Swift helper.

use anyhow::{anyhow, bail, Context, Result};
use std::{
    path::{Path, PathBuf},
    process::{Command, Stdio},
    sync::{mpsc, Mutex},
    time::{Duration, Instant},
};
use transcribe_cpp::{Feature, Model, RunOptions, Session, VadOptions, VadSession};

/// Silero speech detector (MIT), small enough to build into the program.
const VAD_MODEL: &[u8] = include_bytes!("../assets/silero-vad-v6.2-F32.gguf");

struct Job {
    model: PathBuf,
    pcm: Vec<f32>,
    lang: String,
    names: Vec<String>,
    reply: tokio::sync::oneshot::Sender<Result<String>>,
}

/// Tells speech from clicks and room noise. Speech models invent sentences
/// ("thanks for watching") when they are given those.
pub struct Detector {
    session: Mutex<VadSession>,
}

impl Detector {
    /// Writes the built-in model into `dir`, where the library can load it.
    pub fn load(dir: &Path) -> Result<Detector> {
        let path = dir.join("silero-vad-v6.2-F32.gguf");
        if std::fs::metadata(&path).map_or(true, |m| m.len() != VAD_MODEL.len() as u64) {
            std::fs::create_dir_all(dir)?;
            std::fs::write(&path, VAD_MODEL)?;
        }
        let session = Model::load(&path)?.vad_session()?;
        Ok(Detector {
            session: Mutex::new(session),
        })
    }

    pub fn has_speech(&self, pcm: &[f32]) -> Result<bool> {
        let mut session = self.session.lock().unwrap_or_else(|e| e.into_inner());
        // Low enough to keep a lone "No."
        let options = VadOptions {
            min_speech_ms: 100,
            ..Default::default()
        };
        Ok(!session.run(pcm, &options)?.segments.is_empty())
    }
}

/// One thread owns the loaded model; jobs run in the order they arrive.
pub struct LocalStt {
    tx: mpsc::Sender<Job>,
}

impl LocalStt {
    pub fn start() -> LocalStt {
        let (tx, rx) = mpsc::channel::<Job>();
        std::thread::spawn(move || {
            let mut loaded: Option<(PathBuf, Model, Session)> = None;
            for job in rx {
                let result = run(&mut loaded, &job);
                let _ = job.reply.send(result);
            }
        });
        LocalStt { tx }
    }

    pub async fn transcribe(
        &self,
        model: PathBuf,
        pcm: Vec<f32>,
        lang: String,
        names: Vec<String>,
    ) -> Result<String> {
        let (reply, result) = tokio::sync::oneshot::channel();
        self.tx
            .send(Job {
                model,
                pcm,
                lang,
                names,
                reply,
            })
            .map_err(|_| anyhow!("the speech engine stopped"))?;
        result.await.context("the speech engine crashed")?
    }
}

fn run(loaded: &mut Option<(PathBuf, Model, Session)>, job: &Job) -> Result<String> {
    if loaded.as_ref().is_none_or(|(path, ..)| *path != job.model) {
        // Free the previous model first, so two are never in memory together.
        *loaded = None;
        let model = Model::load(&job.model).context("cannot load the model")?;
        let session = model.session()?;
        *loaded = Some((job.model.clone(), model, session));
    }
    let (_, model, session) = loaded.as_mut().context("no model")?;
    let mut options = RunOptions {
        language: Some(job.lang.clone()),
        ..Default::default()
    };
    if model.supports(Feature::Vocabulary) {
        options.vocabulary = job.names.clone();
    }
    Ok(session.run(&job.pcm, &options)?.text.trim().to_string())
}

/// 16 kHz mono WAV to samples in [-1, 1].
pub fn decode_wav(bytes: &[u8]) -> Result<Vec<f32>> {
    let mut wav = hound::WavReader::new(bytes).context("not a WAV file")?;
    let spec = wav.spec();
    if spec.sample_rate != 16000 || spec.channels != 1 {
        bail!("audio must be 16 kHz mono");
    }
    let samples = match spec.sample_format {
        hound::SampleFormat::Float => wav.samples::<f32>().collect::<Result<Vec<_>, _>>()?,
        hound::SampleFormat::Int => {
            let scale = (1u64 << (spec.bits_per_sample - 1)) as f32;
            wav.samples::<i32>()
                .map(|s| s.map(|s| s as f32 / scale))
                .collect::<Result<Vec<_>, _>>()?
        }
    };
    Ok(samples)
}

/// The Swift helper sits next to our executable.
pub fn apple_helper() -> Option<PathBuf> {
    if !cfg!(target_os = "macos") {
        return None;
    }
    let path = std::env::current_exe()
        .ok()?
        .with_file_name("apple-dictation");
    path.is_file().then_some(path)
}

pub fn apple_status() -> Result<(), &'static str> {
    if !cfg!(target_os = "macos") {
        Err("only available on a Mac")
    } else if apple_helper().is_none() {
        Err("the Apple helper was not built; see the README")
    } else {
        Ok(())
    }
}

pub fn apple_transcribe(wav: &Path, lang: &str, names: &[String]) -> Result<String> {
    let helper = apple_helper().context("Apple dictation is not available here")?;
    let locale = match lang {
        "tr" => "tr-TR",
        _ => "en-US",
    };
    let mut child = Command::new(helper)
        .arg(wav)
        .arg(locale)
        .args(names)
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()?;
    // A stalled helper would hold up every later passage. The first use may
    // have to download Apple's language data, hence the generous limit.
    let start = Instant::now();
    while child.try_wait()?.is_none() {
        if start.elapsed() > Duration::from_secs(180) {
            child.kill()?;
            child.wait()?;
            bail!("Apple dictation did not answer; choose a local model");
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    let out = child.wait_with_output()?;
    if !out.status.success() {
        bail!(
            "Apple dictation: {}",
            String::from_utf8_lossy(&out.stderr).trim()
        );
    }
    Ok(String::from_utf8_lossy(&out.stdout).trim().to_string())
}
