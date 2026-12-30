//! The client of `vocalink-assistant`, the small language model: whether a
//! doubtful phrase was a command, what an instruction asks for, and new text.
//! It runs in its own process, without network.

use crate::{
    fault::Fault,
    models::{context, speeds, Kv, CATALOG},
    sandbox,
    speech::commands::Doubt,
    worker::{Helper, Line},
};
use anyhow::{anyhow, Context, Result};
use serde_json::{json, Value};
use std::{
    collections::VecDeque,
    io::Write as _,
    path::{Path, PathBuf},
    process::Command,
    sync::{
        atomic::{AtomicBool, AtomicUsize, Ordering},
        mpsc, Arc, Condvar, Mutex, MutexGuard, OnceLock, Weak,
    },
    time::{Duration, Instant},
};

/// The code of a question that was cancelled.
pub const CANCELLED: &str = "cancelled";
/// The code of a text the model has no room for.
pub const TOO_LONG: &str = "too_long";

/// Questions are asked of one thread, which owns the program: spoken
/// instructions first, the others in turn, and any of them can be cancelled.
pub struct Assistant {
    shared: Arc<Shared>,
}

struct Shared {
    program: Option<PathBuf>,
    /// The data folder, which the program has to keep out of.
    data: OnceLock<PathBuf>,
    queue: Mutex<Queue>,
    wake: Condvar,
    /// How often a program was started.
    starts: AtomicUsize,
}

#[derive(Clone, Copy)]
struct Limits {
    load: Duration,
    ask: Duration,
    write: Duration,
    /// Without a question for this long the model is let go.
    idle: Duration,
    /// After so many answers the program is started anew in the next quiet moment.
    /// It carries nothing from one question to the next (`llm/src/engine.rs`), and
    /// this makes sure of it: no fault that only shows after hours can grow.
    fresh: usize,
    quiet: Duration,
}

/// Work without a quiet moment, such as editing a book, is interrupted for a new
/// start after so many times `fresh`.
const LATEST: usize = 4;

const LIMITS: Limits = Limits {
    load: Duration::from_secs(300),
    // The first question of a kind also reads its fixed prompt, which takes
    // most of a minute on a slow computer.
    ask: Duration::from_secs(180),
    // A long passage is written word by word.
    write: Duration::from_secs(600),
    idle: Duration::from_secs(15 * 60),
    fresh: 500,
    quiet: Duration::from_secs(60),
};

#[derive(Default)]
struct Queue {
    urgent: VecDeque<Work>,
    waiting: VecDeque<Work>,
    /// What is being answered, and the way to tell its program to stop.
    running: Option<Running>,
    /// Every job still in somebody's hands, also between two questions.
    jobs: Vec<Weak<Ticket>>,
    closed: bool,
}

struct Running {
    ticket: Arc<Ticket>,
    model: PathBuf,
    line: Option<Line>,
}

struct Ticket {
    name: String,
    cancelled: AtomicBool,
}

/// What the questions of one piece of work share, so that all of them can be
/// cancelled by its name, or by nobody when the name is empty.
#[derive(Clone)]
pub struct Job(Arc<Ticket>);

impl Job {
    pub fn cancelled(&self) -> bool {
        self.0.cancelled.load(Ordering::SeqCst)
    }
}

enum Work {
    Ask {
        model: PathBuf,
        question: Value,
        /// A long answer is given more time.
        long: bool,
        job: Job,
        reply: mpsc::Sender<Result<Value>>,
    },
    Unload {
        model: PathBuf,
        reply: mpsc::Sender<()>,
    },
}

/// A passage to change, or a wish for new text.
pub struct Rewrite<'a> {
    pub lang: &'a str,
    pub instruction: &'a str,
    /// Empty when new text is wanted.
    pub text: &'a str,
    pub context: &'a Value,
    /// From the second on, another wording is wanted.
    pub attempt: u32,
}

/// The program sits next to our executable.
pub fn program() -> Option<PathBuf> {
    let name = format!("vocalink-assistant{}", std::env::consts::EXE_SUFFIX);
    Some(std::env::current_exe().ok()?.with_file_name(name))
}

fn cancelled() -> anyhow::Error {
    Fault::new(CANCELLED, "cancelled").into()
}

impl Shared {
    fn queue(&self) -> MutexGuard<'_, Queue> {
        self.queue.lock().unwrap_or_else(|e| e.into_inner())
    }
}

