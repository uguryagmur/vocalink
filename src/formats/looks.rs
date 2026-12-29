//! Headings by their look. The Mac's `textutil` keeps bold and sizes but drops
//! the named styles, so headings are written with their look spelled out, and
//! recognised by it when a file is read.

use crate::doc::{list_numbers, Block, Count, Doc, List, Run, DEEPEST_LEVEL};
use std::collections::BTreeMap;

/// How much larger than normal text the headings are, in the editor's stylesheet
/// and in Word files.
pub const SCALES: [(&str, f32); 4] = [("title", 2.2), ("h1", 1.7), ("h2", 1.4), ("h3", 1.15)];

/// Bold text at least this much larger than the rest is a heading, unless it is
/// long.
const LARGER: f32 = 1.08;
const LONGEST: usize = 200;

/// Word counts in half points.
fn heading_size(normal: f32, scale: f32) -> f32 {
    (normal * scale * 2.0).round() / 2.0
}

/// The marks `textutil` writes in front of list items.
const BULLETS: [char; 5] = ['•', '◦', '▪', '‣', '⁃'];

/// List items as text, tab, mark, tab: `textutil` is not known to keep Word's
/// lists, and a mark that is text cannot get lost.
fn spell_lists(doc: &mut Doc) {
    let numbers = list_numbers(&doc.blocks);
    for (block, number) in doc.blocks.iter_mut().zip(numbers) {
        let Some(list) = block.list.take() else {
            continue;
        };
        let tabs = "\t".repeat(usize::from(list.level.min(DEEPEST_LEVEL)) + 1);
        let mark = number.map_or("•".into(), |n| format!("{n}."));
        let mut first = block.runs.first().cloned().unwrap_or_default();
        first.text = format!("{tabs}{mark}\t");
        (first.link, first.v, first.u, first.s) = (None, None, false, false);
        match block.runs.first_mut() {
            Some(run) if run.same_format(&first) => run.text.insert_str(0, &first.text),
            _ => block.runs.insert(0, first),
        }
    }
}

/// The way back. A number that is not the one that would be counted stays text.
fn recognise_lists(doc: &mut Doc) {
    let mut count = Count::default();
    for block in &mut doc.blocks {
        recognise_item(block, &count);
        count.next(block.list.as_ref());
    }
}

fn recognise_item(block: &mut Block, count: &Count) {
    let Some(run) = block.runs.first() else {
        return;
    };
    let rest = run.text.trim_start_matches('\t');
    let tabs = run.text.len() - rest.len();
    let Some((mark, _)) = rest.split_once('\t') else {
        return;
    };
    if tabs == 0 || tabs > usize::from(DEEPEST_LEVEL) + 1 {
        return;
    }
    let bullet = mark.chars().count() == 1 && mark.starts_with(BULLETS);
    let number = mark.strip_suffix('.').and_then(|n| n.parse::<u32>().ok());
    if !bullet && number.is_none() {
        return;
    }
    let level = (tabs - 1) as u8;
    if number.is_some_and(|n| n != count.coming(level)) {
        return;
    }
    let length = tabs + mark.len() + 1;
    let kind = if bullet { "bullet" } else { "number" };
    block.list = Some(List {
        kind: kind.into(),
        level,
    });
    block.runs[0].text.drain(..length);
    if block.runs[0].text.is_empty() {
        block.runs.remove(0);
    }
}

pub fn spelled_out(mut doc: Doc) -> Doc {
    spell_lists(&mut doc);
    let normal = doc.settings.size;
    for block in &mut doc.blocks {
        let scale = SCALES.iter().find(|(s, _)| *s == block.style);
        if block.style == "title" {
            block.align.get_or_insert("center".into());
        }
        for run in &mut block.runs {
            run.b |= scale.is_some();
            let scale = scale.map_or(1.0, |(_, scale)| *scale);
            run.size.get_or_insert(heading_size(normal, scale));
            run.font.get_or_insert_with(|| doc.settings.font.clone());
        }
    }
    doc
}

/// What most of the letters have.
fn usual<T: Ord + Clone>(doc: &Doc, of: impl Fn(&Run) -> T) -> Option<T> {
    let mut letters = BTreeMap::new();
    for run in doc.blocks.iter().flat_map(|b| &b.runs) {
        *letters.entry(of(run)).or_insert(0) += run.text.chars().count();
    }
    letters.into_iter().max_by_key(|(_, n)| *n).map(|(t, _)| t)
}

