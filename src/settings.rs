//! The settings the server has to know, in `settings.json` in the data folder.
//! API keys are kept apart in `secrets.json`, readable by the user only, and are
//! never sent back to the page. What only concerns the page's looks and habits
//! is in `prefs.json`: the server keeps it, so that another port, which to a
//! browser is another page, loses nothing.

use anyhow::{bail, Context, Result};
use serde::{Deserialize, Serialize};
use std::{
    collections::BTreeMap,
    io::Write,
    path::{Path, PathBuf},
    sync::Mutex,
};

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Values {
    /// The network switch. Off until the user turns it on.
    pub network: bool,
    /// Language code from `languages.rs`; empty until the user has chosen.
    pub language: String,
    /// The first-run questions were answered.
    pub setup_done: bool,
    pub cloud: Cloud,
    /// How many days a recording is kept once its words are written; 0 for ever.
    pub recordings: u32,
    /// The user's own voice commands, in the order they were made.
    pub phrases: Vec<Phrase>,
    /// Tokens an assistant is given at once, by model id; only what the user
    /// chose.
    pub context: BTreeMap<String, u32>,
}

/// "When I say `say`, write `write`."
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Phrase {
    pub say: String,
    pub write: String,
}

/// What `recordings` may be.
pub const KEEP_DAYS: [u32; 4] = [1, 7, 30, 0];

