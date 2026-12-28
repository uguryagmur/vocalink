//! `vocalink-assistant`: the small language model on this computer. It tells
//! whether a doubtful phrase in a dictation was a spoken command (`judge`),
//! whether a passage is an instruction and which calls it makes (`decide`), and
//! writes text on request (`write`). One JSON object per line on stdin and
//! stdout; `docs/architecture.md` has the exact shapes.
//!
//!     vocalink-assistant MODEL.gguf [--kv f16|q8]
//!     vocalink-assistant --probe

// Started by the app, which has no console; this one must not open one either.
#![cfg_attr(windows, windows_subsystem = "windows")]

mod decide;
mod engine;
mod fill;
mod judge;
#[path = "../../src/prompts.rs"]
mod prompts;
#[path = "../../src/sandbox.rs"]
mod sandbox;
mod template;
#[path = "../../src/threads.rs"]
mod threads;
mod write;

use anyhow::{anyhow, bail, Context, Result};
use engine::Engine;
use llama_cpp_2::{
    llama_backend::LlamaBackend,
    model::{params::LlamaModelParams, LlamaModel},
};
use serde::Deserialize;
use serde_json::json;
use std::io::{BufRead, Write as _};

/// One line from the app.
#[derive(Deserialize)]
#[serde(tag = "op", rename_all = "lowercase")]
enum Request {
    Judge(judge::Question),
    Prepare { tools: serde_json::Value },
    Decide(decide::Question),
    Write(write::Question),
    // TEMPORARY
    Score { opening: String, text: String, yes: Vec<String>, no: Vec<String> },
    Fill(fill::Question),
}

fn say(value: serde_json::Value) -> Result<()> {
    let mut out = std::io::stdout().lock();
    writeln!(out, "{value}")?;
    out.flush()?;
    Ok(())
}

fn serve(path: &str, q8: bool) -> Result<()> {
    if !std::path::Path::new(path).is_file() {
        bail!("no model file at {path}");
    }
    let backend = LlamaBackend::builder().with_void_logging(true).init()?;
    let model = LlamaModel::load_from_file(
        &backend,
        path,
        &LlamaModelParams::default().with_n_gpu_layers(999),
    )
    .context("cannot load the model")?;
    let mut engine = Engine::new(&backend, &model, q8)?;
    let judge = judge::Judge::new(&engine)?;
    let mut decide = decide::Decide::new(&engine)?;
    // The fixed start of each prompt is read when it is first needed: which
    // languages and operations will be used is not known here.
    say(json!({ "ready": true }))?;
    for line in std::io::stdin().lock().lines() {
        // The parser's own message could quote the author's words.
        let answer = serde_json::from_str::<Request>(&line?)
            .map_err(|_| anyhow!("bad question"))
            .and_then(|request| {
                Ok(match request {
                    Request::Judge(q) => json!({ "command": judge.answer(&mut engine, &q)? }),
                    Request::Prepare { tools } => {
                        decide.prepare(&mut engine, &tools)?;
                        json!({ "prepared": true })
                    }
                    Request::Decide(q) => decide.answer(&mut engine, &q)?,
                    Request::Score { opening, text, yes, no } => {
                        let at = if opening.is_empty() { engine.context.clear_kv_cache(); 0 } else { engine.open(&opening)? };
                        let tokens = engine.tokens(&text, opening.is_empty());
                        engine.read(&tokens, at)?;
                        let pick = |w: &Vec<String>| engine.single(&w.iter().map(String::as_str).collect::<Vec<_>>());
                        let (yes, no) = (pick(&yes)?, pick(&no)?);
                        json!({ "lead": engine.score(tokens.len() - 1, &yes) - engine.score(tokens.len() - 1, &no) })
                    }
                    Request::Write(q) => json!({ "text": write::answer(&mut engine, &q)? }),
                    Request::Fill(q) => json!({ "value": fill::answer(&mut engine, &q)? }),
                })
            });
        say(answer.unwrap_or_else(|e| json!({ "error": format!("{e:#}") })))?;
    }
    Ok(())
}

/// The model file, and whether `--kv q8` was asked for.
fn arguments(args: &[String]) -> Result<(&str, bool)> {
    let usage = "usage: vocalink-assistant MODEL.gguf [--kv f16|q8] | --probe";
    Ok(match args {
        [path] => (path, false),
        [path, flag, kv] if flag == "--kv" && (kv == "f16" || kv == "q8") => (path, kv == "q8"),
        _ => bail!(usage),
    })
}

fn main() -> Result<()> {
    // First of all: nothing is loaded while this process could still reach out.
    let cut = sandbox::cut_network();
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.first().is_some_and(|a| a == "--probe") {
        cut?;
        sandbox::prove_no_network()?;
        println!("blocked");
        return Ok(());
    }
    let result = cut.and_then(|()| {
        let (path, q8) = arguments(&args)?;
        serve(path, q8)
    });
    if let Err(e) = &result {
        say(json!({ "error": format!("{e:#}") }))?;
    }
    result
}
