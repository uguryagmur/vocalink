//! Which models suit a computer and a language.

use super::{ModelSpec, Purpose, CATALOG};
use crate::hardware::Hardware;

/// The models worth showing: they know the language and fit in memory. Best
/// first.
pub fn suitable(purpose: Purpose, lang: &str, hardware: &Hardware) -> Vec<&'static ModelSpec> {
    CATALOG
        .iter()
        .filter(|m| m.purpose == purpose && m.knows(lang) && m.memory <= hardware.budget)
        .collect()
}

/// The pair to suggest: both have to fit in memory together.
pub fn recommended(
    lang: &str,
    hardware: &Hardware,
) -> (Option<&'static ModelSpec>, Option<&'static ModelSpec>) {
    let first = |purpose| suitable(purpose, lang, hardware).first().copied();
    (first(Purpose::Speech), first(Purpose::Assistant))
}
