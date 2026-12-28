//! The local server behind the page. It listens on this computer only.

use crate::{
    command_models::COMMAND_MODELS,
    commands::{self, Outcome},
    doc::{Block, Doc, STYLES},
    docx,
    judge::Judge,
    models::{self, ModelSpec, Models, Progress, CATALOG},
    store::{Conflict, Store},
    stt, tts, worker,
};
use anyhow::Context as _;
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
    pub stt: worker::Stt,
    pub judge: Judge,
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
        .route(
            "/api/models/{id}",
            post(download_model).delete(delete_model),
        )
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

fn model_list(app: &App, specs: &[ModelSpec]) -> Vec<Value> {
    specs
        .iter()
        .map(|m| {
            let (done, error) = match app.models.progress(m) {
                Some(Progress::Running(n)) => (Some(n), None),
                Some(Progress::Failed(e)) => (None, Some(e)),
                None => (None, None),
            };
            json!({
                "id": m.id, "name": m.name, "bytes": m.bytes, "langs": m.langs, "names": m.names,
                "note": m.note, "downloaded": app.models.downloaded(m), "progress": done,
                "error": error,
            })
        })
        .collect()
}

async fn engines(State(app): Shared) -> Json<Value> {
    let apple = stt::apple_status();
    let judge = app.judge.available();
    Json(json!({
        "models": model_list(&app, &CATALOG),
        "command_models": model_list(&app, &COMMAND_MODELS),
        "apple": { "available": apple.is_ok(), "reason": apple.err() },
        "judge": {
            "available": judge,
            "reason": (!judge).then_some("the command helper was not built; see the README"),
        },
    }))
}

async fn download_model(State(app): Shared, Path(id): Path<String>) -> Reply<Json<Value>> {
    app.models.download(&id)?;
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
    tokio::task::spawn_blocking(move || app.judge.unload(&path)).await?;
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
    /// "0" leaves spoken commands as words.
    #[serde(default)]
    commands: String,
    /// The command model to ask about doubtful phrases; empty for rules only.
    #[serde(default)]
    smart: String,
    /// "1" when a quotation is still open before the cursor.
    #[serde(default)]
    quote: String,
}

async fn transcribe(
    State(app): Shared,
    Query(q): Query<TranscribeQuery>,
    body: Bytes,
) -> Reply<Json<Value>> {
    // Stored before anything else can fail, so the words are never lost.
    let wav = app.store.save_audio(&q.doc, &body)?;
    let lang = if q.lang == "tr" { "tr" } else { "en" }.to_string();
    let names: Vec<String> = q
        .names
        .split(',')
        .map(|n| n.trim().to_string())
        .filter(|n| !n.is_empty())
        .collect();
    let commands = q.commands != "0";
    let mut judge = None;
    let mut warning = None;
    if commands && !q.smart.is_empty() {
        match command_model(&app, &q.smart) {
            Ok(model) => judge = Some(model),
            Err(why) => warning = Some(format!("{why}; only the simple rules were used")),
        }
    }
    let text = match q.engine.as_str() {
        "apple" => {
            if app.stt.has_speech(wav.clone()).await? {
                let lang = lang.clone();
                tokio::task::spawn_blocking(move || stt::apple_transcribe(&wav, &lang, &names))
                    .await??
            } else {
                String::new()
            }
        }
        _ => {
            let model = local_model(&app, &q.model, &lang)?;
            app.stt.transcribe(model, wav, lang.clone(), names).await?
        }
    };
    // Before the commands, so that dictated brackets are never taken for noise.
    let text = without_noise(&text);
    if !commands || text.is_empty() {
        return Ok(Json(
            json!({ "text": text, "action": null, "warning": warning }),
        ));
    }
    let quote_open = q.quote == "1";
    let reply = tokio::task::spawn_blocking(move || {
        let outcome = commands::apply(&text, &lang, quote_open, &mut |doubt| {
            let model = judge.as_ref()?;
            match app.judge.ask(model, doubt) {
                Ok(command) => Some(command),
                Err(e) => {
                    eprintln!("command helper: {e:#}");
                    // Not tried again for this passage: each try can take long.
                    judge = None;
                    warning = Some(
                        "the command helper did not work; only the simple rules were used"
                            .to_string(),
                    );
                    None
                }
            }
        });
        let (text, action) = match outcome {
            Outcome::Text(text) => (text, None),
            Outcome::Undo => (String::new(), Some("undo")),
        };
        json!({ "text": text, "action": action, "warning": warning })
    })
    .await?;
    Ok(Json(reply))
}

/// Words speech models put in brackets for sounds that are not speech.
const NOISES: &[&str] = &[
    "applause",
    "audio",
    "blank",
    "breathing",
    "click",
    "clicking",
    "clicks",
    "cough",
    "coughing",
    "coughs",
    "inaudible",
    "laughing",
    "laughs",
    "laughter",
    "music",
    "noise",
    "sighs",
    "silence",
    "static",
    "typing",
    "wind",
    "alkış",
    "gülme",
    "gülüşmeler",
    "müzik",
    "sessizlik",
];

