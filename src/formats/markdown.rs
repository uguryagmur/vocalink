//! Markdown. A Markdown file is edited as its own characters (see `text.rs`);
//! here is also the way between that and paragraphs with styles, for saving a
//! document in the other kind of file.

use super::{
    text::{self, line_block, text_of},
    Format, Opened,
};
use crate::doc::{list_numbers, safe_link, Block, Count, Doc, List, Mode, Run, DEEPEST_LEVEL};
use std::borrow::Cow;

pub const FORMAT: Format = Format {
    id: "markdown",
    name: "Markdown",
    extensions: &["md", "markdown", "mdown"],
    mode: Mode::Markdown,
    rich: true,
    available: || Ok(()),
    open: |bytes, title| {
        Ok(Opened {
            doc: text::document(bytes, title, Mode::Markdown)?,
            notes: text::guessed(bytes),
        })
    },
    save: |doc, original| {
        let (lines, notes) = match doc.mode {
            Mode::Rich => from_rich(doc),
            // The characters are the document.
            Mode::Markdown | Mode::Text => (
                doc.blocks
                    .iter()
                    .flat_map(|b| {
                        let text = text_of(b);
                        text.split('\n').map(String::from).collect::<Vec<_>>()
                    })
                    .collect(),
                Vec::new(),
            ),
        };
        Ok(text::write(&lines, original, notes))
    },
};

const CODE_FONT: &str = "Courier New";

/// Whether something would be lost without styles.
pub(super) fn has_formatting(doc: &Doc) -> bool {
    doc.blocks.iter().any(|b| {
        b.style != "p"
            || b.align.is_some()
            || b.list.is_some()
            || b.indent.is_some()
            || b.line.is_some()
            || b.runs.iter().any(|r| !r.same_format(&Run::default()))
    })
}

// ------------------------------------------------------- styles to Markdown

fn escape(text: &str) -> String {
    let chars: Vec<char> = text.chars().collect();
    let mut out = String::new();
    for (i, &c) in chars.iter().enumerate() {
        let inside_word = i > 0
            && chars[i - 1].is_alphanumeric()
            && chars.get(i + 1).is_some_and(|c| c.is_alphanumeric());
        // One tilde is only a tilde; two strike text through.
        let tildes = c == '~' && (chars.get(i + 1) == Some(&'~') || (i > 0 && chars[i - 1] == '~'));
        if "\\`*[]<".contains(c) || (c == '_' && !inside_word) || tildes {
            out.push('\\');
        }
        out.push(c);
    }
    out
}

/// What opens and closes each piece of formatting of a run, outermost first.
fn markers(run: &Run) -> Vec<(String, String)> {
    let mut out = Vec::new();
    if let Some(url) = run.link.as_deref().filter(|l| safe_link(l)) {
        // What would end the address early.
        let mut url = url.replace(' ', "%20");
        if url.matches('(').count() != url.matches(')').count() {
            url = url.replace('(', "%28").replace(')', "%29");
        }
        out.push(("[".to_string(), format!("]({url})")));
    }
    let both = |m: &str| (m.to_string(), m.to_string());
    if run.b {
        out.push(both("**"));
    }
    if run.i {
        out.push(both("*"));
    }
    if run.s {
        out.push(both("~~"));
    }
    if let Some(v @ ("sub" | "sup")) = run.v.as_deref() {
        out.push((format!("<{v}>"), format!("</{v}>")));
    }
    out
}

fn close(line: &mut String, open: &mut Vec<(String, String)>, keep: usize) {
    for (_, end) in open.drain(keep..).rev() {
        line.push_str(&end);
    }
}

/// Runs as lines of Markdown, with markers that open and close properly.
fn inline(runs: &[Run]) -> Vec<String> {
    let mut lines = vec![String::new()];
    let mut open: Vec<(String, String)> = Vec::new();
    // Markers must touch words, so spaces wait until it is known what follows.
    let mut space = String::new();
    for run in runs {
        for (n, part) in run.text.replace('\u{c}', "").split('\n').enumerate() {
            if n > 0 {
                close(lines.last_mut().expect("never empty"), &mut open, 0);
                space.clear();
                lines.push(String::new());
            }
            let core = part.trim();
            if core.is_empty() {
                space.push_str(part);
                continue;
            }
            let line = lines.last_mut().expect("never empty");
            let wanted = markers(run);
            let keep = open.iter().take_while(|m| wanted.contains(m)).count();
            close(line, &mut open, keep);
            line.push_str(&space);
            line.push_str(&part[..part.len() - part.trim_start().len()]);
            for marker in wanted {
                if !open.contains(&marker) {
                    line.push_str(&marker.0);
                    open.push(marker);
                }
            }
            line.push_str(&escape(core));
            space = part[part.trim_end().len()..].to_string();
        }
    }
    close(lines.last_mut().expect("never empty"), &mut open, 0);
    lines
}

