//! How fast each language model reads and writes on this computer: what was
//! measured last, kept in `speeds.json` in the data folder, and before that a
//! cautious guess. Stored in tokens, told in words of the user's language.

use super::ModelSpec;
use crate::{hardware::Hardware, store::write_atomic};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::{
    collections::BTreeMap,
    fs,
    path::{Path, PathBuf},
    sync::Mutex,
};

/// The cores of the laptop the speeds in the catalog are from (8 threads).
const REFERENCE_CORES: usize = 8;

/// Also the lock under which the file is changed.
static FILE: Mutex<Option<PathBuf>> = Mutex::new(None);

/// Tokens per second.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct Measured {
    read: f64,
    write: f64,
}

/// Words per second (characters for Chinese and Japanese), `None` when unknown.
#[derive(Debug, PartialEq, Serialize)]
pub struct Speed {
    pub read: Option<f64>,
    pub write: Option<f64>,
    pub measured: bool,
    /// The same in the model's own measure, for who knows it.
    pub tokens: Option<Measured>,
}

/// Where to keep them; without this call nothing is kept.
pub fn open(data: &Path) {
    *FILE.lock().unwrap_or_else(|e| e.into_inner()) = Some(data.join("speeds.json"));
}

/// After an answer of the model in this file, which may tell its speed.
pub fn answered(model: &Path, speed: &Value) {
    let spec = super::of_file(model);
    let (read, write) = (speed["read"].as_f64(), speed["write"].as_f64());
    if let (Some(spec), true) = (spec, read.or(write).is_some()) {
        note(spec.id, read, write);
    }
}

/// After an answer or a measurement, in tokens per second. A speed that says
/// nothing is left out, and a file that cannot be written only costs a guess.
pub fn note(id: &str, read: Option<f64>, write: Option<f64>) {
    let file = FILE.lock().unwrap_or_else(|e| e.into_inner());
    if let Some(file) = file.as_deref() {
        if let Err(e) = keep(file, id, read, write) {
            eprintln!("keeping the speed of {id}: {e:#}");
        }
    }
}

fn all(file: &Path) -> BTreeMap<String, Measured> {
    let text = fs::read(file).unwrap_or_default();
    serde_json::from_slice(&text).unwrap_or_default()
}

fn keep(file: &Path, id: &str, read: Option<f64>, write: Option<f64>) -> anyhow::Result<()> {
    let mut all = all(file);
    let old = all.get(id).copied();
    let sound = |n: &f64| n.is_finite() && *n > 0.0;
    let read = read.filter(sound).or(old.map(|o| o.read));
    let write = write.filter(sound).or(old.map(|o| o.write));
    let (Some(read), Some(write)) = (read, write) else {
        return Ok(());
    };
    // Every answer tells its speed; the disk only hears of a real change.
    let near = |a: f64, b: f64| (a - b).abs() < 0.05 * b;
    if old.is_some_and(|o| near(read, o.read) && near(write, o.write)) {
        return Ok(());
    }
    all.insert(id.to_string(), Measured { read, write });
    write_atomic(file, &serde_json::to_vec_pretty(&all)?)
}

/// One factor per script: how many of a model's tokens a word takes (a
/// character for Chinese and Japanese). Rough, from how such tokenizers split.
fn tokens_per_word(lang: &str) -> f64 {
    match lang {
        "zh" | "ja" => 0.8,
        "ko" => 2.0,
        "ru" | "uk" | "ar" => 2.2,
        "el" | "hi" => 2.5,
        // The Latin script.
        _ => 1.5,
    }
}

/// About how many words the model reads at once, in the app.
pub fn words(lang: &str, context: u32) -> u64 {
    (f64::from(context) / tokens_per_word(lang) / 100.0).round() as u64 * 100
}

/// Tokens per second in words, to one decimal.
pub fn in_words(tokens: f64, lang: &str) -> f64 {
    (tokens / tokens_per_word(lang) * 10.0).round() / 10.0
}

/// What is known about a model's speed on this computer.
pub fn of(model: &ModelSpec, hardware: &Hardware, lang: &str) -> Speed {
    let file = FILE.lock().unwrap_or_else(|e| e.into_inner());
    let found = file.as_deref().and_then(|f| all(f).remove(model.id));
    speed(model, hardware, lang, found)
}

fn speed(model: &ModelSpec, hardware: &Hardware, lang: &str, found: Option<Measured>) -> Speed {
    // Fewer cores than ours are slower; more are not counted on.
    let share = hardware.cores.min(REFERENCE_CORES) as f64 / REFERENCE_CORES as f64;
    let guess = model.lm.map(|lm| Measured {
        read: f64::from(lm.read) * share,
        write: f64::from(lm.write) * share,
    });
    let tokens = found.or(guess);
    Speed {
        read: tokens.map(|s| in_words(s.read, lang)),
        write: tokens.map(|s| in_words(s.write, lang)),
        measured: found.is_some(),
        tokens,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_measurement_takes_the_place_of_the_guess() {
        let dir = std::env::temp_dir().join(format!("vocalink-speeds-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        let file = dir.join("speeds.json");
        let model = crate::models::spec("gemma-4-e4b").unwrap();
        let four = Hardware::new(16 << 30, "x".into(), 4, None, String::new());
        // Half the cores of our laptop: half its speed, in English words.
        let guess = speed(model, &four, "en", all(&file).remove(model.id));
        assert_eq!(
            (guess.read, guess.write, guess.measured),
            (Some(40.0), Some(6.0), false)
        );
        // Half of it is not enough; after that, each half can change alone.
        keep(&file, model.id, Some(100.0), None).unwrap();
        assert!(!file.exists());
        keep(&file, model.id, Some(100.0), Some(30.0)).unwrap();
        keep(&file, model.id, Some(150.0), None).unwrap();
        // Nonsense does not replace it.
        keep(&file, model.id, Some(0.0), Some(f64::NAN)).unwrap();
        let found = speed(model, &four, "en", all(&file).remove(model.id));
        assert_eq!(
            (found.read, found.write, found.measured),
            (Some(100.0), Some(20.0), true)
        );
        let speech = crate::models::spec("whisper-large-v3").unwrap();
        assert_eq!(speed(speech, &four, "en", None).write, None);
        assert_eq!(
            (words("en", 4096), words("ru", 4096), words("zh", 4096)),
            (2700, 1900, 5100)
        );
        fs::remove_dir_all(dir).unwrap();
    }
}
