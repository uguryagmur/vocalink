//! Which paragraphs of the page belong to which of the file, where the file has
//! table cells or boxes around whole paragraphs that the page does not show.

use super::*;

pub(super) const UNCLEAR_CELL: &str = "Paragraphs were added or removed in a table, and it was not clear in which cell some text belongs. Please check the tables in Word.";

pub(super) enum Part {
    /// An original paragraph and the block that shows it unchanged.
    Copy(usize, usize),
    /// Original paragraphs and the blocks that replace them.
    Change(Range<usize>, Range<usize>),
}

/// What a person did with one paragraph.
#[derive(Clone, Copy)]
enum Edit {
    /// Left it, or changed its text.
    Match,
    Delete,
    Insert,
    /// Enter in the middle.
    Split,
}

/// How unlikely each edit is, as minus the logarithm of its chance. Lines come
/// and go more often outside a table than in it. The numbers were chosen by the
/// counts in `simulate.rs`: run them after a change.
const CHANGE: f64 = 2.0;
/// Typing into an empty paragraph.
const FILL: f64 = 3.5;
const DELETE_LINE: f64 = 4.0;
const DELETE_EMPTY: f64 = 3.5;
const DELETE_IN_CELL: f64 = 6.0;
const INSERT_LINE: f64 = 4.0;
const INSERT_IN_CELL: f64 = 5.0;
const SPLIT: f64 = 5.0;
const SPLIT_AGAIN: f64 = 4.0;
/// A line cut here and pasted there, at each of the two places: nobody typed it.
const MOVE_LINE: f64 = 1.5;
/// Unchanged text, there only once, has left its table or come into one.
const CROSSED: f64 = 12.0;

/// A paragraph is looked for in so many pieces.
const MOST_PIECES: usize = 6;

/// Text whose cell is less certain than this is told.
const SURE: f64 = 0.8;

/// So many lines may be added and as many removed elsewhere in one stretch,
/// beside those that unchanged text shows to have moved.
const DETOUR: usize = 8;

/// Numbers in memory for one stretch: more would take longer than a moment.
const LARGEST: usize = 2_000_000;

/// The rule: what a person most likely did, judged over a whole stretch with
/// its tables. Every paragraph was left, changed, removed, added or split, each
/// with a cost (`Ways`), and the cheapest way from the old paragraphs to the new
/// ones decides which cell a block belongs to. The other ways tell how sure that
/// is: the second value returned is whether some text might as well belong into
/// another cell.
///
/// A stretch lies between two unchanged paragraphs outside every frame whose
/// text is there only once, before and now, and across which no text of a table
/// has moved: where many lines were moved over a small table, `ops` keeps the
/// lines and gives up the table. Without a frame in it, `ops`, the
/// comparison of whole paragraphs, is followed as it is.
pub(super) fn plan(
    paras: &[Para],
    old: &[Shape],
    new: &[Shape],
    ops: &[DiffOp],
) -> (Vec<Part>, bool) {
    let matches: Vec<(usize, usize)> = ops
        .iter()
        .filter(|op| op.tag() == DiffTag::Equal)
        .flat_map(|op| op.old_range().zip(op.new_range()))
        .collect();
    let framed = |o: &Range<usize>| paras[o.clone()].iter().any(|p| p.frame.is_some());
    let (mut parts, mut unclear) = (Vec::new(), false);
    if !framed(&(0..old.len())) {
        follow(&mut parts, &matches, 0..old.len(), 0..new.len());
        return (parts, false);
    }
    let once = once(old, new);
    let crossed = crossed(paras, &once, old.len());
    let certain = |&(i, j): &(usize, usize)| {
        let there = once.binary_search(&(i, j)).is_ok();
        there && paras[i].frame.is_none() && !crossed(i, j)
    };
    let (mut i, mut j, mut from) = (0, 0, 0);
    let ends = matches.iter().enumerate();
    let ends = ends.filter(|(_, m)| certain(m)).map(|(k, &m)| (k, m));
    for (k, (a, b)) in ends.chain([(matches.len(), (old.len(), new.len()))]) {
        let (o, n) = (i..a, j..b);
        let ways = framed(&o).then(|| {
            let here = once.iter().filter(|m| o.contains(&m.0) && n.contains(&m.1));
            let certain: Vec<_> = here.map(|&(x, y)| (x - i, y - j)).collect();
            Ways::new(
                &paras[o.clone()],
                &new[n.clone()],
                &old[o.clone()],
                &certain,
            )
        });
        match ways {
            Some(Some(ways)) => unclear |= ways.cheapest(&mut parts, i, j),
            too_large => {
                let start = parts.len();
                follow(&mut parts, &matches[from..k], o, n);
                unclear |= too_large.is_some()
                    && parts[start..]
                        .iter()
                        .any(|p| matches!(p, Part::Change(o, _) if framed(o)));
            }
        }
        if k < matches.len() {
            parts.push(Part::Copy(a, b));
        }
        (i, j, from) = (a + 1, b + 1, k + 1);
    }
    (parts, unclear)
}