fn numbered(line: &str) -> bool {
    let rest = line.trim_start_matches(|c: char| c.is_ascii_digit());
    rest.len() < line.len() && rest.starts_with(". ")
}

fn from_rich(doc: &Doc) -> (Vec<String>, Vec<String>) {
    let mut out: Vec<String> = Vec::new();
    let mut listed = false;
    for (block, number) in doc.blocks.iter().zip(list_numbers(&doc.blocks)) {
        if text_of(block).trim().is_empty() && block.list.is_none() {
            continue;
        }
        let mut lines = inline(&block.runs);
        let prefix = match block.style.as_str() {
            "title" | "h1" => "# ",
            "h2" => "## ",
            "h3" => "### ",
            _ => "",
        };
        let mut list = false;
        let marker = block.list.as_ref().map(|l| {
            let indent = "    ".repeat(l.level.min(DEEPEST_LEVEL).into());
            indent + &number.map_or("- ".into(), |n| format!("{n}. "))
        });
        if prefix.is_empty() && marker.is_none() {
            for line in &mut lines {
                if line.starts_with(['#', '>', '+', '-', '=', '~']) {
                    line.insert(0, '\\');
                }
            }
            if let Some(item) = lines[0].strip_prefix("• ") {
                lines[0] = format!("- {item}");
                list = true;
            }
            list |= numbered(&lines[0]);
        }
        if let Some(marker) = &marker {
            list = true;
            lines[0].insert_str(0, marker);
        }
        if !out.is_empty() && !(list && listed) {
            out.push(String::new());
        }
        listed = list;
        let count = lines.len();
        for (i, line) in lines.into_iter().enumerate() {
            let start = if i == 0 { prefix } else { "" };
            // A backslash at the end breaks the line.
            let end = if i + 1 < count { "\\" } else { "" };
            out.push(format!("{start}{line}{end}"));
        }
    }
    let lost = doc.blocks.iter().any(|b| {
        b.align.is_some()
            || b.indent.is_some()
            || b.line.is_some()
            || text_of(b).contains('\u{c}')
            || b.runs
                .iter()
                .any(|r| r.u || r.size.is_some() || r.font.is_some())
    });
    let note = "Markdown cannot keep underlining, fonts, sizes, alignment, indents, line spacing or page breaks.";
    (out, lost.then(|| note.to_string()).into_iter().collect())
}

// ------------------------------------------------------- Markdown to styles

fn push(out: &mut Vec<Run>, base: &Run, text: &str) {
    if text.is_empty() {
        return;
    }
    match out.last_mut() {
        Some(last) if last.same_format(base) => {
            last.text.push_str(text);
        }
        _ => out.push(Run {
            text: text.into(),
            ..base.clone()
        }),
    }
}

/// Emphasis and links inside each other; deeper marks stay as typed.
const DEEPEST: usize = 16;

/// What one paragraph may still cost. Every `[` or `*` that is never closed is
/// searched for to the end of the paragraph, which for a long one full of them
/// would take hours. Ordinary text stays far below the budget; past it, the
/// marks stay as typed.
struct Budget(usize);

impl Budget {
    fn new(length: usize) -> Budget {
        Budget(100_000 + 64 * length)
    }

    fn spend(&mut self, steps: usize) -> Option<()> {
        self.0 = self.0.checked_sub(steps)?;
        Some(())
    }
}

/// How many times `chars[at]` stands there in a row.
fn repeat(chars: &[char], at: usize) -> usize {
    chars[at..].iter().take_while(|&&c| c == chars[at]).count()
}

