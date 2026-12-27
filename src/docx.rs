//! Reading and writing Word (.docx) files.
//!
//! The editor understands paragraphs, headings and basic character formatting.
//! A real manuscript has much more (indents, footnotes, tables, page numbers…),
//! so when a document came from Word, saving builds on that file: everything in
//! it is carried over, untouched paragraphs byte for byte, and only the text
//! she changed is rewritten. The imported file itself is never modified.

use crate::doc::{page_twips, Block, Doc, Run, Settings};
use anyhow::{Context, Result};
use roxmltree::Node;
use std::{
    collections::{BTreeSet, HashMap},
    fmt::Write as _,
    io::{Cursor, Read, Write},
    ops::Range,
};
use zip::{write::SimpleFileOptions, ZipArchive, ZipWriter};

const W: &str = "http://schemas.openxmlformats.org/wordprocessingml/2006/main";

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

fn esc(s: &str) -> String {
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
type Props = Vec<(String, String)>;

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

fn jc(align: Option<&str>) -> Option<&'static str> {
    match align {
        Some("center") => Some("center"),
        Some("right") => Some("right"),
        Some("justify") => Some("both"),
        _ => None,
    }
}

/// A paragraph that owes nothing to an imported file.
fn plain_paragraph(block: &Block, style: Option<&str>) -> String {
    let mut props = Props::new();
    if let Some(id) = style {
        props.push((
            "pStyle".into(),
            format!(r#"<w:pStyle w:val="{}"/>"#, esc(id)),
        ));
    }
    if let Some(v) = jc(block.align.as_deref()) {
        props.push(("jc".into(), format!(r#"<w:jc w:val="{v}"/>"#)));
    }
    let mut out = format!("<w:p>{}", props_xml("pPr", props, PPR));
    for run in &block.runs {
        out.push_str("<w:r>");
        out.push_str(&props_xml("rPr", own_run_props(run), RPR));
        text_xml(&mut out, &run.text);
        out.push_str("</w:r>");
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
    let (id, name, level, scale, center) = match kind {
        "title" => ("Title", "Title", None, 2.2, true),
        "h1" => ("Heading1", "heading 1", Some(0), 1.7, false),
        "h2" => ("Heading2", "heading 2", Some(1), 1.4, false),
        _ => ("Heading3", "heading 3", Some(2), 1.15, false),
    };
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

fn styles_xml(s: &Settings) -> String {
    let font = esc(&s.font);
    let half = (s.size * 2.0).round() as u32;
    let mut styles = String::from(
        r#"<w:style w:type="paragraph" w:default="1" w:styleId="Normal"><w:name w:val="Normal"/><w:qFormat/></w:style>"#,
    );
    for kind in ["title", "h1", "h2", "h3"] {
        styles.push_str(&heading_style(kind, s));
    }
    format!(
        r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?><w:styles xmlns:w="{W}"><w:docDefaults><w:rPrDefault><w:rPr><w:rFonts w:ascii="{font}" w:hAnsi="{font}" w:cs="{font}"/><w:sz w:val="{half}"/><w:szCs w:val="{half}"/></w:rPr></w:rPrDefault><w:pPrDefault><w:pPr><w:spacing w:after="160" w:line="360" w:lineRule="auto"/></w:pPr></w:pPrDefault></w:docDefaults>{styles}</w:styles>"#
    )
}

fn write_new(doc: &Doc) -> Result<Vec<u8>> {
    let body: String = doc
        .blocks
        .iter()
        .map(|b| plain_paragraph(b, style_id(&b.style)))
        .collect();
    let margin = if page_twips(&doc.settings.page).0 < 10000 {
        1080
    } else {
        1440
    };
    let document = format!(
        r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?><w:document xmlns:w="{W}"><w:body>{body}<w:sectPr>{}<w:pgMar w:top="{margin}" w:right="{margin}" w:bottom="{margin}" w:left="{margin}" w:header="708" w:footer="708" w:gutter="0"/></w:sectPr></w:body></w:document>"#,
        page_size_xml(&doc.settings)
    );
    let types = r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?><Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types"><Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/><Default Extension="xml" ContentType="application/xml"/><Override PartName="/word/document.xml" ContentType="application/vnd.openxmlformats-officedocument.wordprocessingml.document.main+xml"/><Override PartName="/word/styles.xml" ContentType="application/vnd.openxmlformats-officedocument.wordprocessingml.styles+xml"/></Types>"#;
    let rels = r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?><Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument" Target="word/document.xml"/></Relationships>"#;
    let doc_rels = r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?><Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/styles" Target="styles.xml"/></Relationships>"#;
    let mut zip = ZipWriter::new(Cursor::new(Vec::new()));
    for (name, data) in [
        ("[Content_Types].xml", types.to_string()),
        ("_rels/.rels", rels.to_string()),
        ("word/_rels/document.xml.rels", doc_rels.to_string()),
        ("word/document.xml", document),
        ("word/styles.xml", styles_xml(&doc.settings)),
    ] {
        zip.start_file(name, SimpleFileOptions::default())?;
        zip.write_all(data.as_bytes())?;
    }
    Ok(zip.finish()?.into_inner())
}

// ------------------------------------------------------------------ reading

fn child<'a>(node: Node<'a, 'a>, name: &str) -> Option<Node<'a, 'a>> {
    node.children().find(|c| c.has_tag_name((W, name)))
}

fn val<'a>(node: Node<'a, 'a>) -> Option<&'a str> {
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
        if let Some(size) = child(p, "sz")
            .and_then(val)
            .and_then(|v| v.parse::<f32>().ok())
        {
            run.size = Some(size / 2.0);
        }
        if let Some(font) = child(p, "rFonts").and_then(|f| f.attribute((W, "ascii"))) {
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

/// Where the text and the styles are. Usually `word/document.xml`, but the
/// package says, and some programs choose other names.
fn parts(zip: &mut ZipArchive<Cursor<&[u8]>>) -> (String, String) {
    let main = read_part(zip, "_rels/.rels")
        .ok()
        .and_then(|rels| {
            let xml = roxmltree::Document::parse(&rels).ok()?;
            xml.root_element().children().find_map(|r| {
                r.attribute("Type")?.ends_with("/officeDocument").then(|| {
                    r.attribute("Target")
                        .map(|t| t.trim_start_matches('/').to_string())
                })?
            })
        })
        .unwrap_or_else(|| "word/document.xml".to_string());
    let folder = main.rsplit_once('/').map_or("", |(f, _)| f);
    let styles = format!("{folder}/styles.xml")
        .trim_start_matches('/')
        .to_string();
    (main, styles)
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

struct Atom {
    piece: Piece,
    format: Run,
    props: Props,
    /// Opening tag of the hyperlink this sits in.
    link: Option<String>,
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
}

struct Top {
    xml: Range<usize>,
    paragraph: bool,
}

struct Parsed {
    settings: Settings,
    paras: Vec<Para>,
    tops: Vec<Top>,
    /// Between `<w:body>` and `</w:body>`.
    body: Range<usize>,
    section: Option<Range<usize>>,
    page_size: Option<Range<usize>>,
    /// The file's own style ids, which differ in localised versions of Word.
    style_ids: HashMap<&'static str, String>,
    kept: BTreeSet<&'static str>,
}

struct Reader<'x> {
    xml: &'x str,
    styles: HashMap<String, &'static str>,
    /// Bold, italic and underline that come from a named style.
    looks: HashMap<String, Run>,
    kept: BTreeSet<&'static str>,
    paras: Vec<Para>,
}

impl Reader<'_> {
    fn atoms(&mut self, node: Node, base: &Run, link: Option<&str>, out: &mut Vec<Atom>) {
        for c in node.children().filter(Node::is_element) {
            let opaque = |xml: Range<usize>| Atom {
                piece: Piece::Opaque { xml, in_run: false },
                format: Run::default(),
                props: Props::new(),
                link: link.map(String::from),
            };
            match c.tag_name().name() {
                "r" => self.run(c, base, link, out),
                "pPr" | "proofErr" => {}
                "hyperlink" => {
                    let open = &self.xml[c.range()];
                    let open = &open[..open.find('>').map_or(0, |i| i + 1)];
                    let open = open.to_string();
                    self.atoms(c, base, Some(&open), out);
                }
                "del" | "moveFrom" => {
                    self.kept.insert("tracked changes");
                    out.push(opaque(c.range()));
                }
                "bookmarkStart" | "bookmarkEnd" | "commentRangeStart" | "commentRangeEnd"
                | "oMath" | "oMathPara" => out.push(opaque(c.range())),
                // Inserted text, content controls, simple fields and the like.
                _ => self.atoms(c, base, link, out),
            }
        }
    }

    fn run(&mut self, r: Node, base: &Run, link: Option<&str>, out: &mut Vec<Atom>) {
        let props = child(r, "rPr");
        let mut start = base.clone();
        if let Some(look) = props
            .and_then(|p| child(p, "rStyle"))
            .and_then(val)
            .and_then(|id| self.looks.get(id))
        {
            start.b |= look.b;
            start.i |= look.i;
            start.u |= look.u;
        }
        let format = apply_props(&start, props);
        if let Some(p) = props {
            if flag(p, "strike") == Some(true) || flag(p, "dstrike") == Some(true) {
                self.kept.insert("strikethrough");
            }
            if child(p, "vertAlign").is_some() {
                self.kept.insert("superscript and subscript");
            }
            if flag(p, "vanish") == Some(true) {
                self.kept.insert("hidden text (shown here)");
            }
        }
        let props = props_of(props, self.xml);
        let mut push = |piece| {
            out.push(Atom {
                piece,
                format: format.clone(),
                props: props.clone(),
                link: link.map(String::from),
            })
        };
        for part in r.children().filter(Node::is_element) {
            let kind = part.attribute((W, "type"));
            match part.tag_name().name() {
                "t" => part
                    .text()
                    .unwrap_or("")
                    .chars()
                    .for_each(|c| push(Piece::Char(c))),
                "tab" => push(Piece::Char('\t')),
                "noBreakHyphen" => push(Piece::Char('\u{2011}')),
                "cr" => push(Piece::Char('\n')),
                "br" if kind == Some("page") => push(Piece::Char('\u{c}')),
                "br" if kind != Some("column") => push(Piece::Char('\n')),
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
                    push(Piece::Opaque {
                        xml: part.range(),
                        in_run: true,
                    });
                }
            }
        }
    }

    fn paragraphs(&mut self, node: Node, top: usize, cell: Option<usize>) {
        match node.tag_name().name() {
            "p" => {
                let props = child(node, "pPr");
                let mut style = "p";
                let mut align = None;
                let mut base = Run::default();
                if let Some(p) = props {
                    if let Some(id) = child(p, "pStyle").and_then(val) {
                        style = self.styles.get(id).copied().unwrap_or("p");
                        if style == "p" {
                            base = self.looks.get(id).cloned().unwrap_or_default();
                        }
                    }
                    if child(p, "numPr").is_some() {
                        self.kept.insert("list bullets and numbering");
                    }
                    if child(p, "ind").is_some() {
                        self.kept.insert("indents");
                    }
                    align = match child(p, "jc").and_then(val) {
                        Some("center") => Some("center".into()),
                        Some("right" | "end") => Some("right".into()),
                        Some("both") => Some("justify".into()),
                        _ => None,
                    };
                }
                let mut atoms = Vec::new();
                self.atoms(node, &base, None, &mut atoms);
                let mut runs: Vec<Run> = Vec::new();
                for atom in &atoms {
                    let Piece::Char(c) = atom.piece else {
                        continue;
                    };
                    match runs.last_mut() {
                        Some(last) if key(last) == key(&atom.format) => last.text.push(c),
                        _ => runs.push(Run {
                            text: c.into(),
                            ..atom.format.clone()
                        }),
                    }
                }
                let src = Some(self.paras.len() as u32);
                self.paras.push(Para {
                    xml: node.range(),
                    top,
                    cell,
                    props: props_of(props, self.xml),
                    atoms,
                    block: Block {
                        style: style.into(),
                        align,
                        runs,
                        src,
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

type Format = (bool, bool, bool, Option<u32>, Option<String>);

fn key(r: &Run) -> Format {
    (r.b, r.i, r.u, r.size.map(f32::to_bits), r.font.clone())
}

fn parse(body_xml: &str, styles_xml: &str) -> Result<Parsed> {
    let mut settings = Settings::default();
    let mut reader = Reader {
        xml: body_xml,
        styles: HashMap::new(),
        looks: HashMap::new(),
        kept: BTreeSet::new(),
        paras: Vec::new(),
    };
    let mut style_ids = HashMap::new();
    if let Ok(xml) = roxmltree::Document::parse(styles_xml) {
        let root = xml.root_element();
        let defaults = child(root, "docDefaults")
            .and_then(|d| child(d, "rPrDefault"))
            .and_then(|d| child(d, "rPr"));
        let mut base = apply_props(&Run::default(), defaults);
        for style in root.children().filter(|n| n.has_tag_name((W, "style"))) {
            let Some(id) = style.attribute((W, "styleId")) else {
                continue;
            };
            let name = child(style, "name").and_then(val).unwrap_or(id);
            if child(style, "pPr").is_some_and(|p| child(p, "numPr").is_some()) {
                reader.kept.insert("list bullets and numbering");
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
                    ..Run::default()
                };
                reader.looks.insert(id.to_string(), look);
            }
        }
        settings.font = base.font.unwrap_or(settings.font);
        settings.size = base.size.unwrap_or(settings.size);
    }

    let xml = roxmltree::Document::parse(body_xml).context("the Word file is damaged")?;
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
    let outer = &body_xml[body.range()];
    let start = body.range().start + outer.find('>').context("empty body")? + 1;
    let end = body.range().start + outer.rfind("</").context("the Word file has no text")?;

    Ok(Parsed {
        settings,
        paras: reader.paras,
        tops,
        body: start..end,
        section,
        page_size,
        style_ids,
        kept: reader.kept,
    })
}

/// Returns the document and what the file holds that the screen does not show
/// (it is all still there when saved as Word again).
pub fn read(bytes: &[u8], title: &str) -> Result<(Doc, Vec<String>)> {
    let mut zip = ZipArchive::new(Cursor::new(bytes)).context("this is not a .docx file")?;
    let (main, styles) = parts(&mut zip);
    let body_xml = read_part(&mut zip, &main).context("this is not a Word document")?;
    let styles = read_part(&mut zip, &styles).unwrap_or_default();
    let mut parsed = parse(&body_xml, &styles)?;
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
        ..Doc::default()
    };
    Ok((doc, parsed.kept.into_iter().map(String::from).collect()))
}

// ------------------------------------------------------- saving on the original

/// A paragraph's text as the editor would give it back, for comparison.
fn chars(block: &Block, s: &Settings) -> Vec<(char, Format)> {
    let mut out = Vec::new();
    for run in &block.runs {
        let mut format = run.clone();
        // The editor drops formatting that only repeats the document's own.
        if format.font.as_deref() == Some(s.font.as_str()) {
            format.font = None;
        }
        if block.style == "p" && format.size == Some(s.size) {
            format.size = None;
        }
        let format = key(&format);
        out.extend(run.text.chars().map(|c| (plain(c), format.clone())));
    }
    while out.last().is_some_and(|(c, _)| *c == '\n') {
        out.pop();
    }
    out
}

fn plain(c: char) -> char {
    if c == '\u{a0}' {
        ' '
    } else {
        c
    }
}

fn unchanged(block: &Block, para: &Para, s: &Settings) -> bool {
    block.style == para.block.style
        && block.align == para.block.align
        && chars(block, s) == chars(&para.block, s)
}

/// Paragraph properties: the original ones, with style and alignment brought up
/// to date. `copy` is for a paragraph added after `para`, as Enter does in Word.
fn paragraph_props(para: &Para, block: &Block, copy: bool, style: Option<&str>) -> String {
    let mut props = para.props.clone();
    if copy {
        props.retain(|(n, _)| !matches!(n.as_str(), "sectPr" | "pageBreakBefore" | "pPrChange"));
    }
    if block.style != para.block.style {
        props.retain(|(n, _)| !matches!(n.as_str(), "pStyle" | "outlineLvl" | "numPr"));
        if let Some(id) = style {
            props.push((
                "pStyle".into(),
                format!(r#"<w:pStyle w:val="{}"/>"#, esc(id)),
            ));
        }
    }
    if block.align != para.block.align {
        props.retain(|(n, _)| n != "jc");
        let v = jc(block.align.as_deref()).unwrap_or("left");
        props.push(("jc".into(), format!(r#"<w:jc w:val="{v}"/>"#)));
    }
    props_xml("pPr", props, PPR)
}

/// Formatting for newly typed text: that of `near` (colour, language…) with the
/// editor's own settings on top.
fn new_props(near: Option<&Atom>, format: &Run) -> Props {
    let mut props = near.map(|a| a.props.clone()).unwrap_or_default();
    props.retain(|(n, _)| {
        !matches!(
            n.as_str(),
            "rStyle"
                | "rFonts"
                | "b"
                | "bCs"
                | "i"
                | "iCs"
                | "u"
                | "sz"
                | "szCs"
                | "strike"
                | "dstrike"
                | "vertAlign"
                | "vanish"
                | "rPrChange"
        )
    });
    props.extend(own_run_props(format));
    props
}

/// A character or kept element on its way back into the file.
struct Out {
    link: Option<String>,
    props: String,
    content: Result<char, Range<usize>>,
    in_run: bool,
}

/// The paragraph's runs after editing. Whatever lies before and after the
/// changed stretch stays exactly as formatted, footnote marks included.
fn edited_runs(para: &Para, block: &Block, xml: &str, s: &Settings) -> String {
    let old: Vec<usize> = (0..para.atoms.len())
        .filter(|&i| matches!(para.atoms[i].piece, Piece::Char(_)))
        .collect();
    let old_chars = chars(&para.block, s);
    let new_chars = chars(block, s);
    let new_runs: Vec<(char, &Run)> = block
        .runs
        .iter()
        .flat_map(|r| r.text.chars().map(move |c| (c, r)))
        .collect();
    let n = new_chars.len().min(old_chars.len());
    let prefix = (0..n).take_while(|&i| old_chars[i] == new_chars[i]).count();
    let suffix = (0..n - prefix)
        .take_while(|&i| old_chars[old_chars.len() - 1 - i] == new_chars[new_chars.len() - 1 - i])
        .count();
    let from = old.get(prefix).copied().unwrap_or(para.atoms.len());
    let to = old
        .get(old_chars.len() - suffix)
        .copied()
        .unwrap_or(para.atoms.len())
        .max(from);

    let before = old.iter().take(prefix).next_back().map(|&i| &para.atoms[i]);
    let after = old.get(old_chars.len() - suffix).map(|&i| &para.atoms[i]);
    let link = match (before, after) {
        (Some(a), Some(b)) if a.link == b.link => a.link.clone(),
        _ => None,
    };

    let keep = |out: &mut Vec<Out>, atom: &Atom| {
        let (content, in_run) = match &atom.piece {
            Piece::Char(c) => (Ok(*c), true),
            Piece::Opaque { xml, in_run } => (Err(xml.clone()), *in_run),
        };
        out.push(Out {
            link: atom.link.clone(),
            props: props_xml("rPr", atom.props.clone(), RPR),
            content,
            in_run,
        });
    };
    let mut kept = Vec::new();
    para.atoms[..from].iter().for_each(|a| keep(&mut kept, a));
    for &(c, run) in &new_runs[prefix..new_chars.len() - suffix] {
        let format = &chars(
            &Block {
                runs: vec![Run {
                    text: "x".into(),
                    ..run.clone()
                }],
                ..block.clone()
            },
            s,
        )[0]
        .1;
        let same = |a: &&Atom| {
            matches!(a.piece, Piece::Char(_)) && {
                let mut f = a.format.clone();
                f.font = f.font.filter(|x| *x != s.font);
                f.size = f.size.filter(|x| block.style != "p" || *x != s.size);
                key(&f) == *format
            }
        };
        let props = match [before, after].into_iter().flatten().find(|a| same(a)) {
            Some(a) => a.props.clone(),
            None => new_props(before.or(after), run),
        };
        kept.push(Out {
            link: link.clone(),
            props: props_xml("rPr", props, RPR),
            content: Ok(c),
            in_run: true,
        });
    }
    // Marks inside the rewritten stretch move to its end rather than vanish.
    para.atoms[from..to]
        .iter()
        .filter(|a| matches!(a.piece, Piece::Opaque { .. }))
        .for_each(|a| keep(&mut kept, a));
    para.atoms[to..].iter().for_each(|a| keep(&mut kept, a));
    let mut out = String::new();
    let mut open_link = None;
    let mut text = String::new();
    let mut text_props = String::new();
    let flush = |out: &mut String, text: &mut String, props: &str| {
        if !text.is_empty() {
            out.push_str("<w:r>");
            out.push_str(props);
            text_xml(out, text);
            out.push_str("</w:r>");
            text.clear();
        }
    };
    for Out {
        link,
        props,
        content,
        in_run,
    } in kept
    {
        let link_changes = link != open_link;
        if link_changes || props != text_props || content.is_err() {
            flush(&mut out, &mut text, &text_props);
        }
        if link_changes {
            if open_link.is_some() {
                out.push_str("</w:hyperlink>");
            }
            if let Some(tag) = &link {
                out.push_str(tag);
            }
            open_link = link;
        }
        text_props = props;
        match content {
            Ok(c) => text.push(c),
            Err(range) if in_run => {
                let _ = write!(out, "<w:r>{text_props}{}</w:r>", &xml[range]);
            }
            Err(range) => out.push_str(&xml[range]),
        }
    }
    flush(&mut out, &mut text, &text_props);
    if open_link.is_some() {
        out.push_str("</w:hyperlink>");
    }
    out
}

struct Body {
    xml: String,
    /// Things worth telling her about.
    notes: BTreeSet<&'static str>,
}

fn rebuild(doc: &Doc, parsed: &Parsed, xml: &str) -> Body {
    let s = &parsed.settings;
    let blocks = &doc.blocks;

    // Each original paragraph belongs to one block. The browser copies the
    // mark when a paragraph is split, so pick the closest of the claimants.
    let mut owner: HashMap<u32, usize> = HashMap::new();
    let score = |b: &Block| {
        let para = &parsed.paras[b.src.unwrap_or(0) as usize];
        (
            unchanged(b, para, s),
            b.runs.iter().map(|r| r.text.len()).sum::<usize>(),
        )
    };
    for (i, block) in blocks.iter().enumerate() {
        let Some(src) = block.src.filter(|&n| (n as usize) < parsed.paras.len()) else {
            continue;
        };
        match owner.get(&src) {
            Some(&j) if score(&blocks[j]) >= score(block) => {}
            _ => {
                owner.insert(src, i);
            }
        }
    }
    let owned: Vec<Option<usize>> = blocks
        .iter()
        .enumerate()
        .map(|(i, b)| {
            b.src
                .filter(|n| owner.get(n) == Some(&i))
                .map(|n| n as usize)
        })
        .collect();

    let style = |b: &Block| {
        let kind = style_id(&b.style)?;
        Some(
            parsed
                .style_ids
                .get(b.style.as_str())
                .cloned()
                .unwrap_or_else(|| kind.to_string()),
        )
    };
    // The paragraph XML for block `i`; `prev` is the last original one seen.
    let paragraph = |i: usize, prev: &mut Option<usize>| -> String {
        let block = &blocks[i];
        match owned[i] {
            Some(n) => {
                *prev = Some(n);
                let para = &parsed.paras[n];
                if unchanged(block, para, s) {
                    xml[para.xml.clone()].to_string()
                } else {
                    format!(
                        "<w:p>{}{}</w:p>",
                        paragraph_props(para, block, false, style(block).as_deref()),
                        edited_runs(para, block, xml, s)
                    )
                }
            }
            None => match prev.map(|n| &parsed.paras[n]) {
                // A new paragraph carries on like the one before it.
                Some(para) if para.block.style == block.style => {
                    let props = paragraph_props(para, block, true, style(block).as_deref());
                    let near = para
                        .atoms
                        .iter()
                        .rev()
                        .find(|a| matches!(a.piece, Piece::Char(_)));
                    let mut out = format!("<w:p>{props}");
                    for run in &block.runs {
                        out.push_str("<w:r>");
                        out.push_str(&props_xml("rPr", new_props(near, run), RPR));
                        text_xml(&mut out, &run.text);
                        out.push_str("</w:r>");
                    }
                    out + "</w:p>"
                }
                _ => plain_paragraph(block, style(block).as_deref()),
            },
        }
    };

    let top_of = |i: usize| owned[i].map(|n| parsed.paras[n].top);
    let mut out = String::new();
    let mut notes = BTreeSet::new();
    let mut prev = None;
    // Body elements without paragraphs keep their place.
    let empty: Vec<usize> = (0..parsed.tops.len())
        .filter(|&t| parsed.paras.iter().all(|p| p.top != t))
        .collect();
    let mut next_empty = 0;
    let mut written_tables = BTreeSet::new();
    let mut i = 0;
    while i < blocks.len() {
        let table = top_of(i).filter(|&t| !parsed.tops[t].paragraph);
        if let Some(t) = top_of(i) {
            while next_empty < empty.len() && empty[next_empty] < t {
                out.push_str(&xml[parsed.tops[empty[next_empty]].xml.clone()]);
                next_empty += 1;
            }
        }
        let Some(t) = table else {
            out.push_str(&paragraph(i, &mut prev));
            i += 1;
            continue;
        };
        // Everything up to the last block that came from this table.
        let mut end = i + 1;
        for j in i + 1..blocks.len() {
            match top_of(j) {
                Some(other) if other == t => end = j + 1,
                Some(_) => break,
                None => {}
            }
        }
        let sources: Vec<usize> = (i..end).filter_map(|j| owned[j]).collect();
        if sources.windows(2).any(|w| w[0] > w[1]) || !written_tables.insert(t) {
            notes.insert("a table was rearranged, so it is now ordinary paragraphs");
            (i..end).for_each(|j| out.push_str(&paragraph(j, &mut prev)));
            i = end;
            continue;
        }
        // Put each paragraph, and any added after it, where it was.
        let mut replace: HashMap<usize, String> = HashMap::new();
        let mut current = sources[0];
        for (j, own) in owned.iter().enumerate().take(end).skip(i) {
            current = own.unwrap_or(current);
            let p = paragraph(j, &mut prev);
            replace.entry(current).or_default().push_str(&p);
        }
        let range = parsed.tops[t].xml.clone();
        let mut at = range.start;
        let mut cells_done = BTreeSet::new();
        for (n, para) in parsed.paras.iter().enumerate() {
            // Text boxes nest paragraphs; only the outer one is replaced.
            if para.top != t || para.xml.start < at {
                continue;
            }
            out.push_str(&xml[at..para.xml.start]);
            match replace.get(&n) {
                Some(new) => out.push_str(new),
                None => {
                    let survivor = parsed
                        .paras
                        .iter()
                        .enumerate()
                        .any(|(m, q)| q.cell == para.cell && replace.contains_key(&m));
                    if let Some(cell) = para.cell {
                        if !survivor && cells_done.insert(cell) {
                            out.push_str("<w:p/>");
                        }
                    }
                }
            }
            at = para.xml.end;
        }
        out.push_str(&xml[at..range.end]);
        i = end;
    }
    for &t in &empty[next_empty..] {
        out.push_str(&xml[parsed.tops[t].xml.clone()]);
    }

    let lost_marks = parsed.paras.iter().enumerate().any(|(n, p)| {
        !owner.contains_key(&(n as u32))
            && p.atoms.iter().any(|a| match &a.piece {
                Piece::Opaque { xml: r, in_run } => {
                    *in_run && {
                        let e = &xml[r.clone()];
                        ["footnoteReference", "endnoteReference", "drawing", "pict"]
                            .iter()
                            .any(|k| e.contains(k))
                    }
                }
                Piece::Char(_) => false,
            })
    });
    if lost_marks {
        notes.insert("a footnote or picture left with a paragraph you removed or merged");
    }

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
    Body { xml: out, notes }
}

/// The original styles, plus any heading style it lacks and a changed font or
/// size for normal text.
fn updated_styles(original: &str, doc: &Doc, parsed: &Parsed) -> Option<String> {
    let xml = roxmltree::Document::parse(original).ok()?;
    let root = xml.root_element();
    if root.lookup_prefix(W) != Some("w") {
        return None;
    }
    let mut out = original.to_string();
    let added: String = ["title", "h1", "h2", "h3"]
        .into_iter()
        .filter(|&k| !parsed.style_ids.contains_key(k) && doc.blocks.iter().any(|b| b.style == k))
        .map(|k| heading_style(k, &doc.settings))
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
    let (main, styles_name) = parts(&mut zip);
    let body_xml = read_part(&mut zip, &main)?;
    let styles = read_part(&mut zip, &styles_name).unwrap_or_default();
    let parsed = parse(&body_xml, &styles)?;
    let prefix_ok = roxmltree::Document::parse(&body_xml)?
        .root_element()
        .lookup_prefix(W)
        == Some("w");
    anyhow::ensure!(prefix_ok, "unusual namespace prefix");

    let body = rebuild(doc, &parsed, &body_xml);
    let document = format!(
        "{}{}{}",
        &body_xml[..parsed.body.start],
        body.xml,
        &body_xml[parsed.body.end..]
    );
    roxmltree::Document::parse(&document).context("the rebuilt file would be damaged")?;
    let new_styles = updated_styles(&styles, doc, &parsed);

    let mut out = ZipWriter::new(Cursor::new(Vec::new()));
    for i in 0..zip.len() {
        let file = zip.by_index_raw(i)?;
        let replacement = if file.name() == main {
            Some(&document)
        } else if file.name() == styles_name {
            new_styles.as_ref()
        } else {
            None
        };
        match replacement {
            Some(data) => {
                out.start_file(file.name(), SimpleFileOptions::default())?;
                out.write_all(data.as_bytes())?;
            }
            None => out.raw_copy_file(file)?,
        }
    }
    Ok((
        out.finish()?.into_inner(),
        body.notes.into_iter().map(String::from).collect(),
    ))
}

/// The Word file for `doc`, and anything she should know about it.
pub fn write(doc: &Doc, original: Option<&[u8]>) -> Result<(Vec<u8>, Vec<String>)> {
    let Some(original) = original else {
        return Ok((write_new(doc)?, Vec::new()));
    };
    write_over(doc, original).or_else(|e| {
        eprintln!("cannot build on the original Word file: {e:#}");
        let note = "the original layout could not be reused, so this is a plain copy";
        Ok((write_new(doc)?, vec![note.to_string()]))
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn run(text: &str) -> Run {
        Run {
            text: text.into(),
            ..Run::default()
        }
    }

    fn block(style: &str, runs: Vec<Run>) -> Block {
        Block {
            style: style.into(),
            align: None,
            runs,
            src: None,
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
        let (mut back, kept) = read(&bytes, "t").unwrap();
        back.blocks.iter_mut().for_each(|b| b.src = None);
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
        let runs = &mut doc.blocks[1].runs;
        let joined: String = runs.iter().map(|r| r.text.as_str()).collect();
        *runs = vec![run(&joined.replace("ran", "slept"))];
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
}
