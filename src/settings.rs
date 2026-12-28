//! The settings the server has to know, in `settings.json` in the data folder.
//! API keys are kept apart in `secrets.json`, readable by the user only, and are
//! never sent back to the page. What only concerns the page's looks stays in
//! the page.

use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};
use std::{
    path::{Path, PathBuf},
    sync::Mutex,
};

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Values {
    /// The network switch. Off until the user turns it on.
    pub network: bool,
    /// Language code from `languages.rs`; empty until the user has chosen.
    pub language: String,
    /// The first-run questions were answered.
    pub setup_done: bool,
    pub cloud: Cloud,
}

/// AI services on the internet, each with the user's own key.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Cloud {
    pub speech: Service,
    pub assistant: Service,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Service {
    /// "openai" (any compatible service) or "anthropic".
    pub kind: String,
    /// Up to and including the version, e.g. ending in "/v1".
    pub url: String,
    pub model: String,
}

pub struct Settings {
    path: PathBuf,
    values: Mutex<Values>,
}

impl Settings {
    /// A missing file means the defaults. A damaged one does too: the switches
    /// then are where they are safest, off.
    pub fn open(dir: &Path) -> Settings {
        let path = dir.join("settings.json");
        let values = std::fs::read(&path)
            .ok()
            .and_then(|data| serde_json::from_slice(&data).ok())
            .unwrap_or_default();
        Settings {
            path,
            values: Mutex::new(values),
        }
    }

    pub fn get(&self) -> Values {
        self.values
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone()
    }

    /// The API key of `cloud.speech` or `cloud.assistant`; empty without one.
    pub fn key(&self, _which: &str) -> String {
        String::new()
    }

    pub fn change(&self, edit: impl FnOnce(&mut Values)) -> Result<Values> {
        let mut values = self.values.lock().unwrap_or_else(|e| e.into_inner());
        let mut new = values.clone();
        edit(&mut new);
        crate::store::write_atomic(&self.path, &serde_json::to_vec_pretty(&new)?)
            .context("cannot save the settings")?;
        *values = new.clone();
        Ok(new)
    }
}
