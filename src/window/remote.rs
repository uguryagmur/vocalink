//! The program's side of its window on Linux, which is a program of its own:
//! `vocalink` itself must start without WebKitGTK. When it is not there or
//! cannot make a window, the browser does.

use crate::dialogs::{Answer, Request};
use anyhow::{bail, Context, Result};
use protocol::Order;
use serde_json::Value;
use std::{
    future::Future,
    io::{BufRead, BufReader, Write},
    path::{Path, PathBuf},
    process::{Child, ChildStdin, Command, Stdio},
    sync::{mpsc, Arc, Mutex},
    time::Duration,
};

#[path = "protocol.rs"]
mod protocol;

const PROGRAM: &str = "vocalink-window";
/// A first start reads many libraries, from a slow disk perhaps.
const START: Duration = Duration::from_secs(60);

type Orders = Arc<Mutex<ChildStdin>>;

fn send(orders: &Orders, order: &Order) -> Result<()> {
    let mut line = serde_json::to_vec(order)?;
    line.push(b'\n');
    let mut to = orders.lock().unwrap_or_else(|e| e.into_inner());
    to.write_all(&line)?;
    Ok(to.flush()?)
}

pub struct Window {
    child: Child,
    orders: Orders,
    /// What it says; closed when the window is gone.
    said: mpsc::Receiver<Value>,
}

impl Window {
    /// Starts the program next to this one and waits until it can show pages.
    fn start(program: &Path, origin: &str, folder: &Path) -> Result<Window> {
        let mut child = Command::new(program)
            .arg(origin)
            .arg(folder)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()?;
        let orders = Arc::new(Mutex::new(child.stdin.take().context("no stdin")?));
        let stdout = child.stdout.take().context("no stdout")?;
        let (tx, said) = mpsc::channel();
        std::thread::spawn(move || {
            for line in BufReader::new(stdout).lines() {
                let Ok(line) = line else { break };
                // The libraries may print what they like.
                if let Ok(value @ Value::Object(_)) = serde_json::from_str(&line) {
                    if tx.send(value).is_err() {
                        break;
                    }
                }
            }
        });
        let mut window = Window {
            child,
            orders,
            said,
        };
        match window.said.recv_timeout(START) {
            Ok(hello) if hello["ready"] == true => Ok(window),
            _ => {
                let _ = window.child.kill();
                let status = window.child.wait()?;
                bail!("{PROGRAM} did not start ({status})")
            }
        }
    }

    /// The window, or `None` with the reason printed: then the browser does.
    pub fn open(origin: &str, folder: &Path, _browser: fn(&str)) -> Option<Window> {
        let screen = ["DISPLAY", "WAYLAND_DISPLAY"]
            .iter()
            .any(|v| std::env::var_os(v).is_some_and(|v| !v.is_empty()));
        let program = std::env::current_exe().ok()?.with_file_name(PROGRAM);
        if !screen || !program.is_file() {
            return None;
        }
        Window::start(&program, origin, folder)
            .map_err(|e| eprintln!("no window of its own, using the browser: {e:#}"))
            .ok()
    }

    /// Brings the window to the front, from any thread.
    pub fn shower(&self) -> Arc<dyn Fn() + Send + Sync> {
        let orders = self.orders.clone();
        Arc::new(move || {
            // Gone already: the program is about to end.
            let _ = send(&orders, &Order::Show);
        })
    }

    /// Asks the page to save and close, from any thread.
    pub fn closer(&self) -> Arc<dyn Fn() + Send + Sync> {
        let orders = self.orders.clone();
        Arc::new(move || {
            let _ = send(&orders, &Order::Close);
        })
    }

    /// Shows `url` and serves until the server stops or the window is gone,
    /// which `quit` then tells the server. Files are handed over by a second
    /// start, so nothing is ever given to the last argument.
    pub fn run(
        mut self,
        runtime: tokio::runtime::Runtime,
        server: impl Future<Output = std::io::Result<()>> + Send + 'static,
        url: String,
        dialogs: mpsc::Receiver<Request>,
        quit: impl FnOnce() + Send + 'static,
        _open: Arc<dyn Fn(Vec<PathBuf>) + Send + Sync>,
    ) -> Result<()> {
        send(&self.orders, &Order::Load { url })?;
        let (orders, said) = (self.orders.clone(), self.said);
        std::thread::spawn(move || {
            relay(dialogs, &orders, &said);
            // Nothing more will be said once the window has gone.
            for _ in said {}
            quit();
        });
        let served = runtime.block_on(server);
        end(&mut self.child, &self.orders);
        // Not dropped: that would wait for a model or a converter.
        runtime.shutdown_timeout(Duration::from_secs(2));
        Ok(served?)
    }
}

