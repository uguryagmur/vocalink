//! The AI child processes. The server loads no model itself: speech runs in
//! `vocalink stt-worker`, which cuts itself off from the network first. One
//! JSON object per line goes each way.

use crate::speech::stt::{self, Detector, Engine};
use anyhow::{anyhow, bail, Context, Result};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::{
    ffi::OsStr,
    io::{BufRead, BufReader, Write},
    path::{Path, PathBuf},
    process::{Child, ChildStdin, Command, Stdio},
    sync::{
        atomic::{AtomicBool, Ordering},
        mpsc, Arc, Mutex, MutexGuard,
    },
    time::{Duration, Instant},
};

/// For a helper that is given the manuscript or her voice but cannot cut itself
/// off: it is started without network, and not at all if that fails.
pub fn offline_command(program: impl AsRef<OsStr>) -> Command {
    // Windows has no way to do that for a program of others: none is started.
    #[cfg(windows)]
    {
        let _ = program;
        Command::new("")
    }
    #[cfg(target_os = "macos")]
    {
        use std::os::unix::ffi::OsStrExt as _;
        let mut cmd = Command::new("/usr/bin/sandbox-exec");
        cmd.arg("-p")
            .arg(OsStr::from_bytes(crate::sandbox::NO_NETWORK.to_bytes()))
            .arg(program);
        cmd
    }
    #[cfg(not(any(target_os = "macos", windows)))]
    {
        let mut cmd = Command::new(program);
        // A document may name pictures on the internet, and LibreOffice would
        // fetch them.
        #[cfg(target_os = "linux")]
        // SAFETY: runs in the new process before the program does. It allocates,
        // which glibc allows after `fork`, and touches no lock of ours.
        unsafe {
            std::os::unix::process::CommandExt::pre_exec(&mut cmd, || {
                crate::sandbox::cut_internet().map_err(std::io::Error::other)
            });
        }
        cmd
    }
}

/// Like `offline_command`, for a program that is given a document it may have
/// been attacked with (LibreOffice). On Linux it also sees only the system, its
/// own folder and `scratch`, the one place it can write; `HOME` and `TMPDIR` are
/// inside. An installation that does not start like that (Snap, Flatpak) keeps
/// the limits of `offline_command`, rather than no file opening at all.
pub fn offline_command_in(program: impl AsRef<OsStr>, scratch: &Path) -> Command {
    #[cfg(target_os = "linux")]
    if let Some(command) = confine::command(program.as_ref(), scratch) {
        return command;
    }
    #[cfg(not(target_os = "linux"))]
    let _ = scratch;
    offline_command(program)
}

#[cfg(target_os = "linux")]
mod confine {
    use super::*;
    use crate::sandbox::linux::{self, Access};
    use std::{collections::HashMap, os::unix::process::CommandExt as _, sync::Mutex};

    /// Longer than the first start of a large program on a slow computer.
    const TRIAL: Duration = Duration::from_secs(90);

    pub fn command(program: &OsStr, scratch: &Path) -> Option<Command> {
        // Per program, so that one start in a run of the app pays for the trial.
        static STARTS: Mutex<Option<HashMap<PathBuf, bool>>> = Mutex::new(None);
        let mut starts = STARTS.lock().unwrap_or_else(|e| e.into_inner());
        let starts = starts.get_or_insert_default();
        let works = *starts.entry(program.into()).or_insert_with(|| {
            if linux::version() == 0 {
                eprintln!("this Linux has no Landlock: converters can open your files");
                return false;
            }
            let office = Path::new(program)
                .file_name()
                .is_some_and(|n| n.to_string_lossy().contains("office"));
            let works = !office || converts(program, scratch);
            if !works {
                eprintln!(
                    "{} does not start shut in: it can open your files, but not reach the internet",
                    Path::new(program).display()
                );
            }
            works
        });
        works.then(|| shut_in(program, scratch)).flatten()
    }

