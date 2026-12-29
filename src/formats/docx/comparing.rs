//! Comparing the file's text with the edited one.

use super::*;

/// Whether the first letter is one of a script written from right to left, as
/// the page decides it (ui/js/editor/schema.js). `None`: there is no letter.
pub(super) fn starts_rtl(text: &str) -> Option<bool> {
    text.chars().find_map(|c| match c {
        '\u{200e}' => Some(false),
        '\u{200f}' => Some(true),
        c if !c.is_alphabetic() => None,
        c => Some(matches!(c,
            '\u{590}'..='\u{8ff}' | '\u{fb1d}'..='\u{fdff}' | '\u{fe70}'..='\u{feff}'
            | '\u{10800}'..='\u{10fff}' | '\u{1e800}'..='\u{1efff}')),
    })
}

pub(super) fn text_of_runs(runs: &[Run]) -> String {
    runs.iter().map(|r| r.text.as_str()).collect()
}

pub(super) fn block_rtl(block: &Block) -> Option<bool> {
    starts_rtl(&text_of_runs(&block.runs))
}

pub(super) fn has_rtl(text: &str) -> bool {
    text.chars()
        .any(|c| starts_rtl(c.encode_utf8(&mut [0; 4])) == Some(true))
}

/// The direction of each character of typed text: a letter's own, else that of
/// the letter before it, or after it at the start. `None`: there is no letter.
pub(super) fn directions(text: &[char]) -> Vec<Option<bool>> {
    let own = |c: &char| starts_rtl(c.encode_utf8(&mut [0; 4]));
    let mut last = text.iter().find_map(own);
    text.iter()
        .map(|c| {
            last = own(c).or(last);
            last
        })
        .collect()
}

/// Bold, italic, underlined, struck through, superscript (or else subscript),
/// size, font, and the link's hash: an address copied for every character would
/// use up the memory.
/// Shared by the characters of a run: a copy for each would use up the memory.
pub(super) type Look = Rc<Marks>;

type Marks = (
    bool,
    bool,
    bool,
    bool,
    Option<bool>,
    Option<u32>,
    Option<String>,
    Option<u64>,
);

pub(super) fn key(r: &Run) -> Marks {
    let script = r.v.as_deref().map(|v| v == "sup");
    let link = r.link.as_deref().filter(|l| safe_link(l)).map(|l| {
        let mut hash = DefaultHasher::new();
        l.hash(&mut hash);
        hash.finish()
    });
    let size = r.size.map(f32::to_bits);
    // Documents stored by 0.2.0 hold names as the file had them.
    let font = r.font.as_deref().and_then(font_name);
    (r.b, r.i, r.u, r.s, script, size, font, link)
}

// ------------------------------------------------------- saving on the original
//
// The original paragraphs and the edited ones are compared as one stream of
// characters and paragraph ends, so it does not matter how the text got where
// it is: typing, splitting, merging, restyling or pasting. Characters that
// survive keep their original formatting, and things the editor cannot show
// (footnote marks, fields, bookmarks, pictures) stay where they were.

/// A character as the editor shows it, or the end of a paragraph.
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub(super) enum Token {
    Char(char, Look),
    End,
}

/// Formatting as the editor reports it: what only repeats the document's own
/// font or size is left out.
pub(super) fn shown(run: &Run, style: &str, s: &Settings) -> Look {
    let mut look = key(run);
    if look.6.is_some() && look.6 == font_name(&s.font) {
        look.6 = None;
    }
    if style == "p" && run.size == Some(s.size) {
        look.5 = None;
    }
    Rc::new(look)
}

pub(super) fn plain(c: char) -> char {
    if c == '\u{a0}' {
        ' '
    } else {
        c
    }
}

#[derive(PartialEq, Eq, Hash, PartialOrd, Ord)]
pub(super) struct Shape {
    pub(super) style: String,
    pub(super) align: Option<String>,
    /// Numbered or not, and the level.
    pub(super) list: Option<(bool, u8)>,
    pub(super) indent: Option<u8>,
    pub(super) line: Option<u32>,
    pub(super) text: Vec<(char, Look)>,
}

pub(super) fn shape(block: &Block, s: &Settings) -> Shape {
    let mut text = Vec::new();
    for run in &block.runs {
        let format = shown(run, &block.style, s);
        text.extend(run.text.chars().map(|c| (c, format.clone())));
    }
    Shape {
        style: block.style.clone(),
        align: block.align.clone(),
        list: block.list.as_ref().map(|l| (l.kind == "number", l.level)),
        indent: block.indent,
        line: block.line.map(f32::to_bits),
        text,
    }
}

/// How a stretch of the new text comes from the old.
#[derive(Clone, Copy, PartialEq)]
pub(super) enum Step {
    /// Kept as it was.
    Same,
    /// The same letters, formatted or capitalised differently.
    Restyled,
    Replaced,
}

pub(super) type Steps = Vec<(Step, Range<usize>, Range<usize>)>;

/// Long enough to retype a whole chapter on a slow computer.
pub(in crate::formats) const LONGEST_COMPARISON: Duration = Duration::from_secs(10);

/// The differences, or `None` when there was no time to find them all: a rough
/// result counts untouched text as retyped and loses what lies in it.
pub(in crate::formats) fn diff<T: Eq + Hash + Ord>(
    old: &[T],
    new: &[T],
    limit: Duration,
) -> Option<Vec<DiffOp>> {
    let end = Instant::now() + limit;
    let ops = sound_diff(old, new, end)?;
    (Instant::now() < end).then_some(ops)
}

