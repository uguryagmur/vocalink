//! Diagrams: the assistant fills a form from the text, piece by piece, and
//! `crate::diagram` writes the picture's text from it. Also saves a finished
//! picture to Downloads.

use super::{speech::ask_service, App, Reply, Shared};
use crate::{
    assistant::CANCELLED,
    diagram::{self, Form, Kind},
    fault::Fault,
    languages, models, store,
};
use anyhow::{anyhow, ensure, Context, Result};
use axum::{
    body::Bytes,
    extract::{Query, State},
    routing::post,
    Json, Router,
};
use serde::Deserialize;
use serde_json::{json, Value};
use std::{
    io::{ErrorKind, Write as _},
    path::{Path, PathBuf},
    sync::Arc,
    time::{Duration, Instant},
};

/// Characters read at once: what fits the small model's memory with the answer,
/// and more for a service.
const PIECE: usize = 4500;
const CLOUD_PIECE: usize = 24_000;
/// Longer than any book.
const TEXT: usize = 2_000_000;
/// After this long no further piece is started.
const TIME: Duration = Duration::from_secs(120);

/// The job of a drawing that was given no name; the old Cancel ends it.
const UNNAMED: &str = "diagram";

pub fn routes() -> Router<Arc<App>> {
    Router::new()
        .route("/api/assistant/diagram", post(draw).delete(cancel))
        .route("/api/diagram/save", post(save))
}

#[derive(Deserialize)]
struct Wish {
    kind: String,
    #[serde(default)]
    about: String,
    text: String,
    #[serde(default)]
    title: String,
    lang: String,
    model: String,
    /// The user was asked about this one use of the network and said yes.
    #[serde(default)]
    once: bool,
    /// The name to cancel it by.
    #[serde(default)]
    job: String,
}

fn make(app: &App, wish: &Wish) -> Result<Value> {
    let started = Instant::now();
    let name = match wish.job.as_str() {
        "" => UNNAMED,
        name => name,
    };
    let job = app.assistant.job(name);
    let cancelled = || Fault::new(CANCELLED, "cancelled");
    let kind = Kind::parse(&wish.kind).context("this kind of diagram is not known")?;
    let language = languages::get(&wish.lang);
    ensure!(language.code == wish.lang, "this language is not known");
    ensure!(
        wish.text.len() <= TEXT,
        "this text is too long; choose a part of it"
    );
    let local = match wish.model.as_str() {
        "cloud" => None,
        id => {
            let spec = models::spec(id)?;
            ensure!(
                spec.purpose == models::Purpose::Assistant,
                "{} is not an assistant",
                spec.name
            );
            ensure!(app.models.downloaded(spec), "download this model first");
            ensure!(app.assistant.available(), "the assistant is missing");
            Some(app.models.path(spec))
        }
    };
    let instruction = kind.instruction(&wish.about, language.name);
    let schema = kind.schema();
    let size = if local.is_some() { PIECE } else { CLOUD_PIECE };
    let pieces = diagram::pieces(&wish.text, size);
    let mut form = Form::new(kind);
    let mut note = None;
    for (read, piece) in pieces.iter().enumerate() {
        ensure!(!job.cancelled(), cancelled());
        let part = |why: &str| {
            Some(format!(
                "Only the first {read} of {} parts of the text are in the diagram: {why}.",
                pieces.len()
            ))
        };
        if read > 0 && started.elapsed() > TIME {
            note = part("reading all of it takes too long");
            break;
        }
        let answer = match &local {
            Some(model) => app
                .assistant
                .fill(model, &instruction, piece, &schema, &job),
            None => ask_service(app, wish.once, &instruction, piece, &schema),
        };
        // Cancelled while it was read: not a part of a picture.
        ensure!(!job.cancelled(), cancelled());
        match answer {
            Ok(value) => form.add(&value, piece),
            Err(e) if read > 0 => {
                eprintln!("diagram: {e:#}");
                note = part("the assistant stopped there");
                break;
            }
            Err(e) => return Err(e),
        }
    }
    let mermaid = form
        .mermaid(&wish.title)
        .ok_or_else(|| anyhow!(kind.nothing()))?;
    Ok(json!({ "title": kind.title(&wish.title), "mermaid": mermaid, "note": note }))
}

async fn draw(State(app): Shared, Json(wish): Json<Wish>) -> Reply<Json<Value>> {
    let made = tokio::task::spawn_blocking(move || make(&app, &wish)).await??;
    Ok(Json(made))
}

async fn cancel(State(app): Shared) -> Json<Value> {
    app.assistant.cancel(UNNAMED);
    Json(json!({}))
}

#[derive(Deserialize)]
struct Picture {
    name: String,
    kind: String,
}

/// A new file in `dir`; nothing there is ever overwritten.
fn new_file(dir: &Path, name: &str, extension: &str, data: &[u8]) -> Result<PathBuf> {
    std::fs::create_dir_all(dir)?;
    let name = store::file_name(name);
    for n in 1.. {
        let suffix = if n == 1 {
            String::new()
        } else {
            format!(" ({n})")
        };
        let path = dir.join(format!("{name}{suffix}.{extension}"));
        match std::fs::File::create_new(&path) {
            Ok(mut file) => {
                file.write_all(data)?;
                return Ok(path);
            }
            Err(e) if e.kind() == ErrorKind::AlreadyExists => {}
            Err(e) => return Err(e.into()),
        }
    }
    unreachable!()
}

async fn save(State(app): Shared, Query(q): Query<Picture>, body: Bytes) -> Reply<Json<Value>> {
    let path = tokio::task::spawn_blocking(move || {
        let is_picture = match q.kind.as_str() {
            "svg" => body.starts_with(b"<svg"),
            "png" => body.starts_with(b"\x89PNG"),
            _ => false,
        };
        ensure!(is_picture, "this is not a picture");
        new_file(&app.exports, &q.name, &q.kind, &body)
    })
    .await??;
    Ok(Json(json!({ "path": path })))
}