impl Assistant {
    pub fn new(program: Option<PathBuf>) -> Assistant {
        Assistant::with(program, LIMITS)
    }

    fn with(program: Option<PathBuf>, limits: Limits) -> Assistant {
        let shared = Arc::new(Shared {
            program,
            data: OnceLock::new(),
            queue: Mutex::default(),
            wake: Condvar::new(),
            starts: AtomicUsize::new(0),
        });
        let owner = shared.clone();
        std::thread::spawn(move || own(&owner, limits));
        Assistant { shared }
    }

    pub fn available(&self) -> bool {
        self.shared.program.as_ref().is_some_and(|p| p.is_file())
    }

    /// The program is told this folder when it starts: a sandbox that forbids
    /// by name (macOS) cannot guess one that is elsewhere.
    pub fn keep_out_of(&self, data: &Path) {
        let _ = self.shared.data.set(data.to_path_buf());
    }

    /// How often a program was started; a model that stayed loaded adds nothing.
    pub fn starts(&self) -> usize {
        self.shared.starts.load(Ordering::SeqCst)
    }

    pub fn job(&self, name: &str) -> Job {
        let ticket = Arc::new(Ticket {
            name: name.to_string(),
            cancelled: AtomicBool::new(false),
        });
        let mut queue = self.shared.queue();
        queue.jobs.retain(|job| job.strong_count() > 0);
        queue.jobs.push(Arc::downgrade(&ticket));
        Job(ticket)
    }

    /// Ends the jobs of this name, waiting or running.
    pub fn cancel(&self, name: &str) {
        if !name.is_empty() {
            stop(&self.shared, |ticket| ticket.name == name);
        }
    }

    /// Ends everything and lets the model go; nothing is answered afterwards.
    pub fn quit(&self) {
        self.shared.queue().closed = true;
        stop(&self.shared, |_| true);
        self.shared.wake.notify_all();
    }

    pub fn judge(&self, model: &Path, doubt: &Doubt<'_>) -> Result<bool> {
        let question = json!({
            "op": "judge",
            "lang": doubt.lang,
            "before": doubt.before,
            "phrase": doubt.phrase,
            "after": doubt.after,
            "meaning": doubt.meaning,
        });
        let reply = self.ask(model, question, &self.job(""))?;
        read(&reply, reply["command"].as_bool())
    }

    /// Loads the model and reads the fixed part of the prompt for these tools.
    pub fn prepare(&self, model: &Path, tools: &Value) -> Result<()> {
        let question = json!({ "op": "prepare", "tools": tools });
        let reply = self.ask(model, question, &self.job(""))?;
        read(&reply, reply["prepared"].as_bool().map(drop))
    }

    /// The parts of what was heard, see `docs/architecture.md`, with unchecked
    /// calls. `sure`: the user made clear that it is an instruction.
    pub fn decide(
        &self,
        model: &Path,
        lang: &str,
        utterance: &str,
        sure: bool,
        tools: &Value,
        context: &Value,
    ) -> Result<Value> {
        let question = json!({
            "op": "decide",
            "lang": lang,
            "utterance": utterance,
            "sure": sure,
            "tools": tools,
            "context": context,
        });
        let reply = self.ask(model, question, &self.job(""))?;
        let parts = reply["parts"].is_array().then(|| reply["parts"].clone());
        read(&reply, parts)
    }

    /// The new text.
    pub fn write(&self, model: &Path, rewrite: &Rewrite, job: &Job) -> Result<String> {
        let question = json!({
            "op": "write",
            "lang": rewrite.lang,
            "instruction": rewrite.instruction,
            "text": rewrite.text,
            "context": rewrite.context,
            "attempt": rewrite.attempt,
        });
        let reply = self.ask(model, question, job)?;
        read(&reply, reply["text"].as_str().map(str::to_string))
    }

    /// How probable each way to go on after `before` is, as natural logarithms.
    pub fn likely(
        &self,
        model: &Path,
        before: &str,
        options: &[String],
        job: &Job,
    ) -> Result<Vec<f64>> {
        let question = json!({ "op": "likely", "before": before, "options": options });
        let reply = self.ask(model, question, job)?;
        let scores: Option<Vec<f64>> = reply["scores"]
            .as_array()
            .and_then(|all| all.iter().map(Value::as_f64).collect());
        read(&reply, scores.filter(|s| s.len() == options.len()))
    }