impl Default for Values {
    fn default() -> Values {
        Values {
            network: false,
            language: String::new(),
            setup_done: false,
            cloud: Cloud::default(),
            recordings: 1,
            phrases: Vec::new(),
            context: BTreeMap::new(),
        }
    }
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

/// The API keys. No `Debug`, so that they cannot end up in a log.
#[derive(Default, Serialize, Deserialize)]
#[serde(default)]
struct Keys {
    speech: String,
    assistant: String,
}

impl Keys {
    fn of(&mut self, which: &str) -> Option<&mut String> {
        match which {
            "speech" => Some(&mut self.speech),
            "assistant" => Some(&mut self.assistant),
            _ => None,
        }
    }
}

/// The most the page's looks and habits may take.
pub const PREFS_BYTES: usize = 100_000;

/// The page's looks and habits: its own names and texts.
pub type Prefs = BTreeMap<String, String>;

/// An API key as it may be stored and sent in a request.
pub fn check_key(key: &str) -> Result<()> {
    if key.len() > 500 || !key.bytes().all(|b| b.is_ascii_graphic()) {
        bail!("this does not look like an API key; copy it again without spaces");
    }
    Ok(())
}

pub struct Settings {
    path: PathBuf,
    values: Mutex<Values>,
}

impl Settings {
    /// A missing file means the defaults. A damaged one does too: the switches
    /// then are where they are safest, off. It is set aside first, so that the
    /// next change does not write over what the user had made.
    pub fn open(dir: &Path) -> Settings {
        let path = dir.join("settings.json");
        let values = match std::fs::read(&path).map(|data| serde_json::from_slice(&data)) {
            Ok(Ok(values)) => values,
            Ok(Err(e)) => {
                let name = format!("settings.damaged-{}.json", crate::store::now_ms());
                eprintln!("damaged settings, kept as {name}: {e}");
                if let Err(e) = std::fs::rename(&path, path.with_file_name(name)) {
                    eprintln!("cannot set the damaged settings aside: {e}");
                }
                Values::default()
            }
            Err(_) => Values::default(),
        };
        crate::models::context::choose(&values.context);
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

    /// `None` until the page has stored some; a damaged file is as none.
    pub fn prefs(&self) -> Option<Prefs> {
        let data = std::fs::read(self.path.with_file_name("prefs.json")).ok()?;
        serde_json::from_slice(&data).ok()
    }

    /// Sets the entries named, and removes those without a value.
    pub fn change_prefs(&self, part: BTreeMap<String, Option<String>>) -> Result<()> {
        let _guard = self.values.lock().unwrap_or_else(|e| e.into_inner());
        let mut prefs = self.prefs().unwrap_or_default();
        for (key, value) in part {
            match value {
                Some(value) => prefs.insert(key, value),
                None => prefs.remove(&key),
            };
        }
        let data = serde_json::to_vec(&prefs)?;
        if data.len() > PREFS_BYTES {
            bail!("there is no room for more of these settings");
        }
        crate::store::write_atomic(&self.path.with_file_name("prefs.json"), &data)
            .context("cannot save the settings")
    }

    /// The API key of `cloud.speech` or `cloud.assistant`; empty without one.
    pub fn key(&self, which: &str) -> String {
        self.service(which).1
    }

    /// `cloud.speech` or `cloud.assistant` together with its key. Taken in one
    /// step, so that a key never goes to an address that was just changed.
    pub fn service(&self, which: &str) -> (Service, String) {
        let values = self.values.lock().unwrap_or_else(|e| e.into_inner());
        let service = match which {
            "speech" => values.cloud.speech.clone(),
            "assistant" => values.cloud.assistant.clone(),
            _ => Service::default(),
        };
        let key = self.keys().of(which).cloned().unwrap_or_default();
        (service, key)
    }

    /// Stores the key of `speech` or `assistant`; an empty one removes it.
    pub fn set_key(&self, which: &str, key: &str) -> Result<()> {
        check_key(key)?;
        let _guard = self.values.lock().unwrap_or_else(|e| e.into_inner());
        let mut keys = self.keys();
        *keys.of(which).context("there is no such service")? = key.to_string();
        self.write_keys(&keys)
    }

    pub fn change(&self, edit: impl FnOnce(&mut Values)) -> Result<Values> {
        self.change_with_keys(edit, None, None)
    }

    /// Changes settings and keys in one step. A service that moves to another
    /// host loses its key unless a new one comes with the change.
    pub fn change_with_keys(
        &self,
        edit: impl FnOnce(&mut Values),
        speech: Option<&str>,
        assistant: Option<&str>,
    ) -> Result<Values> {
        for key in [speech, assistant].into_iter().flatten() {
            check_key(key)?;
        }
        let mut values = self.values.lock().unwrap_or_else(|e| e.into_inner());
        let mut new = values.clone();
        edit(&mut new);
        let moved = |old: &Service, new: &Service| {
            old.url != new.url
                && crate::net::address(&old.url).ok() != crate::net::address(&new.url).ok()
        };
        let mut keys = self.keys();
        let mut removed = false;
        for (key, sent, moved) in [
            (
                &mut keys.speech,
                speech,
                moved(&values.cloud.speech, &new.cloud.speech),
            ),
            (
                &mut keys.assistant,
                assistant,
                moved(&values.cloud.assistant, &new.cloud.assistant),
            ),
        ] {
            if (moved || sent.is_some()) && !key.is_empty() {
                key.clear();
                removed = true;
            }
        }
        // Old keys go first and new ones come last: stopped anywhere in between,
        // no key is left next to an address it was not meant for.
        if removed {
            self.write_keys(&keys)?;
        }
        crate::store::write_atomic(&self.path, &serde_json::to_vec_pretty(&new)?)
            .context("cannot save the settings")?;
        *values = new.clone();
        crate::models::context::choose(&values.context);
        if speech.is_some() || assistant.is_some() {
            if let Some(key) = speech {
                keys.speech = key.to_string();
            }
            if let Some(key) = assistant {
                keys.assistant = key.to_string();
            }
            self.write_keys(&keys)?;
        }
        Ok(new)
    }

    fn secrets(&self) -> PathBuf {
        self.path.with_file_name("secrets.json")
    }

    fn keys(&self) -> Keys {
        std::fs::read(self.secrets())
            .ok()
            .and_then(|data| serde_json::from_slice(&data).ok())
            .unwrap_or_default()
    }

    /// Like `write_atomic`, but readable by the user only from the first byte.
    fn write_keys(&self, keys: &Keys) -> Result<()> {
        let path = self.secrets();
        let tmp = path.with_extension("tmp");
        let write = || -> Result<()> {
            // A leftover could have other permissions.
            let _ = std::fs::remove_file(&tmp);
            let mut options = std::fs::OpenOptions::new();
            options.write(true).create_new(true);
            #[cfg(unix)]
            std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
            let mut file = options.open(&tmp)?;
            file.write_all(&serde_json::to_vec(keys)?)?;
            file.sync_all()?;
            std::fs::rename(&tmp, &path)?;
            crate::store::sync_folder(&path);
            Ok(())
        };
        write().context("cannot save the API key")
    }
}
