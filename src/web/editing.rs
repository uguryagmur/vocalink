//! AI Editing: rulesets, and the jobs that go through a document.

use super::{refusal, App, Reply, Shared};
use crate::{
    assistant::Assistant,
    editing::{Decided, Editing, Patch, Strategy, Tools, Wish, OPEN, OTHER},
    fault::Fault,
    models,
};
use anyhow::{Context, Result};
use axum::{
    extract::{Path, Query, Request, State},
    http::{Method, StatusCode},
    middleware::Next,
    response::{IntoResponse, Response},
    routing::{get, post, put},
    Extension, Json, Router,
};
use serde::Deserialize;
use serde_json::{json, Value};
use std::sync::{Arc, Weak};

/// The jobs, and the program they belong to.
#[derive(Clone)]
pub struct Jobs {
    editing: Arc<Editing>,
    app: Weak<App>,
}

type Known = Extension<Jobs>;

pub fn routes(jobs: Jobs) -> Router<Arc<App>> {
    Router::new()
        .route("/api/editing", get(overview))
        .route("/api/rulesets", post(create))
        .route("/api/rulesets/{id}", put(change).delete(delete))
        .route(
            "/api/docs/{id}/editing",
            get(progress).post(begin).delete(stop),
        )
        .route("/api/docs/{id}/editing/notes", get(notes))
        .route("/api/docs/{id}/editing/estimate", post(estimate))
        .route("/api/docs/{id}/editing/decide", post(decide))
        .route("/api/docs/{id}/editing/pause", post(pause))
        .route("/api/docs/{id}/editing/resume", post(resume))
        .layer(Extension(jobs))
}

fn tools(app: &App) -> Tools<'_> {
    Tools {
        store: &app.store,
        models: &app.models,
        assistant: &app.assistant,
    }
}

/// A job that is there already, or not any more, is told with 409.
fn answered(result: Result<Value>) -> Response {
    match result {
        Ok(shown) => Json(shown).into_response(),
        Err(e) => {
            let fault = e.downcast_ref::<Fault>();
            let other = fault.is_some_and(|f| [OPEN, OTHER].contains(&f.code));
            let mut response = refusal(e, false);
            if other {
                *response.status_mut() = StatusCode::CONFLICT;
            }
            response
        }
    }
}

/// Finds the jobs that were not finished, and the thread that goes on with them.
pub fn start(app: &Arc<App>) -> Jobs {
    // Before anything can ask it: `editing/` is in the data folder.
    if let Some(data) = app.store.editing().parent() {
        app.assistant.keep_out_of(data);
    }
    let jobs = Jobs {
        editing: Arc::new(Editing::open(&app.store)),
        app: Arc::downgrade(app),
    };
    let own = jobs.clone();
    std::thread::spawn(move || {
        // Not longer than the program it belongs to.
        while let Some(app) = own.app.upgrade() {
            let worked = own.editing.work(tools(&app));
            drop(app);
            if !worked {
                own.editing.wait();
            }
        }
    });
    jobs
}

/// Whether the user is waiting for the answer: dictation and instructions.
fn is_first(request: &Request) -> bool {
    let path = request.uri().path();
    request.method() == Method::POST
        && (path == "/api/transcribe"
            || path.starts_with("/api/assistant")
            || (path.starts_with("/api/docs/") && path.ends_with("/recordings")))
}

/// Jobs wait while the user dictates or gives an instruction.
pub async fn go_first(State(jobs): State<Jobs>, request: Request, next: Next) -> Response {
    let app = is_first(&request).then(|| jobs.app.upgrade()).flatten();
    let assistant = app.as_ref().map(|app| &app.assistant);
    let _ahead = assistant.map(|a: &Assistant| jobs.editing.go_ahead(a));
    next.run(request).await
}

/// Everything here reads or writes files.
async fn blocking<T: Send + 'static>(
    app: Arc<App>,
    jobs: Jobs,
    work: impl FnOnce(&App, &Editing) -> Result<T> + Send + 'static,
) -> Result<T> {
    let work = move |app: &App| work(app, &jobs.editing);
    super::files::blocking(app, work).await
}

