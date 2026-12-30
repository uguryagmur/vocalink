//! Instructions given by voice, carried out by the language model on this
//! computer or, when the user chose it, by a cloud service.

use super::{files::blocking, App, Reply, Shared};
use crate::{
    assistant::{Rewrite, CANCELLED, TOO_LONG},
    cloud,
    fault::{plain, Fault, OFFLINE},
    models, prompts,
};
use anyhow::{bail, ensure, Context, Result};
use axum::{
    extract::{DefaultBodyLimit, Path, State},
    routing::{delete, post},
    Json, Router,
};
use serde::Deserialize;
use serde_json::{json, Map, Value};
use std::{path::PathBuf, sync::Arc};

/// Longer passages are taken as dictation without asking: nobody gives an
/// instruction this long, and the model would take long to read it.
const UTTERANCE: usize = 2000;
const INSTRUCTION: usize = 1000;
/// What the model has room to read and write again.
const TEXT: usize = 6000;
/// The page's tools, as JSON.
const TOOLS: usize = 32 * 1024;
const CONTEXT: usize = 600;
/// What is open and chosen, for the second step.
const STATE: usize = 1200;

pub fn routes() -> Router<Arc<App>> {
    Router::new()
        .route("/api/assistant", post(decide))
        .route("/api/assistant/write", post(write))
        .route("/api/assistant/prepare", post(prepare))
        .route("/api/assistant/join", post(join))
        .route("/api/assistant/jobs/{job}", delete(cancel))
        .layer(DefaultBodyLimit::max(64 * 1024))
}

#[derive(Deserialize)]
struct Heard {
    utterance: String,
    lang: String,
    model: String,
    tools: Value,
    #[serde(default)]
    context: Value,
    /// The wake word or the instruction key: nothing of it is dictation.
    #[serde(default)]
    sure: bool,
    /// The second step: `tools` are the other functions of the app, `what` is the
    /// wish as the first step put it, `state` what is open and chosen now.
    #[serde(default)]
    other: bool,
    #[serde(default)]
    what: String,
    #[serde(default)]
    state: String,
    /// The user was asked about this one use of the network and said yes.
    #[serde(default)]
    once: bool,
}

#[derive(Deserialize)]
struct Task {
    instruction: String,
    #[serde(default)]
    text: String,
    lang: String,
    model: String,
    #[serde(default)]
    context: Value,
    #[serde(default)]
    once: bool,
    /// The name to cancel it by.
    #[serde(default)]
    job: String,
    /// From the second on, another wording is wanted.
    #[serde(default)]
    attempt: u32,
}

/// Who answers.
enum Model {
    Local(PathBuf),
    Cloud,
}

fn model(app: &App, id: &str) -> Result<Model> {
    if id == "cloud" {
        return Ok(Model::Cloud);
    }
    let spec = models::spec(id)?;
    ensure!(
        spec.purpose == models::Purpose::Assistant,
        "{} is not an assistant",
        spec.name
    );
    ensure!(app.models.downloaded(spec), "download this model first");
    ensure!(app.assistant.available(), "the assistant is missing");
    Ok(Model::Local(app.models.path(spec)))
}

/// One answer in the shape of `schema` from the service the user set up.
fn ask_cloud(app: &App, once: bool, system: &str, user: &str, schema: &Value) -> Result<Value> {
    let (service, key) = app.settings.service("assistant");
    let permit = app.net.permit(&cloud::host(&service)?, once)?;
    cloud::ask(&permit, &service, &key, system, user, schema)
}

fn cut(text: &str, keep: usize, from_end: bool) -> String {
    let skip = if from_end {
        text.chars().count().saturating_sub(keep)
    } else {
        0
    };
    text.chars().skip(skip).take(keep).collect()
}

/// Only the fields of the contract, each no longer than it may be.
fn context(sent: &Value) -> Value {
    let fields: Map<String, Value> = ["title", "mode", "before", "after", "selection"]
        .into_iter()
        .filter_map(|key| {
            let text = sent[key].as_str()?;
            Some((key.to_string(), json!(cut(text, CONTEXT, key == "before"))))
        })
        .collect();
    Value::Object(fields)
}

fn language(lang: &str) -> Result<&str> {
    ensure!(
        lang.len() <= 8 && lang.chars().all(|c| c.is_ascii_alphabetic() || c == '-'),
        "this is not a language"
    );
    Ok(lang)
}

