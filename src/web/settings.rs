//! The settings, the computer and the languages.

use super::{files::blocking, App, Reply, Shared};
use crate::{
    languages::LANGUAGES,
    models::{self, context::CHOICES},
    net,
    settings::{check_key, Phrase, Service, Values, KEEP_DAYS},
};
use anyhow::{anyhow, ensure, Context, Result};
use axum::{
    body::Bytes, extract::State, http::header, response::IntoResponse, routing::get, Json, Router,
};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::{collections::BTreeMap, sync::Arc};

pub fn routes() -> Router<Arc<App>> {
    Router::new()
        .route("/api/settings", get(read).patch(change))
        .route("/api/prefs", get(read_prefs).patch(change_prefs))
        // In the place of the page's own file, which the fallback would give.
        .route(EARLY, get(early))
}

/// The script that colours the page before anything is drawn.
const EARLY: &str = "/js/core/early.js";

/// The theme it reads is the page's copy of the stored one. A page on a new
/// port has none, so the stored one is put there first.
async fn early(State(app): Shared) -> Reply<impl IntoResponse> {
    let prefs = blocking(app, |app| Ok(app.settings.prefs())).await?;
    let mut script = String::new();
    if let Some(prefs) = prefs {
        // Only known words go into a script.
        let theme = ["light", "dark", "sepia"]
            .into_iter()
            .find(|&t| prefs.get("theme").is_some_and(|v| v == t))
            .unwrap_or("auto");
        // Unless the page's own is newer: chosen, but not sent before a reload.
        script = format!(
            "if (!(localStorage.getItem(\"vocalink-unsent\") || \"\").includes('\"theme\"')) \
             localStorage.setItem(\"vocalink.theme\", \"{theme}\");\n"
        );
    }
    if let Some((.., bytes)) = super::ASSETS.iter().find(|(name, ..)| *name == EARLY) {
        script.push_str(&String::from_utf8_lossy(bytes));
    }
    Ok((
        [
            (header::CONTENT_TYPE, "text/javascript"),
            (header::CACHE_CONTROL, "no-cache"),
        ],
        script,
    ))
}

async fn read_prefs(State(app): Shared) -> Reply<Json<Value>> {
    let prefs = blocking(app, |app| Ok(app.settings.prefs())).await?;
    Ok(Json(json!({ "prefs": prefs })))
}

async fn change_prefs(
    State(app): Shared,
    Json(part): Json<BTreeMap<String, Option<String>>>,
) -> Reply<Json<Value>> {
    blocking(app, move |app| app.settings.change_prefs(part)).await?;
    Ok(Json(json!({})))
}

/// The most voice commands of the user's own, and how long each side may be.
const PHRASES: usize = 100;
const SAY: usize = 100;
const WRITE: usize = 5000;

/// Trims what was typed; a command needs both halves, and says its own words.
fn check_phrases(list: &mut [Phrase]) -> Result<()> {
    ensure!(
        list.len() <= PHRASES,
        "there is room for {PHRASES} voice commands; delete one first"
    );
    let mut said = std::collections::HashSet::new();
    for phrase in list {
        phrase.say = phrase.say.trim().to_string();
        phrase.write = phrase.write.replace("\r\n", "\n").trim().to_string();
        ensure!(
            phrase.say.chars().any(char::is_alphanumeric) && !phrase.write.is_empty(),
            "fill in both what you say and what is written"
        );
        ensure!(
            phrase.say.chars().count() <= SAY,
            "what you say can have {SAY} characters at most"
        );
        ensure!(
            phrase.write.chars().count() <= WRITE,
            "what is written can have {WRITE} characters at most"
        );
        ensure!(
            said.insert(phrase.say.to_lowercase()),
            "there is already a command for “{}”",
            phrase.say
        );
    }
    Ok(())
}

/// A service the settings screen can fill in for the user.
#[derive(Serialize)]
struct Suggestion {
    id: &'static str,
    name: &'static str,
    kind: &'static str,
    url: &'static str,
    speech_model: Option<&'static str>,
    assistant_model: Option<&'static str>,
    /// Where one gets a key: shown as text, never opened by the app.
    key_url: Option<&'static str>,
}

/// Model names as the services listed them in December 2026.
const SERVICES: &[Suggestion] = &[
    Suggestion {
        id: "openai",
        name: "OpenAI",
        kind: "openai",
        url: "https://api.openai.com/v1",
        speech_model: Some("gpt-transcribe"),
        assistant_model: Some("gpt-6-luna"),
        key_url: Some("https://platform.openai.com/api-keys"),
    },
    Suggestion {
        id: "groq",
        name: "Groq",
        kind: "openai",
        url: "https://api.groq.com/openai/v1",
        speech_model: Some("whisper-large-v3-turbo"),
        assistant_model: Some("openai/gpt-oss-120b"),
        key_url: Some("https://console.groq.com/keys"),
    },
    Suggestion {
        id: "mistral",
        name: "Mistral",
        kind: "openai",
        url: "https://api.mistral.ai/v1",
        speech_model: Some("voxtral-mini-latest"),
        assistant_model: Some("mistral-small-latest"),
        key_url: Some("https://console.mistral.ai/api-keys"),
    },
    Suggestion {
        id: "openrouter",
        name: "OpenRouter",
        kind: "openai",
        url: "https://openrouter.ai/api/v1",
        speech_model: Some("openai/whisper-large-v3-turbo"),
        assistant_model: Some("openai/gpt-6-luna"),
        key_url: Some("https://openrouter.ai/settings/keys"),
    },
    Suggestion {
        id: "anthropic",
        name: "Anthropic",
        kind: "anthropic",
        url: "https://api.anthropic.com/v1",
        speech_model: None,
        assistant_model: Some("claude-haiku-5-5"),
        key_url: Some("https://platform.claude.com/settings/keys"),
    },
    Suggestion {
        id: "ollama",
        name: "On this computer (Ollama)",
        kind: "openai",
        url: "http://localhost:11434/v1",
        speech_model: None,
        assistant_model: Some("qwen3.5:4b"),
        key_url: None,
    },
    Suggestion {
        id: "lmstudio",
        name: "On this computer (LM Studio)",
        kind: "openai",
        url: "http://localhost:1234/v1",
        speech_model: None,
        assistant_model: None,
        key_url: None,
    },
];

