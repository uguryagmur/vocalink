//! Which paragraphs of the page belong to which of the file, where the file has
//! table cells or boxes around whole paragraphs that the page does not show.

use super::*;

pub(super) const UNCLEAR_CELL: &str = "Paragraphs were added or removed in a table, and it was not clear in which cell some text belongs. Please check the tables in Word.";

/// More paragraphs than this added or removed between two certain matches are
/// not worth searching a place for: the cells would take too long to try.
const MOST_MOVED: usize = 40;

pub(super) enum Part {
    /// An original paragraph and the block that shows it unchanged.
    Copy(usize, usize),
    /// Original paragraphs and the blocks that replace them.
    Change(Range<usize>, Range<usize>),
}

/// `frames` says for each original paragraph which cell or box it is in, `ops`
/// how whole paragraphs compare. Also returns whether a cell had to be guessed.
///
/// The rule: unchanged paragraphs with text outside every frame are certain.
/// Between two of them, when a frame is involved, paragraphs are paired one to
/// one in their order if their numbers agree. Matches inside a table are not
/// trusted: cells are often empty or equal, and a paragraph matched with the
/// same words elsewhere pushes text into the next column. If the numbers differ
/// because paragraphs were only added, every old one is its own match. Else
/// each frame gets the blocks that fit its old text best, in order, so that
/// text only leaves it when the user took the border away.
pub(super) fn plan(
    frames: &[Option<usize>],
    old: &[Shape],
    new: &[Shape],
    ops: &[DiffOp],
) -> (Vec<Part>, bool) {
    let matches: Vec<(usize, usize)> = ops
        .iter()
        .filter(|op| op.tag() == DiffTag::Equal)
        .flat_map(|op| op.old_range().zip(op.new_range()))
        .collect();
    let certain = |&(i, _): &(usize, usize)| frames[i].is_none() && !old[i].text.is_empty();
    let framed = frames.iter().any(Option::is_some);
    let mut parts = Vec::new();
    let mut unclear = false;
    let (mut i, mut j, mut from) = (0, 0, 0);
    let ends = matches
        .iter()
        .enumerate()
        .filter(|(_, m)| !framed || certain(m))
        .map(|(k, &m)| (k, m, true))
        .chain([(matches.len(), (old.len(), new.len()), false)]);
    for (k, (a, b), matched) in ends {
        let (o, n) = (i..a, j..b);
        let inside = &matches[from..k];
        if frames[o.clone()].iter().all(Option::is_none) {
            if !o.is_empty() || !n.is_empty() {
                parts.push(Part::Change(o, n));
            }
        } else if o.len() == n.len() {
            // Two paragraphs found elsewhere: one may have been added here
            // and another removed there, which pairing in order cannot see.
            let moved = inside
                .iter()
                .filter(|&&(x, y)| !old[x].text.is_empty() && x - i != y - j);
            unclear |= moved.count() > 1;
            pair(&mut parts, old, new, o, n);
        } else {
            unclear |= spread(&mut parts, frames, old, new, o, n, inside);
        }
        if matched {
            parts.push(Part::Copy(a, b));
        }
        (i, j, from) = (a + 1, b + 1, k + 1);
    }
    (parts, unclear)
}

fn pair(parts: &mut Vec<Part>, old: &[Shape], new: &[Shape], o: Range<usize>, n: Range<usize>) {
    for (i, j) in o.zip(n) {
        parts.push(if old[i] == new[j] {
            Part::Copy(i, j)
        } else {
            Part::Change(i..i + 1, j..j + 1)
        });
    }
}

