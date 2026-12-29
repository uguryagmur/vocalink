//! Files on the computer: open, save, save as, formats.

use super::{App, Reply, Shared};
use crate::{
    dialogs::Answer,
    doc::{Doc, Home},
    fault::Fault,
    formats::{self, FORMATS},
    store::file_name,
};
use axum::{
    body::Bytes,
    extract::{Path, Query, State},
    routing::{get, post},
    Json, Router,
};
use serde::Deserialize;
use serde_json::{json, Value};
use std::{
    collections::BTreeMap,
    io::{self, ErrorKind},
    path::PathBuf,
    sync::Arc,
};
use tokio::task::JoinError;

pub fn routes() -> Router<Arc<App>> {
    Router::new()
        .route("/api/formats", get(list))
        .route("/api/files/open", post(open))
        .route("/api/files/upload", post(upload))
        .route("/api/files/pending", get(pending))
        .route("/api/files/hand", post(hand))
        .route("/api/docs/{id}/state", get(state))
        .route("/api/docs/{id}/reload", post(reload))
        .route("/api/docs/{id}/save", post(save))
        .route("/api/docs/{id}/save-as", post(save_as))
}

/// Dialogs, converters and large files all block.
pub(super) async fn blocking<T: Send + 'static>(
    app: Arc<App>,
    work: impl FnOnce(&App) -> anyhow::Result<T> + Send + 'static,
) -> anyhow::Result<T> {
    tokio::task::spawn_blocking(move || work(&app))
        .await
        .map_err(anyhow::Error::from)
        .and_then(|done| done)
        .map_err(plain)
}

/// Something is wrong with this program, not with what was asked.
const INTERNAL: &str = "internal";
const BROKEN: &str = "something went wrong in VocalInk; close it, open it again and try again";

/// What the system says about a full disk or a locked folder, as a sentence
/// that says what to do, and nothing of what a panic says. Everything else stays
/// as it is.
pub(super) fn plain(error: anyhow::Error) -> anyhow::Error {
    if error.chain().any(|e| e.is::<JoinError>()) {
        // A panic, whose message may quote the text. The place was printed
        // when it happened (`fault::quiet_panics`).
        eprintln!("a request ended because of a mistake in VocalInk");
        return Fault::new(INTERNAL, BROKEN).into();
    }
    // Its sentence and its code are for the page already.
    if error.is::<Fault>() {
        return error;
    }
    let cause = error.chain().find_map(|e| e.downcast_ref::<io::Error>());
    let Some(cause) = cause else {
        return error;
    };
    let sentence = match cause.kind() {
        ErrorKind::StorageFull | ErrorKind::QuotaExceeded => {
            "the disk is full; free some space and try again"
        }
        ErrorKind::PermissionDenied => {
            "VocalInk has no permission for this; check who may change the folder or file"
        }
        ErrorKind::ReadOnlyFilesystem => "this disk can only be read; save somewhere else",
        ErrorKind::NotFound => "a file or program it needs is not there",
        _ if cause.raw_os_error().is_some() => "the computer refused; try again",
        _ => return error,
    };
    eprintln!("{error:#}");
    // What was being done, when that was said.
    match error.chain().next().filter(|e| e.is::<io::Error>()) {
        Some(_) => anyhow::anyhow!(sentence),
        None => anyhow::anyhow!("{error}: {sentence}"),
    }
}

async fn list(State(app): Shared) -> Reply<Json<Value>> {
    // Whether a converter is there is looked up on the disk.
    Ok(Json(blocking(app, |_| Ok(json!(formats_list()))).await?))
}

fn formats_list() -> Vec<Value> {
    FORMATS
        .iter()
        .map(|f| {
            let reason = (f.available)().err();
            json!({
                "id": f.id, "name": f.name, "extensions": f.extensions, "mode": f.mode,
                "rich": f.rich,
                "available": reason.is_none(), "reason": reason,
            })
        })
        .collect()
}

