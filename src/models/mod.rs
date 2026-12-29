//! The AI models the app offers, which of them suit this computer and the
//! user's language, and their download. Adding a model: AGENTS.md, "Choosing
//! and adding AI models".

pub mod catalog;
pub mod context;
pub mod download;
pub mod fit;
pub mod speeds;

pub use catalog::CATALOG;
pub use download::{Models, Progress};

use anyhow::{Context, Result};
use serde::Serialize;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Purpose {
    /// Writes down what was said.
    Speech,
    /// Understands spoken commands and rewrites text on request.
    Assistant,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ModelFile {
    /// Path inside the repository; only its last part is used on this computer.
    pub path: &'static str,
    pub bytes: u64,
    /// Of the file as it was reviewed; a changed file is refused. Lower case.
    pub sha256: &'static str,
}

impl ModelFile {
    pub fn name(&self) -> &'static str {
        self.path.rsplit('/').next().unwrap_or(self.path)
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Languages {
    /// The measured share of wrong words (of characters for zh, ja and ko) in
    /// percent, per language code. Lower is better.
    Measured(&'static [(&'static str, f32)]),
    /// A general language model: every language of the app.
    All,
}

/// What only language models have.
#[derive(Debug, Clone, Copy)]
pub struct Lm {
    /// The tokens it could read at once.
    pub context_max: u32,
    /// Tokens per second on our laptop without a graphics chip (catalog.rs).
    pub read: u16,
    pub write: u16,
    /// MiB its working memory grows by for every 1024 tokens more than 4096
    /// (F16; computed from the metadata of the files).
    pub growth: u16,
    pub quality: Option<Quality>,
}

/// The last check of the instructions (experiments/assistant/RESULTS.md).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub struct Quality {
    /// Of `of` instructions: done at once, and offered on a card.
    pub at_once: u8,
    pub offered: u8,
    pub of: u8,
    /// Of `story_of` story sentences made to sound like orders: carried out.
    pub story: u8,
    pub story_of: u8,
}

/// How the model's working memory (KV cache) is stored.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kv {
    /// Not ours to choose (speech models).
    Fixed,
    F16,
    Q8,
}

#[derive(Debug, Clone, Copy)]
pub struct ModelSpec {
    /// Stable: stored in the user's settings.
    pub id: &'static str,
    pub name: &'static str,
    pub purpose: Purpose,
    /// "owner/name" on huggingface.co.
    pub repo: &'static str,
    /// The commit of the repository the files are from: makers replace files
    /// under the same name, and the checksum would refuse the new ones.
    pub revision: &'static str,
    /// The first one is loaded; more only when the model comes in parts.
    pub files: &'static [ModelFile],
    pub languages: Languages,
    /// Whether it can be told the names to expect.
    pub names: bool,
    pub licence: &'static str,
    /// Bytes it holds while it works: measured, else estimated as AGENTS.md says.
    pub own: u64,
    /// Bytes of its file in the system's cache while it works, which the system
    /// can take back when something else needs them.
    pub cached: u64,
    pub kv: Kv,
    /// One short line for the settings, or empty.
    pub note: &'static str,
    /// No longer offered; who has it can still use and delete it.
    pub retired: bool,
    /// Too slow on the processor alone.
    pub needs_gpu: bool,
    /// The smallest computer (GB of memory) it is recommended for, after the
    /// table in AGENTS.md: one whose models run on the graphics chip, and one
    /// whose models run on the processor.
    pub from_gb: u64,
    pub from_gb_cpu: u64,
    /// Assistants: the per cent of passages handled wholly right on the held-out
    /// cases (experiments/assistant/RESULTS.md). `None`: not measured.
    pub right: Option<u8>,
    /// Assistants only.
    pub lm: Option<Lm>,
}

impl ModelSpec {
    /// Everything it needs: what it holds and what is file cache.
    pub fn memory(&self) -> u64 {
        self.own + self.cached
    }

    pub fn url(&self, file: &ModelFile) -> String {
        format!(
            "https://{}/{}/resolve/{}/{}",
            download::HOST,
            self.repo,
            self.revision,
            file.path
        )
    }

    pub fn bytes(&self) -> u64 {
        self.files.iter().map(|f| f.bytes).sum()
    }

    /// The error rate for a language; `None` when it does not know it. General
    /// models have no measured rate and return 0.
    pub fn error_rate(&self, lang: &str) -> Option<f32> {
        match self.languages {
            Languages::All => Some(0.0),
            Languages::Measured(rates) => rates.iter().find(|(l, _)| *l == lang).map(|(_, e)| *e),
        }
    }

    pub fn knows(&self, lang: &str) -> bool {
        self.error_rate(lang).is_some()
    }
}

/// Speech and assistant models share one id space.
pub fn spec(id: &str) -> Result<&'static ModelSpec> {
    CATALOG
        .iter()
        .find(|m| m.id == id)
        .with_context(|| format!("unknown model {id}"))
}

/// The model whose first file this is.
pub fn of_file(file: &std::path::Path) -> Option<&'static ModelSpec> {
    let name = file.file_name()?;
    CATALOG.iter().find(|m| name == m.files[0].name())
}
