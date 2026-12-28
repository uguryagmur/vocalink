//! Speech to text. Two engines: a local model (transcribe.cpp) and, on a Mac,
//! Apple's own dictation through a small Swift helper.

use crate::{languages, threads, worker::offline_command};
use anyhow::{bail, Context, Result};
use std::{
    path::{Path, PathBuf},
    process::Stdio,
    time::{Duration, Instant},
};
use transcribe_cpp::{
    Feature, Model, RunOptions, Session, SessionOptions, VadOptions, VadSession, VadSessionOptions,
};

/// Silero speech detector (MIT), small enough to build into the program.
const VAD_MODEL: &[u8] = include_bytes!("../../assets/silero-vad-v6.2-F32.gguf");

/// Tells speech from clicks and room noise. Speech models invent sentences
/// ("thanks for watching") when they are given those.
pub struct Detector {
    session: VadSession,
}

/// Writes the built-in speech detector into `dir`, where the library can load
/// it, unless it is there.
pub fn place_detector(dir: &Path) -> Result<std::path::PathBuf> {
    let path = dir.join("silero-vad-v6.2-F32.gguf");
    if std::fs::metadata(&path).map_or(true, |m| m.len() != VAD_MODEL.len() as u64) {
        std::fs::create_dir_all(dir)?;
        std::fs::write(&path, VAD_MODEL)?;
    }
    Ok(path)
}

impl Detector {
    /// Loads the built-in model from `dir`, writing it there if need be.
    pub fn load(dir: &Path) -> Result<Detector> {
        let path = place_detector(dir)?;
        let options = VadSessionOptions {
            n_threads: threads::for_ai(),
        };
        let session = Model::load(&path)?.vad_session_with(&options)?;
        Ok(Detector { session })
    }

    pub fn has_speech(&mut self, pcm: &[f32]) -> Result<bool> {
        // Low enough to keep a lone "No."
        let options = VadOptions {
            min_speech_ms: 100,
            ..Default::default()
        };
        Ok(!self.session.run(pcm, &options)?.segments.is_empty())
    }
}

/// The loaded speech model, kept for the next passage.
#[derive(Default)]
pub struct Engine {
    loaded: Option<(PathBuf, Model, Session)>,
}

impl Engine {
    pub fn run(
        &mut self,
        path: &Path,
        pcm: &[f32],
        lang: &str,
        names: &[String],
    ) -> Result<String> {
        if self.loaded.as_ref().is_none_or(|(p, ..)| p != path) {
            // Free the previous model first, so two are never in memory together.
            self.loaded = None;
            let model = Model::load(path).context("cannot load the model")?;
            let session = model.session_with(&SessionOptions {
                n_threads: threads::for_ai(),
                ..Default::default()
            })?;
            self.loaded = Some((path.to_path_buf(), model, session));
        }
        let (_, model, session) = self.loaded.as_mut().context("no model")?;
        let mut options = RunOptions {
            language: Some(lang.to_string()),
            ..Default::default()
        };
        if model.supports(Feature::Vocabulary) {
            options.vocabulary = names.to_vec();
        }
        Ok(session.run(pcm, &options)?.text.trim().to_string())
    }

    pub fn unload(&mut self, path: &Path) {
        if self.loaded.as_ref().is_some_and(|(p, ..)| p == path) {
            self.loaded = None;
        }
    }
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

/// The Swift helper sits next to our executable; only the Mac app has one.
pub fn apple_helper() -> Option<PathBuf> {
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

/// The helper's exit code when Apple's language data is not there and it was
/// not told to download it.
const DATA_MISSING: i32 = 3;

/// `None` when the data is missing and `download` does not allow fetching it.
pub fn apple_transcribe(
    wav: &Path,
    lang: &str,
    names: &[String],
    download: bool,
) -> Result<Option<String>> {
    let helper = apple_helper().context("Apple dictation is not available here")?;
    let locale = languages::get(lang).locale;
    let mut child = offline_command(helper)
        .args(download.then_some("--download"))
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
    if out.status.code() == Some(DATA_MISSING) {
        return Ok(None);
    }
    if !out.status.success() {
        bail!(
            "Apple dictation: {}",
            String::from_utf8_lossy(&out.stderr).trim()
        );
    }
    Ok(Some(
        String::from_utf8_lossy(&out.stdout).trim().to_string(),
    ))
}