fn without_dialog<T>(answer: Answer<T>) -> Result<T, Value> {
    match answer {
        Answer::Chosen(chosen) => Ok(chosen),
        Answer::Cancelled => Err(json!({ "cancelled": true })),
        Answer::Unavailable => Err(json!({ "dialog": false })),
    }
}

/// Opens what can be opened; an error only when nothing could. The answer has
/// what did not open in `notes`, and what is to be said of a document in `about`.
fn open_all(app: &App, paths: &[PathBuf]) -> anyhow::Result<Value> {
    let mut docs: Vec<Doc> = Vec::new();
    let mut notes = Vec::new();
    let mut about = BTreeMap::new();
    let mut failed = None;
    for path in paths {
        match app.store.open_file(path) {
            Ok((doc, more)) => {
                if !more.is_empty() {
                    about.insert(doc.id.clone(), more);
                }
                docs.push(doc);
            }
            Err(e) => {
                let name = path.file_name().unwrap_or_default().to_string_lossy();
                let e = plain(e);
                notes.push(format!("{name}: {e:#}"));
                failed = Some(e);
            }
        }
    }
    match failed {
        Some(e) if docs.is_empty() => Err(e),
        _ => Ok(json!({ "docs": docs, "notes": notes, "about": about })),
    }
}

async fn open(State(app): Shared) -> Reply<Json<Value>> {
    let answer = blocking(app, |app| {
        let extensions: Vec<&str> = FORMATS
            .iter()
            .filter(|f| (f.available)().is_ok())
            .flat_map(|f| f.extensions.iter().copied())
            .collect();
        Ok(match without_dialog(app.dialogs.open(&extensions)) {
            Ok(paths) => open_all(app, &paths)?,
            Err(answer) => answer,
        })
    })
    .await?;
    Ok(Json(answer))
}

#[derive(Deserialize)]
struct Upload {
    name: String,
}

async fn upload(State(app): Shared, Query(q): Query<Upload>, body: Bytes) -> Reply<Json<Value>> {
    let (doc, notes) = blocking(app, move |app| app.store.upload(&q.name, &body)).await?;
    Ok(Json(json!({ "docs": [doc], "notes": notes })))
}

async fn pending(State(app): Shared) -> Reply<Json<Value>> {
    let pending = blocking(app, |app| Ok(json!(app.store.take_pending()))).await?;
    Ok(Json(pending))
}

/// A second start of the program hands over the files it was given, so that
/// only this one writes the library.
async fn hand(State(app): Shared, Json(paths): Json<Vec<PathBuf>>) -> Reply<Json<Value>> {
    blocking(app, move |app| {
        app.store.open_pending(&paths);
        Ok(())
    })
    .await?;
    Ok(Json(json!({})))
}

#[derive(Deserialize, Default)]
#[serde(default)]
struct Save {
    force: bool,
}

async fn save(
    State(app): Shared,
    Path(id): Path<String>,
    body: Option<Json<Save>>,
) -> Reply<Json<Value>> {
    let force = body.unwrap_or_default().0.force;
    let (home, notes) = blocking(app, move |app| app.store.save_file(&id, force)).await?;
    Ok(Json(json!({ "home": home, "notes": notes })))
}

/// What a window that was away needs to know: whether the document moved on,
/// and whether its file is still there.
async fn state(State(app): Shared, Path(id): Path<String>) -> Reply<Json<Value>> {
    let answer = blocking(app, move |app| {
        let doc = app.store.load(&id)?;
        let gone = matches!(&doc.home, Home::File(f) if !f.path.exists());
        Ok(json!({ "rev": doc.rev, "home": doc.home, "gone": gone }))
    })
    .await?;
    Ok(Json(answer))
}

