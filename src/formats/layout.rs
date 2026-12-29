//! Where a Word paragraph stands: its list, indent and line spacing, from its
//! own properties and those its style gives it.

use super::docx::{child, val, Props, W};
use super::numbering::Numbering;
use crate::doc::{Block, List, DEEPEST_LEVEL};
use roxmltree::Node;
use std::collections::HashMap;

/// Half an inch, one step of indent, in twips.
pub(super) const STEP: i64 = 720;
/// Styles based on styles; more, or a circle, is cut off here.
const LONGEST_CHAIN: usize = 16;

#[derive(Default, Clone)]
pub(super) struct Layout {
    /// The list, 0 for explicitly none.
    pub list: Option<u32>,
    pub level: Option<u8>,
    /// Written from right to left.
    pub bidi: Option<bool>,
    /// Left indent in twips.
    pub left: Option<i64>,
    /// Line height in 240ths of a line, and whether it is a multiple at all
    /// rather than an exact or smallest height.
    pub line: Option<(i64, bool)>,
}

impl Layout {
    pub fn read(props: Option<Node>) -> Layout {
        let Some(p) = props else {
            return Layout::default();
        };
        let number = |n: Node, name| n.attribute((W, name)).and_then(|v| v.parse::<i64>().ok());
        let list = |name| {
            let found = child(p, "numPr").and_then(|n| child(n, name));
            found.and_then(val).and_then(|v| v.parse::<u32>().ok())
        };
        let spacing = child(p, "spacing");
        Layout {
            bidi: child(p, "bidi").map(|n| !matches!(val(n), Some("0" | "false" | "off"))),
            list: list("numId"),
            level: list("ilvl").map(|l| l.min(u32::from(DEEPEST_LEVEL)) as u8),
            left: child(p, "ind").and_then(|i| number(i, "left").or_else(|| number(i, "start"))),
            line: spacing.and_then(|s| {
                let rule = s.attribute((W, "lineRule"));
                Some((number(s, "line")?, matches!(rule, None | Some("auto"))))
            }),
        }
    }

    /// This on top of `base`.
    fn over(&self, base: &Layout) -> Layout {
        Layout {
            bidi: self.bidi.or(base.bidi),
            list: self.list.or(base.list),
            level: self.level.or(base.level),
            left: self.left.or(base.left),
            line: self.line.or(base.line),
        }
    }
}

/// What each paragraph style gives, with everything it is based on.
#[derive(Default)]
pub(super) struct Layouts {
    styles: HashMap<String, Layout>,
    normal: Layout,
}

impl Layouts {
    pub fn read(root: Node) -> Layouts {
        let defaults = Layout::read(
            child(root, "docDefaults")
                .and_then(|d| child(d, "pPrDefault"))
                .and_then(|d| child(d, "pPr")),
        );
        let mut own = HashMap::new();
        let mut default_id = None;
        for style in root.children().filter(|n| n.has_tag_name((W, "style"))) {
            let Some(id) = style.attribute((W, "styleId")) else {
                continue;
            };
            let paragraph = style.attribute((W, "type")) != Some("character");
            let default = matches!(style.attribute((W, "default")), Some("1" | "true"));
            if paragraph && default {
                default_id = Some(id);
            }
            let based = child(style, "basedOn").and_then(val);
            own.insert(id, (Layout::read(child(style, "pPr")), based));
        }
        let whole = |id: &str| {
            let mut layout = Layout::default();
            let mut next = Some(id);
            for _ in 0..LONGEST_CHAIN {
                let Some((own, based)) = next.and_then(|id| own.get(id)) else {
                    break;
                };
                layout = layout.over(own);
                next = *based;
            }
            layout.over(&defaults)
        };
        Layouts {
            styles: own.keys().map(|&id| (id.to_string(), whole(id))).collect(),
            normal: default_id.map_or_else(|| defaults.clone(), whole),
        }
    }

    pub fn of(&self, style: Option<&str>) -> &Layout {
        style
            .and_then(|id| self.styles.get(id))
            .unwrap_or(&self.normal)
    }

    /// List, indent and line spacing of a paragraph, as the editor shows them.
    pub fn shown(
        &self,
        direct: &Layout,
        style: Option<&str>,
        numbering: &Numbering,
    ) -> (Option<List>, Option<u8>, Option<f32>) {
        let inherited = self.of(style);
        let id = direct.list.or(inherited.list).filter(|&n| n != 0);
        let list = id.and_then(|n| {
            let level = direct
                .level
                .or(inherited.level)
                .or_else(|| numbering.level_of_style(n, style?))
                .unwrap_or(0);
            let kind = numbering.kind(n, level)?.to_string();
            Some(List { kind, level })
        });
        let left = direct.left.or(inherited.left).unwrap_or(0);
        let steps = (left.clamp(0, 100 * STEP) + STEP / 2) / STEP;
        let indent =
            (list.is_none() && steps > 0).then(|| steps.min(i64::from(DEEPEST_LEVEL)) as u8);
        // What the paragraph says itself is kept even when it is the usual one.
        let line = direct
            .line
            .or(inherited.line.filter(|&l| Some(l) != self.normal.line))
            .filter(|&(v, multiple)| multiple && (120..=2400).contains(&v))
            .map(|(v, _)| (v as f32 / 2.4).round() / 100.0);
        (list, indent, line)
    }
}

