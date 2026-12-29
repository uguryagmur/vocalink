//! Errors the page has to tell apart. Everything else is a plain message.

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
            "internal" => 500,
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