/// The settings as the page sees them: never a key, only whether there is one.
fn shown(app: &App) -> Value {
    let values = app.settings.get();
    let service = |which| {
        let (service, key): (Service, String) = app.settings.service(which);
        json!({
            "kind": service.kind, "url": service.url, "model": service.model,
            "has_key": !key.is_empty(),
        })
    };
    json!({
        "network": values.network,
        "language": values.language,
        "setup_done": values.setup_done,
        "recordings": values.recordings,
        "phrases": values.phrases,
        "context": values.context,
        // A browser may check spelling on the internet; our own window cannot.
        "window": app.window,
        "version": env!("CARGO_PKG_VERSION"),
        "cloud": { "speech": service("speech"), "assistant": service("assistant") },
        "services": SERVICES,
    })
}

async fn read(State(app): Shared) -> Reply<Json<Value>> {
    Ok(Json(blocking(app, |app| Ok(shown(app))).await?))
}

#[derive(Deserialize, Default)]
#[serde(default)]
struct Patch {
    network: Option<bool>,
    language: Option<String>,
    setup_done: Option<bool>,
    recordings: Option<u32>,
    /// The whole list: what is left out is deleted.
    phrases: Option<Vec<Phrase>>,
    /// Tokens at once, for the models named.
    context: BTreeMap<String, u32>,
    cloud: CloudPatch,
}

#[derive(Deserialize, Default)]
#[serde(default)]
struct CloudPatch {
    speech: ServicePatch,
    assistant: ServicePatch,
}

#[derive(Deserialize, Default)]
#[serde(default)]
struct ServicePatch {
    kind: Option<String>,
    url: Option<String>,
    model: Option<String>,
    key: Option<String>,
}

impl ServicePatch {
    /// Trims what was typed and says plainly what cannot be used.
    fn check(&mut self, kinds: &[&str]) -> Result<()> {
        for text in [&mut self.url, &mut self.model, &mut self.key]
            .into_iter()
            .flatten()
        {
            *text = text.trim().to_string();
        }
        if let Some(kind) = &self.kind {
            ensure!(
                kind.is_empty() || kinds.contains(&kind.as_str()),
                "this kind of service cannot be used here"
            );
        }
        if let Some(url) = &mut self.url {
            *url = url.trim_end_matches('/').to_string();
            if !url.is_empty() {
                net::address(url).context("check the address of the service")?;
            }
        }
        if let Some(key) = &self.key {
            check_key(key)?;
        }
        Ok(())
    }

    fn apply(self, service: &mut Service) {
        service.kind = self.kind.unwrap_or(std::mem::take(&mut service.kind));
        service.url = self.url.unwrap_or(std::mem::take(&mut service.url));
        service.model = self.model.unwrap_or(std::mem::take(&mut service.model));
    }
}

async fn change(State(app): Shared, body: Bytes) -> Reply<Json<Value>> {
    // The parser's own words could repeat a key.
    let mut patch: Patch =
        serde_json::from_slice(&body).map_err(|_| anyhow!("these settings were not understood"))?;
    // Off takes effect first and even if nothing can be saved.
    if patch.network == Some(false) {
        app.net.set(false);
    }
    if let Some(code) = &patch.language {
        let known = code.is_empty() || LANGUAGES.iter().any(|l| l.code == code);
        if !known {
            return Err(anyhow!("this language is not known").into());
        }
    }
    if patch.recordings.is_some_and(|d| !KEEP_DAYS.contains(&d)) {
        return Err(anyhow!("recordings can be kept for 1, 7 or 30 days, or for ever").into());
    }
    if let Some(list) = &mut patch.phrases {
        check_phrases(list)?;
    }
    for (id, &tokens) in &patch.context {
        let max = models::spec(id)?.lm.map_or(0, |lm| lm.context_max);
        if tokens > max || !CHOICES.contains(&tokens) {
            return Err(anyhow!("this model cannot be given that much to read").into());
        }
    }
    patch.cloud.speech.check(&["openai"])?;
    patch.cloud.assistant.check(&["openai", "anthropic"])?;
    let network = patch.network;
    let speech_key = patch.cloud.speech.key.take();
    let assistant_key = patch.cloud.assistant.key.take();
    let edit = move |values: &mut Values| {
        values.network = patch.network.unwrap_or(values.network);
        values.setup_done = patch.setup_done.unwrap_or(values.setup_done);
        values.recordings = patch.recordings.unwrap_or(values.recordings);
        if let Some(phrases) = patch.phrases {
            values.phrases = phrases;
        }
        values.context.extend(patch.context);
        if let Some(language) = patch.language {
            values.language = language;
        }
        patch.cloud.speech.apply(&mut values.cloud.speech);
        patch.cloud.assistant.apply(&mut values.cloud.assistant);
    };
    let answer = blocking(app, move |app| {
        app.settings
            .change_with_keys(edit, speech_key.as_deref(), assistant_key.as_deref())?;
        if let Some(on) = network {
            app.net.set(on);
        }
        Ok(shown(app))
    })
    .await?;
    Ok(Json(answer))
}
