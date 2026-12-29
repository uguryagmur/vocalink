//! The local server behind the page. It listens on this computer only.

mod assistant;
mod diagram;
mod docs;
mod editing;
mod files;
mod models;
mod recordings;
mod settings;
mod speech;

use crate::{
    assistant::Assistant, dialogs::Dialogs, fault::Fault, models::Models, net::Net,
    recordings::Recordings, settings::Settings, store::Store, worker,
};
use axum::{
    extract::{ConnectInfo, DefaultBodyLimit, Request, State},
    http::{header, HeaderMap, HeaderValue, Method, StatusCode, Uri},
    middleware::{self, Next},
    response::{IntoResponse, Redirect, Response},
    routing::{get, post},
    Json, Router,
};
use serde_json::{json, Value};
#[cfg(target_os = "linux")]
use std::net::IpAddr;
use std::{
    net::SocketAddr,
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};

include!(concat!(env!("OUT_DIR"), "/assets.rs"));

pub struct App {
    pub store: Store,
    pub recordings: Recordings,
    /// The page is shown in the app's own window, not in a browser.
    pub window: bool,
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
    pub codes: Codes,
    pub quit: tokio::sync::Notify,
}

type Shared = State<Arc<App>>;

/// How long a code that opens the page is good for.
const CODE_LIVES: Duration = Duration::from_secs(600);

/// 128 random bits as text.
pub fn secret() -> std::io::Result<String> {
    let mut bytes = [0u8; 16];
    #[cfg(not(windows))]
    std::io::Read::read_exact(&mut std::fs::File::open("/dev/urandom")?, &mut bytes)?;
    #[cfg(windows)]
    crate::sandbox::random(&mut bytes)?;
    Ok(bytes.iter().map(|b| format!("{b:02x}")).collect())
}

/// One-time codes that open the page. The address a browser is started with
/// can be read by other accounts on the computer (the list of processes), so
/// the lasting secret is never in it.
#[derive(Default)]
pub struct Codes(Mutex<Vec<(String, Instant)>>);

impl Codes {
    pub fn issue(&self) -> std::io::Result<String> {
        let code = secret()?;
        let mut codes = self.0.lock().unwrap_or_else(|e| e.into_inner());
        codes.push((code.clone(), Instant::now()));
        Ok(code)
    }

    /// Whether `code` is good at `now`; it is not again.
    fn take(&self, code: &str, now: Instant) -> bool {
        let mut codes = self.0.lock().unwrap_or_else(|e| e.into_inner());
        codes.retain(|(_, made)| now.duration_since(*made) < CODE_LIVES);
        let found = codes.iter().position(|(c, _)| c == code);
        found.map(|i| codes.remove(i)).is_some()
    }
}

/// Whether a connection comes from a program of this user. Linux says whose
/// each socket is; elsewhere nothing is known, and the code has to do.
#[cfg(not(target_os = "linux"))]
fn from_this_user(_: SocketAddr, _: u16) -> bool {
    true
}

#[cfg(target_os = "linux")]
fn from_this_user(peer: SocketAddr, port: u16) -> bool {
    // SAFETY: takes nothing and cannot fail.
    let us = unsafe { libc::getuid() };
    let here = SocketAddr::from(([127, 0, 0, 1], port));
    ["/proc/net/tcp", "/proc/net/tcp6"]
        .iter()
        .filter_map(|table| std::fs::read_to_string(table).ok())
        .any(|table| owner(&table, peer, here) == Some(us))
}

/// The user of the socket that is connected from one address to the other, in
/// the format of `/proc/net/tcp`. The whole addresses count: another account can
/// have the same port on 127.0.0.2.
#[cfg(target_os = "linux")]
fn owner(table: &str, from: SocketAddr, to: SocketAddr) -> Option<u32> {
    let (from, to) = (listed(from), listed(to));
    table.lines().skip(1).find_map(|line| {
        let fields: Vec<&str> = line.split_whitespace().collect();
        let [_, local, remote, _, _, _, _, user, ..] = fields[..] else {
            return None;
        };
        (from.iter().any(|a| a == local) && to.iter().any(|a| a == remote))
            .then(|| user.parse().ok())
            .flatten()
    })
}

/// An address as the tables write it. A browser may use an IPv6 socket for an
/// IPv4 address.
#[cfg(target_os = "linux")]
fn listed(address: SocketAddr) -> Vec<String> {
    let hex = |octets: &[u8]| {
        let (words, _) = octets.as_chunks::<4>();
        let words = words.iter().map(|w| u32::from_ne_bytes(*w));
        let ip: String = words.map(|w| format!("{w:08X}")).collect();
        format!("{ip}:{:04X}", address.port())
    };
    match address.ip() {
        IpAddr::V4(ip) => vec![hex(&ip.octets()), hex(&ip.to_ipv6_mapped().octets())],
        IpAddr::V6(ip) => vec![hex(&ip.octets())],
    }
}