    /// How many of the model's tokens `text` is.
    pub fn count(&self, model: &Path, text: &str) -> Result<usize> {
        let question = json!({ "op": "count", "text": text });
        let reply = self.ask(model, question, &self.job(""))?;
        read(&reply, reply["tokens"].as_u64().map(|n| n as usize))
    }

    /// `{"read", "write"}`: tokens per second on this computer, tried out in
    /// about ten seconds.
    pub fn measure(&self, model: &Path, job: &Job) -> Result<Value> {
        let reply = self.ask(model, json!({ "op": "measure" }), job)?;
        let found = reply["read"].is_number() && reply["write"].is_number();
        read(&reply, found.then(|| reply.clone()))
    }

    /// Queues `question` and waits for the reply. The program is started if
    /// needed and kept, with one model loaded; on a crash or silence it is
    /// killed, so the next question starts a fresh one.
    pub(crate) fn ask(&self, model: &Path, question: Value, job: &Job) -> Result<Value> {
        let op = question["op"].as_str().unwrap_or_default();
        let urgent = is_urgent(&question);
        let long = matches!(op, "write" | "fill" | "edit");
        let (reply, result) = mpsc::channel();
        {
            let mut queue = self.shared.queue();
            if queue.closed || job.cancelled() {
                return Err(cancelled());
            }
            let work = Work::Ask {
                model: model.to_path_buf(),
                long,
                question,
                job: job.clone(),
                reply,
            };
            if urgent {
                queue.urgent.push_back(work);
            } else {
                queue.waiting.push_back(work);
            }
        }
        self.shared.wake.notify_all();
        let reply = result.recv().context("the assistant stopped")??;
        speeds::answered(model, &reply["speed"]);
        Ok(reply)
    }

    /// Lets this model go, ending what it is doing.
    pub fn unload(&self, model: &Path) {
        let (reply, done) = mpsc::channel();
        let running = {
            let mut queue = self.shared.queue();
            if queue.closed {
                // Its thread is gone, and the model with it.
                return;
            }
            let queue = &mut *queue;
            for waiting in [&mut queue.urgent, &mut queue.waiting] {
                waiting.retain(|work| match work {
                    Work::Ask {
                        model: m, reply, ..
                    } if m == model => {
                        let _ = reply.send(Err(cancelled()));
                        false
                    }
                    _ => true,
                });
            }
            queue.urgent.push_front(Work::Unload {
                model: model.to_path_buf(),
                reply,
            });
            let running = queue.running.as_ref().filter(|r| r.model == model);
            running.map(|r| r.ticket.clone())
        };
        self.shared.wake.notify_all();
        if let Some(running) = running {
            stop(&self.shared, |ticket| std::ptr::eq(ticket, &*running));
        }
        let _ = done.recv();
    }
}

impl Drop for Assistant {
    fn drop(&mut self) {
        self.quit();
    }
}

/// Marks the chosen jobs as cancelled, answers those that wait and tells the
/// program when one of them is running.
fn stop(shared: &Shared, chosen: impl Fn(&Ticket) -> bool) {
    let running = {
        let mut queue = shared.queue();
        let queue = &mut *queue;
        for ticket in queue.jobs.iter().filter_map(Weak::upgrade) {
            if chosen(&ticket) {
                ticket.cancelled.store(true, Ordering::SeqCst);
            }
        }
        for waiting in [&mut queue.urgent, &mut queue.waiting] {
            waiting.retain(|work| match work {
                Work::Ask { job, reply, .. } if job.cancelled() => {
                    let _ = reply.send(Err(cancelled()));
                    false
                }
                _ => true,
            });
        }
        let running = queue.running.as_ref();
        running
            .filter(|r| r.ticket.cancelled.load(Ordering::SeqCst))
            .and_then(|r| Some((r.ticket.clone(), r.line.clone()?)))
    };
    if let Some((ticket, line)) = running {
        tell(shared, &ticket, &line);
    }
}

/// Tells the program to stop answering for this ticket.
fn tell(shared: &Shared, ticket: &Arc<Ticket>, line: &Line) {
    // While it is held no question is written. The answer may have come before
    // that: then the word would hit the question of somebody else.
    let mut stdin = line.lock();
    let running = |r: &Running| Arc::ptr_eq(&r.ticket, ticket);
    if shared.queue().running.as_ref().is_some_and(running) {
        // A program that is gone needs no telling.
        let _ = stdin.write_all(b"{\"op\":\"cancel\"}\n");
        let _ = stdin.flush();
    }
}