/// Where each text is that is there only once, before and now: the old and the
/// new place, in the order of the old ones.
fn once(old: &[Shape], new: &[Shape]) -> Vec<(usize, usize)> {
    let (before, now) = (seen(old), seen(new));
    let places = new.iter().enumerate();
    let places: HashMap<_, _> = places
        .filter(|(_, s)| !s.text.is_empty() && now[&s.text] == 1)
        .map(|(j, s)| (&s.text, j))
        .collect();
    let old = old.iter().enumerate().filter(|(_, s)| before[&s.text] == 1);
    old.filter_map(|(i, s)| Some((i, *places.get(&s.text)?)))
        .collect()
}

/// Whether some text of a frame was before `(i, j)` and is behind it now, or
/// the other way round.
fn crossed(paras: &[Para], once: &[(usize, usize)], count: usize) -> impl Fn(usize, usize) -> bool {
    // The last place of what was before `i`, the first of what was behind it.
    let (mut last, mut first) = (vec![0; count + 1], vec![usize::MAX; count + 1]);
    for &(i, j) in once.iter().filter(|m| paras[m.0].frame.is_some()) {
        (last[i + 1], first[i]) = (j + 1, j);
    }
    for i in 0..count {
        last[i + 1] = last[i + 1].max(last[i]);
    }
    for i in (0..count).rev() {
        first[i] = first[i].min(first[i + 1]);
    }
    move |i, j| last[i] > j || first[i + 1] < j
}

fn seen(shapes: &[Shape]) -> HashMap<&Vec<(char, Look)>, usize> {
    let mut out = HashMap::new();
    for shape in shapes {
        *out.entry(&shape.text).or_default() += 1;
    }
    out
}

/// Takes the matches as they are, and what lies between them as changed.
fn follow(parts: &mut Vec<Part>, matches: &[(usize, usize)], o: Range<usize>, n: Range<usize>) {
    let (mut i, mut j) = (o.start, n.start);
    for &(a, b) in matches {
        if i < a || j < b {
            parts.push(Part::Change(i..a, j..b));
        }
        parts.push(Part::Copy(a, b));
        (i, j) = (a + 1, b + 1);
    }
    if i < o.end || j < n.end {
        parts.push(Part::Change(i..o.end, j..n.end));
    }
}

/// All ways from the old paragraphs of a stretch to its new blocks. A place
/// `(i, j)` is where `i` paragraphs are done with and `j` blocks explained.
struct Ways<'a> {
    paras: &'a [Para],
    old: &'a [Shape],
    new: &'a [Shape],
    was: Vec<Vec<char>>,
    is: Vec<Vec<char>>,
    /// Places are looked at only where `j - i` is in this range.
    band: Range<isize>,
    /// Of a block whose text was there once and still is: the table it was in,
    /// if any.
    known: Vec<Option<Option<usize>>>,
    /// Whether the text of a paragraph is there only once, and still is.
    kept: Vec<bool>,
}