/// Where the emphasis opened by `n` times `mark` ends.
fn closer(chars: &[char], from: usize, mark: char, n: usize, budget: &mut Budget) -> Option<usize> {
    let mut i = from;
    while i < chars.len() {
        budget.spend(1)?;
        match chars[i] {
            '\\' => i += 2,
            c if c == mark => {
                let len = repeat(chars, i);
                budget.spend(len)?;
                let after = chars.get(i + len);
                let fits = (len == n || (len == 3 && mark != '~'))
                    && i > from
                    && !chars[i - 1].is_whitespace()
                    && (mark != '_' || !after.is_some_and(|c| c.is_alphanumeric()));
                if fits {
                    // Of three, the outer ones are last unless text follows.
                    let glued = after.is_some_and(|c| !c.is_whitespace());
                    return Some(if glued { i } else { i + len - n });
                }
                i += len;
            }
            _ => i += 1,
        }
    }
    None
}

fn find(chars: &[char], from: usize, what: char, budget: &mut Budget) -> Option<usize> {
    let mut depth = 0;
    let mut i = from;
    while i < chars.len() {
        budget.spend(1)?;
        match chars[i] {
            '\\' => i += 1,
            c if c == what && depth == 0 => return Some(i),
            '[' | '(' => depth += 1,
            ']' | ')' => depth -= 1,
            _ => {}
        }
        i += 1;
    }
    None
}

/// Where `tag` stands next.
fn tag_at(chars: &[char], from: usize, tag: &[char], budget: &mut Budget) -> Option<usize> {
    for i in from..chars.len() {
        budget.spend(1)?;
        if chars[i..].starts_with(tag) {
            return Some(i);
        }
    }
    None
}

/// Where code opened by `n` backticks ends: the last `n` of the first run that
/// has as many.
fn code_end(chars: &[char], from: usize, n: usize, budget: &mut Budget) -> Option<usize> {
    let mut i = from;
    while i < chars.len() {
        let len = if chars[i] == '`' { repeat(chars, i) } else { 1 };
        budget.spend(len)?;
        if chars[i] == '`' && len >= n {
            return Some(i + len - n);
        }
        i += len;
    }
    None
}

/// The runs of a paragraph: emphasis, code, and links written out.
fn spans(chars: &[char], base: &Run, depth: usize, budget: &mut Budget, out: &mut Vec<Run>) {
    if depth > DEEPEST {
        push(out, base, &chars.iter().collect::<String>());
        return;
    }
    let mut i = 0;
    while i < chars.len() {
        let c = chars[i];
        let next = chars.get(i + 1);
        match c {
            '\\' if next.is_some_and(|c| c.is_ascii_punctuation()) => {
                push(out, base, &chars[i + 1].to_string());
                i += 2;
                continue;
            }
            '`' => {
                let n = repeat(chars, i);
                if let Some(end) = code_end(chars, i + n, n, budget) {
                    let code = Run {
                        font: Some(CODE_FONT.into()),
                        ..base.clone()
                    };
                    push(out, &code, &chars[i + n..end].iter().collect::<String>());
                    i = end + n;
                    continue;
                }
                push(out, base, &"`".repeat(n));
                i += n;
                continue;
            }
            '[' | '!' => {
                let open = if c == '!' { i + 1 } else { i };
                if chars.get(open) == Some(&'[') {
                    let link = find(chars, open + 1, ']', budget)
                        .filter(|&end| chars.get(end + 1) == Some(&'('))
                        .and_then(|end| Some((end, find(chars, end + 2, ')', budget)?)));
                    if let Some((end, close)) = link {
                        let words = &chars[open + 1..end];
                        let url: String = chars[end + 2..close].iter().collect();
                        // Pictures are not links, and other addresses are
                        // written out so that they are not lost.
                        if c == '[' && safe_link(&url) {
                            let linked = Run {
                                link: Some(url),
                                ..base.clone()
                            };
                            spans(words, &linked, depth + 1, budget, out);
                        } else {
                            spans(words, base, depth + 1, budget, out);
                            if url != words.iter().collect::<String>() {
                                push(out, base, &format!(" ({url})"));
                            }
                        }
                        i = close + 1;
                        continue;
                    }
                }
            }
            '<' => {
                if let Some(end) = find(chars, i + 1, '>', budget) {
                    let inside: String = chars[i + 1..end].iter().collect();
                    if inside == "sub" || inside == "sup" {
                        let closing: Vec<char> = format!("</{inside}>").chars().collect();
                        if let Some(at) = tag_at(chars, end + 1, &closing, budget) {
                            let script = Run {
                                v: Some(inside),
                                ..base.clone()
                            };
                            spans(&chars[end + 1..at], &script, depth + 1, budget, out);
                            i = at + closing.len();
                            continue;
                        }
                    } else if inside.contains(':') && !inside.contains(char::is_whitespace) {
                        let linked = Run {
                            link: Some(inside.clone())
                                .filter(|u| safe_link(u))
                                .or_else(|| base.link.clone()),
                            ..base.clone()
                        };
                        push(out, &linked, &inside);
                        i = end + 1;
                        continue;
                    }
                }
            }
            '~' if repeat(chars, i) == 2 => {
                let opens = chars.get(i + 2).is_some_and(|c| !c.is_whitespace());
                let end = opens.then(|| closer(chars, i + 2, '~', 2, budget));
                if let Some(end) = end.flatten() {
                    let struck = Run {
                        s: true,
                        ..base.clone()
                    };
                    spans(&chars[i + 2..end], &struck, depth + 1, budget, out);
                    i = end + 2;
                    continue;
                }
                push(out, base, "~~");
                i += 2;
                continue;
            }
            '*' | '_' => {
                let n = repeat(chars, i);
                let word_before = i > 0 && chars[i - 1].is_alphanumeric();
                let opens = n <= 3
                    && chars.get(i + n).is_some_and(|c| !c.is_whitespace())
                    && (c == '*' || !word_before);
                let end = opens.then(|| closer(chars, i + n, c, n, budget));
                if let Some(end) = end.flatten() {
                    let mut look = base.clone();
                    look.b |= n >= 2;
                    look.i |= n != 2;
                    spans(&chars[i + n..end], &look, depth + 1, budget, out);
                    i = end + n;
                    continue;
                }
                push(out, base, &c.to_string().repeat(n));
                i += n;
                continue;
            }
            _ => {}
        }
        push(out, base, &c.to_string());
        i += 1;
    }
}

