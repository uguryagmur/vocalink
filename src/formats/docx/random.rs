//! Made-up edits of real Word files: not only the words come back, but what
//! stands at them.

use super::*;

/// The same numbers for the same seed.
struct Dice(u64);

impl Dice {
    fn below(&mut self, n: usize) -> usize {
        self.0 = self.0.wrapping_mul(6364136223846793005).wrapping_add(1);
        (self.0 >> 33) as usize % n.max(1)
    }
}

const SAMPLES: [&[u8]; 3] = [
    include_bytes!("../../../tests/samples/footnotes.docx"),
    include_bytes!("../../../tests/samples/arabic.docx"),
    include_bytes!("../../../tests/samples/lists.docx"),
];

/// Bold, a link and another person's insertion, which the samples lack. No word
/// of it is in them.
const MORE: &str = r#"<w:p><w:r><w:t xml:space="preserve">Quickly zebras </w:t></w:r><w:r><w:rPr><w:b/></w:rPr><w:t xml:space="preserve">juggle heavy </w:t></w:r><w:hyperlink w:anchor="x" r:id="rIdMore"><w:r><w:t>linked</w:t></w:r></w:hyperlink><w:ins w:id="7" w:author="Ann" w:date="2020-01-01T00:00:00Z"><w:r><w:t xml:space="preserve"> Ann wrote this</w:t></w:r></w:ins><w:r><w:t xml:space="preserve"> before lunch.</w:t></w:r></w:p>"#;

fn with_more(original: &[u8]) -> Vec<u8> {
    let more = [TABLE, MORE].concat();
    let mut zip = ZipArchive::new(Cursor::new(original)).unwrap();
    let mut out = ZipWriter::new(Cursor::new(Vec::new()));
    for i in 0..zip.len() {
        let name = zip.by_index_raw(i).unwrap().name().unwrap().into_owned();
        let add = match name.as_str() {
            "word/document.xml" => Some(("<w:sectPr", &*more)),
            "word/_rels/document.xml.rels" => Some((
                "</Relationships>",
                r#"<Relationship Id="rIdMore" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/hyperlink" Target="http://www.w3.org/" TargetMode="External"/>"#,
            )),
            _ => None,
        };
        match add {
            Some((before, more)) => {
                let mut xml = read_part(&mut zip, &name).unwrap();
                let at = xml.rfind(before).unwrap();
                xml.insert_str(at, more);
                out.start_file(name, SimpleFileOptions::default()).unwrap();
                out.write_all(xml.as_bytes()).unwrap();
            }
            None => out.raw_copy_file(zip.by_index_raw(i).unwrap()).unwrap(),
        }
    }
    out.finish().unwrap().into_inner()
}

/// A table whose cells sit beside each other: two alike, one empty, one with
/// two paragraphs.
const TABLE: &str = r#"<w:tbl><w:tr><w:tc><w:p><w:r><w:t>Apples</w:t></w:r></w:p></w:tc><w:tc><w:p><w:r><w:t>100</w:t></w:r></w:p></w:tc><w:tc><w:p><w:r><w:t>100</w:t></w:r></w:p></w:tc></w:tr><w:tr><w:tc><w:p/></w:tc><w:tc><w:p><w:r><w:t>first line</w:t></w:r></w:p><w:p><w:r><w:t>second line</w:t></w:r></w:p></w:tc><w:tc><w:p><w:r><w:t>200</w:t></w:r></w:p></w:tc></w:tr></w:tbl>"#;

/// For each paragraph, which cell or box it stands in, counted through.
fn cells(bytes: &[u8]) -> Vec<Option<usize>> {
    let mut zip = ZipArchive::new(Cursor::new(bytes)).unwrap();
    let (parts, rels) = parts(&mut zip);
    let xml = read_part(&mut zip, &parts.main).unwrap();
    let parsed = parse(&xml, "", "", &rels).unwrap();
    let mut frames: Vec<usize> = parsed.paras.iter().filter_map(|p| p.frame).collect();
    frames.dedup();
    let number = |f| frames.iter().position(|&x| x == f).expect("listed");
    parsed.paras.iter().map(|p| p.frame.map(number)).collect()
}

/// Every character of the editor's blocks with what the user sees of it.
fn seen(blocks: &[Block]) -> Vec<(char, bool, bool, Option<String>)> {
    let mut out = Vec::new();
    for block in blocks {
        for run in &block.runs {
            out.extend(
                run.text
                    .chars()
                    .map(|c| (c, run.b, run.i, run.link.clone())),
            );
        }
        out.push(('\n', false, false, None));
    }
    out
}

/// What the page does not show: how many of each kept element there are, and
/// which characters stand in another person's insertion.
fn hidden(bytes: &[u8]) -> (Vec<String>, String) {
    let mut zip = ZipArchive::new(Cursor::new(bytes)).unwrap();
    let (parts, rels) = parts(&mut zip);
    let xml = read_part(&mut zip, &parts.main).unwrap();
    let styles = read_part(&mut zip, &parts.styles).unwrap_or_default();
    let parsed = parse(&xml, &styles, "", &rels).unwrap();
    let (mut kept, mut inserted) = (Vec::new(), String::new());
    for atom in parsed.paras.iter().flat_map(|p| &p.atoms) {
        match &atom.piece {
            Piece::Opaque { xml: at, .. } => kept.push(xml[at.clone()].to_string()),
            Piece::Char(c) if atom.wraps.iter().any(|w| w.0.contains("Ann")) => {
                inserted.push(*c);
            }
            Piece::Char(_) => {}
        }
    }
    (kept, inserted)
}