/// Gives each cell its blocks when paragraphs were added or removed.
fn spread(
    parts: &mut Vec<Part>,
    frames: &[Option<usize>],
    old: &[Shape],
    new: &[Shape],
    o: Range<usize>,
    n: Range<usize>,
    inside: &[(usize, usize)],
) -> bool {
    // Where every old paragraph is still there, nothing can change cells:
    // new ones go where they go anywhere else.
    let added_only = inside.len() == o.len();
    let too_many = o.len().abs_diff(n.len()) > MOST_MOVED;
    if added_only || too_many {
        let (mut i, mut j) = (o.start, n.start);
        for &(a, b) in inside {
            if i < a || j < b {
                parts.push(Part::Change(i..a, j..b));
            }
            parts.push(Part::Copy(a, b));
            (i, j) = (a + 1, b + 1);
        }
        if i < o.end || j < n.end {
            parts.push(Part::Change(i..o.end, j..n.end));
        }
        !added_only
    } else {
        let mut groups = Vec::new();
        let mut start = o.start;
        for i in o.clone() {
            if i + 1 == o.end || frames[i + 1] != frames[i] {
                groups.push(start..i + 1);
                start = i + 1;
            }
        }
        let (counts, tied) = assign(&groups, &old[o.clone()], &new[n.clone()], o.start);
        let mut j = n.start;
        for (group, count) in groups.into_iter().zip(counts) {
            if group.len() == count {
                pair(parts, old, new, group, j..j + count);
            } else {
                parts.push(Part::Change(group, j..j + count));
            }
            j += count;
        }
        tied
    }
}

/// How many of the blocks each group gets, and whether another choice was as
/// good. `old` begins at paragraph `first`.
fn assign(
    groups: &[Range<usize>],
    old: &[Shape],
    new: &[Shape],
    first: usize,
) -> (Vec<usize>, bool) {
    let text = |shapes: &[Shape]| -> Vec<char> {
        shapes
            .iter()
            .flat_map(|s| s.text.iter().map(|c| c.0))
            .collect()
    };
    let (less, more) = (
        old.len().saturating_sub(new.len()) + 2,
        new.len().saturating_sub(old.len()) + 2,
    );
    // For each group, by the number of blocks used up to its end: the cost,
    // the number before it, and whether that was a toss-up.
    let mut best: Vec<HashMap<usize, (f64, usize, bool)>> = Vec::new();
    for (g, group) in groups.iter().enumerate() {
        let group = group.start - first..group.end - first;
        let was = text(&old[group.clone()]);
        let mut here: HashMap<usize, (f64, usize, bool)> = HashMap::new();
        let low = group.end.saturating_sub(less).min(new.len());
        let high = (group.end + more).min(new.len());
        for k in low..=high {
            if g + 1 == groups.len() && k != new.len() {
                continue;
            }
            // Later starts first: of equal choices, the earlier cell then
            // takes the new paragraph, as Enter at its end would.
            let before = group.start.saturating_sub(less).min(new.len());
            for from in (before..=k.min(group.start + more)).rev() {
                let cost = match g {
                    0 if from == 0 => 0.0,
                    0 => continue,
                    _ => match best[g - 1].get(&from) {
                        Some(b) => b.0,
                        None => continue,
                    },
                };
                let is = text(&new[from..k]);
                let cost =
                    cost + 0.6 * (k - from).abs_diff(group.len()) as f64 + difference(&was, &is);
                match here.get_mut(&k) {
                    Some(b) if cost > b.0 + 1e-9 => {}
                    Some(b) if cost > b.0 - 1e-9 => b.2 = true,
                    _ => {
                        here.insert(k, (cost, from, false));
                    }
                }
            }
        }
        best.push(here);
    }
    let mut counts = vec![0; groups.len()];
    let (mut k, mut tied) = (new.len(), false);
    for g in (0..groups.len()).rev() {
        // The band always holds a way through; were there none, the first
        // group takes all that is left.
        let (_, from, toss) = best[g].get(&k).copied().unwrap_or((0.0, 0, true));
        counts[g] = k - from;
        tied |= toss;
        k = from;
    }
    (counts, tied)
}

/// From 0 (the same) to 1: how much of the longer text is not at the start or
/// the end of both.
fn difference(a: &[char], b: &[char]) -> f64 {
    let longer = a.len().max(b.len());
    if longer == 0 {
        return 0.0;
    }
    let shorter = a.len().min(b.len());
    let start = a.iter().zip(b).take_while(|(x, y)| x == y).count();
    let end = a.iter().rev().zip(b.iter().rev());
    let end = end.take_while(|(x, y)| x == y).count();
    1.0 - (start + end).min(shorter) as f64 / longer as f64
}
