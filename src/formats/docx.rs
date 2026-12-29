//! Reading and writing Word (.docx) files.
//!
//! The editor understands paragraphs, headings and basic character formatting.
//! A real manuscript has much more (indents, footnotes, tables, page numbers…),
//! so when a document came from Word, saving builds on that file: everything in
//! it is carried over, untouched paragraphs byte for byte, and only the text
//! she changed is rewritten. The imported file itself is never modified.

use super::{
    layout::{attr, lay_out, list_of, set_list, style_of, Layout, Layouts},
    looks::SCALES,
    markdown::as_rich,
    numbering::{Item, Lists, Numbering, State},
    package::{insert_last, Rels},
    upgrade::carry,
    Format, Opened, Saved,
};
use crate::doc::{page_twips, safe_link, Block, Doc, Mode, Run, Settings, FIELDS};
use anyhow::{Context, Result};
use roxmltree::Node;
use similar::{capture_diff_slices_deadline, Algorithm, DiffTag};
use std::hash::{DefaultHasher, Hash, Hasher};
use std::{
    borrow::Cow,
    collections::{BTreeSet, HashMap, HashSet},
    fmt::Write as _,
    io::{Cursor, Read, Write},
    ops::Range,
    rc::Rc,
    time::{Duration, Instant},
};
use zip::{write::SimpleFileOptions, ZipArchive, ZipWriter};

pub const FORMAT: Format = Format {
    id: "docx",
    name: "Word",
    extensions: &["docx"],
    mode: Mode::Rich,
    rich: true,
    available: || Ok(()),
    open: |bytes, title| {
        let (doc, notes) = read(bytes, title)?;
        Ok(Opened { doc, notes })
    },
    save: |doc, original| {
        let (bytes, notes) = write(&as_rich(doc), original)?;
        Ok(Saved { bytes, notes })
    },
};

pub(super) const W: &str = "http://schemas.openxmlformats.org/wordprocessingml/2006/main";
const R: &str = "http://schemas.openxmlformats.org/officeDocument/2006/relationships";

// Far more than any real manuscript has: a few kilobytes of a crafted file
// could otherwise overflow the stack or use up the memory.
/// Elements inside each other. The XML library and the reader below call
/// themselves once for each level.
const DEEPEST: usize = 256;
/// Links, content controls and the like around one another.
const MOST_WRAPS: usize = 16;
/// Characters and kept elements together.
const MOST_ATOMS: usize = 5_000_000;
const MOST_KEPT: usize = 50_000;
const MOST_PARAGRAPHS: usize = 200_000;
/// Bytes of one run's formatting; it is repeated when the file is written.
const LONGEST_PROPS: usize = 8 << 10;
/// Word allows 31 characters.
const LONGEST_FONT: usize = 128;
/// Addresses of all linked stretches together; each stretch holds a copy.
const MOST_LINKED: usize = 16 << 20;

fn too_deep(xml: &str) -> bool {
    let bytes = xml.as_bytes();
    let after = |from: usize, end: &str| {
        let found = xml[from..].find(end);
        found.map_or(xml.len(), |n| from + n + end.len())
    };
    let (mut i, mut depth) = (0, 0usize);
    while let Some(at) = xml[i..].find('<').map(|n| i + n) {
        let rest = &xml[at..];
        i = if rest.starts_with("<!--") {
            after(at + 4, "-->")
        } else if rest.starts_with("<![CDATA[") {
            after(at + 9, "]]>")
        } else if rest.starts_with("<?") {
            after(at + 2, "?>")
        } else if rest.starts_with("</") {
            depth = depth.saturating_sub(1);
            at + 2
        } else if rest.starts_with("<!") {
            at + 2
        } else {
            // A start tag; `>` may also stand inside an attribute's quotes.
            let (mut end, mut quote) = (at + 1, None);
            while end < bytes.len() {
                match (quote, bytes[end]) {
                    (None, b'>') => break,
                    (None, q @ (b'"' | b'\'')) => quote = Some(q),
                    (Some(q), c) if q == c => quote = None,
                    _ => {}
                }
                end += 1;
            }
            if bytes[end - 1] != b'/' {
                depth += 1;
                if depth > DEEPEST {
                    return true;
                }
            }
            end
        };
    }
    false
}

/// Every XML part of a file is read through here.
pub(super) fn parse_xml(xml: &str) -> Result<roxmltree::Document<'_>> {
    anyhow::ensure!(
        !too_deep(xml),
        "this Word file is nested too deeply; it may be damaged"
    );
    Ok(roxmltree::Document::parse(xml)?)
}

/// Order of `<w:pPr>` children that Word insists on.
const PPR: &[&str] = &[
    "pStyle",
    "keepNext",
    "keepLines",
    "pageBreakBefore",
    "framePr",
    "widowControl",
    "numPr",
    "suppressLineNumbers",
    "pBdr",
    "shd",
    "tabs",
    "suppressAutoHyphens",
    "kinsoku",
    "wordWrap",
    "overflowPunct",
    "topLinePunct",
    "autoSpaceDE",
    "autoSpaceDN",
    "bidi",
    "adjustRightInd",
    "snapToGrid",
    "spacing",
    "ind",
    "contextualSpacing",
    "mirrorIndents",
    "suppressOverlap",
    "jc",
    "textDirection",
    "textAlignment",
    "textboxTightWrap",
    "outlineLvl",
    "divId",
    "cnfStyle",
    "rPr",
    "sectPr",
    "pPrChange",
];
/// The same for `<w:rPr>`.
const RPR: &[&str] = &[
    "rStyle",
    "rFonts",
    "b",
    "bCs",
    "i",
    "iCs",
    "caps",
    "smallCaps",
    "strike",
    "dstrike",
    "outline",
    "shadow",
    "emboss",
    "imprint",
    "noProof",
    "snapToGrid",
    "vanish",
    "webHidden",
    "color",
    "spacing",
    "w",
    "kern",
    "position",
    "sz",
    "szCs",
    "highlight",
    "u",
    "effect",
    "bdr",
    "shd",
    "fitText",
    "vertAlign",
    "rtl",
    "cs",
    "em",
    "lang",
    "eastAsianLayout",
    "specVanish",
    "oMath",
    "rPrChange",
];

pub(super) fn esc(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for c in s.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            // Other control characters are not allowed in XML at all.
            c if c < ' ' && c != '\t' && c != '\n' => {}
            c => out.push(c),
        }
    }
    out
}