struct Error(anyhow::Error);
impl<E: Into<anyhow::Error>> From<E> for Error {
    fn from(e: E) -> Self {
        Error(e.into())
    }
}
impl IntoResponse for Error {
    fn into_response(self) -> Response {
        refusal(self.0, false)
    }
}
/// `stored`: the recording this was about is safe, and the page may say so.
fn refusal(error: anyhow::Error, stored: bool) -> Response {
    let error = crate::fault::plain(error);
    let fault = error.downcast_ref::<Fault>();
    let status = fault
        .and_then(|f| StatusCode::from_u16(f.status()).ok())
        .unwrap_or(StatusCode::BAD_REQUEST);
    let code = fault.map(|f| f.code);
    let mut body = json!({ "error": format!("{error:#}"), "code": code });
    if stored {
        body["stored"] = json!(true);
    }
    (status, Json(body)).into_response()
}
type Reply<T> = Result<T, Error>;

/// The page may only talk to this program: nothing it holds can leave.
const CSP: &str = "default-src 'self'; style-src 'self' 'unsafe-inline'; media-src 'self' blob:; \
    img-src 'self' data: blob:; object-src 'none'; base-uri 'none'; form-action 'self'; \
    frame-ancestors 'none'";

/// Other web pages must not reach the manuscript: the Host check stops DNS
/// rebinding, and the custom header forces a preflight that we never allow.
async fn guard(State(app): Shared, request: Request, next: Next) -> Response {
    let api = request.uri().path().starts_with("/api/");
    let mut response = match refused_or_let_in(&app, &request) {
        Some(answer) => answer,
        None => next.run(request).await,
    };
    harden(response.headers_mut());
    if api {
        // The manuscript must not end up in a browser's cache.
        response
            .headers_mut()
            .insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    }
    response
}

/// The headers of everything that is sent.
pub fn harden(headers: &mut HeaderMap) {
    for (name, value) in [
        ("content-security-policy", CSP),
        ("x-content-type-options", "nosniff"),
        ("cross-origin-resource-policy", "same-origin"),
        ("referrer-policy", "no-referrer"),
    ] {
        headers.insert(name, HeaderValue::from_static(value));
    }
}

/// The answer to a request that does not reach the routes, if it is one.
fn refused_or_let_in(app: &App, request: &Request) -> Option<Response> {
    let forbidden = || Some(StatusCode::FORBIDDEN.into_response());
    let headers = request.headers();
    let says = |name: &str| headers.get(name).and_then(|h| h.to_str().ok());
    let local = says("host").is_some_and(|h| {
        h == format!("127.0.0.1:{}", app.port) || h == format!("localhost:{}", app.port)
    });
    // Another website may send the user here, but may not load anything.
    let visit = request.method() == Method::GET
        && says("sec-fetch-mode") == Some("navigate")
        && says("sec-fetch-dest") == Some("document");
    if !local || (says("sec-fetch-site") == Some("cross-site") && !visit) {
        return forbidden();
    }
    let uri = request.uri();
    let key = uri.query().and_then(|q| q.strip_prefix("k="));
    let peer = request.extensions().get::<ConnectInfo<SocketAddr>>();
    // Another account may have read the code in the list of processes; it is
    // not used up by that.
    let ours = || peer.is_some_and(|p| from_this_user(p.0, app.port));
    if key.is_some_and(|k| k == app.token || (ours() && app.codes.take(k, Instant::now()))) {
        // After the #, which no request carries: the page keeps it for itself.
        // A cookie would be sent to every other port of this computer.
        return Some(Redirect::to(&format!("/#s={}", app.token)).into_response());
    }
    // Other accounts on the same computer can reach the port, so the page also
    // has to show the secret it was opened with.
    let secret = says("x-vocalink") == Some(app.token.as_str());
    let path = uri.path();
    if path.starts_with("/api/") && path != "/api/ping" && !secret {
        return forbidden();
    }
    None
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
    recordings::clean(app.clone());
    let editing = editing::start(&app);
    Router::new()
        .route("/api/ping", get(|| async { "vocalink" }))
        .route("/api/quit", post(quit))
        .route("/api/code", post(code))
        .merge(assistant::routes())
        .merge(diagram::routes())
        .merge(docs::routes())
        .merge(editing::routes(editing.clone()))
        .merge(files::routes())
        .merge(models::routes())
        .merge(recordings::routes())
        .merge(settings::routes())
        .merge(speech::routes())
        .fallback(get(asset))
        .layer(middleware::from_fn_with_state(editing, editing::go_first))
        .layer(DefaultBodyLimit::max(100 << 20))
        .layer(middleware::from_fn_with_state(app.clone(), guard))
        .with_state(app)
}