fn paragraph(style: &str, source: &str) -> Block {
    let mut runs = Vec::new();
    let chars: Vec<char> = source.chars().collect();
    let mut budget = Budget::new(chars.len());
    spans(&chars, &Run::default(), 0, &mut budget, &mut runs);
    Block {
        style: style.into(),
        runs,
        ..Block::default()
    }
}

fn heading(line: &str) -> Option<(&'static str, &str)> {
    let rest = line.trim_start_matches('#');
    let level = line.len() - rest.len();
    if !(1..=6).contains(&level) || !(rest.is_empty() || rest.starts_with(' ')) {
        return None;
    }
    let style = ["h1", "h2", "h3"][level.min(3) - 1];
    Some((style, rest.trim().trim_end_matches('#').trim_end()))
}

fn rule(line: &str) -> bool {
    let marks: Vec<char> = line.chars().filter(|c| !c.is_whitespace()).collect();
    marks.len() >= 3 && "-*_".contains(marks[0]) && marks.iter().all(|&c| c == marks[0])
}

#[derive(PartialEq, Clone, Copy)]
enum Kind {
    Plain,
    Item,
    Quote,
}

/// The list items above the current line, for their levels.
#[derive(Default)]
struct Nesting {
    /// Indentation and level.
    above: Vec<(usize, u8)>,
}

impl Nesting {
    /// The level of an item indented by `spaces`.
    fn level(&mut self, spaces: usize) -> u8 {
        while self.above.last().is_some_and(|a| a.0 > spaces) {
            self.above.pop();
        }
        let level = match self.above.last() {
            Some(&(at, level)) if at == spaces => return level,
            Some(&(_, level)) => (level + 1).min(DEEPEST_LEVEL),
            None => (spaces / 4).min(DEEPEST_LEVEL.into()) as u8,
        };
        self.above.push((spaces, level));
        level
    }
}

/// The list counts of the blocks made so far, kept up as they come.
#[derive(Default)]
struct Counted {
    count: Count,
    upto: usize,
}

impl Counted {
    /// The text of a numbered item, if its number is the one that would be
    /// counted (or 1, as some write every number). Others stay text, number and
    /// all.
    fn item<'a>(&mut self, blocks: &[Block], line: &'a str, level: u8) -> Option<&'a str> {
        for block in &blocks[self.upto..] {
            self.count.next(block.list.as_ref());
        }
        self.upto = blocks.len();
        let (number, item) = line.split_once(". ")?;
        let number: u32 = number.parse().ok()?;
        let next = self.count.coming(level);
        (number == next || (number == 1 && next > 1)).then_some(item)
    }
}

