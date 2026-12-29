//! Reading a Word file: its paragraphs, and everything the editor does not show.

use super::*;

// ------------------------------------------------------------------ reading
pub(in crate::formats) fn child<'a>(node: Node<'a, 'a>, name: &str) -> Option<Node<'a, 'a>> {
    node.children().find(|c| c.has_tag_name((W, name)))
}

pub(in crate::formats) fn val<'a>(node: Node<'a, 'a>) -> Option<&'a str> {
    node.attribute((W, "val"))
}

/// A toggle such as `<w:b/>`: present means on unless it says otherwise.
pub(super) fn flag(props: Node, name: &str) -> Option<bool> {
    child(props, name).map(|n| !matches!(val(n), Some("0" | "false" | "none" | "off")))
}

/// A font's name goes into the page's styles, so nothing that could end it
/// there stays. Of a list such as `A;B` the first name counts.
pub(super) fn font_name(name: &str) -> Option<String> {
    name.split(';').find_map(|one| {
        let kept = one
            .chars()
            .filter(|c| !c.is_control() && !"\"'{}<>\\".contains(*c));
        let name: String = kept.take(LONGEST_FONT).collect();
        let name = name.trim();
        (!name.is_empty()).then(|| name.to_string())
    })
}

const PICTURES: &str = "Pictures and drawings are not shown here. They stay in the file.";
const FIELDS_NOTE: &str = "This file has automatic fields, such as cross-references. Their text is shown as it was last worked out.";

/// What the body holds anywhere that the screen does not show as such.
fn unseen(body: Node, kept: &mut BTreeSet<&'static str>) {
    for node in body.descendants().filter(Node::is_element) {
        match node.tag_name().name() {
            "ins" | "del" | "moveFrom" | "moveTo" | "cellIns" | "cellDel" | "cellMerge"
            | "numberingChange" | "rPrChange" | "pPrChange" | "sectPrChange" | "tblPrChange"
            | "tblPrExChange" | "trPrChange" | "tcPrChange" | "tblGridChange" => {
                kept.insert("This file has tracked changes. Deleted words are not shown, inserted words look like any other, and your own edits are not tracked.");
            }
            "sdt" => {
                kept.insert("This file has boxes to fill in (content controls). Their text is shown as ordinary text.");
            }
            "dataBinding" => {
                kept.insert("Some boxes are filled from data kept elsewhere in the file. If you change one, check in Word that your words are still there.");
            }
            _ => {}
        }
    }
}

/// Character formatting from a `<w:rPr>`, on top of `base`.
pub(super) fn apply_props(base: &Run, props: Option<Node>) -> Run {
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
        // Half points. Word's own limits; "NaN" would not even be stored.
        if let Some(size) = child(p, "sz")
            .and_then(val)
            .and_then(|v| v.parse::<f32>().ok())
            .filter(|v| (2.0..=3276.0).contains(v))
        {
            run.size = Some(size / 2.0);
        }
        if let Some(font) = child(p, "rFonts")
            .and_then(|f| f.attribute((W, "ascii")))
            .and_then(font_name)
        {
            run.font = Some(font);
        }
    }
    run
}

pub(super) fn kind_from_name(name: &str) -> Option<&'static str> {
    match name.to_ascii_lowercase().replace(' ', "").as_str() {
        "title" => Some("title"),
        "heading1" => Some("h1"),
        "heading2" => Some("h2"),
        "heading3" | "heading4" | "heading5" | "heading6" => Some("h3"),
        _ => None,
    }
}

/// Where the parts of a file are.
pub(super) struct Parts {
    pub(super) main: String,
    pub(super) rels_name: String,
    pub(super) styles: String,
    pub(super) numbering: String,
    pub(super) settings: String,
    /// Whether the numbering part has a relationship already.
    pub(super) numbered: bool,
}

/// The text is usually `word/document.xml`, but the package says, and some
/// programs choose other names.
pub(super) fn parts(zip: &mut ZipArchive<Cursor<&[u8]>>) -> (Parts, Rels) {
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
        settings: rels
            .part("settings", folder)
            .unwrap_or_else(|| beside("settings.xml".into())),
        numbered: numbering.is_some(),
        numbering: numbering.unwrap_or_else(|| beside("numbering.xml".into())),
        rels_name,
        main,
    };
    (parts, rels)
}

pub(super) fn read_part(zip: &mut ZipArchive<Cursor<&[u8]>>, name: &str) -> Result<String> {
    let file = zip.by_name(name)?;
    let mut out = String::new();
    // Bounded, so a crafted archive cannot exhaust memory.
    file.take(64 << 20).read_to_string(&mut out)?;
    Ok(out)
}