/// For a second start, which shows the secret and opens a browser here.
async fn code(State(app): Shared) -> Reply<Json<Value>> {
    Ok(Json(json!({ "code": app.codes.issue()? })))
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

    /// Whatever way an error took, this is the last place before the page.
    #[test]
    fn no_answer_holds_what_a_panic_or_the_system_said() {
        let runtime = tokio::runtime::Runtime::new().unwrap();
        let work = || panic!("the text: {}", "Dear diary");
        let panicked = runtime.block_on(async { tokio::task::spawn_blocking(work).await });
        let panicked: Error = panicked.unwrap_err().into();
        let refused: Error = std::io::Error::from_raw_os_error(13).into();
        for (error, status) in [(panicked, 500), (refused, 400)] {
            let answer = error.into_response();
            assert_eq!(answer.status(), status);
            let body = axum::body::to_bytes(answer.into_body(), 10_000);
            let said = String::from_utf8(runtime.block_on(body).unwrap().to_vec()).unwrap();
            assert!(
                !said.contains("Dear diary") && !said.contains("os error"),
                "{said}"
            );
        }
    }

    #[test]
    fn a_code_opens_the_page_once_and_not_for_long() {
        let codes = Codes::default();
        let (now, later) = (Instant::now(), Instant::now() + CODE_LIVES);
        let code = codes.issue().unwrap();
        assert!(!codes.take("guess", now));
        assert!(codes.take(&code, now));
        assert!(!codes.take(&code, now));
        let code = codes.issue().unwrap();
        assert!(!codes.take(&code, later + Duration::from_secs(1)));
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn a_connection_shows_whose_it_is() {
        let at = |text: &str| text.parse::<SocketAddr>().unwrap();
        let here = at("127.0.0.1:8737");
        // The second and third: another account took our browser's port on
        // another address of this computer.
        let table = "  sl  local_address rem_address   st tx_queue rx_queue tr tm->when retrnsmt   uid  timeout inode\n\
            0: 0100007F:2221 00000000:0000 0A 00000000:00000000 00:00000000 00000000  1000        0 1 1\n\
            1: 0100007F:D431 0100007F:2221 01 00000000:00000000 00:00000000 00000000  1000        0 2 1\n\
            2: 0200007F:D431 0100007F:2221 01 00000000:00000000 00:00000000 00000000  1001        0 3 1\n";
        if cfg!(target_endian = "little") {
            assert_eq!(owner(table, at("127.0.0.1:54321"), here), Some(1000));
            assert_eq!(owner(table, at("127.0.0.2:54321"), here), Some(1001));
            assert_eq!(owner(table, at("127.0.0.3:54321"), here), None);
            assert_eq!(owner(table, at("127.0.0.1:54322"), here), None);
            let mapped = "0000000000000000FFFF00000100007F:2221";
            assert_eq!(listed(here), ["0100007F:2221", mapped]);
        }
        // And for real, also through an IPv6 socket.
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        for to in [
            format!("127.0.0.1:{port}"),
            format!("[::ffff:127.0.0.1]:{port}"),
        ] {
            let _browser = std::net::TcpStream::connect(&to).unwrap();
            let (_ours, peer) = listener.accept().unwrap();
            assert!(from_this_user(peer, port), "{to}");
            assert!(!from_this_user(peer, port ^ 1));
            let other = SocketAddr::from(([127, 0, 0, 2], peer.port()));
            assert!(!from_this_user(other, port));
        }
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
            recordings: Recordings::new(&dir),
            window: false,
            models: Models::new(dir.join("models")),
            stt: worker::Stt::start(dir.join("models")),
            assistant: Assistant::new(None),
            settings: Settings::open(&dir),
            net: Net::new(false),
            dialogs: Box::new(crate::dialogs::None),
            port,
            exports: dir.clone(),
            token: "secret".into(),
            codes: Default::default(),
            quit: Default::default(),
        });
        runtime.spawn(async move { axum::serve(listener, router(app)).await });
        let host = format!("Host: localhost:{port}\r\nx-vocalink: 1\r\n");
        // A cookie is seen by every port, so it opens nothing.
        let cookie = format!("{host}Cookie: vocalink-{port}=secret\r\n");
        let secret = format!("Host: 127.0.0.1:{port}\r\nx-vocalink: secret\r\n");
        for line in [
            "GET /api/engines",
            "DELETE /api/models/whisper-small",
            "POST /api/transcribe?doc=1&engine=local&lang=en",
        ] {
            assert_eq!(status(port, line, &host), "403", "{line}");
            assert_eq!(status(port, line, &cookie), "403", "{line}");
        }
        assert_eq!(status(port, "GET /api/engines", &secret), "200");
        assert_eq!(
            status(port, "DELETE /api/models/whisper-small", &secret),
            "200"
        );
        std::fs::remove_dir_all(dir).unwrap();
    }
}