pub fn recognised(mut doc: Doc) -> Doc {
    recognise_lists(&mut doc);
    // An empty old Word file comes back with one space in it.
    if let [only] = &mut doc.blocks[..] {
        if only.runs.iter().all(|r| r.text == " ") {
            only.runs.clear();
        }
    }
    let (size, font) = (doc.settings.size, doc.settings.font.clone());
    let halves = |r: &Run| (r.size.unwrap_or(size) * 2.0).round() as u32;
    let font_of = |r: &Run| r.font.clone().unwrap_or_else(|| font.clone());
    let (Some(normal), Some(usual_font)) = (usual(&doc, halves), usual(&doc, font_of)) else {
        return doc;
    };
    let normal = normal as f32 / 2.0;
    for block in &mut doc.blocks {
        let style = heading(block, normal, size);
        if style.is_some_and(|(s, _)| s == "title") {
            // Centred is what a title is by itself.
            block.align = match block.align.take().as_deref() {
                Some("center") => None,
                other => Some(other.unwrap_or("left").into()),
            };
        }
        for run in &mut block.runs {
            // What the whole document has is no formatting of its own.
            let own = style.map_or(normal, |(_, scale)| heading_size(normal, scale));
            // Another size than ours is kept, so that saving does not change it.
            run.size = Some(run.size.unwrap_or(size)).filter(|s| *s != own);
            run.font = Some(font_of(run)).filter(|f| *f != usual_font);
            run.b &= style.is_none();
        }
        if let Some((style, _)) = style {
            block.style = style.into();
        }
    }
    doc.settings.size = normal;
    doc.settings.font = usual_font;
    doc
}

