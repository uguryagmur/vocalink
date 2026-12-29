//! Dictation and reading aloud.

use super::{refusal, App, Reply, Shared};
use crate::{
    cloud, languages, models, net,
    recordings::State as Recording,
    speech::{
        commands::{self, Outcome},
        stt, tts,
    },
};
use anyhow::{anyhow, ensure};
use axum::{
    body::Bytes,
    extract::{Query, State},
    http::header,
    response::{IntoResponse, Response},
    routing::{get, post},
    Json, Router,
};
use serde::Deserialize;
use serde_json::{json, Value};
use std::sync::Arc;

pub fn routes() -> Router<Arc<App>> {
    Router::new()
        .route("/api/transcribe", post(transcribe))
        .route("/api/voices", get(voices))
        .route("/api/speak", post(speak))
}

#[derive(Deserialize)]
struct TranscribeQuery {
    doc: String,
    /// The recording, stored before.
    n: u64,
    engine: String,
    #[serde(default)]
    model: String,
    lang: String,
    #[serde(default)]
    names: String,
    /// "0" leaves spoken commands as words.
    #[serde(default)]
    commands: String,
    /// The command model to ask about doubtful phrases; empty for rules only.
    #[serde(default)]
    smart: String,
    /// "1" when a quotation is still open before the cursor.
    #[serde(default)]
    quote: String,
    /// "1": the user was just asked about this one upload and agreed.
    #[serde(default)]
    once: String,
}

async fn transcribe(State(app): Shared, Query(q): Query<TranscribeQuery>) -> Response {
    let wav = match app.recordings.file(&q.doc, q.n) {
        Ok(wav) => wav,
        Err(e) => return refusal(e, false),
    };
    match write_down(&app, &q, wav).await {
        Ok(reply) => Json(reply).into_response(),
        Err(e) => {
            app.recordings.mark(&q.doc, q.n, Recording::Failed);
            refusal(e, true)
        }
    }
}

/// What the recording says, ready for the page.
async fn write_down(
    app: &Arc<App>,
    q: &TranscribeQuery,
    wav: std::path::PathBuf,
) -> anyhow::Result<Value> {
    let recording = wav.clone();
    // The page names it when its words are safe; until then it stays longer.
    let number = q.n;
    let language = languages::get(&q.lang);
    if language.code != q.lang {
        return Err(anyhow!("this language is not known"));
    }
    let lang = language.code.to_string();
    let names: Vec<String> = q
        .names
        .split(',')
        .map(|n| n.trim().to_string())
        .filter(|n| !n.is_empty())
        .collect();
    // Spoken punctuation has rules for these two; others rely on the model.
    let commands = q.commands != "0" && matches!(language.code, "en" | "tr");
    let mut judge = None;
    let mut warning = None;
    if commands && !q.smart.is_empty() {
        match command_model(app, &q.smart) {
            Ok(model) => judge = Some(model),
            Err(why) => warning = Some(format!("{why}; only the simple rules were used")),
        }
    }
    let text = match q.engine.as_str() {
        "apple" => {
            if app.stt.has_speech(wav.clone()).await? {
                let lang = lang.clone();
                // Apple's language data is downloaded only with leave, as
                // everything from the internet is.
                let leave = app.net.permit("Apple", q.once == "1");
                let download = leave.is_ok();
                let heard = tokio::task::spawn_blocking(move || {
                    stt::apple_transcribe(&wav, &lang, &names, download)
                })
                .await??;
                match heard {
                    Some(text) => text,
                    None => {
                        let why = leave
                            .err()
                            .unwrap_or_else(|| anyhow!("Apple's language data is missing"));
                        return Err(why);
                    }
                }
            } else {
                String::new()
            }
        }
        "cloud" => {
            let audio = Bytes::from(std::fs::read(&wav)?);
            cloud_text(app, q.once == "1", wav, audio, &lang, names).await?
        }
        _ => {
            let model = local_model(app, &q.model, &lang)?;
            app.stt.transcribe(model, wav, lang.clone(), names).await?
        }
    };
    // Before the commands, so that dictated brackets are never taken for noise.
    let text = without_noise(&text);
    if text.is_empty() {
        // Speech of which nothing was written down (too quiet, another
        // language) is only in the recording.
        let silence = matches!(app.stt.has_speech(recording).await, Ok(false));
        let state = if silence {
            Recording::Done
        } else {
            Recording::Empty
        };
        app.recordings.mark(&q.doc, q.n, state);
        return Ok(json!({
            "text": text, "raw": text, "action": null, "warning": warning, "empty": true
        }));
    }
    // It may have failed before.
    app.recordings.mark(&q.doc, q.n, Recording::Waiting);
    if !commands {
        return Ok(json!({
            "text": text, "raw": text, "action": null, "warning": warning, "recording": number
        }));
    }
    let raw = text.clone();
    let quote_open = q.quote == "1";
    let app = app.clone();
    let reply = tokio::task::spawn_blocking(move || {
        let outcome = commands::apply(&text, &lang, quote_open, &mut |doubt| {
            let model = judge.as_ref()?;
            match app.assistant.judge(model, doubt) {
                Ok(command) => Some(command),
                Err(e) => {
                    eprintln!("command helper: {e:#}");
                    // Not tried again for this passage: each try can take long.
                    judge = None;
                    warning = Some(
                        "the command helper did not work; only the simple rules were used"
                            .to_string(),
                    );
                    None
                }
            }
        });
        let (text, action) = match outcome {
            Outcome::Text(text) => (text, None),
            Outcome::Undo => (String::new(), Some("undo")),
        };
        json!({ "text": text, "raw": raw, "action": action, "warning": warning, "recording": number })
    })
    .await?;
    Ok(reply)
}

