//! The trash: what is in it, and deleting for good.

use super::super::{files::blocking, App, Reply, Shared};
use axum::{
    extract::{Path, State},
    routing::{delete, get},
    Json, Router,
};
use serde_json::{json, Value};
use std::sync::Arc;

pub fn routes() -> Router<Arc<App>> {
    Router::new()
        .route("/api/trash", get(list).delete(empty))
        .route("/api/trash/{id}", delete(forget))
}

async fn list(State(app): Shared) -> Reply<Json<Value>> {
    let list = blocking(app, |app| Ok(json!(app.store.trashed()?))).await?;
    Ok(Json(list))
}

async fn empty(State(app): Shared) -> Reply<Json<Value>> {
    blocking(app, |app| app.store.empty_trash()).await?;
    Ok(Json(json!({})))
}

async fn forget(State(app): Shared, Path(id): Path<String>) -> Reply<Json<Value>> {
    blocking(app, move |app| app.store.forget(&id)).await?;
    Ok(Json(json!({})))
}
