//! The window of VocalInk on Linux. `vocalink` starts it and tells it what to
//! show over stdin (`src/window/protocol.rs`); it is of no use on its own.

#[cfg(target_os = "linux")]
use vocalink::dialogs;

#[cfg(target_os = "linux")]
#[path = "../window/protocol.rs"]
mod protocol;
#[cfg(target_os = "linux")]
#[path = "../window.rs"]
mod window;

#[cfg(target_os = "linux")]
fn main() -> anyhow::Result<()> {
    linux::run()
}

#[cfg(not(target_os = "linux"))]
fn main() {
    eprintln!("only for Linux; elsewhere the window is part of vocalink");
}

#[cfg(target_os = "linux")]
mod linux {
    use crate::{
        dialogs::{Answer, Request},
        protocol::Order,
        window::{self, Signal, Window},
    };
    use anyhow::{Context, Result};
    use std::{io::BufRead, path::Path, path::PathBuf, sync::mpsc};
    use tao::event_loop::EventLoopProxy;

    fn browser(url: &str) {
        if let Err(e) = std::process::Command::new("xdg-open").arg(url).spawn() {
            eprintln!("cannot open {url}: {e}");
        }
    }

    pub fn run() -> Result<()> {
        let mut args = std::env::args_os().skip(1);
        let usage = "started by vocalink only: vocalink-window ORIGIN FOLDER";
        let origin = args.next().context(usage)?;
        let folder = args.next().context(usage)?;
        let origin = origin.to_str().context(usage)?;
        let window = Window::create(origin, Some(Path::new(&folder)), browser)?;
        println!("{}", serde_json::json!({ "ready": true }));
        let proxy = window.proxy();
        std::thread::spawn(move || obey(&proxy));
        let proxy = window.proxy();
        std::thread::spawn(move || close_when_terminated(&proxy));
        window.show_until_closed(window::show_dialog, |_| {})
    }

    /// Logging out ends every program: the page saves first, rather than die
    /// with the window.
    fn close_when_terminated(proxy: &EventLoopProxy<Signal>) {
        use tokio::signal::unix::{signal, SignalKind};
        let Ok(runtime) = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
        else {
            return;
        };
        runtime.block_on(async {
            let Ok(mut term) = signal(SignalKind::terminate()) else {
                return;
            };
            while term.recv().await.is_some() {
                if proxy.send_event(Signal::Close).is_err() {
                    return;
                }
            }
        });
    }

    /// Passes the orders on to the window, and its answers back. Ends the window
    /// when the program is gone.
    fn obey(proxy: &EventLoopProxy<Signal>) {
        for line in std::io::stdin().lock().lines() {
            let Ok(line) = line else { break };
            let Ok(order) = serde_json::from_str(&line) else {
                continue;
            };
            let signal = match order {
                Order::Load { url } => Signal::Load(url),
                Order::Show => Signal::Show,
                Order::Close => Signal::Close,
                Order::Quit => Signal::Exit,
                Order::Open { extensions } => {
                    let (reply, answer) = mpsc::channel();
                    ask(proxy, Request::Open { extensions, reply });
                    say(answer.recv().ok());
                    continue;
                }
                Order::Save { name, extension } => {
                    let (reply, answer) = mpsc::channel();
                    let request = Request::Save {
                        name,
                        extension,
                        reply,
                    };
                    ask(proxy, request);
                    say(answer.recv().ok().map(|a| match a {
                        Answer::Chosen(path) => Answer::Chosen(vec![path]),
                        Answer::Cancelled => Answer::Cancelled,
                        Answer::Unavailable => Answer::Unavailable,
                    }));
                    continue;
                }
            };
            if proxy.send_event(signal).is_err() {
                return;
            }
        }
        let _ = proxy.send_event(Signal::Exit);
    }

    fn ask(proxy: &EventLoopProxy<Signal>, request: Request) {
        let _ = proxy.send_event(Signal::Dialog(request));
    }

    fn say(answer: Option<Answer<Vec<PathBuf>>>) {
        println!("{}", said(answer));
    }

    /// A name that is not text is given as near as it goes: the program then
    /// says which file it cannot read.
    fn said(answer: Option<Answer<Vec<PathBuf>>>) -> serde_json::Value {
        let chosen = match answer {
            Some(Answer::Chosen(paths)) => Some(
                paths
                    .iter()
                    .map(|p| p.to_string_lossy().into_owned())
                    .collect::<Vec<_>>(),
            ),
            _ => None,
        };
        serde_json::json!({ "chosen": chosen })
    }

    #[cfg(test)]
    mod tests {
        use super::*;
        use std::os::unix::ffi::OsStringExt as _;

        #[test]
        fn a_file_name_that_is_not_text_does_not_stop_the_window() {
            let name = std::ffi::OsString::from_vec(b"/b\xff.txt".to_vec());
            let answer = said(Some(Answer::Chosen(vec![name.into()])));
            assert_eq!(answer["chosen"][0], "/b\u{fffd}.txt");
        }
    }
}
