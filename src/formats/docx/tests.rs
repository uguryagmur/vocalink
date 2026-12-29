use super::*;
use crate::doc::List;

/// A Word file whose body is `body`.
fn package(body: &str) -> Vec<u8> {
    let mut zip = ZipWriter::new(Cursor::new(Vec::new()));
    zip.start_file("word/document.xml", SimpleFileOptions::default())
        .unwrap();
    write!(
        zip,
        r#"<w:document xmlns:w="{W}"><w:body>{body}</w:body></w:document>"#
    )
    .unwrap();
    zip.finish().unwrap().into_inner()
}

#[test]
fn crafted_files_are_refused_before_they_exhaust_anything() {
    let nested = |tag: &str, n: usize, inside: &str| {
        format!(
            "{}{inside}{}",
            format!("<w:{tag}>").repeat(n),
            format!("</w:{tag}>").repeat(n)
        )
    };
    let font = "f".repeat(100_000);
    let styled = format!(
        r#"<w:p><w:r><w:rPr><w:rFonts w:ascii="{font}"/></w:rPr><w:t>{}</w:t></w:r></w:p>"#,
        "a".repeat(100_000)
    );
    let marks = format!("<w:p>{}</w:p>", "<w:bookmarkEnd/>".repeat(MOST_KEPT + 1));
    for (body, why) in [
        (nested("x", 100_000, ""), "nested too deeply"),
        // Quotes and comments hide nothing from the count.
        ("<w:x a='/>'>".repeat(300), "nested too deeply"),
        (styled, "too large or unusual"),
        // One letter more than is read.
        (
            format!(
                "<w:p><w:r><w:t>{}</w:t></w:r></w:p>",
                "a".repeat(MOST_ATOMS + 1)
            ),
            "too large or unusual",
        ),
        (marks, "too large or unusual"),
        (
            nested("p", 1, &nested("ins", MOST_WRAPS + 2, "")),
            "too large or unusual",
        ),
    ] {
        let error = read(&package(&body), "t").unwrap_err();
        assert!(format!("{error:#}").contains(why), "{why}: {error:#}");
    }
    let fine = nested("x", 200, "<!-- <a><a> --><w:y/>") + "<w:p/>";
    assert!(read(&package(&fine), "t").is_ok());
}

#[test]
fn a_file_that_cannot_be_built_on_is_not_replaced_by_a_plain_copy() {
    assert!(write(&Doc::default(), Some(b"not a Word file")).is_err());
}

fn run(text: &str) -> Run {
    Run {
        text: text.into(),
        ..Run::default()
    }
}

fn block(style: &str, runs: Vec<Run>) -> Block {
    Block {
        style: style.into(),
        runs,
        ..Block::default()
    }
}

#[test]
fn round_trip_keeps_text_styles_and_page() {
    let doc = Doc {
        title: "t".into(),
        settings: Settings {
            page: "a5".into(),
            landscape: true,
            font: "Georgia".into(),
            size: 11.0,
            ..Settings::default()
        },
        blocks: vec![
            block("h1", vec![run("Bölüm 1 — İstanbul <&>")]),
            Block {
                align: Some("justify".into()),
                ..block(
                    "p",
                    vec![
                        run("Plain\ttab\nline\u{c}page "),
                        Run {
                            b: true,
                            i: true,
                            u: true,
                            size: Some(18.0),
                            font: Some("Arial".into()),
                            ..run("fancy")
                        },
                    ],
                )
            },
            block("p", vec![]),
        ],
        ..Doc::default()
    };
    let (bytes, notes) = write(&doc, None).unwrap();
    let (back, kept) = read(&bytes, "t").unwrap();
    assert_eq!(back.blocks, doc.blocks);
    assert_eq!(back.settings, doc.settings);
    assert!(notes.is_empty() && kept.is_empty(), "{kept:?}");
}

