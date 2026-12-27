//! The local server behind the page. It listens on this computer only.

use crate::{
    doc::{Block, Doc, STYLES},
    docx,
    models::{Models, Progress, CATALOG},
    store::{Conflict, Store},
    stt, tts,
};
use axum::{
    body::Bytes,
    extract::{DefaultBodyLimit, Path, Query, Request, State},
    http::{header, HeaderValue, Method, StatusCode},
    middleware::{self, Next},
    response::{IntoResponse, Response},
    routing::{get, post},
    Json, Router,
};
use serde::Deserialize;
use serde_json::{json, Value};
use std::{io::Write as _, sync::Arc};

pub struct App {
    pub store: Store,
    pub models: Models,
    pub stt: stt::LocalStt,
    pub detector: stt::Detector,
    pub port: u16,
    /// Where "Save as Word" puts files.
    pub exports: std::path::PathBuf,
    /// When set (the app's own window), only that window may use the API.
    pub token: Option<String>,
    pub quit: tokio::sync::Notify,
}

type Shared = State<Arc<App>>;

struct Error(anyhow::Error);
impl<E: Into<anyhow::Error>> From<E> for Error {
    fn from(e: E) -> Self {
        Error(e.into())
    }
}
impl IntoResponse for Error {
    fn into_response(self) -> Response {
        let status = if self.0.is::<Conflict>() {
            StatusCode::CONFLICT
        } else {
            StatusCode::BAD_REQUEST
        };
        (status, Json(json!({ "error": format!("{:#}", self.0) }))).into_response()
    }
}
type Reply<T> = Result<T, Error>;

/// The page may only talk to this program: nothing it holds can leave.
const CSP: &str = "default-src 'self'; style-src 'self' 'unsafe-inline'; media-src 'self' blob:; \
    img-src 'self' data: blob:; object-src 'none'; base-uri 'none'; form-action 'self'; \
    frame-ancestors 'none'";

/// Other web pages must not reach the manuscript: the Host check stops DNS
/// rebinding, and the custom header forces a preflight that we never allow.
async fn guard(State(app): Shared, request: Request, next: Next) -> Response {
    let headers = request.headers();
    let host = headers.get(header::HOST).and_then(|h| h.to_str().ok());
    let local = host.is_some_and(|h| {
        h == format!("127.0.0.1:{}", app.port) || h == format!("localhost:{}", app.port)
    });
    let writes = request.method() != Method::GET;
    if !local || (writes && !headers.contains_key("x-vocalink")) {
        return StatusCode::FORBIDDEN.into_response();
    }
    // Other accounts on the same computer can reach the port, so the app's
    // window also has to show the secret it was opened with.
    let mut grant = None;
    if let Some(token) = &app.token {
        let cookie = format!("vocalink={token}");
        let uri = request.uri();
        let path = uri.path();
        if uri.query() == Some(format!("k={token}").as_str()) {
            grant = Some(format!("{cookie}; HttpOnly; SameSite=Strict; Path=/"));
        } else if path.starts_with("/api/")
            && path != "/api/ping"
            && !headers
                .get_all(header::COOKIE)
                .iter()
                .filter_map(|c| c.to_str().ok())
                .any(|c| c.split(';').any(|p| p.trim() == cookie))
        {
            return StatusCode::FORBIDDEN.into_response();
        }
    }
    let mut response = next.run(request).await;
    let headers = response.headers_mut();
    headers.insert(
        header::CONTENT_SECURITY_POLICY,
        HeaderValue::from_static(CSP),
    );
    if let Some(Ok(grant)) = grant.map(|g| HeaderValue::from_str(&g)) {
        headers.insert(header::SET_COOKIE, grant);
    }
    response
}

macro_rules! asset {
    ($file:literal, $type:literal) => {
        get(|| async {
            (
                [
                    (header::CONTENT_TYPE, $type),
                    (header::CACHE_CONTROL, "no-cache"),
                ],
                include_str!(concat!("../ui/", $file)),
            )
        })
    };
}

