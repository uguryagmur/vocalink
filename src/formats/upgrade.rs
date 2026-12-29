//! Documents stored by a version that did not know some formatting: their file
//! still has it, and saving must not take the silence for a wish to remove it.

use super::docx::{diff, LONGEST_COMPARISON};
use crate::doc::{Block, Run};
use similar::DiffTag;

/// Characters as they are compared, with `None` for the end of a paragraph.
fn stream(blocks: &[Block]) -> Vec<Option<char>> {
    let mut out = Vec::new();
    for block in blocks {
        let chars = block.runs.iter().flat_map(|r| r.text.chars());
        out.extend(chars.map(|c| Some(if c == '\u{a0}' { ' ' } else { c })));
        out.push(None);
    }
    out
}

/// Gives `blocks` what `file` has of the newer fields: each character that is
/// still there its strikethrough, script and link, and each paragraph its list,
/// indent and line spacing. What a block has already stays. `false`, with
/// nothing done, when there was no time to match them all.
#[must_use]
pub(super) fn carry(blocks: &mut [Block], file: &[Block]) -> bool {
    let old = stream(file);
    let new = stream(blocks);
    // Where each character and paragraph end of the file is now.
    let mut from: Vec<Option<usize>> = vec![None; new.len()];
    let Some(ops) = diff(&old, &new, LONGEST_COMPARISON) else {
        return false;
    };
    for op in ops {
        if op.tag() == DiffTag::Equal {
            for (i, j) in op.old_range().zip(op.new_range()) {
                from[j] = Some(i);
            }
        }
    }
    // The paragraph and run of everything in the file.
    let mut places: Vec<(&Block, Option<&Run>)> = Vec::with_capacity(old.len());
    for block in file {
        for run in &block.runs {
            places.extend(run.text.chars().map(|_| (block, Some(run))));
        }
        places.push((block, None));
    }

    let mut at = 0;
    for block in blocks {
        let mut runs: Vec<Run> = Vec::new();
        // The paragraph in the file that the last surviving character was in:
        // a split paragraph goes by it.
        let mut was = None;
        for run in std::mem::take(&mut block.runs) {
            let plain = Run {
                text: String::new(),
                ..run.clone()
            };
            // Worked out once for characters of the same run of the file.
            let mut last: Option<(Option<*const Run>, Run)> = None;
            for c in run.text.chars() {
                let found = from[at].map(|i| places[i]);
                at += 1;
                was = found.map(|f| f.0).or(was);
                let source = found.and_then(|f| f.1);
                let key = source.map(std::ptr::from_ref);
                if last.as_ref().is_none_or(|l| l.0 != key) {
                    let mut format = plain.clone();
                    if let Some(source) = source {
                        format.s |= source.s;
                        format.v = format.v.or_else(|| source.v.clone());
                        format.link = format.link.or_else(|| source.link.clone());
                    }
                    last = Some((key, format));
                }
                let format = &last.as_ref().expect("just set").1;
                match runs.last_mut() {
                    Some(r) if r.same_format(format) => r.text.push(c),
                    _ => runs.push(Run {
                        text: c.into(),
                        ..format.clone()
                    }),
                }
            }
        }
        block.runs = runs;
        let end = from[at].map(|i| places[i].0);
        at += 1;
        if let Some(source) = end.or(was) {
            if block.list.is_none() && block.indent.is_none() {
                block.list.clone_from(&source.list);
                block.indent = source.indent;
            }
            block.line = block.line.or(source.line);
        }
    }
    true
}
