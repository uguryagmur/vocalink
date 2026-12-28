//! Reading and writing Word (.docx) files.
//!
//! The editor understands paragraphs, headings and basic character formatting.
//! A real manuscript has much more (indents, footnotes, tables, page numbers…),
//! so when a document came from Word, saving builds on that file: everything in
//! it is carried over, untouched paragraphs byte for byte, and only the text
//! she changed is rewritten. The imported file itself is never modified.

use super::{looks::SCALES, markdown::as_rich, Format, Opened, Saved};
use crate::doc::{page_twips, Block, Doc, Mode, Run, Settings};
use anyhow::{Context, Result};
use roxmltree::Node;
use similar::{capture_diff_slices_deadline, Algorithm, DiffTag};
use std::{
    collections::{BTreeSet, HashMap},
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

const W: &str = "http://schemas.openxmlformats.org/wordprocessingml/2006/main";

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
fn parse_xml(xml: &str) -> Result<roxmltree::Document<'_>> {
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

/// Where the text and the styles are. Usually `word/document.xml`, but the
/// package says, and some programs choose other names.
fn parts(zip: &mut ZipArchive<Cursor<&[u8]>>) -> (String, String) {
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
    kept: BTreeSet<&'static str>,
}

struct Reader<'x> {
    xml: &'x str,
    styles: HashMap<String, &'static str>,
    /// Bold, italic and underline that come from a named style.
    looks: HashMap<String, Run>,
    kept: BTreeSet<&'static str>,
    paras: Vec<Para>,
    atoms: usize,
    opaque: usize,
    /// More than the limits above: the file is not opened.
    too_much: bool,
}