pub fn router(app: Arc<App>) -> Router {
    Router::new()
        .route("/", asset!("index.html", "text/html; charset=utf-8"))
        .route(
            "/app.js",
            asset!("app.js", "text/javascript; charset=utf-8"),
        )
        .route("/style.css", asset!("style.css", "text/css; charset=utf-8"))
        .route(
            "/recorder.js",
            asset!("recorder.js", "text/javascript; charset=utf-8"),
        )
        .route(
            "/icon.png",
            get(|| async {
                (
                    [(header::CONTENT_TYPE, "image/png")],
                    include_bytes!("../ui/icon.png").as_slice(),
                )
            }),
        )
        .route("/api/ping", get(|| async { "vocalink" }))
        .route("/api/engines", get(engines))
        .route("/api/models/{id}", post(download_model))
        .route("/api/docs", get(list).post(create))
        .route("/api/docs/{id}", get(load).put(save).delete(trash))
        .route("/api/docs/{id}/versions", get(versions))
        .route("/api/docs/{id}/versions/{v}", post(restore))
        .route("/api/docs/{id}/export", post(export))
        .route("/api/import", post(import))
        .route("/api/transcribe", post(transcribe))
        .route("/api/voices", get(voices))
        .route("/api/speak", post(speak))
        .route("/api/quit", post(quit))
        .layer(DefaultBodyLimit::max(100 << 20))
        .layer(middleware::from_fn_with_state(app.clone(), guard))
        .with_state(app)
}

async fn engines(State(app): Shared) -> Json<Value> {
    let models: Vec<Value> = CATALOG
        .iter()
        .map(|m| {
            let (done, error) = match app.models.progress(m) {
                Some(Progress::Running(n)) => (Some(n), None),
                Some(Progress::Failed(e)) => (None, Some(e)),
                None => (None, None),
            };
            json!({
                "id": m.id, "name": m.name, "bytes": m.bytes, "langs": m.langs, "names": m.names,
                "downloaded": app.models.downloaded(m), "progress": done, "error": error,
            })
        })
        .collect();
    let apple = stt::apple_status();
    Json(json!({
        "models": models,
        "apple": { "available": apple.is_ok(), "reason": apple.err() },
    }))
}

async fn download_model(State(app): Shared, Path(id): Path<String>) -> Reply<Json<Value>> {
    app.models.download(&id)?;
    Ok(Json(json!({})))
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

#[derive(Deserialize)]
struct TranscribeQuery {
    doc: String,
    engine: String,
    #[serde(default)]
    model: String,
    lang: String,
    #[serde(default)]
    names: String,
}

async fn transcribe(
    State(app): Shared,
    Query(q): Query<TranscribeQuery>,
    body: Bytes,
) -> Reply<Json<Value>> {
    // Stored before anything else can fail, so the words are never lost.
    let wav = app.store.save_audio(&q.doc, &body)?;
    let pcm = stt::decode_wav(&body)?;
    let lang = if q.lang == "tr" { "tr" } else { "en" }.to_string();
    let names: Vec<String> = q
        .names
        .split(',')
        .map(|n| n.trim().to_string())
        .filter(|n| !n.is_empty())
        .collect();
    if !app.detector.has_speech(&pcm)? {
        return Ok(Json(json!({ "text": "" })));
    }
    let text = match q.engine.as_str() {
        "apple" => {
            tokio::task::spawn_blocking(move || stt::apple_transcribe(&wav, &lang, &names))
                .await??
        }
        _ => {
            let model = local_model(&app, &q.model, &lang)?;
            app.stt.transcribe(model, pcm, lang, names).await?
        }
    };
    Ok(Json(json!({ "text": text })))
}

fn local_model(app: &App, id: &str, lang: &str) -> anyhow::Result<std::path::PathBuf> {
    let spec = crate::models::spec(id)?;
    anyhow::ensure!(
        spec.langs.contains(&lang),
        "{} does not support this language",
        spec.name
    );
    anyhow::ensure!(app.models.downloaded(spec), "download this model first");
    Ok(app.models.path(spec))
}

#[derive(Deserialize)]
struct LangQuery {
    lang: String,
}

async fn voices(Query(q): Query<LangQuery>) -> Reply<Json<Value>> {
    let v = tokio::task::spawn_blocking(move || tts::voices(&q.lang)).await??;
    Ok(Json(json!(v)))
}

#[derive(Deserialize)]
struct Speak {
    text: String,
    lang: String,
    voice: Option<String>,
    rate: f32,
}

async fn speak(Json(s): Json<Speak>) -> Reply<Response> {
    let wav = tokio::task::spawn_blocking(move || {
        tts::speak(&s.text, &s.lang, s.voice.as_deref(), s.rate)
    })
    .await??;
    Ok(([(header::CONTENT_TYPE, "audio/wav")], wav).into_response())
}

async fn quit(State(app): Shared) -> Json<Value> {
    app.quit.notify_one();
    Json(json!({}))
}