/// What the speech model wrote, without its tags for noise such as
/// "[BLANK_AUDIO]" or "(music)". Only a passage made of nothing but such tags is
/// dropped: brackets among words, or around other words, may be hers.
fn without_noise(text: &str) -> String {
    let text = text.replace("[BLANK_AUDIO]", "");
    let text = text.trim_matches([' ', '\t']);
    let mut rest = text;
    loop {
        rest = rest.trim_start_matches(|c: char| c.is_whitespace() || ".♪".contains(c));
        if rest.is_empty() {
            return String::new();
        }
        let close = match rest.chars().next() {
            Some('[') => ']',
            Some('(') => ')',
            _ => break,
        };
        let Some((tag, after)) = rest[1..].split_once(close) else {
            break;
        };
        let tag = tag.replace('İ', "i").to_lowercase();
        let noise = tag
            .split(|c: char| !c.is_alphabetic())
            .any(|word| NOISES.contains(&word));
        if !noise {
            break;
        }
        rest = after;
    }
    text.to_string()
}

/// The file of the command model `id`, or why it cannot be used.
fn command_model(app: &App, id: &str) -> Result<std::path::PathBuf, &'static str> {
    let spec = COMMAND_MODELS
        .iter()
        .find(|m| m.id == id)
        .ok_or("this command helper is not known")?;
    if !app.models.downloaded(spec) {
        return Err("the command helper is not downloaded");
    }
    if !app.judge.available() {
        return Err("the command helper is missing");
    }
    Ok(app.models.path(spec))
}

fn local_model(app: &App, id: &str, lang: &str) -> anyhow::Result<std::path::PathBuf> {
    let spec = CATALOG
        .iter()
        .find(|m| m.id == id)
        .with_context(|| format!("unknown model {id}"))?;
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

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Read as _;

    fn status(port: u16, line: &str, headers: &str) -> String {
        let mut s = std::net::TcpStream::connect(("127.0.0.1", port)).unwrap();
        write!(
            s,
            "{line} HTTP/1.1\r\n{headers}Content-Length: 0\r\nConnection: close\r\n\r\n"
        )
        .unwrap();
        let mut out = String::new();
        s.read_to_string(&mut out).unwrap();
        out.split(' ').nth(1).unwrap_or_default().to_string()
    }

    #[test]
    fn noise_tags_go_and_her_brackets_stay() {
        for noise in [
            "[BLANK_AUDIO]",
            " [BLANK_AUDIO] [BLANK_AUDIO] ",
            "(music)",
            "[Music].",
            "(wind blowing) (coughs)",
            "♪ (upbeat music) ♪",
            "[MÜZİK]",
        ] {
            assert_eq!(without_noise(noise), "", "{noise}");
        }
        for hers in [
            "(she was lying)",
            "[sic]",
            "(1984)",
            "The music (loud) stopped.",
            "(music) filled the room.",
            "open parenthesis she was lying close parenthesis",
            "(window seat)",
        ] {
            assert_eq!(without_noise(hers), hers);
        }
        assert_eq!(without_noise("Home. [BLANK_AUDIO]"), "Home.");
    }

    /// The app's window only exists on a Mac, so its secret is tested here.
    #[test]
    fn with_a_token_only_the_window_gets_in() {
        let dir = std::env::temp_dir().join(format!("vocalink-web-{}", std::process::id()));
        let runtime = tokio::runtime::Runtime::new().unwrap();
        let listener = runtime
            .block_on(tokio::net::TcpListener::bind("127.0.0.1:0"))
            .unwrap();
        let port = listener.local_addr().unwrap().port();
        let app = Arc::new(App {
            store: Store::open(&dir).unwrap(),
            models: Models::new(dir.join("models")),
            stt: worker::Stt::start(dir.join("models")),
            judge: Judge::new(None),
            port,
            exports: dir.clone(),
            token: Some("secret".into()),
            quit: Default::default(),
        });
        runtime.spawn(async move { axum::serve(listener, router(app)).await });
        let host = format!("Host: localhost:{port}\r\nx-vocalink: 1\r\n");
        let cookie = format!("{host}Cookie: vocalink=secret\r\n");
        for line in [
            "GET /api/engines",
            "DELETE /api/models/whisper-small",
            "POST /api/transcribe?doc=1&engine=local&lang=en",
        ] {
            assert_eq!(status(port, line, &host), "403", "{line}");
        }
        assert_eq!(status(port, "GET /api/engines", &cookie), "200");
        assert_eq!(
            status(port, "DELETE /api/models/whisper-small", &cookie),
            "200"
        );
        std::fs::remove_dir_all(dir).unwrap();
    }
}