/// Somebody who dictates is waiting for the answer.
fn is_urgent(question: &Value) -> bool {
    let op = question["op"].as_str().unwrap_or_default();
    matches!(op, "decide" | "judge" | "likely")
}

/// The next thing to do; `None` when nothing came for as long as `idle`.
fn next(shared: &Shared, idle: Option<Duration>) -> Option<Work> {
    let began = Instant::now();
    let mut queue = shared.queue();
    loop {
        if let Some(work) = queue.urgent.pop_front() {
            return Some(work);
        }
        if let Some(work) = queue.waiting.pop_front() {
            return Some(work);
        }
        if queue.closed {
            return None;
        }
        queue = match idle {
            Some(idle) => {
                let left = idle.checked_sub(began.elapsed())?;
                let waited = shared.wake.wait_timeout(queue, left);
                waited.unwrap_or_else(|e| e.into_inner()).0
            }
            None => shared.wake.wait(queue).unwrap_or_else(|e| e.into_inner()),
        };
    }
}

/// The model file, the context it was started with, and its program.
type Loaded = (PathBuf, u32, Helper);

/// The thread that owns the program.
fn own(shared: &Shared, limits: Limits) {
    let mut loaded: Option<Loaded> = None;
    // Answers of the program that runs now.
    let mut answers = 0;
    loop {
        let old = answers >= limits.fresh && loaded.is_some();
        let idle = if old { limits.quiet } else { limits.idle };
        let work = next(shared, loaded.is_some().then_some(idle));
        match work {
            None if old && !shared.queue().closed => {
                answers = 0;
                // Loaded again at once, so that nobody has to wait for it.
                if let Some((model, _, helper)) = loaded.take() {
                    // Its memory first: there is hardly room for two.
                    drop(helper);
                    match start(shared, &model, context::for_file(&model), limits.load) {
                        Ok(now) => loaded = Some(now),
                        Err(e) => eprintln!("assistant: {e:#}"),
                    }
                }
            }
            None => {
                loaded = None;
                let mut queue = shared.queue();
                if queue.closed {
                    // What came in the last moment is not waited for in vain.
                    queue.urgent.clear();
                    queue.waiting.clear();
                    return;
                }
            }
            Some(Work::Unload { model, reply }) => {
                if loaded.as_ref().is_some_and(|(path, ..)| *path == model) {
                    loaded = None;
                }
                let _ = reply.send(());
            }
            Some(Work::Ask {
                model,
                question,
                long,
                job,
                reply,
            }) => {
                shared.queue().running = Some(Running {
                    ticket: job.0.clone(),
                    model: model.clone(),
                    line: None,
                });
                let urgent = is_urgent(&question);
                if answers >= limits.fresh * LATEST && !urgent {
                    loaded = None;
                }
                if loaded.is_none() {
                    answers = 0;
                }
                answers += 1;
                let timeout = if long { limits.write } else { limits.ask };
                let load = limits.load;
                let answer = answer(shared, &mut loaded, &model, &question, load, timeout, &job);
                shared.queue().running = None;
                // Whatever came of it, nobody wants it any more.
                let answer = if job.cancelled() {
                    Err(cancelled())
                } else {
                    answer
                };
                let _ = reply.send(answer);
            }
        }
    }
}

fn start(shared: &Shared, model: &Path, context: u32, load: Duration) -> Result<Loaded> {
    let program = shared.program.as_ref().context("the program is missing")?;
    let mut command = Command::new(program);
    command.arg(model);
    command.args(["--context", &context.to_string()]);
    if let Some(data) = shared.data.get() {
        command.env(sandbox::DATA, data);
    }
    if wants_q8(model) {
        command.args(["--kv", "q8"]);
    }
    shared.starts.fetch_add(1, Ordering::SeqCst);
    let helper = Helper::start(&mut command, load)?;
    Ok((model.to_path_buf(), context, helper))
}