impl<'a> Ways<'a> {
    /// `None` where there are too many. `certain`: old and new place of unchanged
    /// text that is there only once.
    fn new(
        paras: &'a [Para],
        new: &'a [Shape],
        old: &'a [Shape],
        certain: &[(usize, usize)],
    ) -> Option<Self> {
        let more = new.len() as isize - old.len() as isize;
        let detour = DETOUR as isize;
        let (mut known, mut kept) = (vec![None; new.len()], vec![false; old.len()]);
        let (mut low, mut high) = (more.min(0), more.max(0));
        for &(i, j) in certain {
            (known[j], kept[i]) = (Some(paras[i].table()), true);
            let off = j as isize - i as isize;
            (low, high) = (low.min(off), high.max(off));
        }
        let band = low - detour..high + detour + 1;
        let texts = |shapes: &[Shape]| -> Vec<Vec<char>> {
            let text = |s: &Shape| s.text.iter().map(|c| c.0).collect();
            shapes.iter().map(text).collect()
        };
        ((old.len() + 1) * band.len() <= LARGEST).then(|| Ways {
            paras,
            old,
            new,
            was: texts(old),
            is: texts(new),
            band,
            known,
            kept,
        })
    }

    fn at(&self, (i, j): (usize, usize)) -> Option<usize> {
        let off = j as isize - i as isize;
        let inside = i <= self.old.len() && j <= self.new.len() && self.band.contains(&off);
        inside.then(|| i * self.band.len() + (off - self.band.start) as usize)
    }

    /// What it costs to put block `j` into `table`, or outside of all.
    fn crossed(&self, j: usize, table: Option<usize>) -> f64 {
        match self.known[j] {
            Some(own) if own != table => CROSSED,
            _ => 0.0,
        }
    }

    /// The blocks explained when `i` paragraphs are done with.
    fn row(&self, i: usize) -> Range<usize> {
        let at = |off: isize| (i as isize + off).clamp(0, self.new.len() as isize + 1) as usize;
        at(self.band.start)..at(self.band.end)
    }

    /// The frame a block added after `i` paragraphs goes into: that of the one
    /// before it, unless the table ends there.
    fn between(&self, i: usize) -> Option<usize> {
        let (before, after) = (self.paras.get(i.checked_sub(1)?)?, self.paras.get(i)?);
        before.frame.filter(|_| before.top == after.top)
    }