    fn shut_in(program: &OsStr, scratch: &Path) -> Option<Command> {
        let scratch = scratch.canonicalize().ok()?;
        let (home, tmp) = (scratch.join("home"), scratch.join("tmp"));
        for folder in [&home, &tmp] {
            std::fs::create_dir_all(folder).ok()?;
        }
        let mut rules: Vec<_> = linux::SYSTEM
            .iter()
            .map(|p| (PathBuf::from(p), Access::Run))
            .collect();
        rules.extend(own_folder(Path::new(program)).map(|p| (p, Access::Run)));
        rules.extend(["/dev/null", "/dev/urandom"].map(|p| (p.into(), Access::Device)));
        // LibreOffice makes the socket it talks to itself through in /tmp,
        // and nowhere else.
        rules.push(("/tmp".into(), Access::Socket));
        rules.push((scratch, Access::Write));
        let mut command = offline_command(program);
        command
            .env("HOME", home)
            .env("TMPDIR", tmp)
            .env_remove("XDG_CONFIG_HOME")
            .env_remove("XDG_CACHE_HOME")
            .env_remove("XDG_DATA_HOME")
            .env_remove("XDG_RUNTIME_DIR")
            .env_remove("DBUS_SESSION_BUS_ADDRESS");
        // SAFETY: as in `offline_command`; the new process has one thread.
        unsafe {
            command.pre_exec(move || {
                linux::restrict(&rules)
                    .map(drop)
                    .map_err(std::io::Error::other)
            });
        }
        Some(command)
    }

    /// The folder of an installation outside the system's folders, such as
    /// `/opt/libreoffice25.2`; never the home folder or everything.
    fn own_folder(program: &Path) -> Option<PathBuf> {
        let real = program.canonicalize().ok()?;
        let mut folder = real.parent()?;
        if folder.ends_with("program") {
            folder = folder.parent()?;
        }
        let home = std::env::var_os("HOME").map(PathBuf::from);
        let too_much = folder.parent().is_none() || home.is_some_and(|h| h.starts_with(folder));
        (!too_much).then(|| folder.into())
    }

    /// Whether LibreOffice, shut in, turns a small page into a document.
    fn converts(program: &OsStr, scratch: &Path) -> bool {
        let trial = scratch.join("trial");
        let works = || -> Option<bool> {
            std::fs::create_dir_all(&trial).ok()?;
            std::fs::write(trial.join("in.html"), "<p>trial</p>").ok()?;
            let mut command = shut_in(program, &trial)?;
            // A scratch folder of ours has nothing to escape; if the system's
            // folder for them does, the trial fails.
            let mut profile = std::ffi::OsString::from("-env:UserInstallation=file://");
            profile.push(trial.join("profile"));
            command
                .arg(profile)
                .args(["--headless", "--norestore", "--convert-to", "odt"])
                .arg("--outdir")
                .arg(&trial)
                .arg(trial.join("in.html"))
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .process_group(0);
            let mut child = command.spawn().ok()?;
            let start = Instant::now();
            while child.try_wait().ok()?.is_none() {
                if start.elapsed() > TRIAL {
                    // SAFETY: `kill` takes no pointers; the group is our child's.
                    unsafe { libc::kill(-(child.id() as i32), libc::SIGKILL) };
                    let _ = child.wait();
                    return None;
                }
                std::thread::sleep(Duration::from_millis(20));
            }
            Some(trial.join("in.odt").is_file())
        };
        let works = works() == Some(true);
        let _ = std::fs::remove_dir_all(&trial);
        works
    }
}

/// Where an installed program is, by the `PATH`.
pub fn program(name: &str) -> Option<PathBuf> {
    let name = format!("{name}{}", std::env::consts::EXE_SUFFIX);
    std::env::split_paths(&std::env::var_os("PATH")?)
        .map(|dir| dir.join(&name))
        .find(|path| path.is_file())
}

/// The way into a running child, for a thread that interrupts it while another
/// one waits for its answer. A child that is gone makes writing an error.
#[derive(Clone)]
pub struct Line(Arc<Mutex<ChildStdin>>);

impl Line {
    /// Held only while writing, so that lines stay whole and in order.
    pub fn lock(&self) -> MutexGuard<'_, ChildStdin> {
        self.0.lock().unwrap_or_else(|e| e.into_inner())
    }
}

/// A running child that is asked one thing at a time. Dropping it kills it.
pub struct Helper {
    child: Child,
    stdin: Line,
    lines: mpsc::Receiver<String>,
}