async fn overview(State(app): Shared, Extension(jobs): Known) -> Reply<Json<Value>> {
    let found = blocking(app, jobs, |app, editing| {
        let strategies = Strategy::ALL.map(|s| {
            // The one model it works with, if there is only one.
            let needs = s.needs().and_then(|id| models::spec(id).ok());
            let needs = needs.map(
                |m| json!({ "id": m.id, "name": m.name, "downloaded": app.models.downloaded(m) }),
            );
            json!({ "id": s.id(), "name": s.name(), "about": s.about(), "needs": needs })
        });
        Ok(json!({
            "strategies": strategies,
            "rulesets": editing.rulesets.all(),
            "jobs": editing.jobs_shown(&app.store),
        }))
    });
    Ok(Json(found.await?))
}

async fn create(
    State(app): Shared,
    Extension(jobs): Known,
    Json(patch): Json<Patch>,
) -> Reply<Json<Value>> {
    let work = move |_: &App, editing: &Editing| Ok(json!(editing.rulesets.create(patch)?));
    Ok(Json(blocking(app, jobs, work).await?))
}

async fn change(
    State(app): Shared,
    Extension(jobs): Known,
    Path(id): Path<String>,
    Json(patch): Json<Patch>,
) -> Reply<Json<Value>> {
    let work = move |_: &App, editing: &Editing| Ok(json!(editing.rulesets.change(&id, patch)?));
    Ok(Json(blocking(app, jobs, work).await?))
}

async fn delete(
    State(app): Shared,
    Extension(jobs): Known,
    Path(id): Path<String>,
) -> Reply<Json<Value>> {
    let work = move |_: &App, editing: &Editing| Ok(json!(editing.rulesets.delete(&id)?));
    Ok(Json(blocking(app, jobs, work).await?))
}

async fn notes(
    State(app): Shared,
    Extension(jobs): Known,
    Path(id): Path<String>,
) -> Reply<Json<Value>> {
    let work = move |app: &App, editing: &Editing| editing.notes(&app.store, &id);
    Ok(Json(blocking(app, jobs, work).await?))
}

async fn estimate(
    State(app): Shared,
    Extension(jobs): Known,
    Path(id): Path<String>,
    Json(wish): Json<Wish>,
) -> Reply<Json<Value>> {
    let work = move |app: &App, editing: &Editing| editing.estimate(tools(app), &id, &wish);
    Ok(Json(blocking(app, jobs, work).await?))
}

async fn begin(
    State(app): Shared,
    Extension(jobs): Known,
    Path(id): Path<String>,
    Json(wish): Json<Wish>,
) -> Response {
    let work = move |app: &App, editing: &Editing| editing.start(tools(app), &id, wish);
    answered(blocking(app, jobs, work).await)
}

#[derive(Deserialize)]
struct After {
    #[serde(default)]
    after: usize,
}

async fn progress(
    State(app): Shared,
    Extension(jobs): Known,
    Path(id): Path<String>,
    Query(q): Query<After>,
) -> Reply<Json<Value>> {
    let work = move |app: &App, editing: &Editing| Ok(editing.shown(&app.store, &id, q.after));
    Ok(Json(blocking(app, jobs, work).await?))
}

#[derive(Deserialize)]
struct Decisions {
    /// The job they are about; the present one when it is left out.
    began: Option<u64>,
    changes: Vec<Decided>,
}

async fn decide(
    State(app): Shared,
    Extension(jobs): Known,
    Path(id): Path<String>,
    Json(decided): Json<Decisions>,
) -> Response {
    let work = move |app: &App, editing: &Editing| {
        editing.decide(&app.store, &id, decided.began, &decided.changes)
    };
    answered(blocking(app, jobs, work).await)
}

async fn pause(
    State(app): Shared,
    Extension(jobs): Known,
    Path(id): Path<String>,
) -> Reply<Json<Value>> {
    let work = move |app: &App, editing: &Editing| {
        editing.pause(&app.assistant, &id)?;
        Ok(editing.shown(&app.store, &id, 0))
    };
    Ok(Json(blocking(app, jobs, work).await?))
}

async fn resume(
    State(app): Shared,
    Extension(jobs): Known,
    Path(id): Path<String>,
) -> Reply<Json<Value>> {
    let work = move |app: &App, editing: &Editing| {
        editing.resume(&id)?;
        Ok(editing.shown(&app.store, &id, 0))
    };
    Ok(Json(blocking(app, jobs, work).await?))
}

async fn stop(
    State(app): Shared,
    Extension(jobs): Known,
    Path(id): Path<String>,
) -> Reply<Json<Value>> {
    let work = move |app: &App, editing: &Editing| {
        let stopped = editing.stop(&app.assistant, &id);
        stopped.context("the job could not be ended")?;
        Ok(json!({}))
    };
    Ok(Json(blocking(app, jobs, work).await?))
}
