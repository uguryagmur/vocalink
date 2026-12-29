//! The computer, the languages, and the AI models: what suits them, downloads.

use super::{App, Reply, Shared};
use crate::{
    hardware::{self, Hardware},
    languages::LANGUAGES,
    models::{self, context, download::HOST, fit, speeds, ModelSpec, Progress, Purpose, CATALOG},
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
        .route(
            "/api/models/{id}/measure",
            post(measure).delete(stop_measuring),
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

/// `partner`: the recommended model of the other purpose.
fn entry(app: &App, m: &ModelSpec, lang: &str, partner: Option<&ModelSpec>) -> Value {
    let hardware = hardware::get();
    let tokens = m.lm.map(|_| context::of(m, hardware));
    // From here on the model as it is with that much to read.
    let m = &context::with(m, tokens.unwrap_or(context::BASE));
    let fit = fit::fit(m, hardware, partner);
    // Only the speech model stands beside an assistant in the reason: it is
    // chosen first.
    let beside = partner.filter(|p| p.purpose == Purpose::Speech);
    let reason = (fit == fit::Fit::TooBig).then(|| fit::reason(m, hardware, beside));
    let rate = m.error_rate(lang).filter(|_| m.purpose == Purpose::Speech);
    let (done, error) = match app.models.progress(m) {
        Some(Progress::Running(n)) => (Some(n), None),
        Some(Progress::Failed(e)) => (None, Some(e)),
        None => (None, None),
    };
    let downloaded = app.models.downloaded(m);
    // What a download that did not finish left behind.
    let partial = if downloaded { 0 } else { app.models.kept(m) };
    json!({
        "id": m.id, "name": m.name, "bytes": m.bytes(), "memory": m.memory(),
        "own": m.own, "cached": m.cached, "fit": fit, "reason": reason,
        "purpose": if m.purpose == Purpose::Speech { "speech" } else { "assistant" },
        // Shortest form: 3.27 as an f32 would be sent as 3.2699999809.
        "error_rate": rate.map(|r| (f64::from(r) * 100.0).round() / 100.0),
        "context": tokens, "context_max": m.lm.map(|lm| lm.context_max),
        "contexts": tokens.map(|now| contexts(m.id, now, hardware, lang)),
        "words": tokens.map(|n| speeds::words(lang, n)),
        "speed": speeds::of(m, hardware, lang),
        "quality": m.lm.and_then(|lm| lm.quality),
        "licence": m.licence, "names": m.names, "note": m.note,
        "right": m.right, "retired": m.retired,
        "downloaded": downloaded, "partial": partial, "progress": done, "error": error,
    })
}

/// What each context this computer can give costs: memory in all, and the
/// seconds until the first word when all of it is to be read.
fn contexts(id: &str, now: u32, hardware: &Hardware, lang: &str) -> Vec<Value> {
    let Ok(model) = models::spec(id) else {
        return Vec::new();
    };
    let read = speeds::of(model, hardware, lang).read;
    let cost = |n| {
        let words = speeds::words(lang, n);
        let wait = read
            .filter(|&r| r > 0.0)
            .map(|r| (words as f64 / r).round());
        json!({ "tokens": n, "words": words, "memory": context::with(model, n).memory(), "wait": wait })
    };
    let mut choices = context::choices(model, hardware);
    // Short of memory the one in use can be one that is not offered.
    if !choices.contains(&now) {
        choices.push(now);
    }
    choices.into_iter().map(cost).collect()
}

/// The models of one purpose that suit, best first, then any other that is here
/// and could be deleted.
fn offers(app: &App, purpose: Purpose, lang: &str, partner: Option<&ModelSpec>) -> Vec<Value> {
    let hardware = hardware::get();
    let mut list = fit::suitable(purpose, lang, hardware);
    let here = |m: &&ModelSpec| {
        m.purpose == purpose
            && (app.models.kept(m) > 0 || app.models.progress(m).is_some())
            && list.iter().all(|listed| listed.id != m.id)
    };
    let others: Vec<_> = CATALOG.iter().filter(here).collect();
    list.extend(others);
    list.into_iter()
        .map(|m| entry(app, m, lang, partner))
        .collect()
}

/// Models that know the language and are too big for this computer, without
/// those already `listed` because they are here.
fn others(app: &App, lang: &str, speech: Option<&ModelSpec>, listed: &[&Value]) -> Vec<Value> {
    let hardware = hardware::get();
    let too_big = |m: &&ModelSpec| {
        !m.retired
            && m.knows(lang)
            && fit::fit(m, hardware, None) == fit::Fit::TooBig
            && listed.iter().all(|v| v["id"] != m.id)
    };
    let beside = |m: &ModelSpec| speech.filter(|_| m.purpose == Purpose::Assistant);
    let found = CATALOG.iter().filter(too_big);
    found.map(|m| entry(app, m, lang, beside(m))).collect()
}

#[derive(Deserialize)]
struct EnginesQuery {
    /// Without it, the language in the settings, else English.
    #[serde(default)]
    lang: String,
}

/// The one asked for; without it, the language in the settings.
fn language(app: &App, asked: String) -> &'static str {
    let lang = match asked {
        lang if lang.is_empty() => app.settings.get().language,
        lang => lang,
    };
    crate::languages::get(&lang).code
}

async fn engines(State(app): Shared, Query(q): Query<EnginesQuery>) -> Json<Value> {
    let lang = language(&app, q.lang);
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
    let here: Vec<&Value> = speech_list.iter().chain(&assistant_list).collect();
    let others = others(&app, lang, speech, &here);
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
        "others": others,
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
    let path = app.models.path(spec);
    // Unloaded first: a file that is in use cannot be deleted everywhere.
    // A worker that fails here is gone, and the model with it.
    if let Err(e) = app.stt.unload(path.clone()).await {
        eprintln!("unloading {id}: {e:#}");
    }
    let helper = app.clone();
    tokio::task::spawn_blocking(move || helper.assistant.unload(&path)).await?;
    app.models.delete(spec)?;
    Ok(Json(json!({})))
}

#[derive(Deserialize)]
struct Language {
    #[serde(default)]
    lang: String,
}

/// The job a measurement is cancelled by.
const MEASURE: &str = "measure";

async fn stop_measuring(State(app): Shared) -> Json<Value> {
    app.assistant.cancel(MEASURE);
    Json(json!({}))
}

/// Asks the assistant how fast it is here, and keeps the answer. Words per
/// second.
async fn measure(
    State(app): Shared,
    Path(id): Path<String>,
    Query(q): Query<Language>,
) -> Reply<Json<Value>> {
    let spec = models::spec(&id)?;
    if spec.purpose != Purpose::Assistant || !app.models.downloaded(spec) {
        return Err(anyhow::anyhow!("Download this command helper first.").into());
    }
    let path = app.models.path(spec);
    let lang = language(&app, q.lang);
    let found = tokio::task::spawn_blocking(move || {
        app.assistant.measure(&path, &app.assistant.job(MEASURE))
    })
    .await??;
    let (read, write) = (found["read"].as_f64(), found["write"].as_f64());
    speeds::note(spec.id, read, write);
    let words = |tokens: Option<f64>| tokens.map(|n| speeds::in_words(n, lang));
    Ok(Json(json!({ "read": words(read), "write": words(write) })))
}
