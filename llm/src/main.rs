//! `vocalink-assistant`: the small language model on this computer. It tells
//! whether a doubtful phrase in a dictation was a spoken command (`judge`),
//! whether a passage is an instruction and which calls it makes (`decide`), and
//! writes text on request (`write`). `edit` and `choose` are the questions of the
//! editor. One JSON object per line on stdin and
//! stdout; `docs/architecture.md` has the exact shapes.
//!
//! `{"op":"cancel"}` ends the answer in hand; the end of stdin ends the program.
//!
//!     vocalink-assistant MODEL.gguf [--kv f16|q8] [--context TOKENS]
//!     vocalink-assistant --probe

// Started by the app, which has no console; this one must not open one either.
#![cfg_attr(windows, windows_subsystem = "windows")]

mod choose;
mod decide;
mod engine;
mod fill;
mod judge;
mod likely;
#[path = "../../src/prompts.rs"]
mod prompts;
#[path = "../../src/sandbox.rs"]
mod sandbox;
mod template;
#[path = "../../src/threads.rs"]
mod threads;
mod write;

use anyhow::{bail, Context, Result};
use engine::{Engine, Refusal};
use llama_cpp_2::{
    llama_backend::LlamaBackend,
    model::{params::LlamaModelParams, LlamaModel},
};
use serde::Deserialize;
use serde_json::{json, Value};
use std::{
    io::{BufRead, Write as _},
    sync::{
        atomic::{AtomicU64, Ordering},
        mpsc, Arc,
    },
    time::Duration,
};

/// Time to stop the answer and free the model after the app has gone.
const EXIT_GRACE: Duration = Duration::from_secs(10);

/// One line from the app.
#[derive(Deserialize)]
#[serde(tag = "op", rename_all = "lowercase")]
enum Request {
    Judge(judge::Question),
    Prepare { tools: serde_json::Value },
    Decide(decide::Question),
    Write(write::Question),
    Fill(fill::Question),
    Edit(choose::Edit),
    Choose(choose::Choice),
    Likely(likely::Question),
    Count { text: String },
    Measure,
}

fn say(value: serde_json::Value) -> Result<()> {
    let mut out = std::io::stdout().lock();
    writeln!(out, "{value}")?;
    out.flush()?;
    Ok(())
}

/// Passes on the questions with their numbers, and notes a cancel at once: it
/// covers the questions that came before it.
fn listen(input: impl BufRead, cancelled: &AtomicU64, questions: mpsc::Sender<(u64, String)>) {
    let mut number = 0;
    for line in input.lines() {
        let Ok(line) = line else { break };
        if serde_json::from_str::<Value>(&line).is_ok_and(|v| v["op"] == "cancel") {
            cancelled.fetch_max(number, Ordering::Relaxed);
            continue;
        }
        number += 1;
        if questions.send((number, line)).is_err() {
            break;
        }
    }
}

/// The line that says why there is no answer.
fn failed(error: &anyhow::Error) -> Value {
    let text = format!("{error:#}");
    match error.downcast_ref::<Refusal>() {
        Some(Refusal::Cancelled) => json!({ "cancelled": true }),
        Some(Refusal::TooLong(_)) => json!({ "error": text, "refused": true, "too_long": true }),
        Some(Refusal::Other(_)) => json!({ "error": text, "refused": true }),
        None => json!({ "error": text }),
    }
}

fn serve(path: &str, q8: bool, context: u32) -> Result<()> {
    if !std::path::Path::new(path).is_file() {
        bail!("no model file at {path}");
    }
    // Read on a thread of its own, so that a cancel and the end of the app are
    // heard while the model works.
    let cancelled = Arc::new(AtomicU64::new(0));
    let (send, questions) = mpsc::channel();
    let flag = cancelled.clone();
    std::thread::spawn(move || {
        listen(std::io::stdin().lock(), &flag, send);
        flag.store(u64::MAX, Ordering::Relaxed);
        std::thread::sleep(EXIT_GRACE);
        abandon();
    });
    let backend = LlamaBackend::builder().with_void_logging(true).init()?;
    let model = LlamaModel::load_from_file(
        &backend,
        path,
        &LlamaModelParams::default().with_n_gpu_layers(999),
    )
    .context("cannot load the model")?;
    let mut engine = Engine::new(&backend, &model, q8, context, cancelled)?;
    let judge = judge::Judge::new(&engine)?;
    let mut decide = decide::Decide::new(&engine)?;
    // The fixed start of each prompt is read when it is first needed: which
    // languages and operations will be used is not known here.
    say(json!({ "ready": true }))?;
    for (number, line) in questions {
        engine.take(number);
        // The parser's own message could quote the author's words.
        let answer = serde_json::from_str::<Request>(&line)
            .map_err(|_| Refusal::Other("bad question").into())
            .and_then(|request| {
                // Cancelled while it waited.
                engine.check()?;
                Ok(match request {
                    Request::Judge(q) => json!({ "command": judge.answer(&mut engine, &q)? }),
                    Request::Prepare { tools } => {
                        decide.prepare(&mut engine, &tools)?;
                        json!({ "prepared": true })
                    }
                    Request::Decide(q) => timed(decide.answer(&mut engine, &q)?, &engine),
                    Request::Write(q) => {
                        let text = write::answer(&mut engine, &q)?;
                        timed(json!({ "text": text }), &engine)
                    }
                    Request::Fill(q) => {
                        let value = fill::answer(&mut engine, &q)?;
                        timed(json!({ "value": value }), &engine)
                    }
                    Request::Edit(q) => {
                        let value = choose::edit(&mut engine, &q)?;
                        timed(json!({ "value": value }), &engine)
                    }
                    Request::Choose(q) => {
                        json!({ "scores": choose::choose(&mut engine, &q)? })
                    }
                    Request::Likely(q) => json!({ "scores": likely::answer(&mut engine, &q)? }),
                    Request::Count { text } => {
                        json!({ "tokens": engine.tokens(&text, false).len() })
                    }
                    Request::Measure => engine.measure()?,
                })
            });
        say(answer.unwrap_or_else(|e: anyhow::Error| failed(&e)))?;
    }
    Ok(())
}