/// Tool names go into the prompt and the grammar.
fn check_tools(tools: &Value) -> Result<()> {
    let list = tools.as_array().context("there are no tools")?;
    ensure!(
        !list.is_empty() && tools.to_string().len() <= TOOLS,
        "there are no tools, or too many"
    );
    for tool in list {
        let name = tool["name"].as_str().unwrap_or_default();
        let plain = |c: char| c.is_ascii_alphanumeric() || c == '_' || c == '-' || c == '.';
        if name.is_empty() || name.len() > 64 || !name.chars().all(plain) {
            bail!("a tool has no usable name");
        }
    }
    Ok(())
}

/// Everything as dictation; with the instruction key, as an instruction nobody
/// understood.
fn as_said(utterance: &str, sure: bool) -> Vec<Value> {
    if utterance.is_empty() {
        Vec::new()
    } else if sure {
        vec![json!({ "heard": utterance, "calls": [] })]
    } else {
        vec![json!({ "text": utterance })]
    }
}

/// The second step: which of the other functions was meant. Like the first it only
/// says so; the page does it, or refuses.
fn other(app: &App, heard: &Heard, lang: &str, utterance: &str, model: Model) -> Result<Value> {
    let what = cut(&heard.what, CONTEXT, false);
    let state = cut(&heard.state, STATE, false);
    match model {
        Model::Local(path) => {
            let question = json!({
                "op": "decide",
                "other": true,
                "lang": lang,
                "utterance": utterance,
                "what": what,
                "state": state,
                "tools": heard.tools,
            });
            let reply = app.assistant.ask(&path, question, &app.assistant.job(""))?;
            Ok(reply["parts"].clone())
        }
        Model::Cloud => {
            let (system, schema) = prompts::cloud_other(&heard.tools);
            let user = prompts::other_user(lang, utterance, &what, &state);
            let reply = ask_cloud(app, heard.once, &system, &user, &schema)?;
            Ok(json!([{ "heard": utterance, "calls": reply["run"] }]))
        }
    }
}

/// The parts of what was heard, and what to tell the user when something went
/// wrong.
fn parts_of(app: &App, heard: &Heard) -> Result<(Vec<Value>, Option<String>)> {
    check_tools(&heard.tools)?;
    let lang = language(&heard.lang)?;
    let utterance = heard.utterance.trim();
    if utterance.is_empty() || utterance.chars().count() > UTTERANCE {
        return Ok((as_said(utterance, heard.sure), None));
    }
    // The user's words were taken for an instruction already.
    let sure = heard.sure || heard.other;
    let context = context(&heard.context);
    let answer = model(app, &heard.model).and_then(|model| match model {
        model if heard.other => other(app, heard, lang, utterance, model),
        Model::Local(path) => {
            app.assistant
                .decide(&path, lang, utterance, heard.sure, &heard.tools, &context)
        }
        Model::Cloud => {
            // Nobody measured whether a service takes more of a story for an
            // instruction with it: only when the user made clear that it is one.
            let tools = if sure {
                heard.tools.clone()
            } else {
                prompts::without_other(&heard.tools)
            };
            let system = prompts::cloud_system(&tools);
            let sentences = prompts::sentences(utterance);
            let mut user = prompts::decide_user(lang, &sentences, &context);
            if heard.sure {
                user.push_str(prompts::SURE);
            }
            let schema = prompts::reply_schema(&tools);
            let reply = ask_cloud(app, heard.once, &system, &user, &schema)?;
            Ok(prompts::cloud_parts(&reply, utterance, heard.sure))
        }
    });
    let answer = answer.and_then(|parts| {
        let (parts, dropped) = prompts::check_parts(&parts, &heard.tools, sure);
        ensure!(
            prompts::covers(&parts, utterance),
            "it lost some of the words"
        );
        Ok((parts, dropped))
    });
    match answer {
        Ok((parts, dropped)) => {
            let warning =
                dropped.then(|| "the assistant asked for something that cannot be done".into());
            Ok((parts, warning))
        }
        // The page has to ask about the network. Anything else must not lose
        // the words: they are written, with the reason.
        Err(e) if e.downcast_ref::<Fault>().is_some_and(|f| f.code == OFFLINE) => Err(e),
        Err(e) => {
            let e = plain(e);
            eprintln!("assistant: {e:#}");
            Ok((
                as_said(utterance, sure),
                Some(format!("the assistant did not work: {e:#}")),
            ))
        }
    }
}