pub(super) enum Piece {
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
pub(super) struct Atom {
    pub(super) piece: Piece,
    pub(super) format: Rc<Run>,
    pub(super) props: Rc<Props>,
    pub(super) wraps: Rc<Wraps>,
}

pub(super) struct Para {
    pub(super) xml: Range<usize>,
    /// Index of the body element holding it: itself, or a table.
    pub(super) top: usize,
    /// Start of the table cell it is in, which must not end up empty.
    pub(super) cell: Option<usize>,
    /// Start of the nearest cell or content control around it: its text does
    /// not leave that.
    pub(super) frame: Option<usize>,
    pub(super) props: Props,
    pub(super) atoms: Vec<Atom>,
    pub(super) block: Block,
    /// Formatting the paragraph's style gives all its text.
    pub(super) base: Run,
}

impl Para {
    /// The table (or box) it is in, by its place in the body.
    pub(super) fn table(&self) -> Option<usize> {
        self.frame.map(|_| self.top)
    }
}

pub(super) struct Top {
    pub(super) xml: Range<usize>,
    pub(super) paragraph: bool,
}

pub(super) struct Boxed {
    pub(super) xml: Range<usize>,
    /// From its start to its content.
    pub(super) head: Range<usize>,
}

pub(super) struct Parsed {
    pub(super) body_xml: String,
    pub(super) settings: Settings,
    pub(super) paras: Vec<Para>,
    pub(super) tops: Vec<Top>,
    /// Content controls around whole paragraphs, in the order they begin.
    pub(super) boxes: Vec<Boxed>,
    /// Between `<w:body>` and `</w:body>`.
    pub(super) body: Range<usize>,
    pub(super) section: Option<Range<usize>>,
    pub(super) page_size: Option<Range<usize>>,
    /// The file's own style ids, which differ in localised versions of Word.
    pub(super) style_ids: HashMap<&'static str, String>,
    pub(super) layouts: Layouts,
    pub(super) numbering: Numbering,
    /// Opening tags of the links the editor shows, and where they lead.
    pub(super) links: HashMap<String, String>,
    /// Character styles that only make links look like links.
    pub(super) link_styles: HashSet<String>,
    pub(super) kept: BTreeSet<&'static str>,
}

pub(super) struct Reader<'x> {
    pub(super) xml: &'x str,
    pub(super) styles: HashMap<String, &'static str>,
    /// Bold, italic and the like that come from a named style.
    pub(super) looks: HashMap<String, Run>,
    pub(super) layouts: Layouts,
    pub(super) numbering: Numbering,
    /// Targets outside the file, by relationship id.
    pub(super) external: &'x HashMap<String, String>,
    pub(super) links: HashMap<String, String>,
    pub(super) link_styles: HashSet<String>,
    pub(super) linked: usize,
    pub(super) kept: BTreeSet<&'static str>,
    pub(super) paras: Vec<Para>,
    pub(super) boxes: Vec<Boxed>,
    pub(super) atoms: usize,
    pub(super) opaque: usize,
    /// More than the limits above: the file is not opened.
    pub(super) too_much: bool,
}

