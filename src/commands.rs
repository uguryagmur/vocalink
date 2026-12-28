//! Spoken commands ("begin quote", "new paragraph") turned into punctuation.
//! The words of the story are never written by a model: rules do the editing,
//! and a small model is only asked whether a doubtful phrase was meant.
//!
//! STUB: the command engine work package replaces this file.

/// A phrase that could be a command or part of the story.
pub struct Doubt<'a> {
    pub lang: &'a str,
    pub before: &'a str,
    pub phrase: &'a str,
    pub after: &'a str,
    /// What the phrase would turn into, for example "comma".
    pub meaning: &'static str,
}

#[derive(Debug, PartialEq)]
pub enum Outcome {
    /// Text to insert: '\n' is a line break, '\u{2029}' a paragraph break.
    Text(String),
    /// "Scratch that": take back the passage inserted last.
    Undo,
}

/// `quote_open` says whether a quotation is still open before this passage.
/// `judge` answers whether a doubtful phrase was meant as a command, or `None`
/// when no model can tell.
pub fn apply(
    text: &str,
    _lang: &str,
    _quote_open: bool,
    _judge: &mut dyn FnMut(&Doubt<'_>) -> Option<bool>,
) -> Outcome {
    Outcome::Text(text.to_string())
}