/// Lets the window leave by itself, so that it can write down its size, and
/// ends it if it does not.
fn end(child: &mut Child, orders: &Orders) {
    // Gone already, most of the time.
    let _ = send(orders, &Order::Quit);
    for _ in 0..100 {
        if !matches!(child.try_wait(), Ok(None)) {
            return;
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    let _ = child.kill();
    let _ = child.wait();
}

/// Hands dialogs to the window, one at a time, until the window is gone.
fn relay(dialogs: mpsc::Receiver<Request>, orders: &Orders, said: &mpsc::Receiver<Value>) {
    loop {
        // Looks now and then whether the window is still there.
        let request = match dialogs.recv_timeout(Duration::from_millis(200)) {
            Ok(request) => request,
            Err(mpsc::RecvTimeoutError::Timeout) => match said.try_recv() {
                Err(mpsc::TryRecvError::Disconnected) => return,
                _ => continue,
            },
            Err(mpsc::RecvTimeoutError::Disconnected) => return,
        };
        let chosen = |order| -> Result<Option<Vec<PathBuf>>> {
            send(orders, &order)?;
            let answer = said.recv().context("the window is gone")?;
            Ok(serde_json::from_value(answer["chosen"].clone())?)
        };
        match request {
            Request::Open { extensions, reply } => {
                let _ = reply.send(match chosen(Order::Open { extensions }) {
                    Ok(Some(paths)) => Answer::Chosen(paths),
                    Ok(None) => Answer::Cancelled,
                    Err(_) => Answer::Unavailable,
                });
            }
            Request::Save {
                name,
                extension,
                reply,
            } => {
                let _ = reply.send(match chosen(Order::Save { name, extension }) {
                    Ok(Some(mut paths)) if !paths.is_empty() => Answer::Chosen(paths.remove(0)),
                    Ok(_) => Answer::Cancelled,
                    Err(_) => Answer::Unavailable,
                });
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::PermissionsExt as _;

    /// A stand-in window: a shell script that speaks the protocol.
    fn fake(name: &str, body: &str) -> PathBuf {
        let dir =
            std::env::temp_dir().join(format!("vocalink-window-{}-{name}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let script = dir.join("window");
        std::fs::write(&script, format!("#!/bin/sh\n{body}\n")).unwrap();
        std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o700)).unwrap();
        script
    }

    /// Writing a script and running it can meet another test's `fork`.
    fn start(script: &Path) -> Result<Window> {
        for _ in 0..50 {
            match Window::start(script, "http://127.0.0.1:1", Path::new("/tmp")) {
                Err(e) if format!("{e:#}").contains("busy") => {
                    std::thread::sleep(Duration::from_millis(20));
                }
                done => return done,
            }
        }
        bail!("busy")
    }

    #[test]
    fn a_window_that_cannot_start_is_not_used() {
        for (name, body) in [
            ("no-library", "exit 127"),
            ("confused", "echo '{\"error\":1}'"),
        ] {
            let script = fake(name, body);
            assert!(start(&script).is_err(), "{name}");
            std::fs::remove_dir_all(script.parent().unwrap()).unwrap();
        }
    }

    #[test]
    fn the_window_shows_the_dialogs_and_its_end_is_noticed() {
        let script = fake(
            "good",
            r#"echo 'a library talks'; echo '{"ready":true}'
            read -r load
            read -r open; echo '{"chosen":["/a.txt","/b.txt"]}'
            read -r save; echo '{"chosen":null}'"#,
        );
        let window = start(&script).unwrap();
        let (dialogs, requests) = mpsc::channel();
        let (reply, opened) = mpsc::channel();
        dialogs
            .send(Request::Open {
                extensions: vec!["txt".into()],
                reply,
            })
            .unwrap();
        let (reply, saved) = mpsc::channel();
        dialogs
            .send(Request::Save {
                name: "a".into(),
                extension: "txt".into(),
                reply,
            })
            .unwrap();
        let (gone, quit) = mpsc::channel();
        let runtime = tokio::runtime::Builder::new_multi_thread()
            .enable_all()
            .build()
            .unwrap();
        // The server ends when it is told that the window has.
        let server = async move {
            tokio::task::spawn_blocking(move || quit.recv_timeout(START))
                .await?
                .map_err(std::io::Error::other)
        };
        window
            .run(
                runtime,
                server,
                "u".into(),
                requests,
                move || gone.send(()).unwrap(),
                Arc::new(|_| {}),
            )
            .unwrap();
        let files = vec![PathBuf::from("/a.txt"), PathBuf::from("/b.txt")];
        assert_eq!(opened.recv().unwrap(), Answer::Chosen(files));
        assert_eq!(saved.recv().unwrap(), Answer::Cancelled);
        std::fs::remove_dir_all(script.parent().unwrap()).unwrap();
    }

    #[test]
    fn a_window_is_asked_to_leave_when_the_program_ends() {
        let script = fake(
            "asked",
            r#"echo '{"ready":true}'; read -r load; read -r quit; echo "$quit" > "$0.said""#,
        );
        let window = start(&script).unwrap();
        let runtime = tokio::runtime::Runtime::new().unwrap();
        let (_dialogs, requests) = mpsc::channel();
        let server = async { Ok(()) };
        window
            .run(
                runtime,
                server,
                "u".into(),
                requests,
                || {},
                Arc::new(|_| {}),
            )
            .unwrap();
        let said = std::fs::read_to_string(script.with_extension("said")).unwrap();
        assert_eq!(said.trim(), r#"{"op":"quit"}"#);
        std::fs::remove_dir_all(script.parent().unwrap()).unwrap();
    }
}