impl Reader<'_> {
    /// Whether the paragraph or else its style says right to left.
    pub(super) fn bidi(&self, props: Option<Node>, style: Option<&str>) -> bool {
        let own = Layout::read(props).bidi;
        own.or(self.layouts.of(style).bidi) == Some(true)
    }

    pub(super) fn add(&mut self, out: &mut Vec<Atom>, atom: Atom) {
        self.atoms += 1;
        self.opaque += usize::from(matches!(atom.piece, Piece::Opaque { .. }));
        self.too_much |= self.atoms > MOST_ATOMS || self.opaque > MOST_KEPT;
        if !self.too_much {
            out.push(atom);
        }
    }

    /// The start tag of an element, as written in the file.
    pub(super) fn open_tag(&self, node: Node) -> String {
        let text = &self.xml[node.range()];
        text[..text.find('>').map_or(0, |i| i + 1)].to_string()
    }

    pub(super) fn atoms(&mut self, node: Node, base: &Run, wraps: &Rc<Wraps>, out: &mut Vec<Atom>) {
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
                // An insertion stays innermost, so that it can be split around
                // typed words without splitting what holds it.
                let at = match close {
                    "</w:sdtContent></w:sdt>" | "</w:fldSimple>" => {
                        inner.iter().position(|w| authored(w.1))
                    }
                    _ => None,
                };
                let at = at.unwrap_or(inner.len());
                inner.insert(at, (open.into(), close, c.range().start));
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
                            self.kept.insert(
                                "Links within this file, or to other files, are kept but cannot be followed here.",
                            );
                        }
                    }
                    // Links with the same tag are one link: no place of their own.
                    let mut inner = Wraps::clone(wraps);
                    inner.push((tag.into(), "</w:hyperlink>", 0));
                    let inner = Rc::new(inner);
                    self.atoms(c, &linked, &inner, out);
                }
                "ins" => {
                    let inner = wrapped(self.open_tag(c), "</w:ins>");
                    self.atoms(c, base, &inner, out);
                }
                "fldSimple" => {
                    self.kept.insert(FIELDS_NOTE);
                    let inner = wrapped(self.open_tag(c), "</w:fldSimple>");
                    let before = out.len();
                    self.atoms(c, base, &inner, out);
                    // Nothing inside would carry it into a rebuilt paragraph.
                    if out.len() == before {
                        self.add(out, opaque(c.range()));
                    }
                }
                "sdt" => match child(c, "sdtContent") {
                    Some(content) => {
                        let mut open = self.xml[c.range().start..content.range().start].to_string();
                        open.push_str(&self.open_tag(content));
                        let inner = wrapped(open, "</w:sdtContent></w:sdt>");
                        let before = out.len();
                        self.atoms(content, base, &inner, out);
                        if out.len() == before {
                            self.add(out, opaque(c.range()));
                        }
                    }
                    None => self.add(out, opaque(c.range())),
                },
                "del" | "moveFrom" => {
                    self.add(out, opaque(c.range()));
                }
                "bookmarkStart" | "bookmarkEnd" | "commentRangeStart" | "commentRangeEnd"
                | "oMath" | "oMathPara" => self.add(out, opaque(c.range())),
                name @ ("moveTo" | "dir" | "bdo" | "smartTag" | "customXml") => {
                    let close = match name {
                        "moveTo" => "</w:moveTo>",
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
                "AlternateContent" => {
                    self.kept.insert(PICTURES);
                    self.add(out, opaque(c.range()));
                }
                // Permissions, the ends of moved text and the like.
                _ if !c.children().any(|x| x.is_element()) => self.add(out, opaque(c.range())),
                _ => self.atoms(c, base, wraps, out),
            }
        }
    }

    pub(super) fn run(&mut self, r: Node, base: &Run, wraps: &Rc<Wraps>, out: &mut Vec<Atom>) {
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
                self.kept
                    .insert("This file has hidden text. It is shown here like any other text.");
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
                        "drawing" | "pict" | "object" | "AlternateContent" => Some(PICTURES),
                        "footnoteReference" | "endnoteReference" => {
                            Some("Footnotes are not shown here. They stay in the file.")
                        }
                        "commentReference" => {
                            Some("Comments are not shown here. They stay in the file.")
                        }
                        "fldChar" | "instrText" => Some(FIELDS_NOTE),
                        "sym" => {
                            Some("Some special symbols are not shown here. They stay in the file.")
                        }
                        _ => None,
                    });
                    let xml = part.range();
                    push(self, Piece::Opaque { xml, in_run: true });
                }
            }
        }
    }

    pub(super) fn paragraphs(
        &mut self,
        node: Node,
        top: usize,
        cell: Option<usize>,
        frame: Option<usize>,
    ) {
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
                        self.kept.insert(
                            "First-line and right indents are not shown here. They stay in the file.",
                        );
                    }
                    if child(p, "spacing")
                        .and_then(|s| s.attribute((W, "lineRule")))
                        .is_some_and(|r| r != "auto")
                    {
                        self.kept
                            .insert("Exact line spacing is not shown here. It stays in the file.");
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
                    frame,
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
                    self.kept.insert(
                        "Tables are shown here as ordinary paragraphs. In the file they stay tables.",
                    );
                }
                if let ("sdt", Some(content)) = (name, child(node, "sdtContent")) {
                    let xml = node.range();
                    let head = xml.start..content.range().start;
                    self.boxes.push(Boxed { xml, head });
                }
                let cell = if name == "tc" {
                    Some(node.range().start)
                } else {
                    cell
                };
                let frame = if matches!(name, "tc" | "sdtContent") {
                    Some(node.range().start)
                } else {
                    frame
                };
                for c in node.children().filter(Node::is_element) {
                    self.paragraphs(c, top, cell, frame);
                }
            }
        }
    }
}

pub(super) fn parse(
    body_xml: &str,
    styles_xml: &str,
    numbering_xml: &str,
    rels: &Rels,
) -> Result<Parsed> {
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
        boxes: Vec::new(),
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
    unseen(body, &mut reader.kept);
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
        reader.paragraphs(node, tops.len() - 1, None, None);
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
        boxes: reader.boxes,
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
        .filter_map(Result::ok)
        .any(|n| n.starts_with("word/header") || n.starts_with("word/footer"))
    {
        parsed
            .kept
            .insert("Headers, footers and page numbers are not shown here. They stay in the file.");
    }
    let own = read_part(&mut zip, &parts.settings).unwrap_or_default();
    let tracking = parse_xml(&own).is_ok_and(|xml| {
        let on = flag(xml.root_element(), "trackRevisions");
        on == Some(true)
    });
    if tracking {
        parsed.kept.insert("This file has Track Changes switched on. Edits made here are not tracked, so others will not see what you changed.");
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
