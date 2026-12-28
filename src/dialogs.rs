//! The computer's own "open" and "save as" dialogs.

use std::path::PathBuf;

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