/// One question to the program, which is left in `loaded` when it can go on.
/// The limits of time start here, not while the question waited.
fn answer(
    shared: &Shared,
    loaded: &mut Option<Loaded>,
    model: &Path,
    question: &Value,
    load: Duration,
    timeout: Duration,
    job: &Job,
) -> Result<Value> {
    // Taken out, so that it is only put back after an answer. Another model's
    // program, or one with another context, is dropped before the next loads.
    let context = context::for_file(model);
    let current = loaded
        .take()
        .filter(|(path, size, _)| path == model && *size == context)
        .and_then(|(.., mut h)| h.alive().then_some(h));
    let mut helper = match current {
        Some(h) => h,
        None => start(shared, model, context, load)?.2,
    };
    let mut bytes = serde_json::to_vec(question)?;
    bytes.push(b'\n');
    let line = helper.line();
    {
        // Held until the question is written, so that a cancel cannot overtake it.
        let mut stdin = line.lock();
        {
            let mut queue = shared.queue();
            if job.cancelled() {
                *loaded = Some((model.to_path_buf(), context, helper));
                return Err(cancelled());
            }
            if let Some(running) = &mut queue.running {
                running.line = Some(line.clone());
            }
        }
        stdin.write_all(&bytes)?;
        stdin.flush()?;
    }
    let reply = helper.answer(timeout)?;
    let error = reply["error"].as_str();
    let refused = reply["refused"] == true;
    if reply["cancelled"] == true || refused || error.is_none() {
        *loaded = Some((model.to_path_buf(), context, helper));
    }
    match error {
        _ if reply["cancelled"] == true => Err(cancelled()),
        Some(why) if reply["too_long"] == true => Err(Fault::new(TOO_LONG, why).into()),
        Some(why) => Err(anyhow!("{why}")),
        None => Ok(reply),
    }
}

/// What was asked for out of a reply.
fn read<T>(reply: &Value, found: Option<T>) -> Result<T> {
    found.with_context(|| format!("it gave no answer: {reply}"))
}

/// Whether the catalog says to keep this model's working memory in 8 bits.
fn wants_q8(model: &Path) -> bool {
    let name = model.file_name().and_then(|n| n.to_str());
    CATALOG
        .iter()
        .any(|m| m.kv == Kv::Q8 && m.files.first().map(|f| f.name()) == name)
}

#[cfg(all(test, unix))]
#[allow(clippy::unwrap_used)] // clippy does not see that these are tests
mod tests {
    use super::*;