/// A small "real Word" file: localised heading id, indents, line spacing,
/// a footnote mark, superscript, a table, a header part and odd margins.
fn word_file() -> Vec<u8> {
    let p = |props: &str, runs: &str| format!("<w:p><w:pPr>{props}</w:pPr>{runs}</w:p>");
    let t = |text: &str| format!(r#"<w:r><w:t xml:space="preserve">{text}</w:t></w:r>"#);
    let indent = r#"<w:spacing w:line="480" w:lineRule="auto"/><w:ind w:firstLine="720"/>"#;
    let body = [
        p(r#"<w:pStyle w:val="Balk1"/>"#, &t("Chapter One")),
        p(
            indent,
            &format!(
                r#"{}<w:r><w:rPr><w:color w:val="FF0000"/></w:rPr><w:t>red fox</w:t></w:r><w:r><w:footnoteReference w:id="1"/></w:r>{}<w:r><w:rPr><w:vertAlign w:val="superscript"/></w:rPr><w:t>th</w:t></w:r>"#,
                t("The "),
                t(" ran on the 4")
            ),
        ),
        format!(
            "<w:tbl><w:tblPr/><w:tblGrid><w:gridCol/><w:gridCol/></w:tblGrid><w:tr><w:tc>{}</w:tc><w:tc>{}</w:tc></w:tr></w:tbl>",
            p("", &t("left")),
            p("", &t("right"))
        ),
        p(indent, &t("The end.")),
    ]
    .concat();
    let document = format!(
        r#"<?xml version="1.0"?><w:document xmlns:w="{W}"><w:body>{body}<w:sectPr><w:pgSz w:w="11906" w:h="16838"/><w:pgMar w:top="2000" w:left="1234"/></w:sectPr></w:body></w:document>"#
    );
    let styles = format!(
        r#"<?xml version="1.0"?><w:styles xmlns:w="{W}"><w:style w:type="paragraph" w:styleId="Normal"><w:name w:val="Normal"/></w:style><w:style w:type="paragraph" w:styleId="Balk1"><w:name w:val="heading 1"/></w:style></w:styles>"#
    );
    let mut zip = ZipWriter::new(Cursor::new(Vec::new()));
    for (name, data) in [
        ("word/document.xml", document.as_str()),
        ("word/styles.xml", styles.as_str()),
        ("word/header1.xml", "<header/>"),
        ("[Content_Types].xml", "<Types></Types>"),
    ] {
        zip.start_file(name, SimpleFileOptions::default()).unwrap();
        zip.write_all(data.as_bytes()).unwrap();
    }
    zip.finish().unwrap().into_inner()
}

fn part(bytes: &[u8], name: &str) -> String {
    read_part(&mut ZipArchive::new(Cursor::new(bytes)).unwrap(), name).unwrap()
}

#[test]
fn saving_an_unchanged_word_file_changes_nothing() {
    let file = word_file();
    let (doc, kept) = read(&file, "t").unwrap();
    assert_eq!(doc.blocks[0].style, "h1");
    assert!(kept.iter().any(|k| k.starts_with("Footnotes")), "{kept:?}");
    let (saved, notes) = write(&doc, Some(&file)).unwrap();
    for name in ["word/document.xml", "word/styles.xml", "word/header1.xml"] {
        assert_eq!(part(&saved, name), part(&file, name), "{name}");
    }
    assert!(notes.is_empty());
}

#[test]
fn editing_keeps_what_the_editor_does_not_show() {
    let file = word_file();
    let (mut doc, _) = read(&file, "t").unwrap();
    // Change a word after the footnote mark, edit a table cell, then press
    // Enter at the end (the browser copies the paragraph's mark).
    retype(&mut doc.blocks[1], "ran", "slept");
    doc.blocks[3].runs = vec![run("RIGHT")];
    let mut added = doc.blocks[4].clone();
    added.runs = vec![run("And after.")];
    doc.blocks.push(added);
    let (saved, notes) = write(&doc, Some(&file)).unwrap();
    let xml = part(&saved, "word/document.xml");
    for kept in [
        r#"<w:color w:val="FF0000"/></w:rPr><w:t xml:space="preserve">red fox"#,
        r#"<w:footnoteReference w:id="1"/>"#,
        r#"<w:vertAlign w:val="superscript"/></w:rPr><w:t xml:space="preserve">th"#,
        " slept on the 4",
        "<w:tbl><w:tblPr/>",
        ">left<",
        ">RIGHT<",
        r#"w:top="2000" w:left="1234""#,
    ] {
        assert!(xml.contains(kept), "{kept} missing from {xml}");
    }
    // Both the old last paragraph and the new one are indented.
    assert_eq!(xml.matches(r#"w:firstLine="720""#).count(), 3, "{xml}");
    assert!(xml.find("The end.") < xml.find("And after."));
    assert!(notes.is_empty(), "{notes:?}");
}

/// Paragraphs of the saved file as (properties and runs), after checking
/// that it is well formed and that every cell ends with a paragraph.
fn save(doc: &Doc, file: &[u8]) -> (String, Vec<String>) {
    let (saved, notes) = write(doc, Some(file)).unwrap();
    let xml = part(&saved, "word/document.xml");
    roxmltree::Document::parse(&xml).unwrap();
    assert!(!xml.contains("</w:tbl></w:tc>"), "{xml}");
    (xml, notes)
}

fn paragraph_with<'a>(xml: &'a str, text: &str) -> &'a str {
    xml.split("</w:p>")
        .find(|p| p.contains(text))
        .unwrap_or_else(|| panic!("{text}: {xml}"))
}

/// Changes words as typing does: the formatting around them stays.
fn retype(block: &mut Block, from: &str, to: &str) {
    let run = block.runs.iter_mut().find(|r| r.text.contains(from));
    let run = run.unwrap_or_else(|| panic!("{from}"));
    run.text = run.text.replace(from, to);
}

fn text_of(block: &Block) -> String {
    block.runs.iter().map(|r| r.text.as_str()).collect()
}

#[test]
fn a_fix_followed_by_a_longer_new_paragraph() {
    let file = word_file();
    let (mut doc, _) = read(&file, "t").unwrap();
    retype(&mut doc.blocks[1], "The ", "Teh ");
    let long = "A much longer paragraph than the one before it, typed after pressing Enter.";
    doc.blocks.insert(2, block("p", vec![run(long)]));
    let (xml, _) = save(&doc, &file);
    let old = paragraph_with(&xml, "red fox");
    for kept in ["footnoteReference", "FF0000", "superscript", "firstLine"] {
        assert!(old.contains(kept), "{kept}: {old}");
    }
    assert!(!paragraph_with(&xml, "much longer").contains("footnoteReference"));
}

#[test]
fn two_edits_in_one_paragraph_keep_what_lies_between() {
    let file = word_file();
    let (mut doc, _) = read(&file, "t").unwrap();
    retype(&mut doc.blocks[1], "The ", "A ");
    doc.blocks[1].runs.push(run(" of May"));
    let (xml, _) = save(&doc, &file);
    assert!(
        xml.contains(r#"<w:color w:val="FF0000"/></w:rPr><w:t xml:space="preserve">red fox"#),
        "{xml}"
    );
    assert!(
        xml.contains(r#"<w:vertAlign w:val="superscript"/></w:rPr><w:t xml:space="preserve">th"#),
        "{xml}"
    );
    assert!(xml.find("red fox") < xml.find("footnoteReference"));
    assert!(xml.find("footnoteReference") < xml.find(" ran on"));
    // What was typed after "4th" is not superscript.
    let after = &xml[xml.find(" of May").unwrap() - 90..xml.find(" of May").unwrap()];
    assert!(!after.contains("superscript"), "{after}");
}

#[test]
fn splitting_merging_and_restyling_keep_footnotes() {
    let file = word_file();
    let (original, _) = read(&file, "t").unwrap();
    let text = text_of(&original.blocks[1]);
    // Split after "The "; the footnote goes with the second half.
    let mut doc = original.clone();
    doc.blocks[1].runs = vec![run(&text[..4])];
    doc.blocks.insert(2, block("p", vec![run(&text[4..])]));
    let (xml, notes) = save(&doc, &file);
    assert!(
        paragraph_with(&xml, "red fox").contains("footnoteReference"),
        "{xml}"
    );
    assert_eq!(xml.matches("footnoteReference").count(), 1);
    assert!(notes.is_empty(), "{notes:?}");
    // Merge it into the heading.
    let mut doc = original.clone();
    let merged = doc.blocks.remove(1);
    doc.blocks[0].runs.extend(merged.runs);
    let (xml, _) = save(&doc, &file);
    let first = paragraph_with(&xml, "Chapter One");
    assert!(
        first.contains("footnoteReference") && first.contains("FF0000"),
        "{first}"
    );
    // Change its style.
    let mut doc = original.clone();
    doc.blocks[1].style = "h3".into();
    let (xml, _) = save(&doc, &file);
    let p = paragraph_with(&xml, "red fox");
    assert!(
        p.contains("Heading3") && p.contains("footnoteReference") && p.contains("FF0000"),
        "{p}"
    );
}

#[test]
fn enter_inside_a_table_cell_stays_in_that_cell() {
    let file = word_file();
    let (original, _) = read(&file, "t").unwrap();
    for (i, name) in [(2, "left"), (3, "right")] {
        let mut doc = original.clone();
        doc.blocks[i].runs = vec![run(&name[..2])];
        doc.blocks.insert(i + 1, block("p", vec![run(&name[2..])]));
        let (xml, notes) = save(&doc, &file);
        let cells: Vec<&str> = xml.split("<w:tc>").skip(1).collect();
        let cell = cells[i - 2].split("</w:tc>").next().unwrap();
        assert!(
            cell.contains(&name[..2]) && cell.contains(&name[2..]),
            "{cell}"
        );
        assert!(notes.is_empty(), "{notes:?}");
    }
}

#[test]
fn a_section_break_stays_where_the_text_was() {
    let p = |props: &str, text: &str| {
        format!("<w:p><w:pPr>{props}</w:pPr><w:r><w:t>{text}</w:t></w:r></w:p>")
    };
    let body = [
        p("", "one"),
        p("<w:sectPr/>", "end of part one"),
        p("", "two"),
    ]
    .concat();
    let document = format!(r#"<w:document xmlns:w="{W}"><w:body>{body}</w:body></w:document>"#);
    let mut zip = ZipWriter::new(Cursor::new(Vec::new()));
    zip.start_file("word/document.xml", SimpleFileOptions::default())
        .unwrap();
    zip.write_all(document.as_bytes()).unwrap();
    let file = zip.finish().unwrap().into_inner();
    let (original, _) = read(&file, "t").unwrap();
    // Deleting the last paragraph of the part moves the break up, not down.
    let mut doc = original.clone();
    doc.blocks.remove(1);
    let (xml, _) = save(&doc, &file);
    assert!(paragraph_with(&xml, ">one<").contains("sectPr"), "{xml}");
    assert!(!paragraph_with(&xml, ">two<").contains("sectPr"));
    // Splitting it keeps the break after the second half.
    let mut doc = original.clone();
    doc.blocks[1].runs = vec![run("end of ")];
    doc.blocks.insert(2, block("p", vec![run("part one")]));
    let (xml, _) = save(&doc, &file);
    assert!(paragraph_with(&xml, "part one").contains("sectPr"), "{xml}");
    assert_eq!(xml.matches("sectPr").count(), 1);
}

#[test]
fn links_and_content_controls_survive_editing() {
    let body = r#"<w:p><w:hyperlink w:anchor="x"><w:r><w:t>link text</w:t></w:r></w:hyperlink><w:r><w:t xml:space="preserve"> and </w:t></w:r><w:sdt><w:sdtPr><w:id w:val="7"/></w:sdtPr><w:sdtContent><w:r><w:t>control</w:t></w:r></w:sdtContent></w:sdt></w:p>"#;
    let document = format!(r#"<w:document xmlns:w="{W}"><w:body>{body}</w:body></w:document>"#);
    let mut zip = ZipWriter::new(Cursor::new(Vec::new()));
    zip.start_file("word/document.xml", SimpleFileOptions::default())
        .unwrap();
    zip.write_all(document.as_bytes()).unwrap();
    let file = zip.finish().unwrap().into_inner();
    let (mut doc, _) = read(&file, "t").unwrap();
    // Split in the middle of the content control's text.
    doc.blocks[0].runs = vec![run("link text, and con")];
    doc.blocks.push(block("p", vec![run("trol")]));
    let (xml, notes) = save(&doc, &file);
    assert!(notes.is_empty(), "{notes:?}");
    assert!(xml.contains(r#"<w:hyperlink w:anchor="x">"#), "{xml}");
    assert_eq!(xml.matches(r#"<w:id w:val="7"/>"#).count(), 1, "{xml}");
    assert_eq!(xml.matches("<w:sdtContent>").count(), 1, "{xml}");
}

#[test]
fn deleting_and_restyling() {
    let file = word_file();
    let (mut doc, _) = read(&file, "t").unwrap();
    doc.blocks.remove(2); // the left cell
    doc.blocks.remove(1); // the paragraph with the footnote
    doc.blocks[0].style = "h2".into();
    doc.settings.page = "a5".into();
    doc.settings.font = "Arial".into();
    let (saved, notes) = write(&doc, Some(&file)).unwrap();
    let xml = part(&saved, "word/document.xml");
    assert!(xml.contains("<w:tc><w:p/></w:tc>"), "{xml}");
    assert!(xml.contains(r#"<w:pStyle w:val="Heading2"/>"#), "{xml}");
    assert!(xml.contains(r#"<w:pgSz w:w="8391""#), "{xml}");
    let styles = part(&saved, "word/styles.xml");
    assert!(styles.contains("heading 2") && styles.contains(r#"w:ascii="Arial""#));
    assert!(notes.iter().any(|n| n.contains("footnote")), "{notes:?}");
}

fn zipped(parts: &[(&str, String)]) -> Vec<u8> {
    let mut zip = ZipWriter::new(Cursor::new(Vec::new()));
    for (name, data) in parts {
        zip.start_file(*name, SimpleFileOptions::default()).unwrap();
        zip.write_all(data.as_bytes()).unwrap();
    }
    zip.finish().unwrap().into_inner()
}

fn rels_xml(entries: &str) -> String {
    format!(
        r#"<?xml version="1.0"?><Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">{entries}</Relationships>"#
    )
}

/// Written by hand as Word writes it: numbering from a list style and from
/// the paragraph, a definition standing for another, links of every kind,
/// a double strikethrough and an exact line height.
fn listed_file() -> Vec<u8> {
    let p = |props: &str, runs: &str| format!("<w:p><w:pPr>{props}</w:pPr>{runs}</w:p>");
    let t = |text: &str| format!(r#"<w:r><w:t xml:space="preserve">{text}</w:t></w:r>"#);
    let num = |id, level| {
        format!(r#"<w:numPr><w:ilvl w:val="{level}"/><w:numId w:val="{id}"/></w:numPr>"#)
    };
    let styled = r#"<w:pStyle w:val="ListNumber"/>"#;
    let body = [
        p("", &format!(
            r#"<w:hyperlink r:id="rId7" w:history="1" w:tooltip="tip"><w:r><w:rPr><w:rStyle w:val="Hyperlink"/></w:rPr><w:t>web</w:t></w:r></w:hyperlink>{}<w:hyperlink w:anchor="_Toc1"><w:r><w:t>inside</w:t></w:r></w:hyperlink>{}<w:hyperlink r:id="rId8"><w:r><w:t>disk</w:t></w:r></w:hyperlink><w:r><w:rPr><w:dstrike/></w:rPr><w:t xml:space="preserve"> gone</w:t></w:r>"#,
            t(" and "), t(" and ")
        )),
        p(styled, &t("first")),
        p(styled, &t("second")),
        p(&format!("{styled}{}", num(5, 1)), &t("nested")),
        p(r#"<w:spacing w:line="300" w:lineRule="exact"/><w:ind w:left="1440" w:firstLine="360"/>"#, &t("between")),
        p(&num(6, 0), &t("restarted")),
        p(&num(7, 0), &t("dotted")),
    ]
    .concat();
    let document = format!(
        r#"<?xml version="1.0"?><w:document xmlns:w="{W}" xmlns:r="{R}"><w:body>{body}</w:body></w:document>"#
    );
    let styles = format!(
        r#"<?xml version="1.0"?><w:styles xmlns:w="{W}"><w:style w:type="paragraph" w:default="1" w:styleId="Normal"><w:name w:val="Normal"/></w:style><w:style w:type="paragraph" w:styleId="ListBase"><w:name w:val="List Base"/><w:pPr><w:numPr><w:numId w:val="5"/></w:numPr></w:pPr></w:style><w:style w:type="paragraph" w:styleId="ListNumber"><w:name w:val="List Number"/><w:basedOn w:val="ListBase"/></w:style><w:style w:type="numbering" w:styleId="Dots"><w:name w:val="Dots"/><w:pPr><w:numPr><w:numId w:val="8"/></w:numPr></w:pPr></w:style><w:style w:type="character" w:styleId="Hyperlink"><w:name w:val="Hyperlink"/><w:rPr><w:u w:val="single"/></w:rPr></w:style></w:styles>"#
    );
    let lvl = |level, format: &str| {
        format!(
            r#"<w:lvl w:ilvl="{level}"><w:start w:val="1"/><w:numFmt w:val="{format}"/></w:lvl>"#
        )
    };
    let numbering = format!(
        r#"<?xml version="1.0"?><w:numbering xmlns:w="{W}"><w:abstractNum w:abstractNumId="0">{}{}</w:abstractNum><w:abstractNum w:abstractNumId="1"><w:numStyleLink w:val="Dots"/></w:abstractNum><w:abstractNum w:abstractNumId="2"><w:styleLink w:val="Dots"/>{}</w:abstractNum><w:num w:numId="5"><w:abstractNumId w:val="0"/></w:num><w:num w:numId="6"><w:abstractNumId w:val="0"/><w:lvlOverride w:ilvl="0"><w:startOverride w:val="1"/></w:lvlOverride></w:num><w:num w:numId="7"><w:abstractNumId w:val="1"/></w:num><w:num w:numId="8"><w:abstractNumId w:val="2"/></w:num></w:numbering>"#,
        lvl(0, "upperRoman"),
        lvl(1, "bullet"),
        lvl(0, "bullet"),
    );
    let link = |id, target| {
        format!(
            r#"<Relationship Id="{id}" Type="{R}/hyperlink" Target="{target}" TargetMode="External"/>"#
        )
    };
    let rels = rels_xml(&format!(
        r#"{}{}<Relationship Id="rId2" Type="{R}/numbering" Target="numbering.xml"/>"#,
        link("rId7", "http://localhost/a/"),
        link("rId8", "file:/etc/passwd")
    ));
    zipped(&[
        ("word/document.xml", document),
        ("word/styles.xml", styles),
        ("word/numbering.xml", numbering),
        ("word/_rels/document.xml.rels", rels),
    ])
}

fn list(kind: &str, level: u8) -> Option<List> {
    Some(List {
        kind: kind.into(),
        level,
    })
}

fn paragraphs(xml: &str) -> Vec<&str> {
    let body = &xml[xml.find("<w:body>").unwrap() + 8..xml.find("</w:body>").unwrap()];
    body.split_inclusive("</w:p>").collect()
}

#[test]
fn lists_and_links_of_a_word_file_are_shown() {
    let (doc, kept) = read(&listed_file(), "t").unwrap();
    let lists: Vec<_> = doc.blocks.iter().map(|b| b.list.clone()).collect();
    assert_eq!(
        lists,
        [
            None,
            list("number", 0),
            list("number", 0),
            list("bullet", 1),
            None,
            list("number", 0),
            list("bullet", 0),
        ]
    );
    assert_eq!((doc.blocks[4].indent, doc.blocks[4].line), (Some(2), None));
    let runs = &doc.blocks[0].runs;
    assert_eq!(runs[0].link.as_deref(), Some("http://localhost/a/"));
    // The underline of the link's style is not formatting of the text.
    assert!(!runs[0].u);
    assert_eq!(runs.iter().filter(|r| r.link.is_some()).count(), 1);
    assert!(runs.last().unwrap().s);
    for note in ["Exact line spacing", "First-line", "Links within"] {
        assert!(kept.iter().any(|k| k.contains(note)), "{kept:?}");
    }
}

#[test]
fn saving_lists_and_links_unchanged_keeps_every_byte() {
    for file in [listed_file(), sample("lists.docx")] {
        let (doc, _) = read(&file, "t").unwrap();
        let (saved, notes) = write(&doc, Some(&file)).unwrap();
        assert!(notes.is_empty());
        for name in [
            "word/document.xml",
            "word/styles.xml",
            "word/numbering.xml",
            "word/_rels/document.xml.rels",
        ] {
            assert_eq!(part(&saved, name), part(&file, name), "{name}");
        }
    }
}

fn sample(name: &str) -> Vec<u8> {
    let path = format!("{}/tests/samples/{name}", env!("CARGO_MANIFEST_DIR"));
    std::fs::read(path).unwrap()
}

/// A file written by LibreOffice.
#[test]
fn changing_one_paragraph_leaves_the_others_byte_for_byte() {
    let file = sample("lists.docx");
    let (original, _) = read(&file, "t").unwrap();
    let before = part(&file, "word/document.xml");
    for changed in 0..original.blocks.len() {
        let mut doc = original.clone();
        doc.blocks[changed].runs.last_mut().unwrap().text += " more";
        let (xml, _) = save(&doc, &file);
        let pairs = paragraphs(&before).into_iter().zip(paragraphs(&xml));
        let different: Vec<usize> = pairs
            .enumerate()
            .filter(|(_, (a, b))| a != b)
            .map(|(i, _)| i)
            .collect();
        assert_eq!(different, [changed]);
        let (back, _) = read(&write(&doc, Some(&file)).unwrap().0, "t").unwrap();
        assert_eq!(back.blocks, doc.blocks, "{changed}");
    }
}

#[test]
fn a_changed_link_or_mark_keeps_what_is_around_it() {
    let file = listed_file();
    let (mut doc, _) = read(&file, "t").unwrap();
    // Typing inside a link stays in it; striking is kept as it was.
    retype(&mut doc.blocks[0], "web", "website");
    retype(&mut doc.blocks[0], " gone", " long gone");
    let (xml, _) = save(&doc, &file);
    assert!(xml.contains(r#"<w:hyperlink r:id="rId7" w:history="1" w:tooltip="tip">"#));
    assert_eq!(xml.matches("<w:hyperlink").count(), 3, "{xml}");
    assert!(xml.contains("<w:dstrike/>"), "{xml}");
    // Another address, and one more link.
    doc.blocks[0].runs[0].link = Some("http://localhost/b?a=1&b=2".into());
    doc.blocks[4].runs[0].link = Some("mailto:b@localhost".into());
    let (saved, _) = write(&doc, Some(&file)).unwrap();
    let rels = part(&saved, "word/_rels/document.xml.rels");
    assert!(rels.contains("http://localhost/b?a=1&amp;b=2"), "{rels}");
    assert!(rels.contains("mailto:b@localhost"), "{rels}");
    assert_eq!(read(&saved, "t").unwrap().0.blocks, doc.blocks);
    // No link any more: its look goes, the internal link stays.
    doc.blocks[0].runs[0].link = None;
    let (xml, _) = save(&doc, &file);
    let first = paragraphs(&xml)[0];
    assert!(
        !first.contains("rId7") && !first.contains("Hyperlink\""),
        "{first}"
    );
    assert!(first.contains(r#"w:anchor="_Toc1""#), "{first}");
}

#[test]
fn lists_are_changed_without_touching_the_others() {
    let file = listed_file();
    let (original, _) = read(&file, "t").unwrap();
    let before = part(&file, "word/document.xml");
    let mut doc = original.clone();
    // A new item, one taken out of its style's list, one moved a level
    // down and a new list after ordinary text.
    let mut added = doc.blocks[1].clone();
    added.runs = vec![run("added")];
    doc.blocks[2].list = None;
    doc.blocks.insert(2, added);
    doc.blocks[6].list = list("bullet", 1);
    doc.blocks.push(block("p", vec![run("text")]));
    let mut new = block("p", vec![run("new list")]);
    new.list = list("number", 0);
    doc.blocks.push(new);
    let (saved, _) = write(&doc, Some(&file)).unwrap();
    assert_eq!(read(&saved, "t").unwrap().0.blocks, doc.blocks);
    let xml = part(&saved, "word/document.xml");
    assert!(paragraph_with(&xml, ">restarted<").contains(r#"<w:numId w:val="6"/>"#));
    for untouched in [0, 1, 3, 4, 6] {
        let p = paragraphs(&before)[untouched];
        assert!(xml.contains(p), "{untouched}: {xml}");
    }
    // The new item needs nothing of its own: its style numbers it.
    assert!(!paragraph_with(&xml, ">added<").contains("numPr"), "{xml}");
    assert!(paragraph_with(&xml, ">second<").contains(r#"<w:numId w:val="0"/>"#));
    // The new list looks like VocalInk's and leaves the old definitions.
    let numbering = part(&saved, "word/numbering.xml");
    let old = part(&file, "word/numbering.xml");
    assert!(numbering.contains("56490002") && numbering.contains("startOverride"));
    for definition in old.split_inclusive("</w:abstractNum>").take(3) {
        let definition = definition.split_once("<w:abstractNum ").unwrap().1;
        assert!(numbering.contains(definition), "{numbering}");
    }
    assert!(numbering.rfind("<w:abstractNum ") < numbering.find("<w:num "));
    // Saving again adds no second definition.
    let mut again = read(&saved, "t").unwrap().0;
    again.blocks.push(block("p", vec![run("text")]));
    let mut third = block("p", vec![run("third")]);
    third.list = list("number", 0);
    again.blocks.push(third);
    let (twice, _) = write(&again, Some(&saved)).unwrap();
    assert_eq!(
        part(&twice, "word/numbering.xml")
            .matches("56490002")
            .count(),
        1
    );
    assert_eq!(read(&twice, "t").unwrap().0.blocks, again.blocks);
}

#[test]
fn a_file_without_lists_gets_what_they_need() {
    let file = word_file();
    let (mut doc, _) = read(&file, "t").unwrap();
    doc.blocks[3].list = list("bullet", 0);
    doc.blocks[1].runs[0].link = Some("http://localhost/a".into());
    doc.blocks[0].indent = Some(1);
    doc.blocks[0].line = Some(2.0);
    let (saved, _) = write(&doc, Some(&file)).unwrap();
    for name in ["word/numbering.xml", "word/_rels/document.xml.rels"] {
        parse_xml(&part(&saved, name)).unwrap();
    }
    assert!(part(&saved, "word/styles.xml").contains(r#"w:styleId="Hyperlink""#));
    assert!(part(&saved, "word/document.xml").contains("xmlns:r="));
    assert_eq!(read(&saved, "t").unwrap().0.blocks, doc.blocks);
}

#[test]
fn a_document_from_before_removes_nothing_from_its_file() {
    let file = listed_file();
    let (mut doc, _) = read(&file, "t").unwrap();
    let was = doc.blocks.clone();
    doc.fields = 0;
    for block in &mut doc.blocks {
        (block.list, block.indent, block.line) = (None, None, None);
        for run in &mut block.runs {
            (run.s, run.link) = (false, None);
        }
    }
    for i in [0, 1, 3, 6] {
        doc.blocks[i].runs.push(run(" x"));
    }
    // Split an item.
    doc.blocks[2].runs = vec![run("sec")];
    doc.blocks.insert(3, block("p", vec![run("ond")]));
    let (saved, _) = write(&doc, Some(&file)).unwrap();
    let (back, _) = read(&saved, "t").unwrap();
    let lists = |blocks: &[Block]| -> Vec<_> { blocks.iter().map(|b| b.list.clone()).collect() };
    let mut expected = lists(&was);
    expected.insert(3, list("number", 0));
    assert_eq!(lists(&back.blocks), expected);
    let xml = part(&saved, "word/document.xml");
    assert!(
        xml.contains("<w:dstrike/>") && xml.contains("rId7"),
        "{xml}"
    );
}

#[test]
fn circles_and_floods_of_definitions_end() {
    let style = |id: &str, based: &str| {
        format!(
            r#"<w:style w:type="paragraph" w:styleId="{id}"><w:basedOn w:val="{based}"/></w:style>"#
        )
    };
    let styles = format!(
        r#"<w:styles xmlns:w="{W}">{}{}<w:style w:type="numbering" w:styleId="S"><w:pPr><w:numPr><w:numId w:val="1"/></w:numPr></w:pPr></w:style></w:styles>"#,
        style("A", "B"),
        style("B", "A")
    );
    let definitions: String = (0..20_000)
        .map(|n| format!(r#"<w:abstractNum w:abstractNumId="{n}"><w:numStyleLink w:val="S"/></w:abstractNum><w:num w:numId="{n}"><w:abstractNumId w:val="{n}"/></w:num>"#))
        .collect();
    let numbering = format!(r#"<w:numbering xmlns:w="{W}">{definitions}</w:numbering>"#);
    let body = r#"<w:p><w:pPr><w:pStyle w:val="A"/><w:numPr><w:ilvl w:val="4000000000"/><w:numId w:val="1"/></w:numPr><w:ind w:left="99999999999"/></w:pPr></w:p>"#;
    let document = format!(r#"<w:document xmlns:w="{W}"><w:body>{body}</w:body></w:document>"#);
    let file = zipped(&[
        ("word/document.xml", document),
        ("word/styles.xml", styles),
        ("word/numbering.xml", numbering),
    ]);
    let (doc, _) = read(&file, "t").unwrap();
    assert_eq!(doc.blocks[0].list, None);

    // An address that every one of many stretches would copy.
    let target = format!("http://localhost/a/{}", "a".repeat(2000));
    let runs = "<w:r><w:t>a</w:t></w:r>".repeat(10_000);
    let document = format!(
        r#"<w:document xmlns:w="{W}" xmlns:r="{R}"><w:body><w:p><w:hyperlink r:id="x">{runs}</w:hyperlink></w:p></w:body></w:document>"#
    );
    let rels = rels_xml(&format!(
        r#"<Relationship Id="x" Type="{R}/hyperlink" Target="{target}" TargetMode="External"/>"#
    ));
    let file = zipped(&[
        ("word/document.xml", document),
        ("word/_rels/document.xml.rels", rels),
    ]);
    let error = read(&file, "t").unwrap_err();
    assert!(error.to_string().contains("too large"), "{error}");
}

/// The paragraphs' text with a sign for each thing the editor does not show.
fn skeleton(xml: &str) -> String {
    let parsed = parse_xml(xml).unwrap();
    let mut out = String::new();
    for n in parsed.descendants().filter(Node::is_element) {
        let kind = n.attribute((W, "fldCharType"));
        out.push_str(match n.tag_name().name() {
            "t" => n.text().unwrap_or(""),
            "p" if !out.is_empty() => "¶",
            "footnoteReference" => "¹",
            "commentRangeStart" => "(",
            "commentRangeEnd" => ")",
            "commentReference" => "©",
            "bookmarkStart" => "<",
            "bookmarkEnd" => ">",
            "fldChar" if kind == Some("begin") => "{",
            "fldChar" if kind == Some("separate") => "|",
            "fldChar" => "}",
            "sdtContent" => "⟦",
            "fldSimple" => "§",
            "permStart" => "«",
            "permEnd" => "»",
            "moveTo" => "→",
            "dir" => "↔",
            "smartTag" => "#",
            _ => "",
        });
    }
    out
}

fn r(text: &str) -> String {
    format!(r#"<w:r><w:t xml:space="preserve">{text}</w:t></w:r>"#)
}

/// `body` saved after the first paragraph's text went from `from` to `to`,
/// with `bold` words made bold.
fn edited(body: &str, from: &str, to: &str, change: impl Fn(&mut Run)) -> String {
    let file = package(body);
    let (mut doc, _) = read(&file, "t").unwrap();
    let text = text_of(&doc.blocks[0]);
    assert!(text.contains(from), "{from} in {text}");
    let (a, z) = text.split_once(from).unwrap();
    let mut changed = run(to);
    change(&mut changed);
    doc.blocks[0].runs = [run(a), changed, run(z)]
        .into_iter()
        .filter(|r| !r.text.is_empty())
        .collect();
    save(&doc, &file).0
}

#[test]
fn marks_stay_beside_their_words_when_text_changes() {
    let body = format!(
        "<w:p>{}{}{}<w:r><w:footnoteReference w:id=\"1\"/></w:r>{}\
         <w:commentRangeStart w:id=\"2\"/>{}<w:commentRangeEnd w:id=\"2\"/>\
         <w:r><w:commentReference w:id=\"2\"/></w:r>{}\
         <w:bookmarkStart w:id=\"3\" w:name=\"_Ref1\"/>{}<w:bookmarkEnd w:id=\"3\"/>{}\
         <w:r><w:fldChar w:fldCharType=\"begin\"/></w:r><w:r><w:instrText> REF _Ref1 </w:instrText></w:r>\
         <w:r><w:fldChar w:fldCharType=\"separate\"/></w:r>{}<w:r><w:fldChar w:fldCharType=\"end\"/></w:r>{}\
         <w:sdt><w:sdtPr><w:id w:val=\"7\"/></w:sdtPr><w:sdtContent>{}</w:sdtContent></w:sdt>{}</w:p>",
        r("The "),
        r(""),
        r("foo"),
        r(" ran "),
        r("very far"),
        r(" to "),
        r("the mill"),
        r(", see "),
        r("page 4"),
        r(" and "),
        r("Client"),
        r(" paid."),
    );
    let (plain_body, same) = (
        "The foo¹ ran (very far)© to <the mill>, see {|page 4} and ⟦Client paid.",
        |_: &mut Run| {},
    );
    let kept = |xml: String, want: &str| assert_eq!(skeleton(&xml), want, "{xml}");
    let bold = |r: &mut Run| r.b = true;
    let font = |r: &mut Run| r.font = Some("Arial".into());
    for word in ["foo", "very far", "the mill", "page 4", "Client"] {
        kept(edited(&body, word, word, bold), plain_body);
        kept(edited(&body, word, word, font), plain_body);
        let upper = word.to_uppercase();
        kept(
            edited(&body, word, &upper, same),
            &plain_body.replace(word, &upper),
        );
    }
    // Corrections.
    for (from, to) in [
        ("foo", "fool"),
        ("foo", "fox"),
        ("foo", "dog"),
        ("very far", "quite far"),
        ("the mill", "a mill"),
        ("page 4", "page 14"),
        ("Client", "Tenant"),
    ] {
        kept(edited(&body, from, to, same), &plain_body.replace(from, to));
    }
    // Typed before a field or a range, and after a footnote.
    kept(
        edited(&body, "see ", "see also ", same),
        &plain_body.replace("see ", "see also "),
    );
    kept(
        edited(&body, " ran", " then ran", same),
        &plain_body.replace(" ran", " then ran"),
    );
    // A rewritten sentence: everything is still there, paired and in order.
    let new = "Yesterday our dog walked slowly home, look at page 9 while Bob waited.";
    let file = package(&body);
    let (mut doc, _) = read(&file, "t").unwrap();
    doc.blocks[0].runs = vec![run(new)];
    let xml = save(&doc, &file).0;
    let signs: String = skeleton(&xml)
        .chars()
        .filter(|c| "¹()©<>{|}".contains(*c))
        .collect();
    assert_eq!(signs, "¹()©<>{|}", "{xml}");
    assert_eq!(
        read(&write(&doc, Some(&file)).unwrap().0, "t")
            .unwrap()
            .0
            .blocks,
        doc.blocks
    );
}

#[test]
fn repeated_fields_and_rare_wrappers_survive_editing() {
    let field = format!(
        r#"<w:fldSimple w:instr=" MERGEFIELD Name ">{}</w:fldSimple>"#,
        r("Ann")
    );
    let body = format!(
        "<w:p>{}{field}{}{field}{}<w:permStart w:id=\"1\"/>{}<w:permEnd w:id=\"1\"/>\
         <w:moveTo w:id=\"2\">{}</w:moveTo><w:dir w:val=\"rtl\">{}</w:dir>\
         <w:smartTag w:element=\"place\"><w:smartTagPr/>{}</w:smartTag></w:p>",
        r("Dear "),
        r(" and "),
        r(", "),
        r("you "),
        r("moved "),
        r("שלום "),
        r("Ankara"),
    );
    let xml = edited(&body, "Dear", "Hello", |_| {});
    assert_eq!(
        skeleton(&xml),
        "Hello §Ann and §Ann, «you »→moved ↔שלום #Ankara",
        "{xml}"
    );
}

/// The page takes the same table through `toDoc` and back
/// (tests/ui/editor.py): both must agree on what a field can hold.
#[test]
fn right_to_left_paragraphs_are_marked_and_read_back() {
    let aligned = |align: Option<&str>, text: &str| Block {
        align: align.map(Into::into),
        ..block("p", vec![run(text)])
    };
    let doc = Doc {
        blocks: vec![
            aligned(None, "123. مرحبا"),
            aligned(Some("right"), "שלום"),
            aligned(Some("left"), "مرحبا"),
            aligned(Some("justify"), "مرحبا"),
            aligned(Some("right"), "Hello"),
            block(
                "p",
                vec![
                    run("say "),
                    Run {
                        b: true,
                        ..run("مرحبا")
                    },
                ],
            ),
        ],
        ..Doc::default()
    };
    let (bytes, _) = write(&doc, None).unwrap();
    let xml = part(&bytes, "word/document.xml");
    let paras = paragraphs(&xml);
    let marked: Vec<bool> = paras.iter().map(|p| p.contains("<w:bidi/>")).collect();
    assert_eq!(marked[..6], [true, true, true, true, false, false], "{xml}");
    // As Word writes them: "left" is the side the line starts on.
    assert!(paras[1].contains(r#"<w:jc w:val="left"/>"#), "{xml}");
    assert!(paras[2].contains(r#"<w:jc w:val="right"/>"#), "{xml}");
    assert!(paras[4].contains(r#"<w:jc w:val="right"/>"#), "{xml}");
    assert!(
        paras[5].contains(r#"<w:r><w:t xml:space="preserve">say "#),
        "{xml}"
    );
    assert!(
        paras[5].contains("<w:rPr><w:b/><w:bCs/><w:rtl/></w:rPr>"),
        "{xml}"
    );
    // The right is where such a line starts anyway.
    let mut expected = doc.blocks.clone();
    expected[1].align = None;
    for (i, block) in expected.iter_mut().enumerate().take(6) {
        block.rtl = match i {
            0..=3 => Some(true),
            5 => Some(false),
            _ => None,
        };
    }
    assert_eq!(read(&bytes, "t").unwrap().0.blocks, expected);
}

#[test]
fn direction_is_written_only_where_the_text_was_changed() {
    let p = |props: &str, text: &str| {
        format!(r#"<w:p>{props}<w:r><w:t xml:space="preserve">{text}</w:t></w:r></w:p>"#)
    };
    // Neither has what this program would write.
    let unmarked = p("", "مرحبا");
    let marked = p("<w:pPr><w:bidi/></w:pPr>", "iPhone مرحبا");
    let file = package(&[unmarked.as_str(), &marked, &p("", "one"), &p("", "two")].concat());
    let (mut doc, _) = read(&file, "t").unwrap();
    let (xml, _) = save(&doc, &file);
    assert!(xml.contains(&unmarked) && xml.contains(&marked), "{xml}");
    retype(&mut doc.blocks[1], "iPhone", "iPad");
    retype(&mut doc.blocks[2], "one", "שלום");
    let (xml, _) = save(&doc, &file);
    assert!(xml.contains(&unmarked), "{xml}");
    assert!(paragraph_with(&xml, "iPad").contains("<w:bidi/>"), "{xml}");
    assert!(paragraph_with(&xml, "שלום").contains("<w:bidi/>"), "{xml}");
    assert!(!paragraph_with(&xml, "two").contains("bidi"), "{xml}");
    // Kept while it holds any right-to-left letter, wherever it stands.
    retype(&mut doc.blocks[0], "مرحبا", "USD مرحبا");
    let (xml, _) = save(&doc, &file);
    assert!(!paragraph_with(&xml, "USD").contains("bidi"), "{xml}");
    retype(&mut doc.blocks[0], "USD ", "");
    // Not given to one that only comes to hold such letters further on.
    retype(&mut doc.blocks[3], "two", "two שלום");
    let (xml, _) = save(&doc, &file);
    assert!(!paragraph_with(&xml, "two").contains("bidi"), "{xml}");
    // Where it cannot have come from here, it stays.
    retype(&mut doc.blocks[1], "iPad مرحبا", "just English");
    let (xml, _) = save(&doc, &file);
    assert!(paragraph_with(&xml, "just English").contains("<w:bidi/>"));
    retype(&mut doc.blocks[0], "مرحبا", "hello");
    let (xml, _) = save(&doc, &file);
    assert!(!paragraph_with(&xml, "hello").contains("bidi"), "{xml}");
}

#[test]
fn a_right_to_left_mark_is_taken_away_only_where_it_was_ours() {
    let p = |mark: &str, text: &str| {
        format!(
            r#"<w:p><w:pPr><w:bidi/>{mark}</w:pPr><w:r><w:t xml:space="preserve">{text}</w:t></w:r></w:p>"#
        )
    };
    let file = package(
        &[
            p("", "مرحبا"),
            p("<w:rPr><w:rtl/></w:rPr>", "שלום"),
            p("", "٥٠٠ ريال"),
        ]
        .concat(),
    );
    let (mut doc, _) = read(&file, "t").unwrap();
    retype(&mut doc.blocks[0], "مرحبا", "hello");
    retype(&mut doc.blocks[1], "שלום", "by Word");
    retype(&mut doc.blocks[2], "٥٠٠ ريال", "USD 500 ريال");
    let (xml, _) = save(&doc, &file);
    assert!(!paragraph_with(&xml, "hello").contains("bidi"), "{xml}");
    assert!(
        paragraph_with(&xml, "by Word").contains("<w:bidi/>"),
        "{xml}"
    );
    assert!(paragraph_with(&xml, "USD").contains("<w:bidi/>"), "{xml}");
}

/// Arabic templates give the direction by the style alone.
#[test]
fn a_new_style_keeps_the_direction_the_old_one_gave() {
    let styles = format!(
        r#"<w:styles xmlns:w="{W}"><w:style w:type="paragraph" w:styleId="Body"><w:pPr><w:bidi/></w:pPr></w:style></w:styles>"#
    );
    let p = r#"<w:p><w:pPr><w:pStyle w:val="Body"/><w:jc w:val="right"/></w:pPr><w:r><w:t>مرحبا بكم</w:t></w:r></w:p>"#;
    let document = format!(r#"<w:document xmlns:w="{W}"><w:body>{p}</w:body></w:document>"#);
    let file = zipped(&[("word/document.xml", document), ("word/styles.xml", styles)]);
    let (mut doc, _) = read(&file, "t").unwrap();
    for style in ["h1", "title"] {
        doc.blocks[0].style = style.into();
        let (xml, _) = save(&doc, &file);
        // The side stays too: "right" is the left of a right-to-left line.
        assert!(xml.contains("<w:bidi/>"), "{style}: {xml}");
        assert!(xml.contains(r#"<w:jc w:val="right"/>"#), "{style}: {xml}");
    }
    // Without such letters the new style decides.
    doc.blocks[0].style = "h1".into();
    doc.blocks[0].runs = vec![run("Hello")];
    let (xml, _) = save(&doc, &file);
    assert!(!xml.contains("<w:bidi"), "{xml}");
}

#[test]
fn a_direction_from_the_style_counts() {
    let styles = format!(
        r#"<w:styles xmlns:w="{W}"><w:style w:type="paragraph" w:styleId="Base"><w:pPr><w:bidi/></w:pPr></w:style><w:style w:type="paragraph" w:styleId="Body"><w:basedOn w:val="Base"/></w:style></w:styles>"#
    );
    let body = r#"<w:p><w:pPr><w:pStyle w:val="Body"/><w:jc w:val="right"/></w:pPr><w:r><w:t>مرحبا بكم</w:t></w:r></w:p>"#;
    let document = format!(r#"<w:document xmlns:w="{W}"><w:body>{body}</w:body></w:document>"#);
    let file = zipped(&[("word/document.xml", document), ("word/styles.xml", styles)]);
    let (mut doc, _) = read(&file, "t").unwrap();
    assert_eq!(doc.blocks[0].align.as_deref(), Some("left"));
    assert_eq!(doc.blocks[0].rtl, Some(true));
    retype(&mut doc.blocks[0], "بكم", "بك");
    let (xml, _) = save(&doc, &file);
    assert!(
        xml.contains(r#"<w:pPr><w:pStyle w:val="Body"/><w:jc w:val="right"/></w:pPr>"#),
        "{xml}"
    );
    // The side chosen on the page is written in Word's sense.
    doc.blocks[0].align = None;
    let (xml, _) = save(&doc, &file);
    assert!(xml.contains(r#"<w:jc w:val="left"/>"#), "{xml}");
    assert!(!xml.contains("<w:bidi"), "{xml}");
}

#[test]
fn typed_letters_take_their_own_direction() {
    let body = format!(
        r#"<w:p><w:pPr><w:bidi/></w:pPr><w:r><w:rPr><w:rtl/></w:rPr><w:t xml:space="preserve">هاتف </w:t></w:r>{}</w:p>"#,
        r("iPhone")
    );
    let file = package(&body);
    let (mut doc, _) = read(&file, "t").unwrap();
    retype(&mut doc.blocks[0], "iPhone", "iPad جديد");
    let (xml, _) = save(&doc, &file);
    let runs: Vec<&str> = xml.split("<w:r>").skip(1).collect();
    for run in runs {
        let arabic = run.contains("جديد") || run.contains("هاتف");
        assert_eq!(run.contains("<w:rtl/>"), arabic, "{xml}");
    }
}

#[test]
fn every_field_the_page_keeps_comes_through_a_word_file() {
    let table = include_str!("../../../tests/samples/fields.json");
    let table: serde_json::Value = serde_json::from_str(table).unwrap();
    let kept: Vec<Block> = serde_json::from_value(table["kept"].clone()).unwrap();
    for one in kept {
        let doc = Doc {
            blocks: vec![one],
            ..Doc::default()
        };
        let (bytes, _) = write(&doc, None).unwrap();
        assert_eq!(read(&bytes, "t").unwrap().0.blocks, doc.blocks);
    }
    for url in table["refused_links"].as_array().unwrap() {
        assert!(!safe_link(url.as_str().unwrap()), "{url}");
    }
}

/// A file of these paragraphs, and what is in it after `change`.
fn changed(body: &str, change: impl FnOnce(&mut Doc)) -> (String, Vec<String>) {
    let file = package(body);
    let (mut doc, _) = read(&file, "t").unwrap();
    change(&mut doc);
    save(&doc, &file)
}

#[test]
fn a_new_font_and_two_distant_typos_keep_tables_and_footnotes() {
    let p = |i: usize| {
        let text = format!("Clause {i} says that the tenant pays on the first day. ").repeat(8);
        format!(
            r#"<w:p><w:r><w:rPr><w:color w:val="FF0000"/></w:rPr><w:t xml:space="preserve">{text}</w:t></w:r><w:r><w:footnoteReference w:id="{i}"/></w:r></w:p>"#
        )
    };
    let cell = |i| format!("<w:tbl><w:tr><w:tc>{}</w:tc></w:tr></w:tbl>", p(i));
    let body: String = (0..80)
        .map(|i| if i % 10 == 5 { cell(i) } else { p(i) })
        .collect();
    let started = Instant::now();
    let (xml, notes) = changed(&body, |doc| {
        for run in doc.blocks.iter_mut().flat_map(|b| &mut b.runs) {
            run.font = Some("Arial".into());
        }
        retype(&mut doc.blocks[1], "tenant", "tenent");
        retype(&mut doc.blocks[78], "tenant", "tennant");
    });
    assert!(started.elapsed() < LONGEST_COMPARISON);
    assert_eq!(xml.matches("<w:tbl>").count(), 8);
    assert_eq!(xml.matches("FF0000").count(), 80);
    for i in 0..80 {
        let mark = format!(r#"w:footnoteReference w:id="{i}""#);
        let paragraph = paragraph_with(&xml, &mark);
        assert!(paragraph.contains(&format!("Clause {i} says")), "{i}");
    }
    assert!(notes.is_empty(), "{notes:?}");
}

#[test]
fn a_comparison_that_runs_out_of_time_gives_nothing_rough() {
    let text = |c: char| {
        vec![Token::Char(
            c,
            shown(&Run::default(), "p", &Settings::default()),
        )]
    };
    assert!(steps(&text('a'), &text('b'), Duration::ZERO).is_none());
    assert!(steps(&text('a'), &text('b'), LONGEST_COMPARISON).is_some());
}

const THEIRS: &str = r#"<w:ins w:id="7" w:author="Ann" w:date="2026-01-01T00:00:00Z"><w:r><w:t>one two</w:t></w:r></w:ins>"#;

/// The text inside and outside of insertions, and their ids.
fn signed(xml: &str) -> (String, String, Vec<String>) {
    let parsed = parse_xml(xml).unwrap();
    let (mut theirs, mut ours, mut ids) = (String::new(), String::new(), Vec::new());
    for node in parsed.descendants() {
        if node.has_tag_name((W, "ins")) && node.has_attribute((W, "author")) {
            ids.extend(node.attribute((W, "id")).map(String::from));
        }
        if node.has_tag_name((W, "t")) {
            let inside = node.ancestors().any(|a| a.has_tag_name((W, "ins")));
            let to = if inside { &mut theirs } else { &mut ours };
            to.push_str(node.text().unwrap_or(""));
        }
    }
    (theirs, ours, ids)
}

#[test]
fn typed_words_never_get_another_authors_name() {
    let body = format!("<w:p>{THEIRS}</w:p>");
    let (xml, _) = changed(&body, |doc| retype(&mut doc.blocks[0], "one ", "one and "));
    let (theirs, ours, ids) = signed(&xml);
    assert_eq!(
        (theirs.as_str(), ours.as_str()),
        ("one two", "and "),
        "{xml}"
    );
    assert!(ids.len() == 2 && ids[0] != ids[1], "{ids:?}");
    // Replacing all of it, and a new capital.
    let (xml, _) = changed(&body, |doc| doc.blocks[0].runs = vec![run("One 2")]);
    let (theirs, ours, _) = signed(&xml);
    assert_eq!((theirs.as_str(), ours.as_str()), ("ne ", "O2"), "{xml}");
    // Inside a content control, the words stay in the control.
    let boxed = format!("<w:p><w:sdt><w:sdtContent>{THEIRS}</w:sdtContent></w:sdt></w:p>");
    let (xml, _) = changed(&boxed, |doc| retype(&mut doc.blocks[0], "one ", "one and "));
    assert_eq!(signed(&xml).1, "and ", "{xml}");
    assert_eq!(xml.matches("<w:sdt>").count(), 1, "{xml}");
    assert!(xml.find("</w:sdt>") > xml.find("two"), "{xml}");
}

#[test]
fn a_break_or_link_inside_an_insertion_keeps_the_rest_theirs() {
    let body = format!("<w:p>{THEIRS}</w:p>");
    let (xml, _) = changed(&body, |doc| {
        doc.blocks[0].runs = vec![run("one ")];
        doc.blocks.push(block("p", vec![run("two")]));
    });
    let (theirs, ours, ids) = signed(&xml);
    assert_eq!((theirs.as_str(), ours.as_str()), ("one two", ""), "{xml}");
    assert!(ids.len() == 2 && ids[0] != ids[1], "{ids:?}");
    let document =
        format!(r#"<w:document xmlns:w="{W}" xmlns:r="{R}"><w:body>{body}</w:body></w:document>"#);
    let file = zipped(&[
        ("word/document.xml", document),
        ("[Content_Types].xml", "<Types></Types>".into()),
    ]);
    let (mut doc, _) = read(&file, "t").unwrap();
    let link = Run {
        link: Some("http://localhost/x".into()),
        ..run("e t")
    };
    doc.blocks[0].runs = vec![run("on"), link, run("wo")];
    let (saved, _) = write(&doc, Some(&file)).unwrap();
    let xml = part(&saved, "word/document.xml");
    let (theirs, ours, ids) = signed(&xml);
    assert_eq!((theirs.as_str(), ours.as_str()), ("one two", ""), "{xml}");
    assert_eq!(ids.len(), 3, "{xml}");
}

#[test]
fn enter_never_copies_a_tracked_paragraph_mark() {
    for mark in ["ins", "del"] {
        let body = format!(
            r#"<w:p><w:pPr><w:rPr><w:{mark} w:id="3" w:author="Ann"/></w:rPr></w:pPr><w:r><w:t>first</w:t></w:r></w:p>"#
        );
        let tracked = format!("<w:{mark} ");
        let (xml, _) = changed(&body, |doc| {
            let mut new = doc.blocks[0].clone();
            new.runs = vec![run("second")];
            doc.blocks.push(new);
        });
        assert_eq!(xml.matches(&tracked).count(), 1, "{xml}");
        assert!(!paragraph_with(&xml, "second").contains(&tracked), "{xml}");
        // Enter in the middle of it.
        let (xml, _) = changed(&body, |doc| {
            doc.blocks[0].runs = vec![run("fir")];
            doc.blocks.push(block("p", vec![run("st")]));
        });
        assert_eq!(xml.matches(&tracked).count(), 1, "{xml}");
    }
}

#[test]
fn what_the_page_does_not_show_is_told_in_sentences() {
    let body = r#"<w:p><w:pPr><w:rPr><w:del w:id="1" w:author="A"/></w:rPr></w:pPr><w:r><w:rPr><w:rPrChange w:id="2" w:author="A"><w:rPr/></w:rPrChange></w:rPr><w:t>x</w:t></w:r></w:p>"#;
    let (_, kept) = read(&package(body), "t").unwrap();
    assert!(
        kept.len() == 1 && kept[0].contains("tracked changes"),
        "{kept:?}"
    );
    let body = r#"<w:p><w:sdt><w:sdtPr><w:dataBinding w:xpath="/a"/></w:sdtPr><w:sdtContent><w:r><w:t>Name</w:t></w:r></w:sdtContent></w:sdt></w:p>"#;
    let (_, kept) = read(&package(body), "t").unwrap();
    for part in ["content controls", "kept elsewhere"] {
        assert!(kept.iter().any(|k| k.contains(part)), "{kept:?}");
    }
    assert!(kept.iter().all(|k| k.ends_with('.')), "{kept:?}");
    let file = zipped(&[
        (
            "word/document.xml",
            format!(r#"<w:document xmlns:w="{W}"><w:body><w:p/></w:body></w:document>"#),
        ),
        (
            "word/settings.xml",
            format!(r#"<w:settings xmlns:w="{W}"><w:trackRevisions/></w:settings>"#),
        ),
    ]);
    let (_, kept) = read(&file, "t").unwrap();
    assert!(kept.iter().any(|k| k.contains("switched on")), "{kept:?}");
}

#[test]
fn a_filled_in_box_is_no_longer_bound_or_a_placeholder() {
    let body = r#"<w:p><w:sdt><w:sdtPr><w:showingPlcHdr/><w:dataBinding w:xpath="/a"/></w:sdtPr><w:sdtContent><w:r><w:t>Name</w:t></w:r></w:sdtContent></w:sdt></w:p>"#;
    let (xml, notes) = changed(body, |doc| doc.blocks[0].runs = vec![run("Ada")]);
    assert!(
        xml.contains("<w:sdtPr></w:sdtPr>") && xml.contains("Ada"),
        "{xml}"
    );
    assert!(
        notes.len() == 1 && notes[0].contains("link was removed"),
        "{notes:?}"
    );
    // Left alone beside an edit, it stays as it was.
    let body = format!("{body}<w:p><w:r><w:t>other</w:t></w:r></w:p>");
    let (xml, _) = changed(&body, |doc| retype(&mut doc.blocks[1], "other", "another"));
    assert!(
        xml.contains("showingPlcHdr") && xml.contains("dataBinding"),
        "{xml}"
    );
}

#[test]
fn a_table_of_contents_whose_entries_are_deleted_is_told() {
    let part = |kind: &str| format!(r#"<w:r><w:fldChar w:fldCharType="{kind}"/></w:r>"#);
    let line = |inside: &str| format!("<w:p>{inside}</w:p>");
    let text = |t: &str| format!("<w:r><w:t>{t}</w:t></w:r>");
    let begin = part("begin") + "<w:r><w:instrText>TOC</w:instrText></w:r>" + &part("separate");
    // As Word writes it: the end stands in a paragraph of its own.
    let body = [
        line(&text("Before")),
        line(&(begin + &text("Part one 1"))),
        line(&text("Part two 5")),
        line(&part("end")),
        line(&text("After")),
    ]
    .concat();
    for entries in [1..3, 1..2] {
        let (_, notes) = changed(&body, |doc| {
            doc.blocks.drain(entries);
        });
        assert!(
            notes.iter().any(|n| n.contains("automatic field")),
            "{notes:?}"
        );
    }
}

#[test]
fn a_field_whose_words_are_deleted_is_told() {
    let body = r#"<w:p><w:r><w:t xml:space="preserve">Stay. See </w:t></w:r><w:r><w:fldChar w:fldCharType="begin"/></w:r><w:r><w:instrText>REF a</w:instrText></w:r><w:r><w:fldChar w:fldCharType="separate"/></w:r><w:r><w:t>clause 4</w:t></w:r><w:r><w:fldChar w:fldCharType="end"/></w:r><w:r><w:t>.</w:t></w:r></w:p>"#;
    let (_, notes) = changed(body, |doc| doc.blocks[0].runs = vec![run("Stay.")]);
    assert!(
        notes.iter().any(|n| n.contains("automatic field")),
        "{notes:?}"
    );
    // Only the reference's own words, with all around it left alone.
    let without = |doc: &mut Doc| doc.blocks[0].runs = vec![run("Stay. See .")];
    let (xml, notes) = changed(body, without);
    assert!(xml.contains("REF a"), "{xml}");
    assert!(
        notes.iter().any(|n| n.contains("automatic field")),
        "{notes:?}"
    );
    // A word of it is still there: nothing to tell.
    let (_, notes) = changed(body, |doc| retype(&mut doc.blocks[0], "clause 4", "clause"));
    assert_eq!(notes, Vec::<String>::new());
    // It begins a paragraph, and the one before it changed too.
    let start = body.replace("Stay. See ", "");
    let two = format!("<w:p><w:r><w:t>First.</w:t></w:r></w:p>{start}");
    let (_, notes) = changed(&two, |doc| {
        retype(&mut doc.blocks[0], "First", "The first");
        doc.blocks[1].runs = vec![run(".")];
    });
    assert!(
        notes.iter().any(|n| n.contains("automatic field")),
        "{notes:?}"
    );
}

#[test]
fn making_a_word_bold_keeps_what_else_it_had() {
    let body = r#"<w:p><w:r><w:rPr><w:rStyle w:val="Caps"/><w:rFonts w:asciiTheme="minorHAnsi" w:eastAsia="SimSun"/><w:u w:val="double"/></w:rPr><w:t>word</w:t></w:r></w:p>"#;
    let (xml, _) = changed(body, |doc| doc.blocks[0].runs[0].b = true);
    for kept in [
        "Caps",
        "asciiTheme",
        "SimSun",
        r#"w:val="double""#,
        "<w:b/>",
    ] {
        assert!(xml.contains(kept), "{kept}: {xml}");
    }
}

#[test]
fn empty_controls_and_alternate_content_survive_an_edit() {
    let body = r#"<w:p><w:fldSimple w:instr="PAGE"/><w:sdt><w:sdtPr/><w:sdtContent/></w:sdt><mc:AlternateContent xmlns:mc="m"><mc:Choice><w:r><w:t>new</w:t></w:r></mc:Choice><mc:Fallback><w:r><w:t>old</w:t></w:r></mc:Fallback></mc:AlternateContent><w:r><w:t>end</w:t></w:r></w:p>"#;
    let (doc, _) = read(&package(body), "t").unwrap();
    assert_eq!(text_of(&doc.blocks[0]), "end");
    let (xml, _) = changed(body, |doc| retype(&mut doc.blocks[0], "end", "the end"));
    for kept in ["<w:fldSimple", "<w:sdt>", "mc:Choice", "mc:Fallback"] {
        assert!(xml.contains(kept), "{kept}: {xml}");
    }
}

#[test]
fn a_non_breaking_space_typed_over_a_space_is_saved() {
    let body = "<w:p><w:r><w:t>every night</w:t></w:r></w:p>";
    let (xml, _) = changed(body, |doc| retype(&mut doc.blocks[0], " ", "\u{a0}"));
    assert!(
        xml.contains("every\u{a0}night") || xml.contains(">\u{a0}<"),
        "{xml}"
    );
}

#[test]
fn odd_sizes_fonts_and_characters_do_no_harm() {
    for size in ["NaN", "1e39", "-4", "0"] {
        let body =
            format!(r#"<w:p><w:r><w:rPr><w:sz w:val="{size}"/></w:rPr><w:t>x</w:t></w:r></w:p>"#);
        assert_eq!(
            read(&package(&body), "t").unwrap().0.blocks[0].runs[0].size,
            None
        );
    }
    let name = format!(
        "&quot;;position:fixed{{}}&lt;&gt;\\'&#10;{}",
        "f".repeat(100)
    );
    let body =
        format!(r#"<w:p><w:r><w:rPr><w:rFonts w:ascii="{name}"/></w:rPr><w:t>x</w:t></w:r></w:p>"#);
    let font = read(&package(&body), "t").unwrap().0.blocks[0].runs[0]
        .font
        .clone()
        .unwrap();
    assert_eq!(font.chars().count(), 64);
    assert!(
        font.starts_with("position:fixed")
            && !font.contains(['"', ';', '{', '<', '\\', '\'', '\n'])
    );
    let file = package("<w:p><w:r><w:t>x</w:t></w:r></w:p>");
    let (mut doc, _) = read(&file, "t").unwrap();
    doc.blocks[0].runs[0].text = "x\u{ffff}y".into();
    for base in [Some(file.as_slice()), None] {
        let (saved, _) = write(&doc, base).unwrap();
        assert_eq!(text_of(&read(&saved, "t").unwrap().0.blocks[0]), "xy");
    }
}

#[test]
fn a_bound_control_around_paragraphs_is_unbound_when_changed() {
    let body = r#"<w:sdt><w:sdtPr><w:dataBinding w:xpath="/a"/></w:sdtPr><w:sdtContent><w:p><w:r><w:t>Name</w:t></w:r></w:p></w:sdtContent></w:sdt><w:p><w:r><w:t>end</w:t></w:r></w:p>"#;
    let (xml, notes) = changed(body, |doc| doc.blocks[0].runs = vec![run("Ada")]);
    assert!(
        xml.contains("<w:sdtPr></w:sdtPr>") && !notes.is_empty(),
        "{xml}"
    );
    let (xml, notes) = changed(body, |doc| retype(&mut doc.blocks[1], "end", "End"));
    assert!(xml.contains("dataBinding") && notes.is_empty(), "{xml}");
}

#[test]
fn a_bound_box_in_a_table_cell_is_unbound_when_its_text_changes() {
    let cell = |text: &str| {
        let bound = r#"<w:sdtPr><w:showingPlcHdr/><w:dataBinding w:xpath="/a"/></w:sdtPr>"#;
        format!("<w:tc><w:sdt>{bound}<w:sdtContent><w:p><w:r><w:t>{text}</w:t></w:r></w:p></w:sdtContent></w:sdt><w:p><w:r><w:t>below {text}</w:t></w:r></w:p></w:tc>")
    };
    let (one, two) = (cell("Name"), cell("Town"));
    let body =
        format!("<w:tbl><w:tr>{one}{two}</w:tr></w:tbl><w:p><w:r><w:t>end</w:t></w:r></w:p>");
    let (xml, notes) = changed(&body, |doc| retype(&mut doc.blocks[0], "Name", "Ada"));
    let free = "<w:tc><w:sdt><w:sdtPr></w:sdtPr><w:sdtContent>";
    assert!(xml.contains(free) && xml.contains("Ada"), "{xml}");
    assert!(
        notes.iter().any(|n| n.contains("link was removed")),
        "{notes:?}"
    );
    // The other box, which nobody touched, is still filled from its data.
    assert!(xml.contains(&two), "{xml}");
    // Text beside a box says nothing about it.
    let (xml, notes) = changed(&body, |doc| {
        retype(&mut doc.blocks[1], "below", "under");
    });
    assert!(xml.matches("dataBinding").count() == 2 && notes.is_empty());
}

#[test]
fn typed_words_are_not_part_of_somebodys_formatting_change() {
    let body = r#"<w:p><w:r><w:rPr><w:b/><w:rPrChange w:id="2" w:author="Ann"><w:rPr/></w:rPrChange></w:rPr><w:t>bold words</w:t></w:r></w:p>"#;
    let (xml, _) = changed(body, |doc| retype(&mut doc.blocks[0], "bold ", "bold new "));
    let typed = xml.split("</w:r>").find(|r| r.contains("new")).unwrap();
    assert!(!typed.contains("rPrChange"), "{xml}");
    assert_eq!(xml.matches("<w:rPrChange").count(), 2, "{xml}");
}

#[test]
fn of_a_list_of_fonts_the_first_counts_and_old_names_change_nothing() {
    let list = "Liberation Serif;Times New Roman";
    let para = |text: &str| {
        format!(
            r#"<w:p><w:r><w:rPr><w:rFonts w:ascii="{list}" w:eastAsia="X"/></w:rPr><w:t>{text}</w:t></w:r></w:p>"#
        )
    };
    let original = package(&(para("one") + &para("two") + &para("three")));
    let mut doc = read(&original, "t").unwrap().0;
    assert_eq!(
        doc.blocks[0].runs[0].font.as_deref(),
        Some("Liberation Serif")
    );
    // As 0.2.0 stored it.
    for block in &mut doc.blocks {
        block.runs[0].font = Some(list.into());
    }
    doc.blocks[1].runs[0].text = "2".into();
    let (bytes, _) = write(&doc, Some(&original)).unwrap();
    let mut zip = ZipArchive::new(Cursor::new(bytes.as_slice())).unwrap();
    let xml = read_part(&mut zip, "word/document.xml").unwrap();
    assert!(
        xml.contains(&para("one")) && xml.contains(&para("three")),
        "{xml}"
    );
    assert!(
        xml.contains(r#"w:eastAsia="X"/></w:rPr><w:t xml:space="preserve">2<"#),
        "{xml}"
    );
}

/// What the limit on characters is for, and what it must let through:
/// `cargo test --release --lib -- --ignored --nocapture how_much_a_large`, with
/// `VOCALINK_TEST_LETTERS` for another length. Memory: `/usr/bin/time -v`.
#[test]
#[ignore = "a measurement"]
fn how_much_a_large_word_file_takes() {
    let letters = std::env::var("VOCALINK_TEST_LETTERS").ok();
    let letters: Option<usize> = letters.and_then(|n| n.parse().ok());
    let body = match letters {
        Some(n) => format!("<w:p><w:r><w:t>{}</w:t></w:r></w:p>", "a".repeat(n)),
        // 300,000 words: one in ten bold, in a font of its own, and a footnote,
        // a bookmark and a new paragraph every hundred.
        None => (0..3000)
            .map(|n| {
                let ten = "<w:r><w:t xml:space=\"preserve\">nine words of a contract that nobody reads twice </w:t></w:r><w:r><w:rPr><w:b/><w:rFonts w:ascii=\"Georgia\"/></w:rPr><w:t xml:space=\"preserve\">important </w:t></w:r>";
                format!("<w:p><w:pPr><w:jc w:val=\"both\"/></w:pPr><w:bookmarkStart w:id=\"{n}\" w:name=\"b{n}\"/>{}<w:r><w:footnoteReference w:id=\"{n}\"/></w:r><w:bookmarkEnd w:id=\"{n}\"/></w:p>", ten.repeat(10))
            })
            .collect(),
    };
    let file = package(&body);
    let start = Instant::now();
    let (mut doc, _) = read(&file, "t").unwrap();
    let opened = start.elapsed();
    let length = |b: &Block| text_of(b).chars().count();
    let count: usize = doc.blocks.iter().map(length).sum();
    // Every letter looks new, as after a new font for the whole text.
    for run in doc.blocks.iter_mut().flat_map(|b| &mut b.runs) {
        run.i = true;
    }
    doc.blocks[0].runs[0].text.insert(0, 'x');
    let start = Instant::now();
    write(&doc, Some(&file)).unwrap();
    println!(
        "{count} letters: opened in {opened:?}, saved in {:?}",
        start.elapsed()
    );
}