fn new_text(app: &App, task: &Task) -> Result<String> {
    let lang = language(&task.lang)?;
    ensure!(
        !task.instruction.trim().is_empty(),
        "say what should be done with the text"
    );
    ensure!(
        task.instruction.chars().count() <= INSTRUCTION,
        "this instruction is too long; say it in fewer words"
    );
    ensure!(
        task.text.chars().count() <= TEXT,
        Fault::new(
            TOO_LONG,
            "this passage is too long for the assistant; choose a shorter one"
        )
    );
    let job = app.assistant.job(&task.job);
    let context = context(&task.context);
    let text = match model(app, &task.model)? {
        Model::Local(path) => {
            let rewrite = Rewrite {
                lang,
                instruction: &task.instruction,
                text: &task.text,
                context: &context,
                attempt: task.attempt.max(1),
            };
            app.assistant.write(&path, &rewrite, &job)?
        }
        Model::Cloud => {
            let user = prompts::write_user(lang, &task.instruction, &task.text, &context);
            let schema = json!({
                "type": "object",
                "properties": { "text": { "type": "string" } },
                "required": ["text"],
                "additionalProperties": false,
            });
            let reply = ask_cloud(app, task.once, prompts::write_system(), &user, &schema)?;
            reply["text"]
                .as_str()
                .context("the service gave no text")?
                .to_string()
        }
    };
    ensure!(!job.cancelled(), Fault::new(CANCELLED, "cancelled"));
    // An empty answer would delete the passage.
    ensure!(!text.trim().is_empty(), "the assistant wrote nothing");
    Ok(text)
}

#[derive(Deserialize)]
struct Prepare {
    model: String,
    tools: Value,
}

/// Loads the model and lets it read the tools, which takes up to half a minute
/// on a computer without a graphics chip: the page asks for it when dictation
/// starts, so that the first instruction does not have to wait.
async fn prepare(State(app): Shared, Json(q): Json<Prepare>) -> Reply<Json<Value>> {
    blocking(app, move |app| {
        check_tools(&q.tools)?;
        match model(app, &q.model)? {
            Model::Local(path) => app.assistant.prepare(&path, &q.tools),
            Model::Cloud => Ok(()),
        }
    })
    .await?;
    Ok(Json(json!({})))
}

#[derive(Deserialize)]
struct Pause {
    model: String,
    before: String,
    options: Vec<String>,
    #[serde(default)]
    job: String,
}

/// Which way of going on after a pause in dictation reads like something that
/// somebody wrote. Asked at every pause, so never of a service on the internet.
async fn join(State(app): Shared, Json(q): Json<Pause>) -> Reply<Json<Value>> {
    let scores = blocking(app, move |app| {
        let short = |text: &String| (1..=CONTEXT).contains(&text.chars().count());
        ensure!(
            short(&q.before) && (2..=8).contains(&q.options.len()) && q.options.iter().all(short),
            "this is no pause between two passages"
        );
        match model(app, &q.model)? {
            Model::Local(path) => {
                let job = app.assistant.job(&q.job);
                app.assistant.likely(&path, &q.before, &q.options, &job)
            }
            Model::Cloud => bail!("pauses are only looked at on this computer"),
        }
    })
    .await?;
    Ok(Json(json!({ "scores": scores })))
}

async fn decide(State(app): Shared, Json(heard): Json<Heard>) -> Reply<Json<Value>> {
    let (parts, warning) = blocking(app, move |app| parts_of(app, &heard)).await?;
    // For a passage that is nothing but one instruction, as callers that do not
    // know `parts` expect it.
    let calls = match &parts[..] {
        [one] if one["calls"].is_array() => one["calls"].clone(),
        _ => json!([]),
    };
    Ok(Json(
        json!({ "parts": parts, "calls": calls, "warning": warning }),
    ))
}

async fn cancel(State(app): Shared, Path(job): Path<String>) -> Json<Value> {
    app.assistant.cancel(&job);
    Json(json!({}))
}

async fn write(State(app): Shared, Json(task): Json<Task>) -> Reply<Json<Value>> {
    let text = blocking(app, move |app| new_text(app, &task)).await?;
    Ok(Json(json!({ "text": text })))
}