fn to_blocks(lines: &[String]) -> Vec<Block> {
    let mut out = Vec::new();
    // The paragraph being gathered: lines that belong together.
    let mut open: Option<(Kind, String)> = None;
    // The list the open paragraph is an item of.
    let mut list: Option<List> = None;
    let mut nesting = Nesting::default();
    let mut counted = Counted::default();
    let mut code = false;
    let flush = |out: &mut Vec<Block>, open: &mut Option<(Kind, String)>| {
        if let Some((_, text)) = open.take() {
            out.push(paragraph("p", &text));
        }
    };
    // A line break was asked for by two spaces or a backslash.
    let join = |open: &mut Option<(Kind, String)>, kind: Kind, line: &str| match open {
        Some((_, text)) => {
            let hard = text.ends_with("  ") || text.ends_with('\\');
            if text.ends_with('\\') {
                text.pop();
            }
            text.truncate(text.trim_end().len());
            text.push(if hard { '\n' } else { ' ' });
            text.push_str(line.trim_start());
        }
        None => *open = Some((kind, line.to_string())),
    };
    for line in lines {
        let trimmed = line.trim_start();
        let bullet = ["- ", "* ", "+ "]
            .iter()
            .find_map(|m| trimmed.strip_prefix(m));
        // An item ends where something that is not more of its text begins.
        let starts = code
            || trimmed.is_empty()
            || trimmed.starts_with(['#', '>', '|'])
            || trimmed.starts_with("```")
            || trimmed.starts_with("~~~")
            || bullet.is_some()
            || numbered(trimmed)
            || rule(trimmed);
        if starts && matches!(open, Some((Kind::Item, _))) {
            flush(&mut out, &mut open);
            if let Some(block) = out.last_mut() {
                block.list = list.take();
            }
        }
        if trimmed.starts_with("```") || trimmed.starts_with("~~~") {
            flush(&mut out, &mut open);
            code = !code;
        } else if code {
            let mut block = line_block(line);
            for run in &mut block.runs {
                run.font = Some(CODE_FONT.into());
            }
            out.push(block);
        } else if trimmed.is_empty() {
            flush(&mut out, &mut open);
        } else if let Some((style, text)) = heading(trimmed) {
            flush(&mut out, &mut open);
            out.push(paragraph(style, text));
        } else if matches!(open, Some((Kind::Plain, _)))
            && (trimmed.trim_end().chars().all(|c| c == '=')
                || trimmed.trim_end().chars().all(|c| c == '-'))
        {
            let style = if trimmed.starts_with('=') { "h1" } else { "h2" };
            if let Some((_, text)) = open.take() {
                out.push(paragraph(style, &text));
            }
        } else if rule(trimmed) {
            flush(&mut out, &mut open);
            let mut block = line_block("* * *");
            block.align = Some("center".into());
            out.push(block);
        } else if bullet.is_some() || numbered(trimmed) {
            flush(&mut out, &mut open);
            let spaces = line[..line.len() - trimmed.len()]
                .chars()
                .map(|c| if c == '\t' { 4 } else { 1 })
                .sum();
            let level = nesting.level(spaces);
            let (kind, item) = match bullet {
                Some(item) => (Some("bullet"), item),
                None => match counted.item(&out, trimmed, level) {
                    Some(item) => (Some("number"), item),
                    None => (None, trimmed),
                },
            };
            list = kind.map(|kind| List {
                kind: kind.into(),
                level,
            });
            open = Some((Kind::Item, item.to_string()));
        } else if trimmed.starts_with('>') {
            let text = trimmed.trim_start_matches(['>', ' ']);
            if !matches!(open, Some((Kind::Quote, _))) || text.is_empty() {
                flush(&mut out, &mut open);
            }
            if !text.is_empty() {
                join(&mut open, Kind::Quote, text);
            }
        } else if trimmed.starts_with('|') {
            flush(&mut out, &mut open);
            out.push(paragraph("p", trimmed));
        } else {
            join(&mut open, Kind::Plain, trimmed);
        }
    }
    let item = matches!(open, Some((Kind::Item, _)));
    flush(&mut out, &mut open);
    if let (true, Some(block)) = (item, out.last_mut()) {
        block.list = list;
    }
    out
}