/// Takes over what another program wrote into the document's file.
async fn reload(State(app): Shared, Path(id): Path<String>) -> Reply<Json<Value>> {
    let (doc, notes) = blocking(app, move |app| match app.store.load(&id)?.home {
        Home::File(file) => app.store.open_file(&file.path),
        _ => anyhow::bail!("this document has no file"),
    })
    .await?;
    Ok(Json(json!({ "doc": doc, "notes": notes })))
}

#[derive(Deserialize)]
struct SaveAs {
    format: String,
}

async fn save_as(
    State(app): Shared,
    Path(id): Path<String>,
    Json(body): Json<SaveAs>,
) -> Reply<Json<Value>> {
    let answer = blocking(app, move |app| {
        let format =
            formats::by_id(&body.format).ok_or_else(|| anyhow::anyhow!("unknown kind of file"))?;
        if let Err(reason) = (format.available)() {
            anyhow::bail!("{reason}");
        }
        let doc = app.store.load(&id)?;
        let extension = format.extensions[0];
        let name = match &doc.home {
            // Next to the file it has now.
            Home::File(f) => f.path.with_extension(extension),
            _ => format!("{}.{extension}", file_name(&doc.title)).into(),
        };
        let answer = app.dialogs.save(&name.to_string_lossy(), extension);
        Ok(match without_dialog(answer) {
            Ok(path) => {
                let (home, notes) = app.store.save_as(&id, format.id, &path)?;
                json!({ "home": home, "notes": notes })
            }
            Err(answer) => answer,
        })
    })
    .await?;
    Ok(Json(answer))
}

#[cfg(test)]
mod tests {
    use super::*;
    use anyhow::Context as _;

    #[test]
    fn system_errors_are_said_plainly() {
        for (kind, words) in [
            (ErrorKind::StorageFull, "the disk is full"),
            (ErrorKind::PermissionDenied, "no permission"),
            (ErrorKind::ReadOnlyFilesystem, "can only be read"),
        ] {
            let raw = || Err::<(), _>(io::Error::new(kind, "os error 28"));
            let said = format!("{:#}", plain(raw().context("cannot write x").unwrap_err()));
            assert!(
                said.starts_with("cannot write x: ") && said.contains(words),
                "{said}"
            );
            let said = format!("{:#}", plain(raw().unwrap_err().into()));
            assert!(said.contains(words) && !said.contains("os error"), "{said}");
        }
        // Whatever else the system says has a number too.
        for number in [2, 5] {
            let raw = io::Error::from_raw_os_error(number);
            assert!(!format!("{:#}", plain(raw.into())).contains("os error"));
        }
        let fault = Fault::new("conflict", "changed");
        assert!(plain(fault.into()).downcast_ref::<Fault>().is_some());
    }

    /// Runs itself again, to see what goes to the log.
    #[test]
    fn a_panic_does_not_quote_the_text_in_the_log() {
        if std::env::var_os("VOCALINK_TEST_PANIC").is_some() {
            crate::fault::quiet_panics();
            let runtime = tokio::runtime::Runtime::new().unwrap();
            let work = || -> anyhow::Result<()> { panic!("the text: {}", "Dear diary") };
            let done = runtime.block_on(async { tokio::task::spawn_blocking(work).await });
            let fault = plain(done.unwrap_err().into());
            assert_eq!(fault.downcast_ref::<Fault>().unwrap().code, INTERNAL);
            return;
        }
        let ran = std::process::Command::new(std::env::current_exe().unwrap())
            .args(["a_panic_does_not_quote_the_text_in_the_log", "--nocapture"])
            .env("VOCALINK_TEST_PANIC", "1")
            .env_remove("RUST_BACKTRACE")
            .output()
            .unwrap();
        let said = String::from_utf8_lossy(&ran.stderr);
        assert!(ran.status.success(), "{said}");
        assert!(said.contains("a mistake in VocalInk at src"), "{said}");
        assert!(!said.contains("Dear diary"), "{said}");
    }
}