/// Steps that rebuild both texts, in order and without gaps. `similar` 2.7.0
/// can report stale positions once it has tidied up what it found, so that is
/// checked, and else its untidied steps are taken.
pub(in crate::formats) fn sound_diff<T: Eq + Hash + Ord>(
    old: &[T],
    new: &[T],
    end: Instant,
) -> Option<Vec<DiffOp>> {
    let tidy = capture_diff_slices_deadline(Algorithm::Myers, old, new, Some(end));
    if sound(&tidy, old, new) {
        return Some(tidy);
    }
    let mut untidy = Replace::new(Capture::new());
    let (a, b) = (0..old.len(), 0..new.len());
    diff_deadline(Algorithm::Myers, &mut untidy, old, a, new, b, Some(end)).ok()?;
    let untidy = untidy.into_inner().into_ops();
    sound(&untidy, old, new).then_some(untidy)
}

fn sound<T: PartialEq>(ops: &[DiffOp], old: &[T], new: &[T]) -> bool {
    let (mut i, mut j) = (0, 0);
    ops.iter().all(|op| {
        let (o, n) = (op.old_range(), op.new_range());
        let follows = o.start == i && n.start == j && o.end <= old.len() && n.end <= new.len();
        (i, j) = (o.end, n.end);
        follows && (op.tag() != DiffTag::Equal || old[o] == new[n])
    }) && (i, j) == (old.len(), new.len())
}

/// Letters and paragraph ends are compared first, then what stayed is split by
/// its look: a new font for the whole book changes every character, and with
/// the looks in the comparison it would not finish.
pub(super) fn steps(old: &[Token], new: &[Token], limit: Duration) -> Option<Steps> {
    let letter = |t: &Token| match t {
        Token::Char(c, _) => plain(*c).to_lowercase().next(),
        Token::End => None,
    };
    let a: Vec<_> = old.iter().map(letter).collect();
    let b: Vec<_> = new.iter().map(letter).collect();
    let mut steps = Steps::new();
    let mut gone: Option<(Range<usize>, Range<usize>)> = None;
    for op in diff(&a, &b, limit)? {
        let (o, n) = (op.old_range(), op.new_range());
        if op.tag() != DiffTag::Equal {
            let p = gone.get_or_insert((o.start..o.start, n.start..n.start));
            (p.0.end, p.1.end) = (o.end, n.end);
            continue;
        }
        steps.extend(gone.take().map(|(o, n)| (Step::Replaced, o, n)));
        for (i, j) in o.zip(n) {
            let step = if old[i] == new[j] {
                Step::Same
            } else {
                Step::Restyled
            };
            match steps.last_mut() {
                Some((last, o, n)) if *last == step && o.end == i && n.end == j => {
                    (o.end, n.end) = (i + 1, j + 1);
                }
                _ => steps.push((step, i..i + 1, j..j + 1)),
            }
        }
    }
    steps.extend(gone.map(|(o, n)| (Step::Replaced, o, n)));
    Some(steps)
}

/// Which text a kept element belongs to.
#[derive(Clone, Copy, PartialEq)]
pub(super) enum Side {
    /// Opens something around what follows.
    Ahead,
    /// Closes a range or notes something about the word before it.
    Word,
    /// Anything else stays behind what it followed.
    Behind,
}

impl Side {
    pub(super) fn of(xml: &str) -> Side {
        let end = xml.find([' ', '/', '>']).unwrap_or(xml.len());
        let name = &xml[..end];
        let name = name.rsplit([':', '<']).next().unwrap_or_default();
        let field = attr(xml, "w:fldCharType");
        match name {
            "fldChar" if field != Some("end") => Side::Ahead,
            "instrText" => Side::Ahead,
            "footnoteReference" | "endnoteReference" | "commentReference" => Side::Word,
            _ if name.ends_with("Start") => Side::Ahead,
            _ if name.ends_with("End") => Side::Word,
            _ => Side::Behind,
        }
    }
}

/// The new position of each kept element, in their order. `marks[p]` are the
/// ones in front of old token `p`.
pub(super) fn places(
    old: &[Token],
    new: &[Token],
    steps: &Steps,
    marks: &[Vec<usize>],
    side: impl Fn(usize) -> Side,
) -> Vec<usize> {
    // For the place in front of each old token: where the new text goes on
    // after the token before it, and where it reaches this one.
    let mut after = vec![0; old.len() + 1];
    let mut before = vec![0; old.len() + 1];
    for (step, o, n) in steps {
        for k in 0..o.len() {
            if *step == Step::Replaced {
                before[o.start + k] = n.start + k.min(n.len());
                after[o.start + k + 1] = if k + 1 == o.len() {
                    n.end
                } else {
                    n.start + (k + 1).min(n.len())
                };
            } else {
                before[o.start + k] = n.start + k;
                after[o.start + k + 1] = n.start + k + 1;
            }
        }
    }
    let word = |t: Option<&Token>| matches!(t, Some(Token::Char(c, _)) if c.is_alphanumeric());
    let mut out = Vec::new();
    let mut last = 0;
    for (p, here) in marks.iter().enumerate() {
        for &m in here {
            let side = side(m);
            let first = p == 0 || old[p - 1] == Token::End;
            let ahead = side == Side::Ahead && old.get(p) != Some(&Token::End);
            let mut q = if first || ahead { before[p] } else { after[p] };
            // A footnote after a word stays after it, also when the word grew
            // or was rewritten.
            if side == Side::Word && !first && word(old.get(p - 1)) && !word(old.get(p)) {
                while q > 0 && word(new.get(q - 1)) && word(new.get(q)) {
                    q += 1;
                }
            }
            last = q.max(last);
            out.push(last);
        }
    }
    out
}