/// The document as paragraphs with styles, for files that have them.
pub(super) fn as_rich(doc: &Doc) -> Cow<'_, Doc> {
    if doc.mode == Mode::Rich {
        return Cow::Borrowed(doc);
    }
    let lines: Vec<String> = doc.blocks.iter().map(text_of).collect();
    let blocks = match doc.mode {
        Mode::Markdown => to_blocks(&lines),
        _ => lines.iter().map(|l| line_block(l)).collect(),
    };
    Cow::Owned(Doc {
        mode: Mode::Rich,
        blocks,
        ..doc.clone()
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn lines(text: &str) -> Vec<String> {
        text.lines().map(String::from).collect()
    }

    /// `style:text` with bold in `{}` and italic in `<>`.
    fn show(blocks: &[Block]) -> Vec<String> {
        blocks
            .iter()
            .map(|b| {
                let runs = b.runs.iter().map(|r| {
                    let mut text = r.text.clone();
                    if r.i {
                        text = format!("<{text}>");
                    }
                    if r.b {
                        text = format!("{{{text}}}");
                    }
                    text
                });
                format!("{}:{}", b.style, runs.collect::<String>())
            })
            .collect()
    }

    #[test]
    fn markdown_becomes_paragraphs_with_styles() {
        let source = "# One #\nTwo\n---\n\nsome **bold *both*** and _it_,\nsame paragraph  \nnew line\n\n- a\n- b\n\n2. c\n> quoted\n> more\n\n[site](http://localhost/x) `a*b` snake_case 2 * 3 \\*no\\*\n```\n# not a heading\n```";
        assert_eq!(
            show(&to_blocks(&lines(source))),
            [
                "h1:One",
                "h2:Two",
                "p:some {bold }{<both>} and <it>, same paragraph\nnew line",
                "p:a",
                "p:b",
                "p:2. c",
                "p:quoted more",
                "p:site a*b snake_case 2 * 3 *no*",
                "p:# not a heading",
            ]
        );
    }

    /// Without the limits these take hours or overflow the stack.
    #[test]
    fn a_hostile_line_is_turned_into_paragraphs_quickly() {
        const SIZE: usize = 1 << 20;
        let fill = |part: &str| part.repeat(SIZE / part.len());
        let (done, finished) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            let nested = |open: &str, close: &str| {
                let n = SIZE / (open.len() + close.len());
                format!("{}a{}", open.repeat(n), close.repeat(n))
            };
            let ticks: String = (1..1400).map(|n| "`".repeat(n) + " ").collect();
            for text in [
                fill("["),
                fill("*a "),
                fill("_a "),
                fill("`"),
                ticks,
                fill("<"),
                fill("![a]("),
                nested("[", "](x)"),
                nested("*a ", " b*"),
            ] {
                // The word in front, so that no line is taken for a code fence.
                assert!(!to_blocks(&[format!("x {text}")]).is_empty());
            }
            let _ = done.send(());
        });
        let limit = std::time::Duration::from_secs(60);
        finished
            .recv_timeout(limit)
            .expect("too slow, or it failed");
    }

    #[test]
    fn code_ends_at_the_first_run_long_enough() {
        assert_eq!(show(&to_blocks(&lines("`a`` b"))), ["p:a` b"]);
    }

    #[test]
    fn styles_become_markdown_and_back() {
        let run = |text: &str, b, i| Run {
            text: text.into(),
            b,
            i,
            ..Run::default()
        };
        let block = |style: &str, runs| Block {
            style: style.into(),
            runs,
            ..Block::default()
        };
        let doc = Doc {
            blocks: vec![
                block("h2", vec![run("A *star*", false, false)]),
                block(
                    "p",
                    vec![
                        run("bold ", true, false),
                        run("both", true, true),
                        run(" plain\n", false, false),
                        run("# not [a] heading", false, false),
                    ],
                ),
                block("p", vec![run("a", true, false), run("b", false, true)]),
                block("p", vec![run("• one", false, false)]),
                block("p", vec![run("• two", false, false)]),
            ],
            ..Doc::default()
        };
        let (md, notes) = from_rich(&doc);
        assert!(notes.is_empty());
        assert_eq!(
            md.join("\n"),
            "## A \\*star\\*\n\n**bold *both*** plain\\\n\\# not \\[a\\] heading\n\n**a***b*\n\n- one\n- two"
        );
        assert_eq!(
            show(&to_blocks(&md)),
            [
                "h2:A *star*",
                "p:{bold }{<both>} plain\n# not [a] heading",
                "p:{a}<b>",
                "p:one",
                "p:two",
            ]
        );
    }
}