    /// The edits possible at a place: where each leads, its cost, and the frame
    /// its blocks are in.
    fn edits(
        &self,
        (i, j): (usize, usize),
    ) -> impl Iterator<Item = (Edit, (usize, usize), f64, Option<usize>)> + '_ {
        let (para, was) = (self.paras.get(i), self.was.get(i));
        let is = self.is.get(j);
        let own = para.and_then(|p| p.frame);
        let matched = was.zip(is).map(|(was, is)| {
            let cost = match was.is_empty() {
                _ if was == is => 0.0,
                true => FILL + typed(was, is),
                false => CHANGE + typed(was, is),
            };
            let crossed = self.crossed(j, para.and_then(Para::table));
            (Edit::Match, (i + 1, j + 1), cost + crossed, own)
        });
        let deleted = para.map(|p| {
            let cost = match (p.frame, was.is_some_and(Vec::is_empty)) {
                (Some(_), _) => DELETE_IN_CELL,
                (None, _) if self.kept[i] => MOVE_LINE,
                (None, true) => DELETE_EMPTY,
                (None, false) => DELETE_LINE,
            };
            (Edit::Delete, (i + 1, j), cost, own)
        });
        let inserted = is.map(|is| {
            let home = self.between(i);
            let moved = self.known[j].is_some();
            let cost = match home {
                None if moved => MOVE_LINE,
                None => INSERT_LINE + typed(&[], is),
                Some(_) => INSERT_IN_CELL + typed(&[], is),
            };
            let table = home.and_then(|_| para?.table());
            (
                Edit::Insert,
                (i, j + 1),
                cost + self.crossed(j, table),
                home,
            )
        });
        let split = (2..=MOST_PIECES).filter_map(move |k| {
            let (was, pieces) = (was?, self.is.get(j..j + k)?);
            // Only where the text begins in the first piece and ends in the
            // last, and most of it is still there: else paragraphs were added
            // before or behind it.
            let (first, last) = (&pieces[0], &pieces[k - 1]);
            let begins = was.first().is_some_and(|c| first.first() == Some(c));
            let whole = pieces.concat();
            let same = |(x, y): &(&char, &char)| x == y;
            let start = was.iter().zip(&whole).take_while(same).count();
            let end = was.iter().rev().zip(whole.iter().rev());
            let end = end.take_while(same).count();
            let fits = begins
                && was.last() == last.last()
                && first != was
                && last != was
                && 4 * (start + end) >= 3 * was.len()
                && self.known[j..j + k].iter().all(Option::is_none);
            let cost = || SPLIT + SPLIT_AGAIN * (k - 2) as f64 + typed(was, &whole);
            fits.then(|| (Edit::Split, (i + 1, j + k), cost(), own))
        });
        [matched, deleted, inserted]
            .into_iter()
            .flatten()
            .chain(split)
            .filter(|e| self.at(e.1).is_some())
    }

    /// Adds the cheapest way to `parts`; the stretch begins at `first` and
    /// `first_new`. True when some text may as well belong elsewhere.
    fn cheapest(&self, parts: &mut Vec<Part>, first: usize, first_new: usize) -> bool {
        let end = (self.old.len(), self.new.len());
        let size = (end.0 + 1) * self.band.len();
        let index = |place| self.at(place).expect("in the band");
        // From each place to the end: the cheapest way, and the logarithm of
        // the chance of all ways together.
        let mut least = vec![f64::INFINITY; size];
        let mut after = vec![f64::NEG_INFINITY; size];
        for i in (0..=end.0).rev() {
            for j in self.row(i).rev() {
                let here = index((i, j));
                if (i, j) == end {
                    (least[here], after[here]) = (0.0, 0.0);
                }
                for (_, next, cost, _) in self.edits((i, j)) {
                    let next = index(next);
                    least[here] = least[here].min(cost + least[next]);
                    after[here] = either(after[here], after[next] - cost);
                }
            }
        }

        let mut homes = vec![None; end.1];
        let mut last: Option<Option<usize>> = None;
        let mut place = (0, 0);
        while place != end {
            let total = |e: &(Edit, (usize, usize), f64, _)| e.2 + least[index(e.1)];
            let edits = self.edits(place);
            let Some((edit, next, _, home)) = edits.min_by(|a, b| total(a).total_cmp(&total(b)))
            else {
                break;
            };
            let ((i, j), (a, b)) = (place, next);
            homes[j..b].fill(home);
            let (o, n) = (first + i..first + a, first_new + j..first_new + b);
            if matches!(edit, Edit::Match) && self.old[i] == self.new[j] {
                parts.push(Part::Copy(o.start, n.start));
                last = None;
            } else {
                match parts.last_mut() {
                    // Within one cell, or outside, text may move freely.
                    Some(Part::Change(before, now)) if last == Some(home) => {
                        (before.end, now.end) = (o.end, n.end);
                    }
                    _ => parts.push(Part::Change(o, n)),
                }
                last = Some(home);
            }
            place = next;
        }

        // The chance that each block is in the frame it was given.
        let mut sure = vec![0.0; end.1];
        let mut before = vec![f64::NEG_INFINITY; size];
        before[index((0, 0))] = 0.0;
        let all = after[index((0, 0))];
        for i in 0..=end.0 {
            for j in self.row(i) {
                let here = before[index((i, j))];
                for (_, next, cost, home) in self.edits((i, j)) {
                    let to = index(next);
                    before[to] = either(before[to], here - cost);
                    let chance = (here - cost + after[to] - all).exp();
                    for block in j..next.1 {
                        if homes[block] == home {
                            sure[block] += chance;
                        }
                    }
                }
            }
        }
        let blocks = self.is.iter().zip(sure);
        blocks
            .into_iter()
            .any(|(is, sure)| !is.is_empty() && sure < SURE)
    }
}

/// The logarithm of the sum of two chances given by theirs.
fn either(a: f64, b: f64) -> f64 {
    let (more, less) = (a.max(b), a.min(b));
    if less == f64::NEG_INFINITY {
        return more;
    }
    more + (less - more).exp().ln_1p()
}

/// What it costs to make `new` of `old`: the letters between what both begin
/// and end with. New ones say more than removed ones.
fn typed(old: &[char], new: &[char]) -> f64 {
    let shorter = old.len().min(new.len());
    let start = old.iter().zip(new).take_while(|(x, y)| x == y).count();
    let end = old.iter().rev().zip(new.iter().rev());
    let end = end.take_while(|(x, y)| x == y).count();
    let same = (start + end).min(shorter);
    let (more, gone) = ((new.len() - same) as f64, (old.len() - same) as f64);
    let first = if more > 0.0 { 2.5 } else { 0.0 };
    first + 0.4 * more + (0.1 * gone).min(1.5)
}