fn heading(block: &Block, normal: f32, default: f32) -> Option<(&'static str, f32)> {
    if block.style != "p" {
        return None;
    }
    let mut runs = block.runs.iter().filter(|r| !r.text.trim().is_empty());
    let size = runs.clone().next()?.size.unwrap_or(default);
    let same = runs.all(|r| r.b && (r.size.unwrap_or(default) - size).abs() < 0.1);
    let scale = size / normal;
    let length: usize = block.runs.iter().map(|r| r.text.chars().count()).sum();
    if !same || scale < LARGER || length > LONGEST {
        return None;
    }
    // Our titles are centred, if they were not moved; then they have our size.
    let ours = (size - heading_size(normal, SCALES[0].1)).abs() < 0.1;
    let title = ours || block.align.as_deref() == Some("center");
    let far = |s: &(&str, f32)| (s.1 - scale).abs();
    SCALES
        .into_iter()
        .filter(|(style, _)| title || *style != "title")
        .min_by(|a, b| far(a).total_cmp(&far(b)))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::formats::docx;
    use std::io::{Cursor, Read as _, Write as _};

    /// What `textutil` does to a Word file: no named styles are left.
    fn without_styles(word: &[u8]) -> Vec<u8> {
        let mut from = zip::ZipArchive::new(Cursor::new(word)).unwrap();
        let mut to = zip::ZipWriter::new(Cursor::new(Vec::new()));
        for i in 0..from.len() {
            let mut part = from.by_index(i).unwrap();
            let name = part.name().unwrap().to_string();
            let mut xml = String::new();
            part.read_to_string(&mut xml).unwrap();
            if name == "word/styles.xml" {
                continue;
            }
            for id in ["Title", "Heading1", "Heading2", "Heading3"] {
                xml = xml.replace(&format!(r#"<w:pStyle w:val="{id}"/>"#), "");
            }
            assert!(!xml.contains("pStyle"), "{xml}");
            to.start_file(name, zip::write::SimpleFileOptions::default())
                .unwrap();
            to.write_all(xml.as_bytes()).unwrap();
        }
        to.finish().unwrap().into_inner()
    }

    fn block(style: &str, runs: &[(&str, bool, bool)]) -> Block {
        Block {
            style: style.into(),
            runs: runs
                .iter()
                .map(|&(text, b, i)| Run {
                    text: text.into(),
                    b,
                    i,
                    ..Run::default()
                })
                .collect(),
            ..Block::default()
        }
    }

    #[test]
    fn headings_survive_a_program_that_drops_styles() {
        let long = "Normal text goes on for quite a while, as it does in a book.";
        let doc = Doc {
            blocks: vec![
                block("title", &[("The Lighthouse", false, false)]),
                block("h1", &[("Chapter ", false, false), ("One", false, true)]),
                block("h2", &[("Morning", false, false)]),
                block("h3", &[("Six o'clock", false, false)]),
                // Bold alone is no heading.
                block("p", &[("Stop!", true, false)]),
                block("p", &[(long, false, false), ("loud", true, false)]),
            ],
            ..Doc::default()
        };
        for size in [11.0, 12.0, 14.5] {
            let mut doc = doc.clone();
            doc.settings.size = size;
            doc.settings.font = "Georgia".into();
            let (word, _) = docx::write(&spelled_out(doc.clone()), None).unwrap();
            let (plain, _) = docx::read(&without_styles(&word), "t").unwrap();
            assert!(plain.blocks.iter().all(|b| b.style == "p"));
            let back = recognised(plain);
            assert_eq!(back.blocks, doc.blocks, "{size}");
            assert_eq!(back.settings.size, size);
            assert_eq!(back.settings.font, "Georgia");
            // Saving on what was read changes nothing of it.
            let (again, _) =
                docx::write(&spelled_out(back.clone()), Some(&without_styles(&word))).unwrap();
            let (again, _) = docx::read(&without_styles(&again), "t").unwrap();
            assert_eq!(recognised(again).blocks, doc.blocks, "{size} saved again");
        }
    }

    #[test]
    fn lists_become_marks_that_are_text_and_back() {
        let item = |kind: &str, level, text: &str| Block {
            list: Some(List {
                kind: kind.into(),
                level,
            }),
            ..block("p", &[(text, false, false)])
        };
        let long = "Normal text goes on for quite a while, as it does in a book.";
        let doc = Doc {
            blocks: vec![
                block("p", &[(long, false, false)]),
                item("bullet", 0, "one"),
                item("bullet", 1, "two"),
                item("number", 0, "three"),
                item("number", 0, "four"),
            ],
            ..Doc::default()
        };
        let written = spelled_out(doc.clone());
        assert_eq!(written.blocks[2].runs[0].text, "\t\t•\ttwo");
        assert!(written.blocks.iter().all(|b| b.list.is_none()));
        assert_eq!(recognised(written).blocks, doc.blocks);
        // A number that would be counted differently stays as it is.
        let typed = Doc {
            blocks: vec![block("p", &[("\t7.\tseven", false, false)])],
            ..Doc::default()
        };
        assert_eq!(recognised(typed.clone()).blocks, typed.blocks);
    }

    #[test]
    fn a_title_is_known_wherever_it_stands() {
        for align in [None, Some("left"), Some("right"), Some("justify")] {
            let text = "Normal text goes on for quite a while, as it does in a letter.";
            let mut doc = Doc {
                blocks: vec![
                    block("title", &[("The Harbour", false, false)]),
                    block("p", &[(text, false, false)]),
                ],
                ..Doc::default()
            };
            doc.blocks[0].align = align.map(Into::into);
            let written = spelled_out(doc.clone());
            let mut read = written.clone();
            read.blocks[0].style = "p".into();
            // Left is not written into a file.
            read.blocks[0].align = read.blocks[0].align.take().filter(|a| a != "left");
            let back = recognised(read);
            assert_eq!(back.blocks, doc.blocks, "{align:?}");
            assert_eq!(spelled_out(back).blocks, written.blocks);
        }
    }

    #[test]
    fn other_programs_headings_keep_their_look() {
        let long = "Normal text goes on for quite a while, as it does in a letter.";
        let mut doc = Doc {
            blocks: vec![
                block("p", &[("Terms", true, false)]),
                block("p", &[("Left and large", true, false)]),
                block(
                    "p",
                    &[(&"All of this is said loudly. ".repeat(12), true, false)],
                ),
                block("p", &[(long, false, false)]),
                block("p", &[(&long.repeat(9), false, false)]),
            ],
            ..Doc::default()
        };
        for (i, size) in [(0, 18.0), (1, 24.0), (2, 14.0)] {
            doc.blocks[i].runs[0].size = Some(size);
        }
        let read = recognised(doc.clone());
        let styles: Vec<_> = read.blocks.iter().map(|b| b.style.as_str()).collect();
        assert_eq!(styles, ["h2", "h1", "p", "p", "p"]);
        let written = spelled_out(read);
        for i in 0..3 {
            let (was, is) = (&doc.blocks[i], &written.blocks[i]);
            assert_eq!((is.runs[0].size, is.runs[0].b), (was.runs[0].size, true));
            assert_eq!(is.align, was.align);
        }
    }

    #[test]
    fn text_without_headings_stays_as_it_is() {
        let doc = Doc {
            blocks: vec![block("p", &[("All of it is bold.", true, false)])],
            ..Doc::default()
        };
        assert_eq!(recognised(doc.clone()).blocks, doc.blocks);
        assert!(recognised(Doc::default()).blocks.is_empty());
        let empty = Doc {
            blocks: vec![block("p", &[(" ", false, false)])],
            ..Doc::default()
        };
        assert!(recognised(empty).blocks[0].runs.is_empty());
    }
}
