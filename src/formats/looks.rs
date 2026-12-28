//! Headings by their look. The Mac's `textutil` keeps bold and sizes but drops
//! the named styles, so headings are written with their look spelled out, and
//! recognised by it when a file is read.

use crate::doc::{Block, Doc, Run};
use std::collections::BTreeMap;

/// How much larger than normal text the headings are, in the editor's stylesheet
/// and in Word files.
pub const SCALES: [(&str, f32); 4] = [("title", 2.2), ("h1", 1.7), ("h2", 1.4), ("h3", 1.15)];

/// Bold text at least this much larger than the rest is a heading.
const LARGER: f32 = 1.08;

pub fn spelled_out(mut doc: Doc) -> Doc {
    let normal = doc.settings.size;
    for block in &mut doc.blocks {
        let scale = SCALES.iter().find(|(s, _)| *s == block.style);
        if block.style == "title" {
            block.align.get_or_insert("center".into());
        }
        for run in &mut block.runs {
            run.b |= scale.is_some();
            let size = normal * scale.map_or(1.0, |(_, scale)| *scale);
            // Word counts in half points.
            run.size.get_or_insert((size * 2.0).round() / 2.0);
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
    let (size, font) = (doc.settings.size, doc.settings.font.clone());
    let halves = |r: &Run| (r.size.unwrap_or(size) * 2.0).round() as u32;
    let font_of = |r: &Run| r.font.clone().unwrap_or_else(|| font.clone());
    let (Some(normal), Some(usual_font)) = (usual(&doc, halves), usual(&doc, font_of)) else {
        return doc;
    };
    let normal = normal as f32 / 2.0;
    for block in &mut doc.blocks {
        let style = heading(block, normal, size);
        if style == Some("title") && block.align.as_deref() == Some("center") {
            block.align = None;
        }
        for run in &mut block.runs {
            // What the whole document has is no formatting of its own.
            run.size = Some(run.size.unwrap_or(size)).filter(|s| *s != normal);
            run.font = Some(font_of(run)).filter(|f| *f != usual_font);
            if style.is_some() {
                (run.b, run.size) = (false, None);
            }
        }
        if let Some(style) = style {
            block.style = style.into();
        }
    }
    doc.settings.size = normal;
    doc.settings.font = usual_font;
    doc
}

fn heading(block: &Block, normal: f32, default: f32) -> Option<&'static str> {
    if block.style != "p" {
        return None;
    }
    let mut runs = block.runs.iter().filter(|r| !r.text.trim().is_empty());
    let size = runs.clone().next()?.size.unwrap_or(default);
    let same = runs.all(|r| r.b && (r.size.unwrap_or(default) - size).abs() < 0.1);
    let scale = size / normal;
    if !same || scale < LARGER {
        return None;
    }
    SCALES
        .iter()
        .min_by(|a, b| (a.1 - scale).abs().total_cmp(&(b.1 - scale).abs()))
        .map(|(style, _)| *style)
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
            let name = part.name().to_string();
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
            align: None,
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
            let (word, _) = docx::write(&spelled_out(doc.clone()), None).unwrap();
            let (plain, _) = docx::read(&without_styles(&word), "t").unwrap();
            assert!(plain.blocks.iter().all(|b| b.style == "p"));
            let back = recognised(plain);
            assert_eq!(back.blocks, doc.blocks, "{size}");
            assert_eq!(back.settings.size, size);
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
    }
}
