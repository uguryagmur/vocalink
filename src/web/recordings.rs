//! Storing recordings, and looking after those whose words are not delivered.
//! Writing one down is in `speech.rs`.

use super::{files::blocking, App, Reply, Shared};
use axum::{
    body::Bytes,
    extract::{Path, State},
    http::header,
    response::{IntoResponse, Response},
    routing::{get, post},
    Json, Router,
};
use serde::Deserialize;
use serde_json::{json, Value};
use std::{
    collections::HashMap,
    sync::Arc,
    time::{Duration, SystemTime},
};

pub fn routes() -> Router<Arc<App>> {
    Router::new()
        .route("/api/docs/{id}/recordings", post(store))
        .route("/api/docs/{id}/recordings/done", post(done))
        .route("/api/recordings", get(list))
        .route("/api/recordings/{doc}/{n}", get(sound).delete(delete))
}

async fn store(State(app): Shared, Path(id): Path<String>, body: Bytes) -> Reply<Json<Value>> {
    let n = blocking(app, move |app| app.recordings.store(&id, &body)).await?;
    Ok(Json(json!({ "n": n, "stored": true })))
}

#[derive(Deserialize)]
struct Done {
    done: Vec<u64>,
}

/// The page has written these recordings down, or done what they said, and the
/// document is stored.
async fn done(
    State(app): Shared,
    Path(id): Path<String>,
    Json(body): Json<Done>,
) -> Reply<Json<Value>> {
    blocking(app, move |app| {
        crate::store::check_id(&id)?;
        for n in body.done {
            app.recordings.mark(&id, n, crate::recordings::State::Done);
        }
        Ok(())
    })
    .await?;
    Ok(Json(json!({})))
}

async fn list(State(app): Shared) -> Reply<Json<Value>> {
    let list = blocking(app, move |app| {
        let docs = app.store.list()?;
        let titles: HashMap<_, _> = docs.into_iter().map(|d| (d.id, d.title)).collect();
        let list = app.recordings.undelivered()?;
        Ok(list
            .into_iter()
            .map(|r| {
                let title = titles.get(&r.doc).cloned().unwrap_or_default();
                json!({
                    "doc": r.doc, "n": r.n, "title": title, "at": r.n,
                    "seconds": r.seconds, "state": r.state,
                })
            })
            .collect::<Vec<_>>())
    })
    .await?;
    Ok(Json(json!(list)))
}

async fn sound(State(app): Shared, Path((doc, n)): Path<(String, u64)>) -> Reply<Response> {
    let wav = blocking(app, move |app| {
        Ok(std::fs::read(app.recordings.file(&doc, n)?)?)
    })
    .await?;
    Ok(([(header::CONTENT_TYPE, "audio/wav")], wav).into_response())
}

async fn delete(State(app): Shared, Path((doc, n)): Path<(String, u64)>) -> Reply<Json<Value>> {
    blocking(app, move |app| app.recordings.delete(&doc, n)).await?;
    Ok(Json(json!({})))
}

/// Clears away old recordings, now and every hour.
pub fn clean(app: Arc<App>) {
    std::thread::spawn(move || loop {
        let days = app.settings.get().recordings;
        if let Err(e) = app.recordings.clean(days, SystemTime::now()) {
            eprintln!("old recordings: {e:#}");
        }
        std::thread::sleep(Duration::from_secs(60 * 60));
    });
}