/// The answer with the speed, when there was enough to tell.
fn timed(mut answer: Value, engine: &Engine) -> Value {
    if let Some(speed) = engine.speed() {
        answer["speed"] = speed;
    }
    answer
}

/// Ends the process at once, skipping the libraries' exit destructors.
fn abandon() -> ! {
    extern "C" {
        fn _exit(status: std::ffi::c_int) -> !;
    }
    // SAFETY: `_exit` takes no pointers and only ends the process.
    unsafe { _exit(0) }
}

/// The model file, whether `--kv q8` was asked for, and the context's size.
fn arguments(args: &[String]) -> Result<(&str, bool, u32)> {
    let usage = "usage: vocalink-assistant MODEL.gguf [--kv f16|q8] [--context TOKENS] | --probe";
    let (path, mut flags) = args.split_first().context(usage)?;
    let (mut q8, mut context) = (false, engine::CONTEXT);
    while let [flag, value, rest @ ..] = flags {
        match flag.as_str() {
            "--kv" if value == "f16" || value == "q8" => q8 = value == "q8",
            "--context" => context = value.parse().ok().filter(|&n| n >= 512).context(usage)?,
            _ => bail!(usage),
        }
        flags = rest;
    }
    if !flags.is_empty() {
        bail!(usage);
    }
    Ok((path, q8, context))
}

/// A mistake in the code is told by its place only: the message may quote the
/// text, and the app's log may be sent to others. As in the app's `fault.rs`.
fn quiet_panics() {
    if std::env::var_os("RUST_BACKTRACE").is_some() {
        return;
    }
    std::panic::set_hook(Box::new(|info| match info.location() {
        Some(at) => eprintln!("a mistake in vocalink-assistant at {at}"),
        None => eprintln!("a mistake in vocalink-assistant"),
    }));
}

fn main() -> Result<()> {
    quiet_panics();
    // A crash report must not hold the texts. Elsewhere the app hands this on.
    #[cfg(windows)]
    // SAFETY: takes a number only.
    unsafe {
        use windows_sys::Win32::System::ErrorReporting::{
            WerSetFlags, WER_FAULT_REPORTING_FLAG_NOHEAP,
        };
        WerSetFlags(WER_FAULT_REPORTING_FLAG_NOHEAP);
    }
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
        let (path, q8, context) = arguments(&args)?;
        serve(path, q8, context)
    });
    if let Err(e) = &result {
        say(json!({ "error": format!("{e:#}") }))?;
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_cancel_covers_what_was_asked_before_it() {
        let cancelled = AtomicU64::new(0);
        let (send, questions) = mpsc::channel();
        let input = "{\"op\":\"cancel\"}\n{\"op\":\"a\"}\n{\"op\":\"b\"}\n\
            {\"op\":\"cancel\"}\n{\"op\":\"c\",\"text\":\"cancel\"}\n";
        listen(input.as_bytes(), &cancelled, send);
        assert_eq!(cancelled.load(Ordering::Relaxed), 2);
        let numbers: Vec<u64> = questions.iter().map(|(n, _)| n).collect();
        assert_eq!(numbers, [1, 2, 3]);
    }

    #[test]
    fn a_refusal_is_told_from_a_failure() {
        let long = failed(&Refusal::TooLong("too long").into());
        assert_eq!(long["refused"], true);
        assert_eq!(
            failed(&Refusal::Cancelled.into()),
            json!({ "cancelled": true })
        );
        assert!(failed(&anyhow::anyhow!("broken"))["refused"].is_null());
    }

    #[test]
    fn the_context_is_an_argument() {
        let parse = |line: &str| {
            let args: Vec<String> = line.split(' ').map(str::to_string).collect();
            arguments(&args).map(|(_, q8, context)| (q8, context)).ok()
        };
        assert_eq!(parse("m.gguf"), Some((false, 4096)));
        assert_eq!(parse("m.gguf --context 8192 --kv q8"), Some((true, 8192)));
        assert_eq!(parse("m.gguf --context"), None);
    }

    /// Runs itself again, to see what goes to the app's log.
    #[test]
    fn a_panic_does_not_quote_the_text() {
        if std::env::var_os("VOCALINK_TEST_PANIC").is_some() {
            quiet_panics();
            std::thread::spawn(|| panic!("the text: {}", "Dear diary"))
                .join()
                .unwrap_err();
            return;
        }
        let ran = std::process::Command::new(std::env::current_exe().unwrap())
            .args(["a_panic_does_not_quote_the_text", "--nocapture"])
            .env("VOCALINK_TEST_PANIC", "1")
            .env_remove("RUST_BACKTRACE")
            .output()
            .unwrap();
        let said = String::from_utf8_lossy(&ran.stderr);
        assert!(ran.status.success(), "{said}");
        assert!(
            said.contains("a mistake in vocalink-assistant at"),
            "{said}"
        );
        assert!(!said.contains("Dear diary"), "{said}");
    }
}