/// `<w:t>`, `<w:tab/>` and `<w:br/>` for a piece of text. A form feed is a
/// page break.
fn text_xml(out: &mut String, text: &str) {
    let mut start = 0;
    let flush = |out: &mut String, part: &str| {
        if !part.is_empty() {
            let _ = write!(out, r#"<w:t xml:space="preserve">{}</w:t>"#, esc(part));
        }
    };
    for (i, c) in text.char_indices() {
        let element = match c {
            '\n' => "<w:br/>",
            '\t' => "<w:tab/>",
            '\u{c}' => r#"<w:br w:type="page"/>"#,
            _ => continue,
        };
        flush(out, &text[start..i]);
        out.push_str(element);
        start = i + 1;
    }
    flush(out, &text[start..]);
}

/// Elements of a `pPr`/`rPr` by name, so some can be replaced.
pub(super) type Props = Vec<(String, String)>;

fn props_of(node: Option<Node>, xml: &str) -> Props {
    node.map(|n| {
        n.children()
            .filter(Node::is_element)
            .map(|c| (c.tag_name().name().to_string(), xml[c.range()].to_string()))
            .collect()
    })
    .unwrap_or_default()
}

/// Wraps the elements in `tag`, in schema order; nothing when there are none.
fn props_xml(tag: &str, mut props: Props, order: &[&str]) -> String {
    if props.is_empty() {
        return String::new();
    }
    props.sort_by_key(|(name, _)| order.iter().position(|o| o == name).unwrap_or(order.len()));
    let body: String = props.into_iter().map(|(_, xml)| xml).collect();
    format!("<w:{tag}>{body}</w:{tag}>")
}

fn own_run_props(run: &Run) -> Props {
    let mut props = Props::new();
    if let Some(font) = &run.font {
        let f = esc(font);
        props.push((
            "rFonts".into(),
            format!(r#"<w:rFonts w:ascii="{f}" w:hAnsi="{f}" w:cs="{f}"/>"#),
        ));
    }
    if run.b {
        props.push(("b".into(), "<w:b/>".into()));
    }
    if run.i {
        props.push(("i".into(), "<w:i/>".into()));
    }
    if let Some(size) = run.size {
        let half = (size * 2.0).round() as u32;
        props.push(("sz".into(), format!(r#"<w:sz w:val="{half}"/>"#)));
        props.push(("szCs".into(), format!(r#"<w:szCs w:val="{half}"/>"#)));
    }
    if run.u {
        props.push(("u".into(), r#"<w:u w:val="single"/>"#.into()));
    }
    if run.s {
        props.push(("strike".into(), "<w:strike/>".into()));
    }
    let script = match run.v.as_deref() {
        Some("sub") => Some("subscript"),
        Some("sup") => Some("superscript"),
        _ => None,
    };
    if let Some(script) = script {
        props.push((
            "vertAlign".into(),
            format!(r#"<w:vertAlign w:val="{script}"/>"#),
        ));
    }
    props
}

fn style_id(style: &str) -> Option<&'static str> {
    match style {
        "title" => Some("Title"),
        "h1" => Some("Heading1"),
        "h2" => Some("Heading2"),
        "h3" => Some("Heading3"),
        _ => None,
    }
}

/// Whether the first letter is one of a script written from right to left, as
/// the page decides it (ui/js/editor/schema.js). `None`: there is no letter.
fn starts_rtl(text: &str) -> Option<bool> {
    text.chars().find_map(|c| match c {
        '\u{200e}' => Some(false),
        '\u{200f}' => Some(true),
        c if !c.is_alphabetic() => None,
        c => Some(matches!(c,
            '\u{590}'..='\u{8ff}' | '\u{fb1d}'..='\u{fdff}' | '\u{fe70}'..='\u{feff}'
            | '\u{10800}'..='\u{10fff}' | '\u{1e800}'..='\u{1efff}')),
    })
}

fn text_of_runs(runs: &[Run]) -> String {
    runs.iter().map(|r| r.text.as_str()).collect()
}

fn block_rtl(block: &Block) -> Option<bool> {
    starts_rtl(&text_of_runs(&block.runs))
}

fn has_rtl(text: &str) -> bool {
    text.chars()
        .any(|c| starts_rtl(c.encode_utf8(&mut [0; 4])) == Some(true))
}

/// The direction of each character of typed text: a letter's own, else that of
/// the letter before it, or after it at the start. `None`: there is no letter.
fn directions(text: &[char]) -> Vec<Option<bool>> {
    let own = |c: &char| starts_rtl(c.encode_utf8(&mut [0; 4]));
    let mut last = text.iter().find_map(own);
    text.iter()
        .map(|c| {
            last = own(c).or(last);
            last
        })
        .collect()
}

/// `w:jc` for this alignment. In a right-to-left paragraph Word swaps the sides:
/// "left" is where lines start, on the right of the page.
fn jc(align: Option<&str>, rtl: bool) -> Option<&'static str> {
    match align {
        Some("center") => Some("center"),
        Some("right") if rtl => Some("left"),
        Some("right") => Some("right"),
        Some("left") if rtl => Some("right"),
        Some("justify") => Some("both"),
        _ => None,
    }
}

/// Marks a paragraph as written from right to left, or takes the mark away.
fn set_bidi(props: &mut Props, rtl: bool) {
    props.retain(|(n, _)| n != "bidi");
    if rtl {
        props.push(("bidi".into(), "<w:bidi/>".into()));
    }
}

/// Word takes a right-to-left run's bold, italic and size from the properties
/// for complex scripts.
fn direct_run(props: &mut Props, rtl: Option<bool>) {
    let Some(rtl) = rtl else {
        return;
    };
    if !rtl {
        props.retain(|(n, _)| n != "rtl");
        return;
    }
    for (name, also) in [("b", "bCs"), ("i", "iCs")] {
        let on = props.iter().find(|p| p.0 == name).map(|p| p.1.clone());
        if let Some(on) = on.filter(|_| !props.iter().any(|p| p.0 == also)) {
            props.push((also.into(), on.replacen(name, also, 1)));
        }
    }
    if !props.iter().any(|p| p.0 == "rtl") {
        props.push(("rtl".into(), "<w:rtl/>".into()));
    }
}

fn link_tag(id: &str) -> String {
    format!(r#"<w:hyperlink r:id="{id}" w:history="1">"#)
}

/// A paragraph that owes nothing to an imported file.
fn plain_paragraph(block: &Block, props: Props, rels: &mut Rels) -> String {
    let mut out = format!("<w:p>{}", props_xml("pPr", props, PPR));
    let mut open: Option<&str> = None;
    for run in &block.runs {
        let link = run.link.as_deref().filter(|l| safe_link(l));
        if link != open {
            if open.is_some() {
                out.push_str("</w:hyperlink>");
            }
            if let Some(url) = link {
                out.push_str(&link_tag(&rels.link(url)));
            }
            open = link;
        }
        let mut props = own_run_props(run);
        if link.is_some() {
            let style = r#"<w:rStyle w:val="Hyperlink"/>"#;
            props.push(("rStyle".into(), style.into()));
        }
        direct_run(&mut props, starts_rtl(&run.text));
        out.push_str("<w:r>");
        out.push_str(&props_xml("rPr", props, RPR));
        text_xml(&mut out, &run.text);
        out.push_str("</w:r>");
    }
    if open.is_some() {
        out.push_str("</w:hyperlink>");
    }
    out.push_str("</w:p>");
    out
}

fn page_size_xml(s: &Settings) -> String {
    let (mut w, mut h) = page_twips(&s.page);
    let orient = if s.landscape {
        std::mem::swap(&mut w, &mut h);
        r#" w:orient="landscape""#
    } else {
        ""
    };
    format!(r#"<w:pgSz w:w="{w}" w:h="{h}"{orient}/>"#)
}

/// Sizes are relative to normal text, matching the editor's stylesheet.
fn heading_style(kind: &str, s: &Settings) -> String {
    let (id, name, level, center) = match kind {
        "title" => ("Title", "Title", None, true),
        "h1" => ("Heading1", "heading 1", Some(0), false),
        "h2" => ("Heading2", "heading 2", Some(1), false),
        _ => ("Heading3", "heading 3", Some(2), false),
    };
    let scale = SCALES.iter().find(|s| s.0 == kind).map_or(1.0, |s| s.1);
    let size = (s.size * scale * 2.0).round() as u32;
    let outline = level.map_or(String::new(), |l| format!(r#"<w:outlineLvl w:val="{l}"/>"#));
    let jc = if center {
        r#"<w:jc w:val="center"/>"#
    } else {
        ""
    };
    format!(
        r#"<w:style w:type="paragraph" w:styleId="{id}"><w:name w:val="{name}"/><w:basedOn w:val="Normal"/><w:next w:val="Normal"/><w:qFormat/><w:pPr><w:keepNext/><w:spacing w:before="240" w:after="120"/>{jc}{outline}</w:pPr><w:rPr><w:b/><w:sz w:val="{size}"/><w:szCs w:val="{size}"/></w:rPr></w:style>"#
    )
}

const LINK_STYLE: &str = r#"<w:style w:type="character" w:styleId="Hyperlink"><w:name w:val="Hyperlink"/><w:uiPriority w:val="99"/><w:unhideWhenUsed/><w:rPr><w:color w:val="0563C1"/><w:u w:val="single"/></w:rPr></w:style>"#;

fn styles_xml(s: &Settings) -> String {
    let font = esc(&s.font);
    let half = (s.size * 2.0).round() as u32;
    let mut styles = String::from(
        r#"<w:style w:type="paragraph" w:default="1" w:styleId="Normal"><w:name w:val="Normal"/><w:qFormat/></w:style>"#,
    );
    for kind in ["title", "h1", "h2", "h3"] {
        styles.push_str(&heading_style(kind, s));
    }
    styles.push_str(LINK_STYLE);
    format!(
        r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?><w:styles xmlns:w="{W}"><w:docDefaults><w:rPrDefault><w:rPr><w:rFonts w:ascii="{font}" w:hAnsi="{font}" w:cs="{font}"/><w:sz w:val="{half}"/><w:szCs w:val="{half}"/></w:rPr></w:rPrDefault><w:pPrDefault><w:pPr><w:spacing w:after="160" w:line="360" w:lineRule="auto"/></w:pPr></w:pPrDefault></w:docDefaults>{styles}</w:styles>"#
    )
}

const STYLES_TYPE: &str =
    "application/vnd.openxmlformats-officedocument.wordprocessingml.styles+xml";
const NUMBERING_TYPE: &str =
    "application/vnd.openxmlformats-officedocument.wordprocessingml.numbering+xml";

fn declared(part: &str, kind: &str) -> String {
    format!(r#"<Override PartName="/{part}" ContentType="{kind}"/>"#)
}

fn write_new(doc: &Doc) -> Result<Vec<u8>> {
    let (none, styles) = (Numbering::default(), Layouts::default());
    let mut lists = Lists::new(&none);
    let mut items: Vec<Item> = doc
        .blocks
        .iter()
        .map(|b| Item {
            list: b.list.as_ref(),
            own: None,
            state: State::New,
            chosen: None,
        })
        .collect();
    lists.assign(&mut items);
    let mut rels = Rels::read(None);
    rels.add_part("styles", "styles.xml");
    let numbering = lists.part(None).flatten();
    if numbering.is_some() {
        rels.add_part("numbering", "numbering.xml");
    }
    let body: String = doc
        .blocks
        .iter()
        .zip(&items)
        .map(|(block, item)| {
            let mut props = fresh_props(block, style_id(&block.style));
            lay_out(&mut props, block, None, &styles);
            if let (Some(list), Some(at)) = (item.chosen, &block.list) {
                set_list(&mut props, list, at.level.min(8), &styles);
            }
            plain_paragraph(block, props, &mut rels)
        })
        .collect();
    let margin = if page_twips(&doc.settings.page).0 < 10000 {
        1080
    } else {
        1440
    };
    let document = format!(
        r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?><w:document xmlns:w="{W}" xmlns:r="{R}"><w:body>{body}<w:sectPr>{}<w:pgMar w:top="{margin}" w:right="{margin}" w:bottom="{margin}" w:left="{margin}" w:header="708" w:footer="708" w:gutter="0"/></w:sectPr></w:body></w:document>"#,
        page_size_xml(&doc.settings)
    );
    let mut overrides = declared("word/styles.xml", STYLES_TYPE);
    if numbering.is_some() {
        overrides += &declared("word/numbering.xml", NUMBERING_TYPE);
    }
    let types = format!(
        r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?><Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types"><Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/><Default Extension="xml" ContentType="application/xml"/><Override PartName="/word/document.xml" ContentType="application/vnd.openxmlformats-officedocument.wordprocessingml.document.main+xml"/>{overrides}</Types>"#
    );
    let root = r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?><Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument" Target="word/document.xml"/></Relationships>"#;
    let mut zip = ZipWriter::new(Cursor::new(Vec::new()));
    let parts = [
        ("[Content_Types].xml", Some(types)),
        ("_rels/.rels", Some(root.to_string())),
        ("word/_rels/document.xml.rels", rels.changed()),
        ("word/document.xml", Some(document)),
        ("word/styles.xml", Some(styles_xml(&doc.settings))),
        ("word/numbering.xml", numbering),
    ];
    for (name, data) in parts {
        if let Some(data) = data {
            zip.start_file(name, SimpleFileOptions::default())?;
            zip.write_all(data.as_bytes())?;
        }
    }
    Ok(zip.finish()?.into_inner())
}

// ------------------------------------------------------------------ reading

pub(super) fn child<'a>(node: Node<'a, 'a>, name: &str) -> Option<Node<'a, 'a>> {
    node.children().find(|c| c.has_tag_name((W, name)))
}

pub(super) fn val<'a>(node: Node<'a, 'a>) -> Option<&'a str> {
    node.attribute((W, "val"))
}

/// A toggle such as `<w:b/>`: present means on unless it says otherwise.
fn flag(props: Node, name: &str) -> Option<bool> {
    child(props, name).map(|n| !matches!(val(n), Some("0" | "false" | "none" | "off")))
}

/// Character formatting from a `<w:rPr>`, on top of `base`.
fn apply_props(base: &Run, props: Option<Node>) -> Run {
    let mut run = base.clone();
    if let Some(p) = props {
        run.b = flag(p, "b").unwrap_or(run.b);
        run.i = flag(p, "i").unwrap_or(run.i);
        run.u = flag(p, "u").unwrap_or(run.u);
        let (one, two) = (flag(p, "strike"), flag(p, "dstrike"));
        if one.or(two).is_some() {
            run.s = one == Some(true) || two == Some(true);
        }
        match child(p, "vertAlign").and_then(val) {
            Some("superscript") => run.v = Some("sup".into()),
            Some("subscript") => run.v = Some("sub".into()),
            Some(_) => run.v = None,
            None => {}
        }
        if let Some(size) = child(p, "sz")
            .and_then(val)
            .and_then(|v| v.parse::<f32>().ok())
        {
            run.size = Some(size / 2.0);
        }
        if let Some(font) = child(p, "rFonts")
            .and_then(|f| f.attribute((W, "ascii")))
            .filter(|f| f.len() <= LONGEST_FONT)
        {
            run.font = Some(font.to_string());
        }
    }
    run
}

fn kind_from_name(name: &str) -> Option<&'static str> {
    match name.to_ascii_lowercase().replace(' ', "").as_str() {
        "title" => Some("title"),
        "heading1" => Some("h1"),
        "heading2" => Some("h2"),
        "heading3" | "heading4" | "heading5" | "heading6" => Some("h3"),
        _ => None,
    }
}

/// Where the parts of a file are.
struct Parts {
    main: String,
    rels_name: String,
    styles: String,
    numbering: String,
    /// Whether the numbering part has a relationship already.
    numbered: bool,
}

/// The text is usually `word/document.xml`, but the package says, and some
/// programs choose other names.
fn parts(zip: &mut ZipArchive<Cursor<&[u8]>>) -> (Parts, Rels) {
    let main = read_part(zip, "_rels/.rels")
        .ok()
        .and_then(|rels| {
            let xml = parse_xml(&rels).ok()?;
            xml.root_element().children().find_map(|r| {
                r.attribute("Type")?.ends_with("/officeDocument").then(|| {
                    r.attribute("Target")
                        .map(|t| t.trim_start_matches('/').to_string())
                })?
            })
        })
        .unwrap_or_else(|| "word/document.xml".to_string());
    let (folder, file) = main.rsplit_once('/').unwrap_or(("", &main));
    let beside = |name: String| {
        format!("{folder}/{name}")
            .trim_start_matches('/')
            .to_string()
    };
    let rels_name = beside(format!("_rels/{file}.rels"));
    let rels = Rels::read(read_part(zip, &rels_name).ok());
    let numbering = rels.part("numbering", folder);
    let parts = Parts {
        styles: beside("styles.xml".into()),
        numbered: numbering.is_some(),
        numbering: numbering.unwrap_or_else(|| beside("numbering.xml".into())),
        rels_name,
        main,
    };
    (parts, rels)
}

fn read_part(zip: &mut ZipArchive<Cursor<&[u8]>>, name: &str) -> Result<String> {
    let file = zip.by_name(name)?;
    let mut out = String::new();
    // Bounded, so a crafted archive cannot exhaust memory.
    file.take(64 << 20).read_to_string(&mut out)?;
    Ok(out)
}

enum Piece {
    Char(char),
    /// Something the editor does not show (footnote mark, picture, bookmark…),
    /// kept as it is. `in_run` says it has to sit inside a `<w:r>`.
    Opaque {
        xml: Range<usize>,
        in_run: bool,
    },
}

/// One character or kept element. What a whole run or wrapper shares is shared:
/// a copy for every character would use up the memory.
struct Atom {
    piece: Piece,
    format: Rc<Run>,
    props: Rc<Props>,
    wraps: Rc<Wraps>,
}

struct Para {
    xml: Range<usize>,
    /// Index of the body element holding it: itself, or a table.
    top: usize,
    /// Start of the table cell it is in, which must not end up empty.
    cell: Option<usize>,
    props: Props,
    atoms: Vec<Atom>,
    block: Block,
    /// Formatting the paragraph's style gives all its text.
    base: Run,
}

struct Top {
    xml: Range<usize>,
    paragraph: bool,
}

struct Parsed {
    body_xml: String,
    settings: Settings,
    paras: Vec<Para>,
    tops: Vec<Top>,
    /// Between `<w:body>` and `</w:body>`.
    body: Range<usize>,
    section: Option<Range<usize>>,
    page_size: Option<Range<usize>>,
    /// The file's own style ids, which differ in localised versions of Word.
    style_ids: HashMap<&'static str, String>,
    layouts: Layouts,
    numbering: Numbering,
    /// Opening tags of the links the editor shows, and where they lead.
    links: HashMap<String, String>,
    /// Character styles that only make links look like links.
    link_styles: HashSet<String>,
    kept: BTreeSet<&'static str>,
}

struct Reader<'x> {
    xml: &'x str,
    styles: HashMap<String, &'static str>,
    /// Bold, italic and the like that come from a named style.
    looks: HashMap<String, Run>,
    layouts: Layouts,
    numbering: Numbering,
    /// Targets outside the file, by relationship id.
    external: &'x HashMap<String, String>,
    links: HashMap<String, String>,
    link_styles: HashSet<String>,
    linked: usize,
    kept: BTreeSet<&'static str>,
    paras: Vec<Para>,
    atoms: usize,
    opaque: usize,
    /// More than the limits above: the file is not opened.
    too_much: bool,
}

impl Reader<'_> {
    /// Whether the paragraph or else its style says right to left.
    fn bidi(&self, props: Option<Node>, style: Option<&str>) -> bool {
        let own = Layout::read(props).bidi;
        own.or(self.layouts.of(style).bidi) == Some(true)
    }

    fn add(&mut self, out: &mut Vec<Atom>, atom: Atom) {
        self.atoms += 1;
        self.opaque += usize::from(matches!(atom.piece, Piece::Opaque { .. }));
        self.too_much |= self.atoms > MOST_ATOMS || self.opaque > MOST_KEPT;
        if !self.too_much {
            out.push(atom);
        }
    }

    /// The start tag of an element, as written in the file.
    fn open_tag(&self, node: Node) -> String {
        let text = &self.xml[node.range()];
        text[..text.find('>').map_or(0, |i| i + 1)].to_string()
    }

    fn atoms(&mut self, node: Node, base: &Run, wraps: &Rc<Wraps>, out: &mut Vec<Atom>) {
        self.too_much |= wraps.len() > MOST_WRAPS;
        if self.too_much {
            return;
        }
        for c in node.children().filter(Node::is_element) {
            let opaque = |xml: Range<usize>| Atom {
                piece: Piece::Opaque { xml, in_run: false },
                format: Rc::default(),
                props: Rc::default(),
                wraps: wraps.clone(),
            };
            let wrapped = |open: String, close: &'static str| {
                let mut inner = Wraps::clone(wraps);
                inner.push((open.into(), close, c.range().start));
                Rc::new(inner)
            };
            match c.tag_name().name() {
                "r" => self.run(c, base, wraps, out),
                "pPr" | "proofErr" | "sdtPr" | "sdtEndPr" | "smartTagPr" => {}
                "hyperlink" => {
                    let tag = self.open_tag(c);
                    let mut linked = base.clone();
                    let target = c.attribute((R, "id")).and_then(|id| self.external.get(id));
                    let url = target.map(|t| match c.attribute((W, "anchor")) {
                        Some(anchor) => format!("{t}#{anchor}"),
                        None => t.clone(),
                    });
                    match url.filter(|u| safe_link(u)) {
                        Some(url) => {
                            linked.link = Some(url.clone());
                            self.links.insert(tag.clone(), url);
                        }
                        None => {
                            self.kept.insert("links within the file or to other files");
                        }
                    }
                    // Links with the same tag are one link: no place of their own.
                    let mut inner = Wraps::clone(wraps);
                    inner.push((tag.into(), "</w:hyperlink>", 0));
                    let inner = Rc::new(inner);
                    self.atoms(c, &linked, &inner, out);
                }
                "ins" => {
                    self.kept.insert("tracked changes");
                    let inner = wrapped(self.open_tag(c), "</w:ins>");
                    self.atoms(c, base, &inner, out);
                }
                "fldSimple" => {
                    self.kept.insert("automatic fields");
                    let inner = wrapped(self.open_tag(c), "</w:fldSimple>");
                    self.atoms(c, base, &inner, out);
                }
                "sdt" => match child(c, "sdtContent") {
                    Some(content) => {
                        let mut open = self.xml[c.range().start..content.range().start].to_string();
                        open.push_str(&self.open_tag(content));
                        let inner = wrapped(open, "</w:sdtContent></w:sdt>");
                        self.atoms(content, base, &inner, out);
                    }
                    None => self.add(out, opaque(c.range())),
                },
                "del" | "moveFrom" => {
                    self.kept.insert("tracked changes");
                    self.add(out, opaque(c.range()));
                }
                "bookmarkStart" | "bookmarkEnd" | "commentRangeStart" | "commentRangeEnd"
                | "oMath" | "oMathPara" => self.add(out, opaque(c.range())),
                name @ ("moveTo" | "dir" | "bdo" | "smartTag" | "customXml") => {
                    let close = match name {
                        "moveTo" => {
                            self.kept.insert("tracked changes");
                            "</w:moveTo>"
                        }
                        "dir" => "</w:dir>",
                        "bdo" => "</w:bdo>",
                        "smartTag" => "</w:smartTag>",
                        _ => "</w:customXml>",
                    };
                    let mut open = self.open_tag(c);
                    let own = c
                        .children()
                        .find(|x| matches!(x.tag_name().name(), "smartTagPr" | "customXmlPr"));
                    open.extend(own.map(|x| &self.xml[x.range()]));
                    let inner = wrapped(open, close);
                    self.atoms(c, base, &inner, out);
                }
                "customXmlPr" => {}
                // Permissions, the ends of moved text and the like.
                _ if !c.children().any(|x| x.is_element()) => self.add(out, opaque(c.range())),
                _ => self.atoms(c, base, wraps, out),
            }
        }
    }

    fn run(&mut self, r: Node, base: &Run, wraps: &Rc<Wraps>, out: &mut Vec<Atom>) {
        let props = child(r, "rPr");
        if props.is_some_and(|p| p.range().len() > LONGEST_PROPS) {
            self.too_much = true;
            return;
        }
        let mut start = base.clone();
        let style = props.and_then(|p| child(p, "rStyle")).and_then(val);
        // A link's own style is how links look, not formatting of the text.
        let style = style.filter(|&id| base.link.is_none() || !self.link_styles.contains(id));
        if let Some(look) = style.and_then(|id| self.looks.get(id)) {
            start.b |= look.b;
            start.i |= look.i;
            start.u |= look.u;
            start.s |= look.s;
            start.v = look.v.clone().or(start.v);
        }
        let format = apply_props(&start, props);
        self.linked += format.link.as_ref().map_or(0, String::len);
        self.too_much |= self.linked > MOST_LINKED;
        if self.too_much {
            return;
        }
        if let Some(p) = props {
            if flag(p, "vanish") == Some(true) {
                self.kept.insert("hidden text (shown here)");
            }
        }
        let format = Rc::new(format);
        let props = Rc::new(props_of(props, self.xml));
        let atom = |piece| Atom {
            piece,
            format: format.clone(),
            props: props.clone(),
            wraps: wraps.clone(),
        };
        let mut push = |reader: &mut Self, piece| reader.add(out, atom(piece));
        for part in r.children().filter(Node::is_element) {
            let kind = part.attribute((W, "type"));
            match part.tag_name().name() {
                "t" => part
                    .text()
                    .unwrap_or("")
                    .chars()
                    .for_each(|c| push(self, Piece::Char(c))),
                "tab" => push(self, Piece::Char('\t')),
                "noBreakHyphen" => push(self, Piece::Char('\u{2011}')),
                "cr" => push(self, Piece::Char('\n')),
                "br" if kind == Some("page") => push(self, Piece::Char('\u{c}')),
                "br" if kind != Some("column") => push(self, Piece::Char('\n')),
                "rPr" | "lastRenderedPageBreak" => {}
                other => {
                    self.kept.extend(match other {
                        "drawing" | "pict" | "object" | "AlternateContent" => {
                            Some("pictures and drawings")
                        }
                        "footnoteReference" | "endnoteReference" => Some("footnotes"),
                        "commentReference" => Some("comments"),
                        "fldChar" | "instrText" => Some("automatic fields"),
                        "sym" => Some("special symbols"),
                        _ => None,
                    });
                    let xml = part.range();
                    push(self, Piece::Opaque { xml, in_run: true });
                }
            }
        }
    }

    fn paragraphs(&mut self, node: Node, top: usize, cell: Option<usize>) {
        self.too_much |= self.paras.len() >= MOST_PARAGRAPHS;
        if self.too_much {
            return;
        }
        match node.tag_name().name() {
            "p" => {
                let props = child(node, "pPr");
                let mut style = "p";
                let mut align = None;
                let mut base = Run::default();
                let style_id = props.and_then(|p| child(p, "pStyle")).and_then(val);
                let (list, indent, line) =
                    self.layouts
                        .shown(&Layout::read(props), style_id, &self.numbering);
                if let Some(p) = props {
                    if let Some(id) = style_id {
                        style = self.styles.get(id).copied().unwrap_or("p");
                        if style == "p" {
                            base = self.looks.get(id).cloned().unwrap_or_default();
                        }
                    }
                    let ind = child(p, "ind").filter(|_| list.is_none());
                    if ind.is_some_and(|i| {
                        ["firstLine", "right", "end"]
                            .iter()
                            .any(|&n| i.attribute((W, n)).is_some_and(|v| v != "0"))
                    }) {
                        self.kept.insert("first-line and right indents");
                    }
                    if child(p, "spacing")
                        .and_then(|s| s.attribute((W, "lineRule")))
                        .is_some_and(|r| r != "auto")
                    {
                        self.kept.insert("exact line spacing");
                    }
                    let bidi = self.bidi(Some(p), style_id);
                    align = match child(p, "jc").and_then(val) {
                        Some("center") => Some("center".into()),
                        // Sides are swapped there: "left" and "start" are where
                        // lines begin, which is no alignment of its own.
                        Some("right" | "end") if bidi => Some("left".into()),
                        Some("right" | "end") => Some("right".into()),
                        Some("both") => Some("justify".into()),
                        _ => None,
                    };
                }
                let mut atoms = Vec::new();
                self.atoms(node, &base, &Rc::default(), &mut atoms);
                let mut runs: Vec<Run> = Vec::new();
                let mut shared: Option<&Rc<Run>> = None;
                for atom in &atoms {
                    let Piece::Char(c) = atom.piece else {
                        continue;
                    };
                    let same = shared.is_some_and(|f| Rc::ptr_eq(f, &atom.format));
                    shared = Some(&atom.format);
                    match runs.last_mut() {
                        Some(last) if same || last.same_format(&atom.format) => last.text.push(c),
                        _ => runs.push(Run {
                            text: c.into(),
                            ..Run::clone(&atom.format)
                        }),
                    }
                }
                let bidi = self.bidi(props, style_id);
                // Said only where the page could not tell from the letters.
                let rtl = if bidi {
                    Some(true)
                } else {
                    has_rtl(&text_of_runs(&runs)).then_some(false)
                };
                self.paras.push(Para {
                    base,
                    xml: node.range(),
                    top,
                    cell,
                    props: props_of(props, self.xml),
                    atoms,
                    block: Block {
                        style: style.into(),
                        align,
                        list,
                        indent,
                        line,
                        rtl,
                        runs,
                    },
                });
            }
            "sectPr" | "Fallback" => {}
            name => {
                if name == "tbl" {
                    self.kept.insert("tables (shown as plain paragraphs)");
                }
                let cell = if name == "tc" {
                    Some(node.range().start)
                } else {
                    cell
                };
                for c in node.children().filter(Node::is_element) {
                    self.paragraphs(c, top, cell);
                }
            }
        }
    }
}

/// Bold, italic, underlined, struck through, superscript (or else subscript),
/// size, font, and the link's hash: an address copied for every character would
/// use up the memory.
type Look = (
    bool,
    bool,
    bool,
    bool,
    Option<bool>,
    Option<u32>,
    Option<String>,
    Option<u64>,
);

fn key(r: &Run) -> Look {
    let script = r.v.as_deref().map(|v| v == "sup");
    let link = r.link.as_deref().filter(|l| safe_link(l)).map(|l| {
        let mut hash = DefaultHasher::new();
        l.hash(&mut hash);
        hash.finish()
    });
    let size = r.size.map(f32::to_bits);
    (r.b, r.i, r.u, r.s, script, size, r.font.clone(), link)
}

fn parse(body_xml: &str, styles_xml: &str, numbering_xml: &str, rels: &Rels) -> Result<Parsed> {
    let mut settings = Settings::default();
    let mut reader = Reader {
        xml: body_xml,
        styles: HashMap::new(),
        looks: HashMap::new(),
        layouts: Layouts::default(),
        numbering: Numbering::read(numbering_xml),
        external: &rels.external,
        links: HashMap::new(),
        link_styles: HashSet::new(),
        linked: 0,
        kept: BTreeSet::new(),
        paras: Vec::new(),
        atoms: 0,
        opaque: 0,
        too_much: false,
    };
    let mut style_ids = HashMap::new();
    if let Ok(xml) = parse_xml(styles_xml) {
        let root = xml.root_element();
        let defaults = child(root, "docDefaults")
            .and_then(|d| child(d, "rPrDefault"))
            .and_then(|d| child(d, "rPr"));
        let mut base = apply_props(&Run::default(), defaults);
        reader.layouts = Layouts::read(root);
        let layouts = &reader.layouts;
        reader
            .numbering
            .follow_links(|id| layouts.of(Some(id)).list);
        for style in root.children().filter(|n| n.has_tag_name((W, "style"))) {
            let Some(id) = style.attribute((W, "styleId")) else {
                continue;
            };
            let name = child(style, "name").and_then(val).unwrap_or(id);
            if ["hyperlink", "internet link", "internetlink"]
                .iter()
                .any(|n| name.eq_ignore_ascii_case(n))
            {
                reader.link_styles.insert(id.to_string());
            }
            if let Some(kind) = kind_from_name(name) {
                reader.styles.insert(id.to_string(), kind);
                style_ids.entry(kind).or_insert_with(|| id.to_string());
            } else if name.eq_ignore_ascii_case("normal") {
                base = apply_props(&base, child(style, "rPr"));
            } else {
                let look = apply_props(&Run::default(), child(style, "rPr"));
                let look = Run {
                    b: look.b,
                    i: look.i,
                    u: look.u,
                    s: look.s,
                    v: look.v,
                    ..Run::default()
                };
                reader.looks.insert(id.to_string(), look);
            }
        }
        settings.font = base.font.unwrap_or(settings.font);
        settings.size = base.size.unwrap_or(settings.size);
    }

    let xml = parse_xml(body_xml).context("the Word file is damaged")?;
    let body = child(xml.root_element(), "body").context("the Word file has no text")?;
    let mut tops = Vec::new();
    let mut section = None;
    let mut page_size = None;
    for node in body.children().filter(Node::is_element) {
        if node.has_tag_name((W, "sectPr")) {
            section = Some(node.range());
            if let Some(size) = child(node, "pgSz") {
                page_size = Some(size.range());
                let get = |n| size.attribute((W, n)).and_then(|v| v.parse::<i64>().ok());
                if let (Some(w), Some(h)) = (get("w"), get("h")) {
                    settings.landscape = w > h;
                    let (w, h) = (w.min(h), w.max(h));
                    settings.page = ["a4", "letter", "a5", "b5", "6x9"]
                        .into_iter()
                        .min_by_key(|p| {
                            let (pw, ph) = page_twips(p);
                            (pw as i64 - w).abs() + (ph as i64 - h).abs()
                        })
                        .unwrap_or("a4")
                        .into();
                }
            }
            continue;
        }
        tops.push(Top {
            xml: node.range(),
            paragraph: node.has_tag_name((W, "p")),
        });
        reader.paragraphs(node, tops.len() - 1, None);
    }
    anyhow::ensure!(
        !reader.too_much,
        "this Word file is too large or unusual for VocalInk to open"
    );
    let outer = &body_xml[body.range()];
    let start = body.range().start + outer.find('>').context("empty body")? + 1;
    let end = body.range().start + outer.rfind("</").context("the Word file has no text")?;

    Ok(Parsed {
        body_xml: body_xml.to_string(),
        settings,
        paras: reader.paras,
        tops,
        body: start..end,
        section,
        page_size,
        style_ids,
        layouts: reader.layouts,
        numbering: reader.numbering,
        links: reader.links,
        link_styles: reader.link_styles,
        kept: reader.kept,
    })
}

/// Returns the document and what the file holds that the screen does not show
/// (it is all still there when saved as Word again).
pub fn read(bytes: &[u8], title: &str) -> Result<(Doc, Vec<String>)> {
    let mut zip = ZipArchive::new(Cursor::new(bytes)).context("this is not a .docx file")?;
    let (parts, rels) = parts(&mut zip);
    let body_xml = read_part(&mut zip, &parts.main).context("this is not a Word document")?;
    let styles = read_part(&mut zip, &parts.styles).unwrap_or_default();
    let numbering = read_part(&mut zip, &parts.numbering).unwrap_or_default();
    let mut parsed = parse(&body_xml, &styles, &numbering, &rels)?;
    if zip
        .file_names()
        .any(|n| n.starts_with("word/header") || n.starts_with("word/footer"))
    {
        parsed.kept.insert("headers, footers and page numbers");
    }
    let doc = Doc {
        title: title.to_string(),
        settings: parsed.settings,
        blocks: parsed.paras.into_iter().map(|p| p.block).collect(),
        fields: FIELDS,
        ..Doc::default()
    };
    Ok((doc, parsed.kept.into_iter().map(String::from).collect()))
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
enum Token {
    Char(char, Look),
    End,
}

/// Formatting as the editor reports it: what only repeats the document's own
/// font or size is left out.
fn shown(run: &Run, style: &str, s: &Settings) -> Look {
    let mut look = key(run);
    if look.6.as_deref() == Some(s.font.as_str()) {
        look.6 = None;
    }
    if style == "p" && run.size == Some(s.size) {
        look.5 = None;
    }
    look
}

fn plain(c: char) -> char {
    if c == '\u{a0}' {
        ' '
    } else {
        c
    }
}

#[derive(PartialEq, Eq, Hash, PartialOrd, Ord)]
struct Shape {
    style: String,
    align: Option<String>,
    /// Numbered or not, and the level.
    list: Option<(bool, u8)>,
    indent: Option<u8>,
    line: Option<u32>,
    text: Vec<(char, Look)>,
}

fn shape(block: &Block, s: &Settings) -> Shape {
    let mut text = Vec::new();
    for run in &block.runs {
        let format = shown(run, &block.style, s);
        text.extend(run.text.chars().map(|c| (plain(c), format.clone())));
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

/// A tag that surrounds runs (hyperlink, content control, field, insertion).
type Wraps = Vec<(Rc<str>, &'static str, usize)>;

/// One character or kept element on its way into the new file.
#[derive(Clone)]
struct Out {
    wraps: Rc<Wraps>,
    props: Rc<Props>,
    content: Result<char, Range<usize>>,
    in_run: bool,
}

impl Out {
    fn of(atom: &Atom) -> Out {
        let (content, in_run) = match &atom.piece {
            Piece::Char(c) => (Ok(*c), true),
            Piece::Opaque { xml, in_run } => (Err(xml.clone()), *in_run),
        };
        Out {
            wraps: atom.wraps.clone(),
            props: atom.props.clone(),
            content,
            in_run,
        }
    }
}

/// How a stretch of the new text comes from the old.
#[derive(Clone, Copy, PartialEq)]
enum Step {
    /// Kept as it was.
    Same,
    /// The same letters, formatted or capitalised differently.
    Restyled,
    Replaced,
}

type Steps = Vec<(Step, Range<usize>, Range<usize>)>;

fn steps(old: &[Token], new: &[Token]) -> Steps {
    let deadline = Some(Instant::now() + Duration::from_secs(2));
    let ops = capture_diff_slices_deadline(Algorithm::Myers, old, new, deadline);
    // Where formatting or capitals changed, the letters still say what is what.
    let letter = |t: &Token| match t {
        Token::Char(c, _) => c.to_lowercase().next(),
        Token::End => None,
    };
    let mut steps = Steps::new();
    let mut pending: Option<(Range<usize>, Range<usize>)> = None;
    let refine = |steps: &mut Steps, o: Range<usize>, n: Range<usize>| {
        let a: Vec<_> = old[o.clone()].iter().map(letter).collect();
        let b: Vec<_> = new[n.clone()].iter().map(letter).collect();
        let mut gone: Option<(Range<usize>, Range<usize>)> = None;
        for op in capture_diff_slices_deadline(Algorithm::Myers, &a, &b, deadline) {
            let shift = |r: Range<usize>, by: usize| r.start + by..r.end + by;
            let (x, y) = (
                shift(op.old_range(), o.start),
                shift(op.new_range(), n.start),
            );
            if op.tag() == DiffTag::Equal {
                steps.extend(gone.take().map(|(o, n)| (Step::Replaced, o, n)));
                steps.push((Step::Restyled, x, y));
            } else {
                let p = gone.get_or_insert((x.start..x.start, y.start..y.start));
                (p.0.end, p.1.end) = (x.end, y.end);
            }
        }
        steps.extend(gone.map(|(o, n)| (Step::Replaced, o, n)));
    };
    for op in ops {
        let (o, n) = (op.old_range(), op.new_range());
        if op.tag() != DiffTag::Equal {
            let p = pending.get_or_insert((o.start..o.start, n.start..n.start));
            (p.0.end, p.1.end) = (o.end, n.end);
            continue;
        }
        if let Some((o, n)) = pending.take() {
            refine(&mut steps, o, n);
        }
        steps.push((Step::Same, o, n));
    }
    if let Some((o, n)) = pending {
        refine(&mut steps, o, n);
    }
    steps
}

/// Which text a kept element belongs to.
#[derive(Clone, Copy, PartialEq)]
enum Side {
    /// Opens something around what follows.
    Ahead,
    /// Closes a range or notes something about the word before it.
    Word,
    /// Anything else stays behind what it followed.
    Behind,
}

impl Side {
    fn of(xml: &str) -> Side {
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
fn places(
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

struct OutPara {
    /// The original paragraph it replaces or follows; `None` goes into the body
    /// before the element at `before`.
    home: Option<usize>,
    before: usize,
    /// Set while it is exactly the original, which is then copied as it is.
    verbatim: bool,
    props: Props,
    pieces: Vec<Out>,
    /// The block it shows, for its list; `None` when it shows none.
    block: Option<usize>,
    /// The list it was in, or the one of the paragraph it was copied from.
    own_list: Option<u32>,
    state: State,
}

fn runs_xml(pieces: &[Out], xml: &str, used: &mut BTreeSet<usize>) -> String {
    let mut out = String::new();
    let mut open: Rc<Wraps> = Rc::default();
    // Closing tags of the wrappers that were actually written.
    let mut closers: Vec<Option<&'static str>> = Vec::new();
    let mut text = String::new();
    let mut text_props = String::new();
    let mut shared: Option<&Rc<Props>> = None;
    let flush = |out: &mut String, text: &mut String, props: &str| {
        if !text.is_empty() {
            out.push_str("<w:r>");
            out.push_str(props);
            text_xml(out, text);
            out.push_str("</w:r>");
            text.clear();
        }
    };
    for piece in pieces {
        // Written out only when they are another run's than the last piece's.
        let props = (!shared.is_some_and(|p| Rc::ptr_eq(p, &piece.props)))
            .then(|| props_xml("rPr", Props::clone(&piece.props), RPR))
            .filter(|props| *props != text_props);
        shared = Some(&piece.props);
        let changes = !Rc::ptr_eq(&piece.wraps, &open) && piece.wraps != open;
        if changes || props.is_some() || piece.content.is_err() {
            flush(&mut out, &mut text, &text_props);
        }
        if changes {
            let same = open
                .iter()
                .zip(piece.wraps.iter())
                .take_while(|(a, b)| a == b)
                .count();
            for close in closers.drain(same..).rev().flatten() {
                out.push_str(close);
            }
            for (tag, close, place) in piece.wraps.iter().skip(same) {
                // Content controls, fields and insertions carry ids or results
                // that may appear only once; a link and the like may be
                // repeated.
                let repeats = ["</w:hyperlink>", "</w:dir>", "</w:bdo>", "</w:smartTag>"];
                let write = repeats.contains(close) || used.insert(*place);
                if write {
                    out.push_str(tag);
                }
                closers.push(write.then_some(*close));
            }
            open = piece.wraps.clone();
        }
        if let Some(props) = props {
            text_props = props;
        }
        match &piece.content {
            Ok(c) => text.push(*c),
            Err(range) if piece.in_run => {
                let _ = write!(out, "<w:r>{text_props}{}</w:r>", &xml[range.clone()]);
            }
            Err(range) => out.push_str(&xml[range.clone()]),
        }
    }
    flush(&mut out, &mut text, &text_props);
    for close in closers.into_iter().rev().flatten() {
        out.push_str(close);
    }
    out
}

/// Properties that hide or move text; newly typed text must not pick them up.
const UNSEEN: &[&str] = &["vanish", "specVanish", "webHidden", "rPrChange"];
/// Properties the editor controls itself.
const EDITABLE: &[&str] = &[
    "rStyle",
    "rFonts",
    "b",
    "bCs",
    "i",
    "iCs",
    "u",
    "sz",
    "szCs",
    "strike",
    "dstrike",
    "vertAlign",
];

/// Formatting for text the file did not have in this form: that of `near`
/// (colour, language…) with the editor's own settings on top. `inside` means
/// the text sits within one formatted stretch, which it then joins.
fn new_props(
    near: Option<&Atom>,
    inside: bool,
    run: &Run,
    style: &str,
    base: &Run,
    s: &Settings,
    link_styles: &HashSet<String>,
) -> Props {
    let mut props = near.map(|a| Props::clone(&a.props)).unwrap_or_default();
    if !inside {
        props.retain(|(n, _)| !UNSEEN.contains(&n.as_str()));
    }
    let format = shown(run, style, s);
    if near.is_none_or(|a| shown(&a.format, style, s) != format) {
        let linked_look = props.iter().any(|(n, xml)| {
            n == "rStyle" && attr(xml, "w:val").is_some_and(|id| link_styles.contains(id))
        });
        let new_link = near.is_none_or(|a| a.format.link != run.link);
        // A double line stays double while the text stays struck through.
        let struck = |(n, _): &(String, String)| n == "strike" || n == "dstrike";
        let line: Props = props
            .iter()
            .filter(|p| run.s && struck(p))
            .cloned()
            .collect();
        props.retain(|(n, _)| !EDITABLE.contains(&n.as_str()));
        props.extend(own_run_props(run));
        if !line.is_empty() {
            props.retain(|p| !struck(p));
            props.extend(line);
        }
        if run.link.is_some() && (linked_look || new_link) {
            let id = link_styles.iter().min().map_or("Hyperlink", String::as_str);
            props.push((
                "rStyle".into(),
                format!(r#"<w:rStyle w:val="{}"/>"#, esc(id)),
            ));
        }
        // Switch off what the paragraph's style would otherwise switch on.
        for (on, wanted, name, off) in [
            (base.b, run.b, "b", r#"<w:b w:val="0"/>"#),
            (base.i, run.i, "i", r#"<w:i w:val="0"/>"#),
            (base.u, run.u, "u", r#"<w:u w:val="none"/>"#),
            (base.s, run.s, "strike", r#"<w:strike w:val="0"/>"#),
            (
                base.v.is_some(),
                run.v.is_some(),
                "vertAlign",
                r#"<w:vertAlign w:val="baseline"/>"#,
            ),
        ] {
            if on && !wanted {
                props.push((name.into(), off.into()));
            }
        }
    }
    props
}

/// Paragraph properties of `para`, brought up to date with `block`. `added`
/// says that the block is a new paragraph which only takes after `para`.
fn paragraph_props(
    para: &Para,
    block: &Block,
    style: Option<&str>,
    layouts: &Layouts,
    added: bool,
) -> Props {
    let mut props = para.props.clone();
    if block.style != para.block.style {
        props.retain(|(n, _)| !matches!(n.as_str(), "pStyle" | "outlineLvl" | "numPr"));
        if let Some(id) = style {
            props.push((
                "pStyle".into(),
                format!(r#"<w:pStyle w:val="{}"/>"#, esc(id)),
            ));
        }
    }
    // A paragraph keeps its direction while it holds right-to-left letters. It
    // gets one with its first such letters, if it begins with them.
    let own = |props: &Props| {
        let found = props.iter().find(|p| p.0 == "bidi")?;
        Some(!matches!(
            attr(&found.1, "w:val"),
            Some("0" | "false" | "off")
        ))
    };
    let styled = layouts.of(style_of(&props)).bidi;
    let had_bidi = own(&props).or(styled) == Some(true);
    let was = match added {
        true => String::new(),
        false => text_of_runs(&para.block.runs),
    };
    let now = text_of_runs(&block.runs);
    let (had, starts) = (has_rtl(&was), starts_rtl(&now));
    let gains = !had_bidi && !had && starts == Some(true);
    // Taken away only where this program may have put it: Word also marks the
    // paragraph's end, and a style's direction is not ours.
    let by_word = props
        .iter()
        .any(|(n, xml)| n == "rPr" && xml.contains("<w:rtl"));
    let ours = added || (starts_rtl(&was) == Some(true) && !by_word);
    let loses = own(&props) == Some(true)
        && styled != Some(true)
        && ours
        && starts == Some(false)
        && !has_rtl(&now);
    // The old style may have been what gave the direction.
    let was_rtl = own(&para.props).or(layouts.of(style_of(&para.props)).bidi) == Some(true);
    let keeps = block.style != para.block.style
        && was_rtl
        && own(&props).or(styled) != Some(true)
        && has_rtl(&now);
    let turns = gains || keeps || loses;
    if turns {
        set_bidi(&mut props, gains || keeps);
    }
    if block.align != para.block.align || (turns && block.align.is_some()) {
        props.retain(|(n, _)| n != "jc");
        let rtl = own(&props).or(styled) == Some(true);
        let v = jc(block.align.as_deref(), rtl).unwrap_or("left");
        props.push(("jc".into(), format!(r#"<w:jc w:val="{v}"/>"#)));
    }
    lay_out(&mut props, block, Some(&para.block), layouts);
    props
}

fn fresh_props(block: &Block, style: Option<&str>) -> Props {
    let mut props = Props::new();
    if let Some(id) = style {
        props.push((
            "pStyle".into(),
            format!(r#"<w:pStyle w:val="{}"/>"#, esc(id)),
        ));
    }
    let rtl = block.rtl.unwrap_or(block_rtl(block) == Some(true));
    if rtl {
        set_bidi(&mut props, true);
    }
    if let Some(v) = jc(block.align.as_deref(), rtl) {
        props.push(("jc".into(), format!(r#"<w:jc w:val="{v}"/>"#)));
    }
    props
}

struct Body {
    xml: String,
    /// What `numbering.xml` has to gain.
    numbering: Option<String>,
    /// Whether a link was written that the file did not have.
    linked: bool,
    /// Things worth telling her about.
    notes: BTreeSet<&'static str>,
}

struct Builder<'a> {
    parsed: &'a Parsed,
    blocks: &'a [Block],
    out: Vec<OutPara>,
    /// Pieces of the paragraph being put together.
    pieces: Vec<Out>,
    /// A section break whose paragraph is gone, waiting for a new home.
    section: Option<(String, String)>,
    /// The original paragraph whose first part has just been split off.
    split: Option<usize>,
    notes: BTreeSet<&'static str>,
    rels: &'a mut Rels,
    linked: bool,
}

impl Builder<'_> {
    fn style(&self, block: &Block) -> Option<String> {
        let kind = style_id(&block.style)?;
        let own = self.parsed.style_ids.get(block.style.as_str());
        Some(own.cloned().unwrap_or_else(|| kind.to_string()))
    }

    /// `wraps` with the link that `url` asks for. Links the editor does not
    /// show stay unless another one takes their place.
    fn linked(
        &mut self,
        wraps: &Rc<Wraps>,
        url: Option<&str>,
        near: [Option<&Atom>; 2],
    ) -> Rc<Wraps> {
        let links = &self.parsed.links;
        let now = wraps.iter().find_map(|w| links.get(&*w.0));
        let url = url.filter(|u| safe_link(u));
        if now.map(String::as_str) == url {
            return wraps.clone();
        }
        let mut wraps = Wraps::clone(wraps);
        wraps.retain(|(tag, close, _)| match url {
            Some(_) => *close != "</w:hyperlink>",
            None => !links.contains_key(&**tag),
        });
        if let Some(url) = url {
            // The neighbours' own tag, with its tooltip and the like.
            let same = near.iter().flatten().flat_map(|a| a.wraps.iter());
            let tag = same
                .filter(|w| links.get(&*w.0).is_some_and(|u| u == url))
                .map(|w| w.0.clone())
                .next()
                .unwrap_or_else(|| {
                    self.linked = true;
                    link_tag(&self.rels.link(url)).into()
                });
            // A link may hold an insertion, not the other way round.
            let at = wraps.iter().position(|w| w.1 == "</w:ins>");
            wraps.insert(at.unwrap_or(wraps.len()), (tag, "</w:hyperlink>", 0));
        }
        Rc::new(wraps)
    }

    fn in_table(&self, para: usize) -> bool {
        !self.parsed.tops[self.parsed.paras[para].top].paragraph
    }

    fn push(&mut self, mut para: OutPara) {
        if let Some(section) = self.section.take() {
            // The break closes a section, so it goes on the last paragraph
            // written before the one that lost it.
            match self.out.last_mut() {
                Some(last) if last.props.iter().all(|(n, _)| n != "sectPr") => {
                    last.props.push(section);
                    last.verbatim = false;
                }
                _ => {
                    para.props.push(section);
                    para.verbatim = false;
                }
            }
        }
        self.out.push(para);
    }

    /// Ends block `b`. `old` is the original paragraph whose end it keeps, if
    /// any; otherwise `at` is where in the original this new end appears.
    fn end_paragraph(&mut self, b: usize, old: Option<usize>, at: usize, mid: bool) {
        let parsed = self.parsed;
        let block = &self.blocks[b];
        let style = self.style(block);
        let pieces = std::mem::take(&mut self.pieces);
        if let Some(n) = old {
            let para = &parsed.paras[n];
            let s = &parsed.settings;
            let same = shape(block, s) == shape(&para.block, s)
                && pieces.len() == para.atoms.len()
                && pieces.iter().zip(&para.atoms).all(|(p, a)| {
                    let a = Out::of(a);
                    p.content == a.content && p.props == a.props
                });
            let mut props = paragraph_props(para, block, style.as_deref(), &parsed.layouts, false);
            let kept = block.style == para.block.style && block.list == para.block.list;
            // The second half of a split does not start a new page again.
            if self.split.take() == Some(n) {
                props.retain(|(name, _)| name != "pageBreakBefore");
            }
            self.push(OutPara {
                home: Some(n),
                before: para.top,
                verbatim: same,
                props,
                pieces,
                block: Some(b),
                own_list: list_of(&para.props, &parsed.layouts).0,
                state: if kept { State::Kept } else { State::Changed },
            });
            return;
        }
        let paras = &parsed.paras;
        // Splitting a paragraph: both halves look like it, and a section break
        // stays with the last one.
        if mid && at < paras.len() {
            let mut props =
                paragraph_props(&paras[at], block, style.as_deref(), &parsed.layouts, false);
            props.retain(|(n, _)| !matches!(n.as_str(), "sectPr" | "pPrChange"));
            if self.split.replace(at) == Some(at) {
                props.retain(|(n, _)| n != "pageBreakBefore");
            }
            self.push(OutPara {
                home: Some(at),
                before: paras[at].top,
                verbatim: false,
                props,
                pieces,
                block: Some(b),
                own_list: list_of(&paras[at].props, &parsed.layouts).0,
                state: State::New,
            });
            return;
        }
        // A new paragraph between two: it carries on like the one before it,
        // as Enter does in Word.
        let prev = at.checked_sub(1).map(|i| (i, &paras[i]));
        let next = paras.get(at);
        let like = |p: &&Para| p.block.style == block.style;
        let alike = |p: &&Para| like(p) && p.block.list == block.list;
        let before_it = prev.map(|(_, p)| p);
        let model = before_it
            .filter(alike)
            .or_else(|| next.filter(alike))
            .or_else(|| before_it.filter(like))
            .or_else(|| next.filter(like));
        let own_list = model.and_then(|p| list_of(&p.props, &parsed.layouts).0);
        let props = match model {
            Some(para) => {
                let mut props =
                    paragraph_props(para, block, style.as_deref(), &parsed.layouts, true);
                props.retain(|(n, _)| {
                    !matches!(n.as_str(), "sectPr" | "pageBreakBefore" | "pPrChange")
                });
                props
            }
            None => {
                let mut props = fresh_props(block, style.as_deref());
                lay_out(&mut props, block, None, &parsed.layouts);
                props
            }
        };
        // It belongs inside a table only when it is between two cells of one,
        // or right after a paragraph of one with more to come.
        let inside = prev.and_then(|(i, p)| {
            let same_table = self.in_table(i) && next.is_some_and(|n| n.top == p.top);
            same_table.then_some(i)
        });
        let before = next.map_or(parsed.tops.len(), |p| p.top);
        let home = inside.or_else(|| prev.map(|(i, _)| i).filter(|&i| !self.in_table(i)));
        self.push(OutPara {
            home,
            before,
            verbatim: false,
            props,
            pieces,
            block: Some(b),
            own_list,
            state: State::New,
        });
    }

    /// Compares a changed stretch of the original (`paras`) with the blocks
    /// that replace it.
    fn stretch(&mut self, paras: Range<usize>, blocks: Range<usize>) {
        let parsed = self.parsed;
        let s = &parsed.settings;
        // The old stream, remembering where each token came from.
        let mut old = Vec::new();
        let mut from = Vec::new();
        // Kept elements, each before the old token at its position.
        let mut marks: Vec<Vec<usize>> = vec![Vec::new()];
        let mut mark_atoms: Vec<&Atom> = Vec::new();
        for n in paras.clone() {
            let para = &parsed.paras[n];
            // Worked out once for characters that share their formatting.
            let mut last: Option<(&Rc<Run>, Look)> = None;
            for (i, atom) in para.atoms.iter().enumerate() {
                match atom.piece {
                    Piece::Char(c) => {
                        let look = match &last {
                            Some((f, look)) if Rc::ptr_eq(f, &atom.format) => look.clone(),
                            _ => shown(&atom.format, &para.block.style, s),
                        };
                        last = Some((&atom.format, look.clone()));
                        old.push(Token::Char(plain(c), look));
                        from.push((n, i));
                        marks.push(Vec::new());
                    }
                    Piece::Opaque { .. } => {
                        marks
                            .last_mut()
                            .expect("never empty")
                            .push(mark_atoms.len());
                        mark_atoms.push(atom);
                    }
                }
            }
            old.push(Token::End);
            from.push((n, para.atoms.len()));
            marks.push(Vec::new());
        }
        let mut new = Vec::new();
        let mut to = Vec::new();
        for b in blocks {
            let block = &self.blocks[b];
            for run in &block.runs {
                let format = shown(run, &block.style, s);
                for c in run.text.chars() {
                    new.push(Token::Char(plain(c), format.clone()));
                    to.push((b, Some((run, c))));
                }
            }
            new.push(Token::End);
            to.push((b, None));
        }

        let steps = steps(&old, &new);
        let mut deleted = vec![false; old.len()];
        for (step, o, _) in &steps {
            if *step == Step::Replaced {
                o.clone().for_each(|i| deleted[i] = true);
            }
        }
        let kept = places(&old, &new, &steps, &marks, |m| match &mark_atoms[m].piece {
            Piece::Opaque { xml, .. } => Side::of(&parsed.body_xml[xml.clone()]),
            Piece::Char(_) => Side::Behind,
        });
        for (p, at_mark) in marks.iter().enumerate() {
            let gone = |i: usize| i < deleted.len() && deleted[i];
            let visible = ["footnoteReference", "endnoteReference", "drawing", "pict"];
            let alone = gone(p) && (p == 0 || gone(p - 1));
            if alone
                && at_mark.iter().any(|&m| match &mark_atoms[m].piece {
                    Piece::Opaque { xml, .. } => visible
                        .iter()
                        .any(|k| parsed.body_xml[xml.clone()].contains(k)),
                    Piece::Char(_) => false,
                })
            {
                self.notes
                    .insert("a footnote or picture stayed although the text around it was removed");
            }
        }

        // Kept elements go out when the new stream reaches their place.
        let mut placed = 0;
        let mut place = |builder: &mut Self, upto: usize| {
            while placed < kept.len() && kept[placed] <= upto {
                builder.pieces.push(Out::of(mark_atoms[placed]));
                placed += 1;
            }
        };
        let atom_at = |i: usize| {
            let (n, a) = from[i];
            parsed.paras[n].atoms.get(a)
        };
        // Made once for each stretch of typed text that shares it.
        type Typed = (*const Atom, bool, *const Run, Option<bool>, Rc<Props>);
        let mut typed: Option<Typed> = None;
        let mut linked: Option<(*const Run, Rc<Wraps>, Rc<Wraps>)> = None;
        // Whether the paragraph being built already holds original characters.
        let mut started = false;

        for (step, o, n) in steps {
            // Removed text: its section break must survive.
            if step == Step::Replaced {
                for i in o.clone() {
                    if old[i] == Token::End {
                        let section = parsed.paras[from[i].0]
                            .props
                            .iter()
                            .find(|(name, _)| name == "sectPr");
                        if let Some(section) = section {
                            self.section = Some(section.clone());
                        }
                    }
                }
            }
            // Text that replaces text in one wrapper (a content control, a
            // field) stays in it.
            let mut replaced = (step == Step::Replaced)
                .then(|| o.clone())
                .into_iter()
                .flatten()
                .filter(|&i| matches!(old[i], Token::Char(..)))
                .filter_map(atom_at)
                .map(|a| &a.wraps);
            let shared = replaced
                .next()
                .filter(|first| replaced.all(|w| w == *first));
            let at = o.end;
            let para = from.get(at).map_or(paras.end, |f| f.0);
            // The direction of typed text is that of its own letters.
            let letters: Vec<char> = to[n.clone()]
                .iter()
                .map(|t| t.1.map_or('\n', |(_, c)| c))
                .collect();
            let start = n.start;
            let rtls = directions(&letters);
            for (k, j) in n.enumerate() {
                place(self, j);
                // The character this one was, if it was one.
                let was = (step != Step::Replaced).then(|| o.start + k);
                let (b, ch) = to[j];
                let Some((run, c)) = ch else {
                    match was {
                        Some(i) => {
                            let para = from[i].0;
                            self.end_paragraph(b, Some(para), para, false);
                        }
                        None => {
                            // In the middle of an original paragraph this is
                            // a split.
                            let mid = started
                                || (at < old.len()
                                    && at > 0
                                    && matches!(old[at - 1], Token::Char(..)));
                            self.end_paragraph(b, None, para, mid);
                        }
                    }
                    started = false;
                    continue;
                };
                if step == Step::Same {
                    let atom = atom_at(o.start + k).expect("a character has an atom");
                    let mut piece = Out::of(atom);
                    // Keep the file's own character (a non-breaking space).
                    piece.content = match atom.piece {
                        Piece::Char(c) => Ok(c),
                        Piece::Opaque { .. } => piece.content,
                    };
                    self.pieces.push(piece);
                    started = true;
                    continue;
                }
                let block = &self.blocks[b];
                // The same letter as before, only formatted or capitalised
                // differently: build on what it had.
                let twin = was.and_then(atom_at);
                // The neighbours in the original paragraph at this position.
                let at = was.map_or(at, |i| i + 1);
                let before = (at > 0 && matches!(old[at - 1], Token::Char(..)))
                    .then(|| atom_at(at - 1))
                    .flatten();
                let after = (at < old.len() && matches!(old[at], Token::Char(..)))
                    .then(|| atom_at(at))
                    .flatten();
                let inside = twin.is_some()
                    || matches!((before, after), (Some(a), Some(z)) if a.props == z.props);
                let wraps = match (twin, shared, before, after) {
                    (Some(t), ..) => t.wraps.clone(),
                    (_, Some(shared), ..) => shared.clone(),
                    (.., Some(a), Some(z)) if a.wraps == z.wraps => a.wraps.clone(),
                    _ => Rc::default(),
                };
                let ptr = std::ptr::from_ref(run);
                let wraps = match &linked {
                    Some((r, from, to)) if *r == ptr && Rc::ptr_eq(from, &wraps) => to.clone(),
                    _ => {
                        let to = self.linked(&wraps, run.link.as_deref(), [before, after]);
                        linked = Some((ptr, wraps, to.clone()));
                        to
                    }
                };
                // A new paragraph takes after the text around it.
                let letter = |a: &&Atom| matches!(a.piece, Piece::Char(_));
                let near = twin.or(before).or(after).or_else(|| {
                    let (earlier, later) = parsed.paras.split_at(para.min(parsed.paras.len()));
                    let last = earlier.iter().rev().take(3);
                    last.flat_map(|p| p.atoms.iter().rev())
                        .find(letter)
                        .or_else(|| later.iter().take(3).flat_map(|p| &p.atoms).find(letter))
                });
                let base = parsed
                    .paras
                    .get(para.min(parsed.paras.len().saturating_sub(1)))
                    .filter(|p| p.block.style == block.style)
                    .map(|p| p.base.clone())
                    .unwrap_or_default();
                let key = near.map_or(std::ptr::null(), std::ptr::from_ref);
                let rtl = rtls[j - start];
                let props = match &typed {
                    Some((n, i, r, d, props))
                        if (*n, *i, *r, *d) == (key, inside, std::ptr::from_ref(run), rtl) =>
                    {
                        props.clone()
                    }
                    _ => {
                        let styles = &parsed.link_styles;
                        let style = &block.style;
                        let mut props = new_props(near, inside, run, style, &base, s, styles);
                        // Its direction is that of its own letters, not of the
                        // neighbour's.
                        direct_run(&mut props, rtl);
                        let props = Rc::new(props);
                        typed = Some((key, inside, run, rtl, props.clone()));
                        props
                    }
                };
                self.pieces.push(Out {
                    wraps,
                    props,
                    content: Ok(c),
                    in_run: true,
                });
            }
        }
        place(self, new.len());
        // Kept elements after the last paragraph end join the previous one.
        if !self.pieces.is_empty() {
            let left = std::mem::take(&mut self.pieces);
            match self.out.last_mut() {
                Some(last) => {
                    last.pieces.extend(left);
                    last.verbatim = false;
                }
                None => self.pieces = left,
            }
        }
    }
}

fn rebuild(doc: &Doc, parsed: &Parsed, rels: &mut Rels, numbering: Option<&str>) -> Result<Body> {
    let s = &parsed.settings;
    let xml = parsed.body_xml.as_str();
    let mut b = Builder {
        parsed,
        blocks: &doc.blocks,
        out: Vec::new(),
        pieces: Vec::new(),
        section: None,
        split: None,
        notes: BTreeSet::new(),
        rels,
        linked: false,
    };

    // First match whole unchanged paragraphs, then look inside what is left.
    let old: Vec<Shape> = parsed.paras.iter().map(|p| shape(&p.block, s)).collect();
    let new: Vec<Shape> = doc.blocks.iter().map(|x| shape(x, s)).collect();
    let deadline = Instant::now() + Duration::from_secs(3);
    let ops = capture_diff_slices_deadline(Algorithm::Myers, &old, &new, Some(deadline));
    let mut pending: Option<(Range<usize>, Range<usize>)> = None;
    for op in ops {
        let (o, n) = (op.old_range(), op.new_range());
        if op.tag() != DiffTag::Equal {
            let p = pending.get_or_insert((o.start..o.start, n.start..n.start));
            p.0.end = o.end;
            p.1.end = n.end;
            continue;
        }
        if let Some((o, n)) = pending.take() {
            b.stretch(o, n);
        }
        for (i, j) in o.zip(n) {
            // Anything left over from before goes in front.
            b.pieces.extend(parsed.paras[i].atoms.iter().map(Out::of));
            b.end_paragraph(j, Some(i), i, false);
        }
    }
    if let Some((o, n)) = pending.take() {
        b.stretch(o, n);
    }
    // A section break left over after the last paragraph, or kept elements
    // with no paragraph at all.
    if b.section.is_some() || !b.pieces.is_empty() {
        let pieces = std::mem::take(&mut b.pieces);
        b.push(OutPara {
            home: None,
            before: parsed.tops.len(),
            verbatim: false,
            props: Props::new(),
            pieces,
            block: None,
            own_list: None,
            state: State::Kept,
        });
    }

    // Which list each paragraph that is new or changed belongs to.
    let mut lists = Lists::new(&parsed.numbering);
    let list_at = |p: &OutPara| p.block.and_then(|n| doc.blocks[n].list.as_ref());
    let mut items: Vec<Item> = b
        .out
        .iter()
        .map(|p| Item {
            list: list_at(p),
            own: p.own_list,
            state: p.state,
            chosen: None,
        })
        .collect();
    lists.assign(&mut items);
    let chosen: Vec<Option<u32>> = items.iter().map(|i| i.chosen).collect();
    for (para, chosen) in b.out.iter_mut().zip(chosen) {
        let (Some(list), Some(at)) = (chosen, list_at(para)) else {
            continue;
        };
        let level = at.level.min(8);
        let (had, had_level) = list_of(&para.props, &parsed.layouts);
        let moved =
            para.state != State::Kept && (had != Some(list) || had_level.unwrap_or(0) != level);
        if moved {
            set_list(&mut para.props, list, level, &parsed.layouts);
            para.verbatim = false;
        }
    }

    let mut used = BTreeSet::new();
    let mut write = |p: &OutPara| {
        if p.verbatim {
            return xml[parsed.paras[p.home.expect("original")].xml.clone()].to_string();
        }
        format!(
            "<w:p>{}{}</w:p>",
            props_xml("pPr", p.props.clone(), PPR),
            runs_xml(&p.pieces, xml, &mut used)
        )
    };

    // Body elements without paragraphs keep their place.
    let empty: Vec<usize> = (0..parsed.tops.len())
        .filter(|&t| parsed.paras.iter().all(|p| p.top != t))
        .collect();
    let mut next_empty = 0;
    let mut out = String::new();
    let mut keep_empty = |out: &mut String, upto: usize| {
        while next_empty < empty.len() && empty[next_empty] < upto {
            out.push_str(&xml[parsed.tops[empty[next_empty]].xml.clone()]);
            next_empty += 1;
        }
    };
    let container = |p: &OutPara| {
        let top = parsed.paras[p.home?].top;
        (!parsed.tops[top].paragraph).then_some(top)
    };
    let mut done = BTreeSet::new();
    let mut i = 0;
    while i < b.out.len() {
        let para = &b.out[i];
        let Some(t) = container(para) else {
            keep_empty(
                &mut out,
                para.home.map_or(para.before, |n| parsed.paras[n].top),
            );
            out.push_str(&write(para));
            i += 1;
            continue;
        };
        keep_empty(&mut out, t);
        let end = i + b.out[i..]
            .iter()
            .take_while(|p| container(p) == Some(t))
            .count();
        if !done.insert(t) {
            b.out[i..end].iter().for_each(|p| out.push_str(&write(p)));
            b.notes.insert("part of a table is now ordinary paragraphs");
            i = end;
            continue;
        }
        // Put each paragraph, and any added after it, where it was.
        let mut replace: HashMap<usize, String> = HashMap::new();
        for p in &b.out[i..end] {
            let text = write(p);
            replace
                .entry(p.home.expect("in a table"))
                .or_default()
                .push_str(&text);
        }
        let range = parsed.tops[t].xml.clone();
        let mut at = range.start;
        let mut table = String::new();
        let mut cells_done = BTreeSet::new();
        for (n, para) in parsed.paras.iter().enumerate() {
            // Text boxes nest paragraphs; only the outer one is replaced.
            if para.top != t || para.xml.start < at {
                continue;
            }
            table.push_str(&xml[at..para.xml.start]);
            match replace.get(&n) {
                Some(new) => table.push_str(new),
                None => {
                    let survivor = parsed
                        .paras
                        .iter()
                        .enumerate()
                        .any(|(m, q)| q.cell == para.cell && replace.contains_key(&m));
                    if let Some(cell) = para.cell {
                        if !survivor && cells_done.insert(cell) {
                            table.push_str("<w:p/>");
                        }
                    }
                }
            }
            at = para.xml.end;
        }
        table.push_str(&xml[at..range.end]);
        // Word insists that a cell ends with a paragraph.
        out.push_str(&table.replace("</w:tbl></w:tc>", "</w:tbl><w:p/></w:tc>"));
        i = end;
    }
    keep_empty(&mut out, parsed.tops.len());

    if let Some(section) = &parsed.section {
        let mut sect = xml[section.clone()].to_string();
        let now = &doc.settings;
        if (&now.page, now.landscape) != (&s.page, s.landscape) {
            if let Some(size) = &parsed.page_size {
                sect.replace_range(
                    size.start - section.start..size.end - section.start,
                    &page_size_xml(now),
                );
            }
        }
        out.push_str(&sect);
    }
    let numbering = lists
        .part(numbering)
        .context("the lists of this file cannot be added to")?;
    Ok(Body {
        xml: out,
        numbering,
        linked: b.linked,
        notes: b.notes,
    })
}

/// The original styles, plus any heading style it lacks and a changed font or
/// size for normal text.
fn updated_styles(original: &str, doc: &Doc, parsed: &Parsed, linked: bool) -> Option<String> {
    let xml = parse_xml(original).ok()?;
    let root = xml.root_element();
    if root.lookup_prefix(W) != Some("w") {
        return None;
    }
    let mut out = original.to_string();
    let added: String = ["title", "h1", "h2", "h3"]
        .into_iter()
        .filter(|&k| !parsed.style_ids.contains_key(k) && doc.blocks.iter().any(|b| b.style == k))
        .map(|k| heading_style(k, &doc.settings))
        .chain((linked && parsed.link_styles.is_empty()).then(|| LINK_STYLE.to_string()))
        .collect();
    let end = out.rfind("</w:styles>")?;
    out.insert_str(end, &added);

    let (now, was) = (&doc.settings, &parsed.settings);
    if now.font != was.font || now.size != was.size {
        let normal = root.children().find(|n| {
            n.has_tag_name((W, "style"))
                && child(*n, "name")
                    .and_then(val)
                    .is_some_and(|v| v.eq_ignore_ascii_case("normal"))
        })?;
        let old = child(normal, "rPr");
        let mut props = props_of(old, original);
        props.retain(|(n, _)| !matches!(n.as_str(), "rFonts" | "sz" | "szCs"));
        props.extend(own_run_props(&Run {
            font: Some(now.font.clone()),
            size: Some(now.size),
            ..Run::default()
        }));
        let new = props_xml("rPr", props, RPR);
        // The insertion above is at the end, so these positions still hold.
        match old {
            Some(o) => out.replace_range(o.range(), &new),
            None => {
                let at = original[..normal.range().end].rfind("</w:style>")?;
                out.insert_str(at, &new);
            }
        }
    }
    Some(out)
}

fn write_over(doc: &Doc, original: &[u8]) -> Result<(Vec<u8>, Vec<String>)> {
    let mut zip = ZipArchive::new(Cursor::new(original))?;
    let (parts, mut rels) = parts(&mut zip);
    let main = &parts.main;
    let body_xml = read_part(&mut zip, main)?;
    let styles = read_part(&mut zip, &parts.styles).unwrap_or_default();
    let numbering = read_part(&mut zip, &parts.numbering).ok();
    let parsed = parse(
        &body_xml,
        &styles,
        numbering.as_deref().unwrap_or_default(),
        &rels,
    )?;
    let xml = parse_xml(&body_xml)?;
    let root = xml.root_element();
    anyhow::ensure!(
        root.lookup_prefix(W) == Some("w"),
        "unusual namespace prefix"
    );

    // A document from before these fields must not remove them from its file.
    let mut doc = Cow::Borrowed(doc);
    if doc.fields < FIELDS {
        let file: Vec<Block> = parsed.paras.iter().map(|p| p.block.clone()).collect();
        carry(&mut doc.to_mut().blocks, &file);
    }
    let doc = &*doc;
    let body = rebuild(doc, &parsed, &mut rels, numbering.as_deref())?;
    let mut head = body_xml[..parsed.body.start].to_string();
    // New links are written with this prefix.
    if body.linked && root.lookup_namespace_uri(Some("r")) != Some(R) {
        anyhow::ensure!(
            root.lookup_namespace_uri(Some("r")).is_none(),
            "unusual namespace prefix"
        );
        let at = head
            .find("<w:document")
            .context("unusual namespace prefix")?;
        head.insert_str(at + "<w:document".len(), &format!(r#" xmlns:r="{R}""#));
    }
    let document = format!("{head}{}{}", body.xml, &body_xml[parsed.body.end..]);
    parse_xml(&document).context("the rebuilt file would be damaged")?;

    // Parts that change or are new.
    let mut changed: HashMap<String, String> = HashMap::from([(main.clone(), document)]);
    let mut overrides = String::new();
    let headings = doc.blocks.iter().any(|b| style_id(&b.style).is_some());
    if zip.index_for_name(&parts.styles).is_some() {
        if let Some(new) = updated_styles(&styles, doc, &parsed, body.linked) {
            changed.insert(parts.styles.clone(), new);
        }
    } else if headings || body.linked {
        // Without a style sheet headings would not stay headings.
        changed.insert(parts.styles.clone(), styles_xml(&doc.settings));
        rels.add_part("styles", "styles.xml");
        overrides += &declared(&parts.styles, STYLES_TYPE);
    }
    if let Some(new) = body.numbering {
        if !parts.numbered {
            rels.add_part("numbering", &format!("/{}", parts.numbering));
        }
        if zip.index_for_name(&parts.numbering).is_none() {
            overrides += &declared(&parts.numbering, NUMBERING_TYPE);
        }
        changed.insert(parts.numbering.clone(), new);
    }
    if let Some(new) = rels.changed() {
        changed.insert(parts.rels_name.clone(), new);
    }
    if !overrides.is_empty() {
        let name = "[Content_Types].xml";
        let types = read_part(&mut zip, name)?;
        let types = insert_last(&types, "Types", &overrides).context("unreadable package")?;
        changed.insert(name.to_string(), types);
    }

    let mut out = ZipWriter::new(Cursor::new(Vec::new()));
    for i in 0..zip.len() {
        let file = zip.by_index_raw(i)?;
        match changed.remove(file.name()) {
            Some(data) => {
                out.start_file(file.name(), SimpleFileOptions::default())?;
                out.write_all(data.as_bytes())?;
            }
            None => out.raw_copy_file(file)?,
        }
    }
    // Parts the original did not have at all, in a fixed order.
    let mut added: Vec<_> = changed.into_iter().collect();
    added.sort();
    for (name, data) in added {
        out.start_file(name, SimpleFileOptions::default())?;
        out.write_all(data.as_bytes())?;
    }
    Ok((
        out.finish()?.into_inner(),
        body.notes.into_iter().map(String::from).collect(),
    ))
}

/// The Word file for `doc`, and anything she should know about it. With an
/// `original` it is built on that or not at all: a plain copy in its place
/// would silently lose what the editor does not show.
pub fn write(doc: &Doc, original: Option<&[u8]>) -> Result<(Vec<u8>, Vec<String>)> {
    match original {
        Some(original) => {
            write_over(doc, original).context("the original Word file cannot be built on")
        }
        None => Ok((write_new(doc)?, Vec::new())),
    }
}

#[cfg(test)]
mod tests {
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
        assert!(kept.iter().any(|k| k == "footnotes"), "{kept:?}");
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
            xml.contains(
                r#"<w:vertAlign w:val="superscript"/></w:rPr><w:t xml:space="preserve">th"#
            ),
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
        for note in ["exact line spacing", "first-line", "links within"] {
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
        let lists =
            |blocks: &[Block]| -> Vec<_> { blocks.iter().map(|b| b.list.clone()).collect() };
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
        let table = include_str!("../../tests/samples/fields.json");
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
}
