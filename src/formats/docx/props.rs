//! The XML of runs and paragraph properties.

use super::*;

/// Order of `<w:pPr>` children that Word insists on.
pub(super) const PPR: &[&str] = &[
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
pub(super) const RPR: &[&str] = &[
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

/// `<w:t>`, `<w:tab/>` and `<w:br/>` for a piece of text. A form feed is a
/// page break.
pub(super) fn text_xml(out: &mut String, text: &str) {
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
pub(in crate::formats) type Props = Vec<(String, String)>;

pub(super) fn props_of(node: Option<Node>, xml: &str) -> Props {
    node.map(|n| {
        n.children()
            .filter(Node::is_element)
            .map(|c| (c.tag_name().name().to_string(), xml[c.range()].to_string()))
            .collect()
    })
    .unwrap_or_default()
}

/// Wraps the elements in `tag`, in schema order; nothing when there are none.
pub(super) fn props_xml(tag: &str, mut props: Props, order: &[&str]) -> String {
    if props.is_empty() {
        return String::new();
    }
    props.sort_by_key(|(name, _)| order.iter().position(|o| o == name).unwrap_or(order.len()));
    let body: String = props.into_iter().map(|(_, xml)| xml).collect();
    format!("<w:{tag}>{body}</w:{tag}>")
}

pub(super) fn own_run_props(run: &Run) -> Props {
    let mut props = Props::new();
    if let Some(font) = run.font.as_deref().and_then(font_name) {
        let f = esc(&font);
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

pub(super) fn style_id(style: &str) -> Option<&'static str> {
    match style {
        "title" => Some("Title"),
        "h1" => Some("Heading1"),
        "h2" => Some("Heading2"),
        "h3" => Some("Heading3"),
        _ => None,
    }
}

/// `w:jc` for this alignment. In a right-to-left paragraph Word swaps the sides:
/// "left" is where lines start, on the right of the page.
pub(super) fn jc(align: Option<&str>, rtl: bool) -> Option<&'static str> {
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
pub(super) fn set_bidi(props: &mut Props, rtl: bool) {
    props.retain(|(n, _)| n != "bidi");
    if rtl {
        props.push(("bidi".into(), "<w:bidi/>".into()));
    }
}

/// Word takes a right-to-left run's bold, italic and size from the properties
/// for complex scripts.
pub(super) fn direct_run(props: &mut Props, rtl: Option<bool>) {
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

pub(super) fn link_tag(id: &str) -> String {
    format!(r#"<w:hyperlink r:id="{id}" w:history="1">"#)
}

/// A tag that surrounds runs (hyperlink, content control, field, insertion).
pub(super) type Wraps = Vec<(Rc<str>, &'static str, usize)>;

/// One character or kept element on its way into the new file.
#[derive(Clone)]
pub(super) struct Out {
    pub(super) wraps: Rc<Wraps>,
    pub(super) props: Rc<Props>,
    pub(super) content: Result<char, Range<usize>>,
    pub(super) in_run: bool,
}

impl Out {
    pub(super) fn of(atom: &Atom) -> Out {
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

/// A wrapper that says who added the text in it, and when.
pub(super) fn authored(close: &str) -> bool {
    matches!(close, "</w:ins>" | "</w:moveTo>")
}

/// `wraps` without other people's names: for what the user typed.
pub(super) fn unsigned(wraps: &Rc<Wraps>) -> Rc<Wraps> {
    if !wraps.iter().any(|w| authored(w.1)) {
        return wraps.clone();
    }
    let mut wraps = Wraps::clone(wraps);
    wraps.retain(|w| !authored(w.1));
    Rc::new(wraps)
}

/// `xml` without its elements of these names, which do not nest.
pub(super) fn without(xml: &str, names: &[&str]) -> String {
    let mut out = xml.to_string();
    for name in names {
        let start = format!("<{name}");
        let mut from = 0;
        while let Some(at) = out[from..].find(&start).map(|i| from + i) {
            let rest = &out[at + start.len()..];
            if !rest.starts_with([' ', '/', '>']) {
                from = at + start.len();
                continue;
            }
            let mut quote = None;
            let close = rest.char_indices().find(|&(_, c)| match quote {
                Some(q) => {
                    quote = (c != q).then_some(q);
                    false
                }
                None => {
                    quote = matches!(c, '"' | '\'').then_some(c);
                    c == '>'
                }
            });
            let Some((close, _)) = close else {
                break;
            };
            let mut end = at + start.len() + close + 1;
            if !rest[..close].ends_with('/') {
                let last = format!("</{name}>");
                end = out[end..].find(&last).map_or(end, |i| end + i + last.len());
            }
            out.replace_range(at..end, "");
            from = at;
        }
    }
    out
}

/// A paragraph mark that is new is nobody's tracked insertion or deletion.
pub(super) fn unsigned_mark(props: &mut Props) {
    for (name, xml) in props {
        if name == "rPr" {
            let marks = ["w:ins", "w:del", "w:moveFrom", "w:moveTo", "w:rPrChange"];
            *xml = without(xml, &marks);
        }
    }
}

/// What has been written so far of things that may appear only once.
pub(super) struct Written {
    used: BTreeSet<usize>,
    /// Larger than every id of the file.
    next_id: u64,
}

impl Written {
    pub(super) fn after(xml: &str) -> Written {
        let ids = xml.split(r#"w:id=""#).skip(1);
        let largest = ids.filter_map(|s| s.split('"').next()?.parse::<u64>().ok());
        Written {
            used: BTreeSet::new(),
            next_id: largest.max().unwrap_or(0).max(1 << 30) + 1,
        }
    }

    /// The tag to open a wrapper with, or `None` when it may not come again.
    fn open<'a>(&mut self, tag: &'a str, close: &str, place: usize) -> Option<Cow<'a, str>> {
        let repeats = ["</w:hyperlink>", "</w:dir>", "</w:bdo>", "</w:smartTag>"];
        if repeats.contains(&close) || self.used.insert(place) {
            return Some(tag.into());
        }
        // A tracked change that had to be split is two changes of its author,
        // each with an id of its own. Content controls and fields carry ids or
        // results that may appear only once.
        if !authored(close) {
            return None;
        }
        let at = tag.find(r#"w:id=""#)? + 6;
        let end = at + tag[at..].find('"')?;
        self.next_id += 1;
        Some(format!("{}{}{}", &tag[..at], self.next_id, &tag[end..]).into())
    }
}

pub(super) fn runs_xml(pieces: &[Out], xml: &str, written: &mut Written) -> String {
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
                let tag = written.open(tag, close, *place);
                closers.push(tag.is_some().then_some(*close));
                out.push_str(tag.as_deref().unwrap_or_default());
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
pub(super) const UNSEEN: &[&str] = &["vanish", "specVanish", "webHidden", "rPrChange"];

/// Formatting for text the file did not have in this form: that of `near`
/// (colour, language…) with the editor's own settings on top. `inside` means
/// the text sits within one formatted stretch, which it then joins.
pub(super) fn new_props(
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
    let old = near.map(|a| shown(&a.format, style, s));
    if old.as_ref() != Some(&format) {
        // Only what differs is written anew: the rest may say more than the
        // editor shows (a double underline, a theme font, a character style).
        let kept = |same: fn(&Look, &Look) -> bool| old.as_ref().is_some_and(|o| same(o, &format));
        let same = [
            (kept(|a, b| a.0 == b.0), &["b", "bCs"][..]),
            (kept(|a, b| a.1 == b.1), &["i", "iCs"]),
            (kept(|a, b| a.2 == b.2), &["u"]),
            (kept(|a, b| a.3 == b.3), &["strike", "dstrike"]),
            (kept(|a, b| a.4 == b.4), &["vertAlign"]),
            (kept(|a, b| a.5 == b.5), &["sz", "szCs"]),
            (kept(|a, b| a.6 == b.6), &["rFonts"]),
        ];
        let stays = |name: &str| same.iter().any(|s| s.0 && s.1.contains(&name));
        let changed = |name: &str| same.iter().any(|s| !s.0 && s.1.contains(&name));
        let new_link = near.is_none_or(|a| a.format.link != run.link);
        let link_style = |(n, xml): &(String, String)| {
            n == "rStyle" && attr(xml, "w:val").is_some_and(|id| link_styles.contains(id))
        };
        let linked_look = props.iter().any(link_style);
        if new_link {
            props.retain(|p| !link_style(p));
        }
        props.retain(|(n, _)| !changed(n));
        props.extend(own_run_props(run).into_iter().filter(|p| !stays(&p.0)));
        if run.link.is_some() && (new_link || linked_look) {
            let id = link_styles.iter().min().map_or("Hyperlink", String::as_str);
            props.retain(|(n, _)| n != "rStyle");
            props.push((
                "rStyle".into(),
                format!(r#"<w:rStyle w:val="{}"/>"#, esc(id)),
            ));
        }
        // Switch off what a style would otherwise switch on.
        let styled = props.iter().any(|p| p.0 == "rStyle");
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
            let had = near.is_some_and(|a| match name {
                "b" => a.format.b,
                "i" => a.format.i,
                "u" => a.format.u,
                "strike" => a.format.s,
                _ => a.format.v.is_some(),
            });
            if !wanted && changed(name) && (on || (had && styled)) {
                props.push((name.into(), off.into()));
            }
        }
    }
    props
}

/// Paragraph properties of `para`, brought up to date with `block`. `added`
/// says that the block is a new paragraph which only takes after `para`.
pub(super) fn paragraph_props(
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

pub(super) fn fresh_props(block: &Block, style: Option<&str>) -> Props {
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