impl Helper {
    /// Starts the program and waits until it says `{"ready":true}`.
    pub fn start(command: &mut Command, timeout: Duration) -> Result<Helper> {
        let mut child = command
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()?;
        // Elsewhere a helper notices that its pipe has closed.
        #[cfg(windows)]
        crate::sandbox::tie_to_us(&child);
        let stdin = child.stdin.take().context("no stdin")?;
        let stdout = child.stdout.take().context("no stdout")?;
        let (tx, lines) = mpsc::channel();
        std::thread::spawn(move || {
            for line in BufReader::new(stdout).lines() {
                let Ok(line) = line else { break };
                if tx.send(line).is_err() {
                    break;
                }
            }
        });
        let mut helper = Helper {
            child,
            stdin: Line(Arc::new(Mutex::new(stdin))),
            lines,
        };
        let hello = helper.receive(timeout).map_err(|e| helper.explain(e))?;
        if hello["ready"] != true {
            bail!("{}", hello["error"].as_str().unwrap_or("it did not start"));
        }
        Ok(helper)
    }

    /// Adds how the program ended, such as "signal: 9", when it is gone: that
    /// is what tells a crash from a refusal by the operating system.
    fn explain(&mut self, error: anyhow::Error) -> anyhow::Error {
        // Its output closes a moment before the system reports its end.
        for _ in 0..20 {
            match self.child.try_wait() {
                Ok(Some(status)) => return anyhow!("{error} ({status})"),
                Ok(None) => std::thread::sleep(Duration::from_millis(10)),
                Err(_) => break,
            }
        }
        error
    }

    pub fn alive(&mut self) -> bool {
        matches!(self.child.try_wait(), Ok(None))
    }

    /// The next JSON line; anything else a library prints is passed over.
    fn receive(&mut self, timeout: Duration) -> Result<Value> {
        let end = Instant::now() + timeout;
        loop {
            let left = end.saturating_duration_since(Instant::now());
            let line = self.lines.recv_timeout(left).map_err(|e| match e {
                mpsc::RecvTimeoutError::Timeout => anyhow!("it did not answer in time"),
                mpsc::RecvTimeoutError::Disconnected => anyhow!("it stopped"),
            })?;
            if let Ok(value @ Value::Object(_)) = serde_json::from_str(&line) {
                return Ok(value);
            }
        }
    }

    pub fn ask(&mut self, request: &impl Serialize, timeout: Duration) -> Result<Value> {
        let mut line = serde_json::to_vec(request)?;
        line.push(b'\n');
        {
            let mut stdin = self.stdin.lock();
            stdin.write_all(&line)?;
            stdin.flush()?;
        }
        self.answer(timeout)
    }

    /// For writing to it from another thread, or before waiting.
    pub fn line(&self) -> Line {
        self.stdin.clone()
    }

    /// The answer to what was written through [`Helper::line`].
    pub fn answer(&mut self, timeout: Duration) -> Result<Value> {
        self.receive(timeout)
    }
}

impl Drop for Helper {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

#[derive(Serialize, Deserialize)]
#[serde(tag = "op", rename_all = "lowercase")]
enum Request {
    /// Is there speech in the recording?
    Detect { wav: PathBuf },
    Transcribe {
        wav: PathBuf,
        model: PathBuf,
        lang: String,
        names: Vec<String>,
    },
    /// Forget this model if it is loaded.
    Unload { model: PathBuf },
}

/// How long a worker whose app is gone may still work on its passage.
const EXIT_GRACE: Duration = Duration::from_secs(5);
const START_TIMEOUT: Duration = Duration::from_secs(60);
/// Loading a large model and a long passage on a slow computer, with room.
const JOB_TIMEOUT: Duration = Duration::from_secs(600);

struct Job {
    request: Request,
    reply: tokio::sync::oneshot::Sender<Result<Value>>,
}

/// After so many passages the speech worker is started anew, when somebody comes
/// back from a pause of this length. Every passage is written down on its own and
/// nothing is carried over; this makes sure of it, however long the day.
const FRESH: usize = 300;
const PAUSE: Duration = Duration::from_secs(60);

#[derive(Default)]
struct Age {
    passages: usize,
    last: Option<Instant>,
}

impl Age {
    /// Counts a passage; `true`: it should meet a new worker.
    fn count(&mut self, now: Instant) -> bool {
        let paused = self.last.is_some_and(|last| now - last >= PAUSE);
        let old = self.passages >= FRESH && paused;
        self.passages = if old { 1 } else { self.passages + 1 };
        self.last = Some(now);
        old
    }
}

/// The server's side of the speech worker. It is started for the first job,
/// keeps its model loaded and takes jobs in the order they arrive.
pub struct Stt {
    tx: mpsc::Sender<Job>,
}

impl Stt {
    pub fn start(models: PathBuf) -> Stt {
        let (tx, rx) = mpsc::channel::<Job>();
        std::thread::spawn(move || {
            let mut worker = None;
            let mut age = Age::default();
            for job in rx {
                let passage = matches!(job.request, Request::Transcribe { .. });
                if passage && age.count(Instant::now()) {
                    worker = None;
                }
                let result = dispatch(&mut worker, &models, &job.request);
                let _ = job.reply.send(result);
            }
        });
        Stt { tx }
    }

