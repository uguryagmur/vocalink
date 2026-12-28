//! Documents in the library: create, save, versions, export.

use super::{App, Reply, Shared};
use crate::{
    doc::{Block, Doc, STYLES},
    formats::docx,
};
use axum::{
    body::Bytes,
    extract::{Path, Query, State},
    routing::{get, post},
    Json, Router,
};
use serde::Deserialize;
use serde_json::{json, Value};
use std::{io::Write as _, sync::Arc};

pub fn routes() -> Router<Arc<App>> {
    Router::new()
        .route("/api/docs", get(list).post(create))
        .route("/api/docs/{id}", get(load).put(save).delete(trash))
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

async fn create(State(app): Shared, Json(doc): Json<Doc>) -> Reply<Json<Doc>> {
    check(&doc)?;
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

/// Writes the Word file to the exports folder; an existing file is never
/// overwritten.
async fn export(State(app): Shared, Path(id): Path<String>) -> Reply<Json<Value>> {
    let doc = app.store.load(&id)?;
    let original = match &doc.original {
        Some(o) => Some(app.store.original(o)?),
        None => None,
    };
    let (bytes, notes) = docx::write(&doc, original.as_deref())?;
    let path = save_new(&app.exports, &doc.title, &bytes)?;
    Ok(Json(json!({ "path": path, "notes": notes })))
}

fn save_new(
    dir: &std::path::Path,
    title: &str,
    bytes: &[u8],
) -> anyhow::Result<std::path::PathBuf> {
    std::fs::create_dir_all(dir)?;
    let name: String = title
        .chars()
        .map(|c| {
            if "/\\:".contains(c) || c.is_control() {
                '-'
            } else {
                c
            }
        })
        .take(100)
        .collect();
    let name = name.trim().trim_start_matches('.');
    let name = if name.is_empty() { "Untitled" } else { name };
    for n in 1.. {
        let suffix = if n == 1 {
            String::new()
        } else {
            format!(" ({n})")
        };
        let path = dir.join(format!("{name}{suffix}.docx"));
        match std::fs::File::create_new(&path) {
            Ok(mut file) => {
                file.write_all(bytes)?;
                return Ok(path);
            }
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {}
            Err(e) => return Err(e.into()),
        }
    }
    unreachable!()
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
    doc.original = Some(app.store.save_original(&body)?);
    let doc = app.store.create(doc)?;
    Ok(Json(json!({ "doc": doc, "kept": kept })))
}
