//! The local server behind the page. It listens on this computer only.

mod assistant;
mod docs;
mod files;
mod models;
mod settings;
mod speech;

use crate::{
    assistant::Assistant, dialogs::Dialogs, fault::Fault, models::Models, net::Net,
    settings::Settings, store::Store, worker,
};
use axum::{
    extract::{DefaultBodyLimit, Request, State},
    http::{header, HeaderValue, Method, StatusCode, Uri},
    middleware::{self, Next},
    response::{IntoResponse, Response},
    routing::{get, post},
    Json, Router,
};
use serde_json::{json, Value};
use std::sync::Arc;

include!(concat!(env!("OUT_DIR"), "/assets.rs"));

pub struct App {
    pub store: Store,
    pub models: Models,
    pub stt: worker::Stt,
    pub assistant: Assistant,
    pub settings: Settings,
    pub net: Net,
    pub dialogs: Box<dyn Dialogs>,
    pub port: u16,
    /// Where exported files go when there is no "save as" dialog.
    pub exports: std::path::PathBuf,
    /// Only a page that was opened with this secret may use the API.
    pub token: String,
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
        let fault = self.0.downcast_ref::<Fault>();
        let status = fault
            .and_then(|f| StatusCode::from_u16(f.status()).ok())
            .unwrap_or(StatusCode::BAD_REQUEST);
        let code = fault.map(|f| f.code);
        let body = json!({ "error": format!("{:#}", self.0), "code": code });
        (status, Json(body)).into_response()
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
    // Other accounts on the same computer can reach the port, so the page also
    // has to show the secret it was opened with. Cookies are shared between
    // ports, hence the port in the name.
    let mut grant = None;
    let cookie = format!("vocalink-{}={}", app.port, app.token);
    let uri = request.uri();
    let path = uri.path();
    if uri.query() == Some(format!("k={}", app.token).as_str()) {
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

/// The page's own files, built into the program.
async fn asset(uri: Uri) -> Response {
    let path = match uri.path() {
        "/" => "/index.html",
        path => path,
    };
    match ASSETS.iter().find(|(name, ..)| *name == path) {
        Some((_, mime, bytes)) => (
            [
                (header::CONTENT_TYPE, *mime),
                (header::CACHE_CONTROL, "no-cache"),
            ],
            *bytes,
        )
            .into_response(),
        None => StatusCode::NOT_FOUND.into_response(),
    }
}

/// Each area of the API is a module with its own `routes()`.
pub fn router(app: Arc<App>) -> Router {
    Router::new()
        .route("/api/ping", get(|| async { "vocalink" }))
        .route("/api/quit", post(quit))
        .merge(assistant::routes())
        .merge(docs::routes())
        .merge(files::routes())
        .merge(models::routes())
        .merge(settings::routes())
        .merge(speech::routes())
        .fallback(get(asset))
        .layer(DefaultBodyLimit::max(100 << 20))
        .layer(middleware::from_fn_with_state(app.clone(), guard))
        .with_state(app)
}

async fn quit(State(app): Shared) -> Json<Value> {
    app.quit.notify_one();
    Json(json!({}))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{Read as _, Write as _};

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
    fn only_a_page_with_the_secret_gets_in() {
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
            assistant: Assistant::new(None),
            settings: Settings::open(&dir),
            net: Net::new(false),
            dialogs: Box::new(crate::dialogs::None),
            port,
            exports: dir.clone(),
            token: "secret".into(),
            quit: Default::default(),
        });
        runtime.spawn(async move { axum::serve(listener, router(app)).await });
        let host = format!("Host: localhost:{port}\r\nx-vocalink: 1\r\n");
        let cookie = format!("{host}Cookie: vocalink-{port}=secret\r\n");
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