impl Reader<'_> {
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
                inner.push((open.into(), close));
                Rc::new(inner)
            };
            match c.tag_name().name() {
                "r" => self.run(c, base, wraps, out),
                "pPr" | "proofErr" | "sdtPr" | "sdtEndPr" | "smartTagPr" => {}
                "hyperlink" => {
                    let inner = wrapped(self.open_tag(c), "</w:hyperlink>");
                    self.atoms(c, base, &inner, out);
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
                // Moved text, smart tags and the like.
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
                self.atoms(node, &base, &Rc::default(), &mut atoms);
                let mut runs: Vec<Run> = Vec::new();
                for atom in &atoms {
                    let Piece::Char(c) = atom.piece else {
                        continue;
                    };
                    match runs.last_mut() {
                        Some(last) if key(last) == key(&atom.format) => last.text.push(c),
                        _ => runs.push(Run {
                            text: c.into(),
                            ..Run::clone(&atom.format)
                        }),
                    }
                }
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

/// Bold, italic, underlined, size in half points, font.
type Look = (bool, bool, bool, Option<u32>, Option<String>);

fn key(r: &Run) -> Look {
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
    let mut format = run.clone();
    if format.font.as_deref() == Some(s.font.as_str()) {
        format.font = None;
    }
    if style == "p" && format.size == Some(s.size) {
        format.size = None;
    }
    key(&format)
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
        text,
    }
}

/// A tag that surrounds runs (hyperlink, content control, field, insertion).
type Wraps = Vec<(Rc<str>, &'static str)>;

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

struct OutPara {
    /// The original paragraph it replaces or follows; `None` goes into the body
    /// before the element at `before`.
    home: Option<usize>,
    before: usize,
    /// Set while it is exactly the original, which is then copied as it is.
    verbatim: bool,
    props: Props,
    pieces: Vec<Out>,
}

fn runs_xml(pieces: &[Out], xml: &str, used: &mut BTreeSet<Rc<str>>) -> String {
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
            for (tag, close) in piece.wraps.iter().skip(same) {
                // Content controls, fields and insertions carry ids or results
                // that may appear only once; a link may be repeated.
                let write = *close == "</w:hyperlink>" || used.insert(tag.clone());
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
const UNSEEN: &[&str] = &[
    "vanish",
    "specVanish",
    "webHidden",
    "strike",
    "dstrike",
    "vertAlign",
    "rPrChange",
];
/// Properties the editor controls itself.
const EDITABLE: &[&str] = &[
    "rStyle", "rFonts", "b", "bCs", "i", "iCs", "u", "sz", "szCs",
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
) -> Props {
    let mut props = near.map(|a| Props::clone(&a.props)).unwrap_or_default();
    if !inside {
        props.retain(|(n, _)| !UNSEEN.contains(&n.as_str()));
    }
    let format = shown(run, style, s);
    if near.is_none_or(|a| shown(&a.format, style, s) != format) {
        props.retain(|(n, _)| !EDITABLE.contains(&n.as_str()));
        props.extend(own_run_props(run));
        // Switch off what the paragraph's style would otherwise switch on.
        for (on, wanted, name, off) in [
            (base.b, run.b, "b", r#"<w:b w:val="0"/>"#),
            (base.i, run.i, "i", r#"<w:i w:val="0"/>"#),
            (base.u, run.u, "u", r#"<w:u w:val="none"/>"#),
        ] {
            if on && !wanted {
                props.push((name.into(), off.into()));
            }
        }
    }
    props
}

/// Paragraph properties of `para`, brought up to date with `block`.
fn paragraph_props(para: &Para, block: &Block, style: Option<&str>) -> Props {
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
    if block.align != para.block.align {
        props.retain(|(n, _)| n != "jc");
        let v = jc(block.align.as_deref()).unwrap_or("left");
        props.push(("jc".into(), format!(r#"<w:jc w:val="{v}"/>"#)));
    }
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
    if let Some(v) = jc(block.align.as_deref()) {
        props.push(("jc".into(), format!(r#"<w:jc w:val="{v}"/>"#)));
    }
    props
}

struct Body {
    xml: String,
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
}

impl Builder<'_> {
    fn style(&self, block: &Block) -> Option<String> {
        let kind = style_id(&block.style)?;
        let own = self.parsed.style_ids.get(block.style.as_str());
        Some(own.cloned().unwrap_or_else(|| kind.to_string()))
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
            let mut props = paragraph_props(para, block, style.as_deref());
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
            });
            return;
        }
        let paras = &parsed.paras;
        // Splitting a paragraph: both halves look like it, and a section break
        // stays with the last one.
        if mid && at < paras.len() {
            let mut props = paragraph_props(&paras[at], block, style.as_deref());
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
            });
            return;
        }
        // A new paragraph between two: it carries on like the one before it,
        // as Enter does in Word.
        let prev = at.checked_sub(1).map(|i| (i, &paras[i]));
        let next = paras.get(at);
        let like = |p: &Para| p.block.style == block.style;
        let model = prev
            .filter(|(_, p)| like(p))
            .map(|(i, p)| (p, Some(i)))
            .or_else(|| next.filter(|p| like(p)).map(|p| (p, None)));
        let props = match model {
            Some((para, _)) => {
                let mut props = paragraph_props(para, block, style.as_deref());
                props.retain(|(n, _)| {
                    !matches!(n.as_str(), "sectPr" | "pageBreakBefore" | "pPrChange")
                });
                props
            }
            None => fresh_props(block, style.as_deref()),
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
            for (i, atom) in para.atoms.iter().enumerate() {
                match atom.piece {
                    Piece::Char(c) => {
                        old.push(Token::Char(
                            plain(c),
                            shown(&atom.format, &para.block.style, s),
                        ));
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

        let deadline = Instant::now() + Duration::from_secs(2);
        let ops = capture_diff_slices_deadline(Algorithm::Myers, &old, &new, Some(deadline));
        let mut deleted = vec![false; old.len()];
        for op in &ops {
            if op.tag() != DiffTag::Equal {
                op.old_range().for_each(|i| deleted[i] = true);
            }
        }

        // Elements before old token `i` go out when the stream reaches it.
        let mut placed = 0;
        let mut place = |builder: &mut Self, upto: usize| {
            while placed <= upto && placed < marks.len() {
                let gone = |i: usize| i < deleted.len() && deleted[i];
                for &m in &marks[placed] {
                    let atom = mark_atoms[m];
                    if let Piece::Opaque { xml, .. } = &atom.piece {
                        let visible = ["footnoteReference", "endnoteReference", "drawing", "pict"];
                        let text = &parsed.body_xml[xml.clone()];
                        if visible.iter().any(|k| text.contains(k))
                            && gone(placed)
                            && (placed == 0 || gone(placed - 1))
                        {
                            builder.notes.insert(
                                "a footnote or picture stayed although the text around it was removed",
                            );
                        }
                    }
                    builder.pieces.push(Out::of(atom));
                }
                placed += 1;
            }
        };
        let atom_at = |i: usize| {
            let (n, a) = from[i];
            parsed.paras[n].atoms.get(a)
        };
        // Made once for each stretch of typed text that shares it.
        let mut typed: Option<(*const Atom, bool, *const Run, Rc<Props>)> = None;
        // Whether the paragraph being built already holds original characters.
        let mut started = false;

        for op in ops {
            let (o, n) = (op.old_range(), op.new_range());
            if op.tag() == DiffTag::Equal {
                for (i, j) in o.zip(n) {
                    place(self, i);
                    match old[i] {
                        Token::Char(..) => {
                            let atom = atom_at(i).expect("a character has an atom");
                            let mut piece = Out::of(atom);
                            // Keep the file's own character (a non-breaking space).
                            piece.content = match atom.piece {
                                Piece::Char(c) => Ok(c),
                                Piece::Opaque { .. } => piece.content,
                            };
                            self.pieces.push(piece);
                            started = true;
                        }
                        Token::End => {
                            let para = from[i].0;
                            self.end_paragraph(to[j].0, Some(para), para, false);
                            started = false;
                        }
                    }
                }
                continue;
            }
            // Removed text: its section break must survive.
            if !o.is_empty() {
                place(self, o.end - 1);
            }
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
            if n.is_empty() {
                continue;
            }
            // Inserted text goes after whatever was kept at this position,
            // except whole paragraphs put in front of one: what that one
            // starts with stays with it.
            let at = o.end;
            let before_paragraph = o.is_empty()
                && new[n.end - 1] == Token::End
                && (at == 0 || old[at - 1] == Token::End);
            if !before_paragraph {
                place(self, at.min(old.len()));
            } else if at > 0 {
                place(self, at - 1);
            }
            let para = from.get(at).map_or(paras.end, |f| f.0);
            for j in n {
                let (b, ch) = to[j];
                let Some((run, c)) = ch else {
                    // In the middle of an original paragraph this is a split.
                    let mid = started
                        || (at < old.len() && at > 0 && matches!(old[at - 1], Token::Char(..)));
                    self.end_paragraph(b, None, para, mid);
                    started = false;
                    continue;
                };
                let block = &self.blocks[b];
                // The neighbours in the original paragraph at this position.
                let before = (at > 0 && matches!(old[at - 1], Token::Char(..)))
                    .then(|| atom_at(at - 1))
                    .flatten();
                let after = (at < old.len() && matches!(old[at], Token::Char(..)))
                    .then(|| atom_at(at))
                    .flatten();
                // The same letter as before, only formatted differently: build
                // on the formatting it had.
                let twin = (o.start..o.end)
                    .nth(j - op.new_range().start)
                    .filter(|&i| matches!(old[i], Token::Char(x, _) if x == plain(c)))
                    .and_then(atom_at);
                let inside = twin.is_some()
                    || matches!((before, after), (Some(a), Some(z)) if a.props == z.props);
                let wraps = match (twin, before, after) {
                    (Some(t), ..) => t.wraps.clone(),
                    (_, Some(a), Some(z)) if a.wraps == z.wraps => a.wraps.clone(),
                    _ => Rc::default(),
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
                let props = match &typed {
                    Some((n, i, r, props))
                        if (*n, *i, *r) == (key, inside, std::ptr::from_ref(run)) =>
                    {
                        props.clone()
                    }
                    _ => {
                        let props = Rc::new(new_props(near, inside, run, &block.style, &base, s));
                        typed = Some((key, inside, run, props.clone()));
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
        place(self, old.len());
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

fn rebuild(doc: &Doc, parsed: &Parsed) -> Body {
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
        });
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
    Body {
        xml: out,
        notes: b.notes,
    }
}

/// The original styles, plus any heading style it lacks and a changed font or
/// size for normal text.
fn updated_styles(original: &str, doc: &Doc, parsed: &Parsed) -> Option<String> {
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

/// A style sheet for a file that came without one, so that headings stay
/// headings, along with the two entries that declare it.
fn added_styles(
    zip: &mut ZipArchive<Cursor<&[u8]>>,
    doc: &Doc,
    main: &str,
    styles_name: &str,
) -> Result<HashMap<String, String>> {
    let (folder, file) = main.rsplit_once('/').unwrap_or(("", main));
    let rels_name = format!("{folder}/_rels/{file}.rels")
        .trim_start_matches('/')
        .to_string();
    let insert = |xml: &str, end: &str, entry: &str| -> Result<String> {
        let at = xml.rfind(end).context("unreadable package")?;
        Ok(format!("{}{entry}{}", &xml[..at], &xml[at..]))
    };
    let rels = read_part(zip, &rels_name).unwrap_or_else(|_| {
        r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?><Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"></Relationships>"#.to_string()
    });
    let types = read_part(zip, "[Content_Types].xml")?;
    Ok(HashMap::from([
        (styles_name.to_string(), styles_xml(&doc.settings)),
        (
            rels_name,
            insert(
                &rels,
                "</Relationships>",
                r#"<Relationship Id="rIdVocalInkStyles" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/styles" Target="styles.xml"/>"#,
            )?,
        ),
        (
            "[Content_Types].xml".to_string(),
            insert(
                &types,
                "</Types>",
                &format!(
                    r#"<Override PartName="/{styles_name}" ContentType="application/vnd.openxmlformats-officedocument.wordprocessingml.styles+xml"/>"#
                ),
            )?,
        ),
    ]))
}

fn write_over(doc: &Doc, original: &[u8]) -> Result<(Vec<u8>, Vec<String>)> {
    let mut zip = ZipArchive::new(Cursor::new(original))?;
    let (main, styles_name) = parts(&mut zip);
    let body_xml = read_part(&mut zip, &main)?;
    let styles = read_part(&mut zip, &styles_name).unwrap_or_default();
    let parsed = parse(&body_xml, &styles)?;
    let prefix_ok = parse_xml(&body_xml)?.root_element().lookup_prefix(W) == Some("w");
    anyhow::ensure!(prefix_ok, "unusual namespace prefix");

    let body = rebuild(doc, &parsed);
    let document = format!(
        "{}{}{}",
        &body_xml[..parsed.body.start],
        body.xml,
        &body_xml[parsed.body.end..]
    );
    parse_xml(&document).context("the rebuilt file would be damaged")?;
    let new_styles = updated_styles(&styles, doc, &parsed);
    let headings = doc.blocks.iter().any(|b| style_id(&b.style).is_some());
    let missing = headings && zip.index_for_name(&styles_name).is_none();
    let mut added = if missing {
        added_styles(&mut zip, doc, &main, &styles_name)?
    } else {
        HashMap::new()
    };

    let mut out = ZipWriter::new(Cursor::new(Vec::new()));
    for i in 0..zip.len() {
        let file = zip.by_index_raw(i)?;
        let changed = added.remove(file.name());
        let replacement = if file.name() == main {
            Some(&document)
        } else if file.name() == styles_name {
            new_styles.as_ref()
        } else {
            changed.as_ref()
        };
        match replacement {
            Some(data) => {
                out.start_file(file.name(), SimpleFileOptions::default())?;
                out.write_all(data.as_bytes())?;
            }
            None => out.raw_copy_file(file)?,
        }
    }
    // Parts the original did not have at all.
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
            align: None,
            runs,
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

    fn text_of(block: &Block) -> String {
        block.runs.iter().map(|r| r.text.as_str()).collect()
    }

    #[test]
    fn a_fix_followed_by_a_longer_new_paragraph() {
        let file = word_file();
        let (mut doc, _) = read(&file, "t").unwrap();
        doc.blocks[1].runs = vec![run(&text_of(&doc.blocks[1]).replace("The ", "Teh "))];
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
        let text = text_of(&doc.blocks[1]).replace("The ", "A ") + " of May";
        doc.blocks[1].runs = vec![run(&text)];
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
}