/// The passage written down by the user's service on the internet. Silence is
/// never sent there.
async fn cloud_text(
    app: &App,
    once: bool,
    wav: std::path::PathBuf,
    audio: Bytes,
    lang: &str,
    names: Vec<String>,
) -> anyhow::Result<String> {
    let (service, key) = app.settings.service("speech");
    let host = cloud::host(&service)?;
    let permit = app.net.permit(&host, once)?;
    // Said before listening, so that it is said for silence too.
    ensure!(
        !key.is_empty() || net::loopback(&host),
        "add your API key for {host} in the settings"
    );
    if !app.stt.has_speech(wav).await? {
        return Ok(String::new());
    }
    let lang = lang.to_string();
    tokio::task::spawn_blocking(move || {
        cloud::transcribe(&permit, &service, &key, &audio, &lang, &names)
    })
    .await?
}

/// One answer in the shape of `schema` from the assistant service the user set
/// up, for drawing diagrams. Here because this file may ask the network switch.
pub(super) fn ask_service(
    app: &App,
    once: bool,
    system: &str,
    user: &str,
    schema: &Value,
) -> anyhow::Result<Value> {
    let (service, key) = app.settings.service("assistant");
    let permit = app.net.permit(&cloud::host(&service)?, once)?;
    cloud::ask(&permit, &service, &key, system, user, schema)
}

/// Words speech models put in brackets for sounds that are not speech.
const NOISES: &[&str] = &[
    "applause",
    "audio",
    "blank",
    "breathing",
    "click",
    "clicking",
    "clicks",
    "cough",
    "coughing",
    "coughs",
    "inaudible",
    "laughing",
    "laughs",
    "laughter",
    "music",
    "noise",
    "sighs",
    "silence",
    "static",
    "typing",
    "wind",
    "alkış",
    "gülme",
    "gülüşmeler",
    "müzik",
    "sessizlik",
];

/// What the speech model wrote, without its tags for noise such as
/// "[BLANK_AUDIO]" or "(music)". Only a passage made of nothing but such tags is
/// dropped: brackets among words, or around other words, may be hers.
fn without_noise(text: &str) -> String {
    let text = text.replace("[BLANK_AUDIO]", "");
    let text = text.trim_matches([' ', '\t']);
    let mut rest = text;
    loop {
        rest = rest.trim_start_matches(|c: char| c.is_whitespace() || ".♪".contains(c));
        if rest.is_empty() {
            return String::new();
        }
        let close = match rest.chars().next() {
            Some('[') => ']',
            Some('(') => ')',
            _ => break,
        };
        let Some((tag, after)) = rest[1..].split_once(close) else {
            break;
        };
        let tag = tag.replace('İ', "i").to_lowercase();
        let noise = tag
            .split(|c: char| !c.is_alphabetic())
            .any(|word| NOISES.contains(&word));
        if !noise {
            break;
        }
        rest = after;
    }
    text.to_string()
}

/// The file of the command model `id`, or why it cannot be used.
fn command_model(app: &App, id: &str) -> Result<std::path::PathBuf, &'static str> {
    let spec = models::spec(id).map_err(|_| "this command helper is not known")?;
    if !app.models.downloaded(spec) {
        return Err("the command helper is not downloaded");
    }
    if !app.assistant.available() {
        return Err("the command helper is missing");
    }
    Ok(app.models.path(spec))
}

fn local_model(app: &App, id: &str, lang: &str) -> anyhow::Result<std::path::PathBuf> {
    let spec = models::spec(id)?;
    anyhow::ensure!(
        spec.purpose == models::Purpose::Speech && spec.knows(lang),
        "{} does not support this language",
        spec.name
    );
    anyhow::ensure!(app.models.downloaded(spec), "download this model first");
    Ok(app.models.path(spec))
}

#[derive(Deserialize)]
struct LangQuery {
    lang: String,
}

async fn voices(Query(q): Query<LangQuery>) -> Reply<Json<Value>> {
    let v = tokio::task::spawn_blocking(move || tts::voices(&q.lang)).await??;
    Ok(Json(json!(v)))
}

#[derive(Deserialize)]
struct Speak {
    text: String,
    lang: String,
    voice: Option<String>,
    rate: f32,
}

async fn speak(Json(s): Json<Speak>) -> Reply<Response> {
    let wav = tokio::task::spawn_blocking(move || {
        tts::speak(&s.text, &s.lang, s.voice.as_deref(), s.rate)
    })
    .await??;
    Ok(([(header::CONTENT_TYPE, "audio/wav")], wav).into_response())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn noise_tags_go_and_her_brackets_stay() {
        for noise in [
            "[BLANK_AUDIO]",
            " [BLANK_AUDIO] [BLANK_AUDIO] ",
            "(music)",
            "[Music].",
            "(wind blowing) (coughs)",
            "♪ (upbeat music) ♪",
            "[MÜZİK]",
        ] {
            assert_eq!(without_noise(noise), "", "{noise}");
        }
        for hers in [
            "(she was lying)",
            "[sic]",
            "(1984)",
            "The music (loud) stopped.",
            "(music) filled the room.",
            "open parenthesis she was lying close parenthesis",
            "(window seat)",
        ] {
            assert_eq!(without_noise(hers), hers);
        }
        assert_eq!(without_noise("Home. [BLANK_AUDIO]"), "Home.");
    }
}