/// The value of an attribute in one element as written in a file.
pub(super) fn attr<'a>(xml: &'a str, name: &str) -> Option<&'a str> {
    attributes(xml).find(|a| a.0 == name).map(|a| a.1)
}

/// Names and values, still escaped, of the first element in `xml`.
fn attributes(xml: &str) -> impl Iterator<Item = (&str, &str)> {
    let tag = &xml[..xml.find('>').unwrap_or(xml.len())];
    let mut rest = tag.find(char::is_whitespace).map_or("", |at| &tag[at..]);
    std::iter::from_fn(move || {
        let (name, after) = rest.split_once('=')?;
        let after = after.trim_start();
        let quote = after.chars().next()?;
        let (value, tail) = after[1..].split_once(quote)?;
        rest = tail;
        Some((name.trim(), value))
    })
}

/// Changes attributes of the property `name`, keeping the others.
fn edit(props: &mut Props, name: &str, drop: &[&str], add: &[(&str, String)]) {
    let old = props
        .iter()
        .position(|p| p.0 == name)
        .map(|i| props.remove(i).1);
    let kept = old.iter().flat_map(|xml| attributes(xml));
    let mut all: String = kept
        .filter(|(n, _)| !drop.contains(n) && !add.iter().any(|a| a.0 == *n))
        .map(|(n, v)| format!(r#" {n}="{}""#, v.replace('"', "&quot;")))
        .collect();
    for (n, v) in add {
        all.push_str(&format!(r#" {n}="{v}""#));
    }
    if !all.is_empty() {
        props.push((name.into(), format!("<w:{name}{all}/>")));
    }
}

pub(super) fn style_of(props: &Props) -> Option<&str> {
    let found = props.iter().find(|p| p.0 == "pStyle")?;
    attr(&found.1, "w:val")
}

/// The list and level of a paragraph with these properties.
pub(super) fn list_of(props: &Props, styles: &Layouts) -> (Option<u32>, Option<u8>) {
    let numbering = props.iter().find(|p| p.0 == "numPr");
    let find = |name: &str| {
        let xml = &numbering?.1;
        let at = xml.find(&format!("<w:{name} "))?;
        attr(&xml[at..], "w:val")?.parse::<u32>().ok()
    };
    let inherited = styles.of(style_of(props));
    let list = find("numId").or(inherited.list).filter(|&n| n != 0);
    let level = find("ilvl")
        .map(|l| l.min(u32::from(DEEPEST_LEVEL)) as u8)
        .or(inherited.level);
    (list, level)
}

/// Puts the paragraph into a list, or leaves that to its style.
pub(super) fn set_list(props: &mut Props, list: u32, level: u8, styles: &Layouts) {
    props.retain(|p| p.0 != "numPr");
    let inherited = styles.of(style_of(props));
    if inherited.list != Some(list) || inherited.level.unwrap_or(0) != level {
        props.push((
            "numPr".into(),
            format!(r#"<w:numPr><w:ilvl w:val="{level}"/><w:numId w:val="{list}"/></w:numPr>"#),
        ));
    }
}

/// Brings indent, line spacing and the end of a list up to date with `block`.
/// `was` is how the paragraph these properties come from was shown.
pub(super) fn lay_out(props: &mut Props, block: &Block, was: Option<&Block>, styles: &Layouts) {
    let inherited = styles.of(style_of(props)).clone();
    let list_changed = was.is_some_and(|w| w.list != block.list);
    if list_changed {
        // The indent that belonged to the old place in a list.
        let places = [
            "w:left",
            "w:start",
            "w:leftChars",
            "w:startChars",
            "w:hanging",
            "w:hangingChars",
            "w:firstLine",
            "w:firstLineChars",
        ];
        edit(props, "ind", &places, &[]);
        if block.list.is_none() {
            props.retain(|p| p.0 != "numPr");
            if inherited.list.is_some_and(|n| n != 0) {
                let none = r#"<w:numPr><w:numId w:val="0"/></w:numPr>"#;
                props.push(("numPr".into(), none.into()));
            }
        }
    }
    let indent = block.indent.map(|n| n.min(DEEPEST_LEVEL));
    let moved = was.map_or(indent.is_some(), |w| {
        list_changed || w.indent != block.indent
    });
    if block.list.is_none() && moved {
        let left = i64::from(indent.unwrap_or(0)) * STEP;
        let add = [("w:left", left.to_string())];
        let needed = indent.is_some() || inherited.left.unwrap_or(0) != 0;
        edit(
            props,
            "ind",
            &["w:left", "w:start", "w:leftChars", "w:startChars"],
            if needed { &add } else { &[] },
        );
    }
    if was.map_or(block.line.is_some(), |w| w.line != block.line) {
        let add = block.line.map(|l| {
            let height = (l.clamp(0.5, 10.0) * 240.0).round().to_string();
            [("w:line", height), ("w:lineRule", "auto".to_string())]
        });
        let add = add.as_ref().map_or(&[][..], |a| &a[..]);
        edit(props, "spacing", &["w:line", "w:lineRule"], add);
    }
}
