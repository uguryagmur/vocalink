//! How many tokens a language model is given at once (`--context` of the
//! assistant), and what more of them costs.

use super::{
    fit::{self, Fit},
    ModelSpec,
};
use crate::hardware::{self, Hardware};
use std::{collections::BTreeMap, path::Path, sync::Mutex};

/// The least, and what the memory in the catalog was measured with.
pub const BASE: u32 = 4096;
/// What the user can choose from.
pub const CHOICES: [u32; 4] = [BASE, 8192, 16384, 32768];
/// Given unless memory is short.
const USUAL: u32 = 8192;
/// Below this size of computer memory is short.
const SHORT_GB: u64 = 16;

/// What the user chose, by model id; the settings keep it.
static CHOSEN: Mutex<BTreeMap<String, u32>> = Mutex::new(BTreeMap::new());

pub fn choose(chosen: &BTreeMap<String, u32>) {
    CHOSEN
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .clone_from(chosen);
}

/// The model as it is with this much context: its working memory grows.
pub fn with(model: &ModelSpec, tokens: u32) -> ModelSpec {
    let mut model = *model;
    if let Some(lm) = model.lm {
        model.own += u64::from(tokens.saturating_sub(BASE) / 1024) * (u64::from(lm.growth) << 20);
    }
    model
}

/// Those of `CHOICES` that the model can read and this computer can hold.
pub fn choices(model: &ModelSpec, hardware: &Hardware) -> Vec<u32> {
    let max = model.lm.map_or(0, |lm| lm.context_max);
    CHOICES
        .into_iter()
        .filter(|&n| {
            n <= max && (n == BASE || fit::fit(&with(model, n), hardware, None) != Fit::TooBig)
        })
        .collect()
}

/// What it is given without a choice.
fn usual(model: &ModelSpec, hardware: &Hardware) -> u32 {
    let roomy = hardware.size_gb() >= SHORT_GB
        && fit::fit(&with(model, USUAL), hardware, None) == Fit::Good;
    if roomy {
        USUAL
    } else {
        BASE
    }
}

fn given(model: &ModelSpec, hardware: &Hardware, chosen: Option<u32>) -> u32 {
    match chosen {
        // Chosen on a bigger computer: the most that goes here.
        Some(wanted) => choices(model, hardware)
            .into_iter()
            .filter(|&n| n <= wanted)
            .max()
            .unwrap_or(BASE),
        None => usual(model, hardware),
    }
}

/// The tokens this model is given on this computer.
pub fn of(model: &ModelSpec, hardware: &Hardware) -> u32 {
    let chosen = CHOSEN.lock().unwrap_or_else(|e| e.into_inner());
    given(model, hardware, chosen.get(model.id).copied())
}

/// The same for the model in this file.
pub fn for_file(model: &Path) -> u32 {
    super::of_file(model).map_or(BASE, |spec| of(spec, hardware::get()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::hardware::GB;

    fn linux(gb: u64) -> Hardware {
        Hardware::new(gb * GB, "x86".into(), 8, None, String::new())
    }

    #[test]
    fn more_where_there_is_room_and_never_more_than_fits() {
        let e4b = super::super::spec("gemma-4-e4b").unwrap();
        assert_eq!(given(e4b, &linux(8), None), 4096);
        assert_eq!(given(e4b, &linux(32), None), 8192);
        assert_eq!(given(e4b, &linux(32), Some(32768)), 32768);
        assert_eq!(with(e4b, 8192).own - e4b.own, 64 << 20);
        // Barely room for it: the choice that does not go is left out.
        let barely = (e4b.own + (100 << 20)) * 2;
        let small = Hardware::new(barely, "x86".into(), 8, None, String::new());
        assert_eq!(choices(e4b, &small), [4096, 8192]);
        assert_eq!(given(e4b, &small, Some(32768)), 8192);
        assert_eq!(given(e4b, &small, None), 4096);
    }
}