/// Removes and types at the same places. Typed letters are in none of the
/// files, so they can be told from those that stayed.
fn edit(blocks: &mut [Block], dice: &mut Dice) {
    for _ in 0..1 + dice.below(5) {
        let b = dice.below(blocks.len());
        let runs = &mut blocks[b].runs;
        if runs.is_empty() {
            runs.push(Run {
                text: "ψω".into(),
                ..Run::default()
            });
            continue;
        }
        let r = dice.below(runs.len());
        let mut text: Vec<char> = runs[r].text.chars().collect();
        let at = dice.below(text.len() + 1);
        let gone = dice.below(8).min(text.len() - at);
        let typed = (0..dice.below(8)).map(|_| ['ψ', 'ω', 'ξ', ' '][dice.below(4)]);
        text.splice(at..at + gone, typed);
        runs[r].text = text.into_iter().collect();
        runs.retain(|r| !r.text.is_empty());
    }
}

#[test]
fn edited_sample_files_keep_what_stands_at_the_words() {
    let each = Duration::from_secs(10) / SAMPLES.len() as u32;
    for (sample, original) in SAMPLES.iter().enumerate() {
        let start = Instant::now();
        let original = with_more(original);
        let (doc, _) = read(&original, "t").unwrap();
        let (marks, _) = hidden(&original);
        let stood = cells(&original);
        // The paragraphs of the table that was added, to edit them more often.
        let table = stood.iter().rposition(Option::is_some).unwrap() - 6;
        for seed in 0.. {
            if seed >= 300 && start.elapsed() > each {
                break;
            }
            let mut dice = Dice(seed);
            let mut edited = doc.clone();
            if seed % 2 == 0 {
                edit(&mut edited.blocks, &mut dice);
            } else {
                edit(&mut edited.blocks[table..table + 7], &mut dice);
            }
            let at = format!("sample {sample}, seed {seed}");
            let (bytes, _) = write(&edited, Some(&original)).unwrap();
            let again = read(&bytes, "t").unwrap().0;
            // Each paragraph, and so each word, is in its cell.
            assert_eq!(cells(&bytes), stood, "{at}");
            let (now, wanted) = (seen(&again.blocks), seen(&edited.blocks));
            let first = now.iter().zip(&wanted).position(|(a, b)| a != b);
            let first = first.unwrap_or(now.len().min(wanted.len()));
            let near =
                |v: &[_]| format!("{:?}", &v[first.saturating_sub(3)..v.len().min(first + 4)]);
            assert!(
                now == wanted,
                "{at}: {} is not {}",
                near(&now),
                near(&wanted)
            );
            let (kept, inserted) = hidden(&bytes);
            assert_eq!(kept, marks, "{at}");
            assert!(!inserted.contains(['ψ', 'ω', 'ξ']), "{at}: {inserted}");
            // Where the added paragraph is as it was, so is Ann's name on it.
            let untouched = |d: &Doc| d.blocks.last().map(|b| seen(std::slice::from_ref(b)));
            if untouched(&edited) == untouched(&doc) {
                assert_eq!(inserted, " Ann wrote this", "{at}");
            }
        }
    }
}

#[test]
fn the_steps_of_a_comparison_rebuild_both_texts() {
    let mut dice = Dice(1);
    for round in 0..20_000 {
        let text = |dice: &mut Dice| -> Vec<u8> {
            (0..dice.below(40)).map(|_| dice.below(4) as u8).collect()
        };
        let old = text(&mut dice);
        let mut new = old.clone();
        for _ in 0..1 + dice.below(4) {
            let at = dice.below(new.len() + 1);
            let gone = dice.below(5).min(new.len() - at);
            let mut typed = text(&mut dice);
            typed.truncate(dice.below(5));
            new.splice(at..at + gone, typed);
        }
        let ops = diff(&old, &new, LONGEST_COMPARISON).expect("steps were found");
        let (mut a, mut b) = (Vec::new(), Vec::new());
        for op in ops {
            assert_eq!(
                (op.old_range().start, op.new_range().start),
                (a.len(), b.len()),
                "{round}"
            );
            a.extend_from_slice(&old[op.old_range()]);
            b.extend_from_slice(&new[op.new_range()]);
            if op.tag() == DiffTag::Equal {
                assert_eq!(old[op.old_range()], new[op.new_range()], "{round}");
            }
        }
        assert_eq!((a, b), (old, new), "{round}");
    }
}

/// How often the library's own steps are wrong: `cargo test -- --ignored
/// --nocapture how_often`.
#[test]
#[ignore = "a measurement"]
fn how_often() {
    let mut dice = Dice(2);
    let (mut wrong, mut failed) = (0, 0);
    for _ in 0..100_000 {
        let doc = read(SAMPLES[0], "t").unwrap().0;
        let mut edited = doc.clone();
        edit(&mut edited.blocks, &mut dice);
        let chars = |d: &Doc| seen(&d.blocks).iter().map(|c| c.0).collect::<Vec<_>>();
        let (old, new) = (chars(&doc), chars(&edited));
        let end = Instant::now() + LONGEST_COMPARISON;
        let ops = capture_diff_slices_deadline(Algorithm::Myers, &old, &new, Some(end));
        let (mut i, mut j) = (0, 0);
        wrong += usize::from(!ops.iter().all(|op| {
            let (o, n) = (op.old_range(), op.new_range());
            let ok = o.start == i && n.start == j && o.end <= old.len() && n.end <= new.len();
            (i, j) = (o.end, n.end);
            ok && (op.tag() != DiffTag::Equal || old[o] == new[n])
        }));
        failed += usize::from(sound_diff(&old, &new, end).is_none());
    }
    println!("wrong: {wrong} of 100000, no sound steps: {failed}");
}