    async fn send(&self, request: Request) -> Result<Value> {
        let (reply, result) = tokio::sync::oneshot::channel();
        self.tx
            .send(Job { request, reply })
            .map_err(|_| anyhow!("the speech engine stopped"))?;
        result.await.context("the speech engine crashed")?
    }

    pub async fn has_speech(&self, wav: PathBuf) -> Result<bool> {
        let reply = self.send(Request::Detect { wav }).await?;
        reply["speech"].as_bool().context("no answer")
    }

    /// Empty when there is no speech in the recording.
    pub async fn transcribe(
        &self,
        model: PathBuf,
        wav: PathBuf,
        lang: String,
        names: Vec<String>,
    ) -> Result<String> {
        let request = Request::Transcribe {
            wav,
            model,
            lang,
            names,
        };
        let reply = self.send(request).await?;
        Ok(reply["text"].as_str().context("no answer")?.to_string())
    }

    pub async fn unload(&self, model: PathBuf) -> Result<()> {
        self.send(Request::Unload { model }).await?;
        Ok(())
    }
}

fn dispatch(worker: &mut Option<Helper>, models: &Path, request: &Request) -> Result<Value> {
    // One that died while idle is replaced without bothering her.
    if worker.as_mut().is_some_and(|w| !w.alive()) {
        *worker = None;
    }
    if worker.is_none() {
        if matches!(request, Request::Unload { .. }) {
            return Ok(json!({}));
        }
        let mut command = Command::new(own_program(std::env::current_exe()?));
        command.arg("stt-worker").arg("--models").arg(models);
        // The worker can write nothing, so the detector is put there for it.
        if let Err(e) = stt::place_detector(models) {
            eprintln!("cannot write the speech detector: {e:#}");
        }
        // All it may read of the user's besides the models.
        if let Request::Detect { wav } | Request::Transcribe { wav, .. } = request {
            command.env(crate::sandbox::RECORDINGS, recordings(wav));
        }
        *worker = Some(
            Helper::start(&mut command, START_TIMEOUT).context("cannot start the speech engine")?,
        );
    }
    let helper = worker.as_mut().context("no speech engine")?;
    // In its container it may read only what it is shown.
    #[cfg(windows)]
    match request {
        Request::Detect { wav } => crate::sandbox::allow_read(wav)?,
        Request::Transcribe { wav, model, .. } => {
            crate::sandbox::allow_read(wav)?;
            crate::sandbox::allow_read(model)?;
        }
        Request::Unload { .. } => {}
    }
    match helper.ask(request, JOB_TIMEOUT) {
        Ok(reply) => match reply["error"].as_str() {
            Some(e) => bail!("{e}"),
            None => Ok(reply),
        },
        Err(e) => {
            *worker = None;
            Err(e.context("the speech engine crashed, please try again"))
        }
    }
}

/// The folder of all recordings (`audio/DOCUMENT/N.wav`), or else the folder of
/// this one.
fn recordings(wav: &Path) -> &Path {
    let folder = wav.parent().unwrap_or(wav);
    folder
        .parent()
        .filter(|p| p.ends_with("audio"))
        .unwrap_or(folder)
}

/// This program, to start it again. An update while it runs takes its file away
/// (Linux then calls it "… (deleted)"); the running one is still in `/proc`.
fn own_program(path: PathBuf) -> PathBuf {
    match cfg!(target_os = "linux") && !path.exists() {
        true => "/proc/self/exe".into(),
        false => path,
    }
}

/// The child's side. The caller has already cut the network.
pub fn serve(models: &Path) -> Result<()> {
    // Read on a thread of its own: when the app goes away its end of the pipe
    // closes, and this process ends soon, even in the middle of a passage. The
    // model is freed first: ggml's Metal backend can crash at exit otherwise.
    let (tx, rx) = mpsc::channel();
    let gone = Arc::new(AtomicBool::new(false));
    let closed = gone.clone();
    std::thread::spawn(move || {
        for line in std::io::stdin().lock().lines() {
            let Ok(line) = line else { break };
            if tx.send(line).is_err() {
                break;
            }
        }
        closed.store(true, Ordering::Relaxed);
        drop(tx);
        // Time to finish the job in hand and free the model; if this thread is
        // still here afterwards, leave without running any exit code.
        std::thread::sleep(EXIT_GRACE);
        abandon();
    });
    let mut out = std::io::stdout();
    let mut detector = match Detector::load(models) {
        Ok(d) => d,
        Err(e) => {
            writeln!(out, "{}", json!({ "error": format!("{e:#}") }))?;
            return Err(e);
        }
    };
    writeln!(out, "{}", json!({ "ready": true }))?;
    let mut engine = Engine::default();
    for line in rx {
        if gone.load(Ordering::Relaxed) {
            break;
        }
        let reply = answer(&mut detector, &mut engine, &line)
            .unwrap_or_else(|e| json!({ "error": format!("{e:#}") }));
        writeln!(out, "{reply}")?;
        out.flush()?;
    }
    drop(engine);
    drop(detector);
    Ok(())
}

/// Ends the process at once, skipping the libraries' exit destructors.
fn abandon() -> ! {
    extern "C" {
        fn _exit(status: std::ffi::c_int) -> !;
    }
    // SAFETY: `_exit` takes no pointers and only ends the process.
    unsafe { _exit(0) }
}

fn answer(detector: &mut Detector, engine: &mut Engine, line: &str) -> Result<Value> {
    let read = |wav: &Path| stt::decode_wav(&std::fs::read(wav)?);
    Ok(match serde_json::from_str(line)? {
        Request::Detect { wav } => json!({ "speech": detector.has_speech(&read(&wav)?)? }),
        Request::Transcribe {
            wav,
            model,
            lang,
            names,
        } => {
            let pcm = read(&wav)?;
            let text = if detector.has_speech(&pcm)? {
                engine.run(&model, &pcm, &lang, &names)?
            } else {
                String::new()
            };
            json!({ "text": text })
        }
        Request::Unload { model } => {
            engine.unload(&model);
            json!({})
        }
    })
}

#[cfg(all(test, target_os = "linux"))]
mod tests {
    use super::*;

    #[test]
    fn an_update_does_not_take_the_program_away() {
        let here = std::env::current_exe().unwrap();
        assert_eq!(own_program(here.clone()), here);
        let gone = own_program("/usr/lib/vocalink/vocalink (deleted)".into());
        assert!(Command::new(gone)
            .arg("--list")
            .output()
            .unwrap()
            .status
            .success());
    }

    #[test]
    fn the_speech_worker_is_renewed_after_a_long_day_and_in_a_pause() {
        let mut age = Age::default();
        let mut now = Instant::now();
        for _ in 0..FRESH + 50 {
            assert!(!age.count(now));
            now += Duration::from_secs(5);
        }
        now += PAUSE;
        assert!(age.count(now));
        now += PAUSE;
        assert!(!age.count(now));
    }

    #[test]
    fn an_offline_program_cannot_connect() {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let connect = format!("exec 3<>/dev/tcp/127.0.0.1/{port}");
        let works = |mut c: Command| c.args(["-c", &connect]).output().unwrap().status.success();
        assert!(works(Command::new("bash")));
        assert!(!works(offline_command("bash")));
    }
}
