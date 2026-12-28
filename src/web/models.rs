//! The computer, the languages, and the AI models: what suits them, downloads.

use super::{App, Reply, Shared};
use crate::{
    hardware::{self, Hardware},
    languages::LANGUAGES,
    models::{
        self,
        download::HOST,
        fit::{self, Fit},
        ModelSpec, Progress, Purpose, CATALOG,
    },
    speech::stt,
};
use axum::{
    extract::{Path, Query, State},
    routing::{get, post},
    Json, Router,
};
use serde::Deserialize;
use serde_json::{json, Value};
use std::sync::Arc;

pub fn routes() -> Router<Arc<App>> {
    Router::new()
        .route("/api/hardware", get(computer))
        .route("/api/languages", get(languages))
        .route("/api/engines", get(engines))
        .route(
            "/api/models/{id}",
            post(download_model).delete(delete_model),
        )
}

async fn computer() -> Json<&'static Hardware> {
    Json(hardware::get())
}

/// Those with a speech model on offer.
async fn languages() -> Json<Value> {
    let offered = |code| {
        CATALOG
            .iter()
            .any(|m| m.purpose == Purpose::Speech && !m.retired && m.knows(code))
    };
    let list: Vec<Value> = LANGUAGES
        .iter()
        .filter(|l| offered(l.code))
        .map(|l| json!({ "code": l.code, "name": l.name, "native": l.native, "rtl": l.rtl }))
        .collect();
    Json(json!(list))
}

fn entry(app: &App, m: &ModelSpec) -> Value {
    let (done, error) = match app.models.progress(m) {
        Some(Progress::Running(n)) => (Some(n), None),
        Some(Progress::Failed(e)) => (None, Some(e)),
        None => (None, None),
    };
    json!({
        "id": m.id, "name": m.name, "bytes": m.bytes(), "memory": m.memory,
        "licence": m.licence, "names": m.names, "note": m.note,
        "downloaded": app.models.downloaded(m), "progress": done, "error": error,
    })
}

/// The models of one purpose that suit, best first, then any other that is here
/// and could be deleted.
fn offers(app: &App, purpose: Purpose, lang: &str, partner: Option<&ModelSpec>) -> Vec<Value> {
    let hardware = hardware::get();
    let mut list = fit::suitable(purpose, lang, hardware);
    let here = |m: &&ModelSpec| {
        m.purpose == purpose
            && (app.models.downloaded(m) || app.models.progress(m).is_some())
            && list.iter().all(|listed| listed.id != m.id)
    };
    let others: Vec<_> = CATALOG.iter().filter(here).collect();
    list.extend(others);
    list.into_iter()
        .map(|m| {
            let mut value = entry(app, m);
            let rate = m.error_rate(lang).filter(|_| purpose == Purpose::Speech);
            // Shortest form: 3.27 as an f32 would be sent as 3.2699999809.
            value["error_rate"] = json!(rate.map(|r| (f64::from(r) * 100.0).round() / 100.0));
            value["fit"] = json!(fit::fit(m, hardware, partner));
            value
        })
        .collect()
}

/// The list the old page reads: every speech model for its two languages, the
/// retired ones too, and the assistants that can run here.
fn old_list(app: &App, purpose: Purpose) -> Vec<Value> {
    CATALOG
        .iter()
        .filter(|m| m.purpose == purpose && (m.knows("en") || m.knows("tr")))
        .filter(|m| {
            purpose == Purpose::Speech
                || app.models.downloaded(m)
                || fit::fit(m, hardware::get(), None) != Fit::TooBig
        })
        .map(|m| {
            let mut value = entry(app, m);
            let langs = LANGUAGES.iter().map(|l| l.code).filter(|l| m.knows(l));
            value["langs"] = json!(langs.collect::<Vec<_>>());
            value
        })
        .collect()
}

#[derive(Deserialize)]
struct EnginesQuery {
    /// Without it, the language in the settings, else English.
    #[serde(default)]
    lang: String,
}

async fn engines(State(app): Shared, Query(q): Query<EnginesQuery>) -> Json<Value> {
    let lang = match q.lang {
        lang if lang.is_empty() => app.settings.get().language,
        lang => lang,
    };
    let lang = crate::languages::get(&lang).code;
    let (speech, assistant) = fit::recommended(lang, hardware::get());
    let speech_list = offers(&app, Purpose::Speech, lang, assistant);
    let assistant_list = offers(&app, Purpose::Assistant, lang, speech);
    let offered = CATALOG.iter().filter(|m| !m.retired).count();
    let listed = speech_list
        .iter()
        .chain(&assistant_list)
        .filter(|v| {
            v["id"]
                .as_str()
                .is_some_and(|id| models::spec(id).is_ok_and(|m| !m.retired))
        })
        .count();
    let apple = stt::apple_status();
    let helper = app.assistant.available();
    let helper = json!({
        "available": helper,
        "reason": (!helper).then_some("the command helper was not built; see the README"),
    });
    Json(json!({
        "speech": speech_list,
        "assistant": assistant_list,
        "recommended": { "speech": speech.map(|m| m.id), "assistant": assistant.map(|m| m.id) },
        "apple": { "available": apple.is_ok(), "reason": apple.err() },
        "helper": helper,
        "hidden": offered - listed,
        "models": old_list(&app, Purpose::Speech),
        "command_models": old_list(&app, Purpose::Assistant),
        "judge": helper,
    }))
}

#[derive(Deserialize)]
struct Once {
    /// "1": the user was just asked about this one download and agreed.
    #[serde(default)]
    once: String,
}

async fn download_model(
    State(app): Shared,
    Path(id): Path<String>,
    Query(q): Query<Once>,
) -> Reply<Json<Value>> {
    let permit = app.net.permit(HOST, q.once == "1")?;
    app.models.download(&id, permit)?;
    Ok(Json(json!({})))
}

async fn delete_model(State(app): Shared, Path(id): Path<String>) -> Reply<Json<Value>> {
    let spec = models::spec(&id)?;
    app.models.delete(spec)?;
    let path = app.models.path(spec);
    // A worker that fails here is gone, and the model with it.
    if let Err(e) = app.stt.unload(path.clone()).await {
        eprintln!("unloading {id}: {e:#}");
    }
    tokio::task::spawn_blocking(move || app.assistant.unload(&path)).await?;
    Ok(Json(json!({})))
}
