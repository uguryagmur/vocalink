//! The AI models: what there is for a language and this computer, downloads.

use super::{App, Reply, Shared};
use crate::{
    languages::LANGUAGES,
    models::{self, download::HOST, Progress, Purpose, CATALOG},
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
    Router::new().route("/api/engines", get(engines)).route(
        "/api/models/{id}",
        post(download_model).delete(delete_model),
    )
}

fn model_list(app: &App, purpose: Purpose) -> Vec<Value> {
    CATALOG
        .iter()
        .filter(|m| m.purpose == purpose)
        .map(|m| {
            let (done, error) = match app.models.progress(m) {
                Some(Progress::Running(n)) => (Some(n), None),
                Some(Progress::Failed(e)) => (None, Some(e)),
                None => (None, None),
            };
            json!({
                "id": m.id, "name": m.name, "bytes": m.bytes(), "names": m.names,
                "langs": LANGUAGES.iter().map(|l| l.code).filter(|l| m.knows(l)).collect::<Vec<_>>(),
                "note": m.note, "downloaded": app.models.downloaded(m), "progress": done,
                "error": error,
            })
        })
        .collect()
}

async fn engines(State(app): Shared) -> Json<Value> {
    let apple = stt::apple_status();
    let helper = app.assistant.available();
    Json(json!({
        "models": model_list(&app, Purpose::Speech),
        "command_models": model_list(&app, Purpose::Assistant),
        "apple": { "available": apple.is_ok(), "reason": apple.err() },
        "judge": {
            "available": helper,
            "reason": (!helper).then_some("the command helper was not built; see the README"),
        },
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