    /// A stand-in judge: a shell script that speaks the protocol.
    fn fake(name: &str, body: &str) -> (Assistant, PathBuf) {
        let dir =
            std::env::temp_dir().join(format!("vocalink-assistant-{}-{name}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let script = dir.join("judge.sh");
        std::fs::write(&script, body).unwrap();
        // Run through sh: executing a file just written can fail with "busy".
        let limits = Limits {
            load: Duration::from_secs(5),
            ask: Duration::from_millis(500),
            write: Duration::from_millis(500),
            idle: LIMITS.idle,
            ..LIMITS
        };
        let assistant = Assistant::with(Some("/bin/sh".into()), limits);
        (assistant, script)
    }

    fn remove(script: &Path) {
        std::fs::remove_dir_all(script.parent().unwrap()).unwrap();
    }

    const DOUBT: Doubt<'static> = Doubt {
        lang: "en",
        before: "the",
        phrase: "period",
        after: "",
        meaning: "period",
    };

    #[test]
    fn answers_and_stays_loaded() {
        let (assistant, script) = fake(
            "good",
            r#"echo '{"ready":true}'; n=0
            while read -r line; do
                n=$((n+1))
                if [ $n = 1 ]; then echo '{"command":true}'; else echo '{"command":false}'; fi
            done"#,
        );
        assert!(assistant.judge(&script, &DOUBT).unwrap());
        assert!(!assistant.judge(&script, &DOUBT).unwrap());
        assistant.unload(&script);
        assert!(assistant.judge(&script, &DOUBT).unwrap());
        remove(&script);
    }

    #[test]
    fn one_program_decides_and_writes() {
        let (assistant, script) = fake(
            "acts",
            r#"echo '{"ready":true}'
            while read -r line; do
                case $line in
                *'"op":"decide"'*) echo '{"parts":[{"heard":"Save.","calls":[{"tool":"save","args":{}}],"score":3}]}' ;;
                *'"op":"write"'*'"text":"long"'*) echo '{"error":"the passage is too long","refused":true,"too_long":true}' ;;
                *'"op":"write"'*) echo '{"text":"New."}' ;;
                esac
            done"#,
        );
        let parts = assistant
            .decide(&script, "en", "Save.", false, &json!([]), &json!({}))
            .unwrap();
        assert_eq!(parts[0]["calls"], json!([{ "tool": "save", "args": {} }]));
        let write = |text| write(&assistant, &script, text, &assistant.job(""));
        assert_eq!(write("Old.").unwrap(), "New.");
        let error = write("long").unwrap_err();
        assert_eq!(error.to_string(), "the passage is too long");
        assert_eq!(code(&error), Some(TOO_LONG));
        // A refusal keeps the model: the same program answers again.
        assert_eq!(write("Old.").unwrap(), "New.");
        assert_eq!(assistant.starts(), 1);
        remove(&script);
    }

    fn write(a: &Assistant, model: &Path, text: &str, job: &Job) -> Result<String> {
        let rewrite = Rewrite {
            lang: "en",
            instruction: "shorter",
            text,
            context: &json!({}),
            attempt: 1,
        };
        a.write(model, &rewrite, job)
    }

    fn code(error: &anyhow::Error) -> Option<&'static str> {
        error.downcast_ref::<Fault>().map(|f| f.code)
    }

    /// A program whose `write` of "slow" only ends when it is cancelled, and
    /// which notes what it was asked.
    const SLOW: &str = r#"asked="$(dirname "$0")/asked"; pid="$(dirname "$0")/pid"
        [ -e "$pid" ] && kill -0 "$(cat "$pid")" 2>/dev/null && echo two >> "$asked"
        echo $$ > "$pid"; echo '{"ready":true}'
        while read -r line; do
            echo "$line" >> "$asked"
            case $line in
            *'"text":"slow"'*) read -r stop; echo "$stop" >> "$asked"; echo '{"cancelled":true}' ;;
            *'"op":"judge"'*) echo '{"command":true}' ;;
            *) echo '{"text":"New."}' ;;
            esac
        done"#;

    fn asked(script: &Path) -> Vec<String> {
        let path = script.with_file_name("asked");
        let text = std::fs::read_to_string(path).unwrap_or_default();
        text.lines().map(str::to_string).collect()
    }

    fn until(what: impl Fn() -> bool) {
        let end = Instant::now() + Duration::from_secs(5);
        while !what() {
            assert!(Instant::now() < end, "it did not happen");
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    #[test]
    fn a_cancelled_job_stops_and_the_instruction_goes_first() {
        let (assistant, script) = fake("queue", SLOW);
        // The limit would end the slow one; it has to be the cancel.
        let assistant = Arc::new(assistant);
        let long = assistant.job("text");
        let ask = |text: &'static str, job: Job| {
            let (a, model) = (assistant.clone(), script.clone());
            std::thread::spawn(move || write(&a, &model, text, &job))
        };
        let slow = ask("slow", long.clone());
        until(|| asked(&script).len() == 1);
        let queued = ask("later", assistant.job("other"));
        until(|| assistant.shared.queue().waiting.len() == 1);
        let spoken = {
            let (a, model) = (assistant.clone(), script.clone());
            std::thread::spawn(move || a.judge(&model, &DOUBT))
        };
        until(|| assistant.shared.queue().urgent.len() == 1);
        assistant.cancel("text");
        assert_eq!(code(&slow.join().unwrap().unwrap_err()), Some(CANCELLED));
        assert!(spoken.join().unwrap().unwrap());
        assert_eq!(queued.join().unwrap().unwrap(), "New.");
        let asked = asked(&script);
        assert_eq!(asked[1], r#"{"op":"cancel"}"#);
        assert!(
            asked[2].contains("judge") && asked[3].contains("later"),
            "{asked:?}"
        );
        // Nothing more is asked for a cancelled job, and the model stayed.
        let error = write(&assistant, &script, "x", &long).unwrap_err();
        assert_eq!(code(&error), Some(CANCELLED));
        assert_eq!(assistant.starts(), 1);
        assistant.quit();
        assert!(assistant.judge(&script, &DOUBT).is_err());
        remove(&script);
    }

    #[test]
    fn a_late_cancel_does_not_reach_the_next_question() {
        let (assistant, script) = fake("late", SLOW);
        let assistant = Arc::new(assistant);
        let first = assistant.job("text");
        assert_eq!(write(&assistant, &script, "x", &first).unwrap(), "New.");
        let next = {
            let (a, model, job) = (assistant.clone(), script.clone(), assistant.job("other"));
            std::thread::spawn(move || write(&a, &model, "slow", &job))
        };
        until(|| asked(&script).len() == 2);
        let line = {
            let queue = assistant.shared.queue();
            queue.running.as_ref().unwrap().line.clone().unwrap()
        };
        // Its answer came while the cancel was on its way.
        tell(&assistant.shared, &first.0, &line);
        std::thread::sleep(Duration::from_millis(100));
        assert_eq!(asked(&script).len(), 2);
        assistant.cancel("other");
        assert_eq!(code(&next.join().unwrap().unwrap_err()), Some(CANCELLED));
        assert_eq!(asked(&script).len(), 3);
        remove(&script);
    }

    #[test]
    fn the_program_is_told_the_data_folder() {
        let (assistant, script) = fake(
            "told",
            r#"echo '{"ready":true}'
            while read -r line; do echo "{\"text\":\"$VOCALINK_DATA\"}"; done"#,
        );
        assistant.keep_out_of(Path::new("/elsewhere/My Ink"));
        let told = write(&assistant, &script, "x", &assistant.job("")).unwrap();
        assert_eq!(told, "/elsewhere/My Ink");
        remove(&script);
    }

    #[test]
    fn nothing_waits_for_a_model_after_the_end() {
        let (assistant, script) = fake("ended", SLOW);
        assert!(assistant.judge(&script, &DOUBT).unwrap());
        assistant.quit();
        let (done, ended) = mpsc::channel();
        let model = script.clone();
        std::thread::spawn(move || {
            assistant.unload(&model);
            done.send(()).unwrap();
        });
        assert!(ended.recv_timeout(Duration::from_secs(5)).is_ok());
        remove(&script);
    }

    #[test]
    fn after_many_answers_the_program_is_started_anew() {
        let (_, script) = fake("fresh", SLOW);
        let limits = Limits {
            fresh: 3,
            quiet: Duration::from_millis(100),
            ..LIMITS
        };
        let assistant = Assistant::with(Some("/bin/sh".into()), limits);
        for _ in 0..3 {
            assert!(assistant.judge(&script, &DOUBT).unwrap());
        }
        assert_eq!(assistant.starts(), 1);
        std::thread::sleep(Duration::from_millis(500));
        // Ready before anybody asks, and only once.
        assert_eq!(assistant.starts(), 2);
        assert!(assistant.judge(&script, &DOUBT).unwrap());
        assert_eq!(assistant.starts(), 2);
        // Somebody who dictates without a pause does not wait for it.
        for _ in 0..3 * LATEST {
            assert!(assistant.judge(&script, &DOUBT).unwrap());
        }
        assert_eq!(assistant.starts(), 2);
        let job = assistant.job("editing");
        let edit = || assistant.ask(&script, json!({ "op": "edit" }), &job);
        let _ = edit();
        assert_eq!(assistant.starts(), 3);
        // Never two at once: each holds a model.
        assert!(!asked(&script).contains(&"two".to_string()));
        remove(&script);
    }

    #[test]
    fn the_model_is_let_go_after_a_quiet_time() {
        let (_, script) = fake("idle", SLOW);
        let limits = Limits {
            idle: Duration::from_millis(100),
            ..LIMITS
        };
        let assistant = Assistant::with(Some("/bin/sh".into()), limits);
        assert!(assistant.judge(&script, &DOUBT).unwrap());
        std::thread::sleep(Duration::from_millis(500));
        assert!(assistant.judge(&script, &DOUBT).unwrap());
        assert_eq!(assistant.starts(), 2);
        remove(&script);
    }

    #[test]
    fn a_broken_or_silent_judge_is_dropped() {
        for (name, body) in [
            ("refuses", r#"echo '{"error":"no network cut"}'; exit 1"#),
            ("dies", r#"echo '{"ready":true}'"#),
            // As macOS 27 did to helpers it did not like.
            ("vanishes", "kill -9 $$"),
            ("hangs", r#"echo '{"ready":true}'; exec sleep 20"#),
            (
                "confused",
                r#"echo '{"ready":true}'; read -r l; echo '{"error":"x"}'; read -r l"#,
            ),
        ] {
            let (assistant, script) = fake(name, body);
            let error = assistant.judge(&script, &DOUBT).unwrap_err();
            if name == "vanishes" {
                assert!(format!("{error:#}").contains("signal: 9"), "{error:#}");
            }
            // It was dropped: the next question starts another.
            let _ = assistant.judge(&script, &DOUBT);
            assert_eq!(assistant.starts(), 2, "{name}");
            remove(&script);
        }
        assert!(Assistant::new(None).judge(Path::new("m"), &DOUBT).is_err());
    }
}
