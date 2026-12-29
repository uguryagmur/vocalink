//! Errors the page has to tell apart. Everything else is a plain message.

use std::io::{self, ErrorKind};
use tokio::task::JoinError;

/// Travels inside an `anyhow::Error`; the server turns it into
/// `{"error": message, "code": code}` with the HTTP status that fits.
#[derive(Debug, Clone, PartialEq)]
pub struct Fault {
    pub code: &'static str,
    pub message: String,
}

/// The network switch is off and this was not allowed once either.
pub const OFFLINE: &str = "offline";
/// Based on an older revision than the stored one.
pub const CONFLICT: &str = "conflict";
/// Another program changed the file since it was opened or saved.
pub const CHANGED_ON_DISK: &str = "changed_on_disk";
/// Saving a document that has no file yet.
pub const NO_FILE: &str = "no_file";

impl Fault {
    pub fn new(code: &'static str, message: impl Into<String>) -> Fault {
        Fault {
            code,
            message: message.into(),
        }
    }

    pub fn status(&self) -> u16 {
        match self.code {
            OFFLINE => 403,
            CONFLICT | CHANGED_ON_DISK => 409,
            INTERNAL => 500,
            _ => 400,
        }
    }
}

impl std::fmt::Display for Fault {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        f.write_str(&self.message)
    }
}

impl std::error::Error for Fault {}

/// Something is wrong with this program, not with what was asked.
pub const INTERNAL: &str = "internal";
pub const BROKEN: &str = "something went wrong in VocalInk; close it, open it again and try again";

/// What the system says about a full disk or a locked folder, as a sentence
/// that says what to do, and nothing of what a panic says. Everything else stays
/// as it is.
pub fn plain(error: anyhow::Error) -> anyhow::Error {
    if error.chain().any(|e| e.is::<JoinError>()) {
        // A panic, whose message may quote the text. The place was printed
        // when it happened (`quiet_panics`).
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

/// A mistake in the code is told by its place only: the message may quote the
/// text, and the log may be sent to others. RUST_BACKTRACE=1 tells all.
pub fn quiet_panics() {
    if std::env::var_os("RUST_BACKTRACE").is_some() {
        return;
    }
    std::panic::set_hook(Box::new(|info| match info.location() {
        Some(at) => eprintln!("a mistake in VocalInk at {at}"),
        None => eprintln!("a mistake in VocalInk"),
    }));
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
            quiet_panics();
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
