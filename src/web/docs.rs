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
        .merge(trash::routes())
}

#[path = "trash.rs"]
mod trash;

async fn list(State(app): Shared) -> Reply<Json<Value>> {
    let list = blocking(app, |app| Ok(json!(app.store.list()?))).await?;
    Ok(Json(list))
}

fn check(doc: &Doc) -> anyhow::Result<()> {
    let known = |b: &Block| STYLES.contains(&b.style.as_str());
    anyhow::ensure!(doc.blocks.iter().all(known), "unknown paragraph style");
    Ok(())
}

async fn create(State(app): Shared, Json(mut doc): Json<Doc>) -> Reply<Json<Doc>> {
    check(&doc)?;
    doc.home = Home::Draft;
    let doc = blocking(app, move |app| app.store.create(doc)).await?;
    Ok(Json(doc))
}

async fn load(State(app): Shared, Path(id): Path<String>) -> Reply<Json<Doc>> {
    Ok(Json(blocking(app, move |app| app.store.load(&id)).await?))
}

async fn save(
    State(app): Shared,
    Path(id): Path<String>,
    Json(mut doc): Json<Doc>,
) -> Reply<Json<Value>> {
    check(&doc)?;
    doc.id = id;
    let rev = blocking(app, move |app| app.store.save(doc)).await?;
    Ok(Json(json!({ "rev": rev })))
}

async fn trash(State(app): Shared, Path(id): Path<String>) -> Reply<Json<Value>> {
    blocking(app, move |app| app.store.trash(&id)).await?;
    Ok(Json(json!({})))
}

async fn untrash(State(app): Shared, Path(id): Path<String>) -> Reply<Json<Doc>> {
    let doc = blocking(app, move |app| {
        app.store.untrash(&id)?;
        app.store.load(&id)
    })
    .await?;
    Ok(Json(doc))
}

async fn versions(State(app): Shared, Path(id): Path<String>) -> Reply<Json<Value>> {
    let found = blocking(app, move |app| app.store.offered_versions(&id)).await?;
    let found: Vec<String> = found.iter().map(u128::to_string).collect();
    Ok(Json(json!(found)))
}

async fn restore(State(app): Shared, Path((id, v)): Path<(String, u128)>) -> Reply<Json<Doc>> {
    let doc = blocking(app, move |app| app.store.restore(&id, v)).await?;
    Ok(Json(doc))
}

async fn keep(State(app): Shared, Path(id): Path<String>) -> Reply<Json<Value>> {
    let home = blocking(app, move |app| app.store.keep(&id)).await?;
    Ok(Json(json!({ "home": home })))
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
    let (doc, kept) = blocking(app, move |app| {
        let (mut doc, kept) = docx::read(&body, &q.title)?;
        doc.original = Some(app.store.save_original(&body, "docx")?);
        Ok((app.store.create(doc)?, kept))
    })
    .await?;
    Ok(Json(json!({ "doc": doc, "kept": kept })))
}
