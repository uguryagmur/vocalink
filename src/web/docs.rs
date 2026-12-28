//! Documents in the library: create, save, versions, export.

use super::{files::blocking, App, Reply, Shared};
use crate::{
    doc::{Block, Doc, Home, STYLES},
    formats::{self, docx},
};
use axum::{
    body::Bytes,
    extract::{Path, Query, State},
    routing::{get, post},
    Json, Router,
};
use serde::Deserialize;
use serde_json::{json, Value};
use std::sync::Arc;

pub fn routes() -> Router<Arc<App>> {
    Router::new()
        .route("/api/docs", get(list).post(create))
        .route("/api/docs/{id}", get(load).put(save).delete(trash))
        .route("/api/docs/{id}/untrash", post(untrash))
        .route("/api/docs/{id}/keep", post(keep))
        .route("/api/docs/{id}/versions", get(versions))
        .route("/api/docs/{id}/versions/{v}", post(restore))
        .route("/api/docs/{id}/export", post(export))
        .route("/api/import", post(import))
}

async fn list(State(app): Shared) -> Reply<Json<Value>> {
    Ok(Json(json!(app.store.list()?)))
}

fn check(doc: &Doc) -> anyhow::Result<()> {
    let known = |b: &Block| STYLES.contains(&b.style.as_str());
    anyhow::ensure!(doc.blocks.iter().all(known), "unknown paragraph style");
    Ok(())
}

async fn create(State(app): Shared, Json(mut doc): Json<Doc>) -> Reply<Json<Doc>> {
    check(&doc)?;
    doc.home = Home::Draft;
    Ok(Json(app.store.create(doc)?))
}

async fn load(State(app): Shared, Path(id): Path<String>) -> Reply<Json<Doc>> {
    Ok(Json(app.store.load(&id)?))
}

async fn save(
    State(app): Shared,
    Path(id): Path<String>,
    Json(mut doc): Json<Doc>,
) -> Reply<Json<Value>> {
    check(&doc)?;
    doc.id = id;
    Ok(Json(json!({ "rev": app.store.save(doc)? })))
}

async fn trash(State(app): Shared, Path(id): Path<String>) -> Reply<Json<Value>> {
    app.store.trash(&id)?;
    Ok(Json(json!({})))
}

async fn untrash(State(app): Shared, Path(id): Path<String>) -> Reply<Json<Doc>> {
    app.store.untrash(&id)?;
    Ok(Json(app.store.load(&id)?))
}

async fn versions(State(app): Shared, Path(id): Path<String>) -> Reply<Json<Value>> {
    let v: Vec<String> = app
        .store
        .versions(&id)?
        .iter()
        .map(u128::to_string)
        .collect();
    Ok(Json(json!(v)))
}

async fn restore(State(app): Shared, Path((id, v)): Path<(String, u128)>) -> Reply<Json<Doc>> {
    Ok(Json(app.store.restore(&id, v)?))
}

async fn keep(State(app): Shared, Path(id): Path<String>) -> Reply<Json<Value>> {
    Ok(Json(json!({ "home": app.store.keep(&id)? })))
}

#[derive(Deserialize)]
struct ExportQuery {
    format: Option<String>,
}

/// Writes a new file to the exports folder; the document keeps its home.
async fn export(
    State(app): Shared,
    Path(id): Path<String>,
    Query(q): Query<ExportQuery>,
) -> Reply<Json<Value>> {
    // The old page asks without a format and means Word.
    let format = q.format.unwrap_or_else(|| "docx".into());
    let (path, notes) = blocking(app, move |app| {
        // The contract names formats by their ending.
        let format = formats::by_id(&format)
            .or_else(|| formats::by_name(&format!(".{format}")))
            .map_or(format.as_str(), |f| f.id);
        app.store.export(&id, format, &app.exports)
    })
    .await?;
    Ok(Json(json!({ "path": path, "notes": notes })))
}

#[derive(Deserialize)]
struct ImportQuery {
    title: String,
}

async fn import(
    State(app): Shared,
    Query(q): Query<ImportQuery>,
    body: Bytes,
) -> Reply<Json<Value>> {
    let (mut doc, kept) = docx::read(&body, &q.title)?;
    doc.original = Some(app.store.save_original(&body, "docx")?);
    let doc = app.store.create(doc)?;
    Ok(Json(json!({ "doc": doc, "kept": kept })))
}
