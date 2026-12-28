//! The computer's own "open" and "save as" dialogs.
//!
//! Linux has no dialog of its own that a program could call, so `zenity` or
//! `kdialog` is run. On a Mac the panels belong to the window's thread: a request
//! is sent there and the answer comes back over a channel.

use crate::worker;
use std::{
    path::PathBuf,
    process::Command,
    sync::{mpsc, Mutex},
};

/// What the user did with a dialog.
#[derive(Debug, Clone, PartialEq)]
pub enum Answer<T> {
    Chosen(T),
    Cancelled,
    /// This computer has no dialog we can show: the page then uses its own way.
    Unavailable,
}

pub trait Dialogs: Send + Sync {
    /// `extensions` without the dot. May block for as long as the user thinks.
    fn open(&self, extensions: &[&str]) -> Answer<Vec<PathBuf>>;
    /// `name` is the suggested file name, or a whole path to start from.
    fn save(&self, name: &str, extension: &str) -> Answer<PathBuf>;
}

/// For computers without a dialog program.
pub struct None;

impl Dialogs for None {
    fn open(&self, _: &[&str]) -> Answer<Vec<PathBuf>> {
        Answer::Unavailable
    }
    fn save(&self, _: &str, _: &str) -> Answer<PathBuf> {
        Answer::Unavailable
    }
}

/// `zenity`, or else `kdialog`.
pub struct Programs;

/// `*.md *.MD …`: the programs tell capitals apart.
fn patterns(extensions: &[&str]) -> String {
    let both: Vec<String> = extensions
        .iter()
        .flat_map(|e| [format!("*.{e}"), format!("*.{}", e.to_uppercase())])
        .collect();
    both.join(" ")
}

/// What the program printed, one path per line.
fn ask(command: &mut Command) -> Answer<Vec<PathBuf>> {
    let out = match command.output() {
        Ok(out) => out,
        Err(e) => {
            eprintln!("cannot show a dialog: {e}");
            return Answer::Unavailable;
        }
    };
    let paths: Vec<PathBuf> = String::from_utf8_lossy(&out.stdout)
        .lines()
        .filter(|l| !l.is_empty())
        .map(PathBuf::from)
        .collect();
    match out.status.code() {
        Some(0) if !paths.is_empty() => Answer::Chosen(paths),
        Some(0 | 1) => Answer::Cancelled,
        _ => Answer::Unavailable,
    }
}

/// Without a screen the programs fail in the same way as when cancelled.
fn screen() -> bool {
    ["DISPLAY", "WAYLAND_DISPLAY"]
        .iter()
        .any(|v| std::env::var_os(v).is_some_and(|v| !v.is_empty()))
}

/// Where a dialog starts: the home folder, unless `name` says otherwise.
fn start(name: &str) -> PathBuf {
    PathBuf::from(std::env::var_os("HOME").unwrap_or_default()).join(name)
}

fn first(answer: Answer<Vec<PathBuf>>) -> Answer<PathBuf> {
    match answer {
        Answer::Chosen(mut paths) => Answer::Chosen(paths.swap_remove(0)),
        Answer::Cancelled => Answer::Cancelled,
        Answer::Unavailable => Answer::Unavailable,
    }
}

impl Dialogs for Programs {
    fn open(&self, extensions: &[&str]) -> Answer<Vec<PathBuf>> {
        if !screen() {
            return Answer::Unavailable;
        }
        if let Some(zenity) = worker::program("zenity") {
            ask(Command::new(zenity)
                .args(["--file-selection", "--multiple", "--separator=\n"])
                .arg(format!("--filename={}", start("").display()))
                .arg(format!(
                    "--file-filter=Documents | {}",
                    patterns(extensions)
                ))
                .arg("--file-filter=All files | *"))
        } else if let Some(kdialog) = worker::program("kdialog") {
            ask(Command::new(kdialog)
                .arg("--getopenfilename")
                .arg(start(""))
                .arg(format!("{}|Documents", patterns(extensions)))
                .args(["--multiple", "--separate-output"]))
        } else {
            Answer::Unavailable
        }
    }

    fn save(&self, name: &str, extension: &str) -> Answer<PathBuf> {
        if !screen() {
            return Answer::Unavailable;
        }
        first(if let Some(zenity) = worker::program("zenity") {
            ask(Command::new(zenity)
                .args(["--file-selection", "--save", "--confirm-overwrite"])
                .arg(format!("--filename={}", start(name).display())))
        } else if let Some(kdialog) = worker::program("kdialog") {
            ask(Command::new(kdialog)
                .arg("--getsavefilename")
                .arg(start(name))
                .arg(patterns(&[extension])))
        } else {
            Answer::Unavailable
        })
    }
}

/// One dialog for the window to show, and where its answer goes.
pub enum Request {
    Open {
        extensions: Vec<String>,
        reply: mpsc::Sender<Answer<Vec<PathBuf>>>,
    },
    Save {
        name: String,
        extension: String,
        reply: mpsc::Sender<Answer<PathBuf>>,
    },
}

/// Dialogs shown by the program's own window.
pub struct Window(Mutex<mpsc::Sender<Request>>);

impl Window {
    pub fn new() -> (Window, mpsc::Receiver<Request>) {
        let (tx, rx) = mpsc::channel();
        (Window(Mutex::new(tx)), rx)
    }

    fn ask<T>(&self, request: impl FnOnce(mpsc::Sender<Answer<T>>) -> Request) -> Answer<T> {
        let (reply, answer) = mpsc::channel();
        let sender = self.0.lock().unwrap_or_else(|e| e.into_inner()).clone();
        if sender.send(request(reply)).is_err() {
            return Answer::Unavailable;
        }
        answer.recv().unwrap_or(Answer::Unavailable)
    }
}

impl Dialogs for Window {
    fn open(&self, extensions: &[&str]) -> Answer<Vec<PathBuf>> {
        let extensions = extensions.iter().map(|e| e.to_string()).collect();
        self.ask(|reply| Request::Open { extensions, reply })
    }

    fn save(&self, name: &str, extension: &str) -> Answer<PathBuf> {
        let (name, extension) = (name.to_string(), extension.to_string());
        self.ask(|reply| Request::Save {
            name,
            extension,
            reply,
        })
    }
}
