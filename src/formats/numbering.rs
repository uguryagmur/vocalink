//! Lists in Word files: the definitions in `numbering.xml`, and which of them a
//! paragraph that was changed or added belongs to. Numbering the file already
//! has is never rewritten; definitions are only added.

use super::docx::{child, parse_xml, val, W};
use crate::doc::{List, DEEPEST_LEVEL};
use roxmltree::Node;
use std::collections::HashMap;

/// Far more than any real file has; further definitions are ignored.
const MOST_LISTS: usize = 10_000;
/// Marks our own definitions, so that saving again uses them again.
const OURS: [(&str, &str); 2] = [("bullet", "56490001"), ("number", "56490002")];
const EMPTY: &str = r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?><w:numbering xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"></w:numbering>"#;

fn id(node: Node, name: &str) -> Option<u32> {
    node.attribute((W, name)).and_then(|v| v.parse().ok())
}

#[derive(Default, Clone)]
struct Level {
    /// `None` for a level without a mark, which is no list to the reader.
    kind: Option<&'static str>,
    style: Option<String>,
}

fn level(node: Node) -> Option<(u8, Level)> {
    let ilvl = id(node, "ilvl").filter(|&l| l <= u32::from(DEEPEST_LEVEL))?;
    let kind = match child(node, "numFmt").and_then(val) {
        Some("none") => None,
        Some("bullet") => Some("bullet"),
        _ => Some("number"),
    };
    let style = child(node, "pStyle").and_then(val).map(String::from);
    Some((ilvl as u8, Level { kind, style }))
}

#[derive(Default)]
struct Abstract {
    levels: HashMap<u8, Level>,
    /// The levels are those of the list that this style is numbered with.
    link: Option<String>,
    nsid: String,
}

#[derive(Default)]
pub(super) struct Numbering {
    abstracts: HashMap<u32, Abstract>,
    /// Each list's definition and the levels it replaces.
    nums: HashMap<u32, (u32, HashMap<u8, Level>)>,
}

impl Numbering {
    pub fn read(xml: &str) -> Numbering {
        let mut out = Numbering::default();
        let Ok(doc) = parse_xml(xml) else {
            return out;
        };
        for node in doc.root_element().children().filter(Node::is_element) {
            match node.tag_name().name() {
                "abstractNum" if out.abstracts.len() < MOST_LISTS => {
                    let Some(n) = id(node, "abstractNumId") else {
                        continue;
                    };
                    let text = |name| child(node, name).and_then(val).map(String::from);
                    let levels = node.children().filter(|c| c.has_tag_name((W, "lvl")));
                    out.abstracts.insert(
                        n,
                        Abstract {
                            levels: levels.filter_map(level).collect(),
                            link: text("numStyleLink"),
                            nsid: text("nsid").unwrap_or_default(),
                        },
                    );
                }
                "num" if out.nums.len() < MOST_LISTS => {
                    let definition = child(node, "abstractNumId")
                        .and_then(val)
                        .and_then(|v| v.parse().ok());
                    let (Some(n), Some(definition)) = (id(node, "numId"), definition) else {
                        continue;
                    };
                    let replaced = node
                        .children()
                        .filter(|c| c.has_tag_name((W, "lvlOverride")))
                        .filter_map(|o| child(o, "lvl").and_then(level))
                        .collect();
                    out.nums.insert(n, (definition, replaced));
                }
                _ => {}
            }
        }
        out
    }

    /// Follows definitions that stand for a list style's, one step, so that
    /// styles pointing at each other end.
    pub fn follow_links(&mut self, style_list: impl Fn(&str) -> Option<u32>) {
        let linked: Vec<(u32, u32)> = self
            .abstracts
            .iter()
            .filter_map(|(&n, a)| {
                let list = style_list(a.link.as_deref()?)?;
                Some((n, self.nums.get(&list)?.0))
            })
            .collect();
        for (from, to) in linked {
            let levels = self.abstracts.get(&to).filter(|a| a.link.is_none());
            if let Some(levels) = levels.map(|a| a.levels.clone()) {
                self.abstracts.get_mut(&from).expect("listed").levels = levels;
            }
        }
    }

    pub fn kind(&self, list: u32, at: u8) -> Option<&'static str> {
        let (definition, replaced) = self.nums.get(&list)?;
        match replaced.get(&at) {
            Some(level) => level.kind,
            None => self.abstracts.get(definition)?.levels.get(&at)?.kind,
        }
    }

    /// The level a list gives to paragraphs of a style.
    pub fn level_of_style(&self, list: u32, style: &str) -> Option<u8> {
        let definition = self.abstracts.get(&self.nums.get(&list)?.0)?;
        let found = definition
            .levels
            .iter()
            .filter(|(_, l)| l.style.as_deref() == Some(style));
        found.map(|(&n, _)| n).min()
    }
}

#[derive(Clone, Copy, PartialEq)]
pub(super) enum State {
    /// Its list is as it was.
    Kept,
    /// Its list, level or style changed.
    Changed,
    New,
}

/// A paragraph on its way into a file, as far as lists care.
pub(super) struct Item<'a> {
    pub list: Option<&'a List>,
    /// The list it was in, or the one it was copied from.
    pub own: Option<u32>,
    pub state: State,
    /// The list it ends up in.
    pub chosen: Option<u32>,
}

/// The definitions of a file and those added to them.
pub(super) struct Lists<'a> {
    have: &'a Numbering,
    next_definition: u32,
    next_list: u32,
    definitions: String,
    lists: String,
    /// Added lists and the definition each uses.
    added: HashMap<u32, u32>,
    /// Our definitions, bullets and numbers.
    ours: [Option<u32>; 2],
    bullets: Option<u32>,
}

/// One of the two kinds of list VocalInk makes, half an inch per level.
fn definition_xml(n: u32, kind: &str) -> String {
    let (name, nsid) = OURS[usize::from(kind == "number")];
    let levels: String = (0..=u32::from(DEEPEST_LEVEL))
        .map(|l| {
            let (format, mark) = match name {
                "bullet" => ("bullet", ["•", "◦", "▪"][l as usize % 3].to_string()),
                _ => (
                    ["decimal", "lowerLetter", "lowerRoman"][l as usize % 3],
                    format!("%{}.", l + 1),
                ),
            };
            format!(
                r#"<w:lvl w:ilvl="{l}"><w:start w:val="1"/><w:numFmt w:val="{format}"/><w:lvlText w:val="{mark}"/><w:lvlJc w:val="left"/><w:pPr><w:ind w:left="{}" w:hanging="360"/></w:pPr></w:lvl>"#,
                720 * (l + 1)
            )
        })
        .collect();
    format!(
        r#"<w:abstractNum w:abstractNumId="{n}"><w:nsid w:val="{nsid}"/><w:multiLevelType w:val="hybridMultilevel"/>{levels}</w:abstractNum>"#
    )
}

impl<'a> Lists<'a> {
    pub fn new(have: &'a Numbering) -> Lists<'a> {
        let after = |ids: Option<&u32>, least| ids.map_or(least, |n| n.saturating_add(1));
        let ours = OURS.map(|(_, nsid)| {
            let found = have.abstracts.iter().filter(|(_, a)| a.nsid == nsid);
            found.map(|(&n, _)| n).min()
        });
        Lists {
            have,
            next_definition: after(have.abstracts.keys().max(), 0),
            next_list: after(have.nums.keys().max(), 1),
            definitions: String::new(),
            lists: String::new(),
            added: HashMap::new(),
            ours,
            bullets: None,
        }
    }

    fn kind(&self, list: u32, level: u8) -> Option<&'static str> {
        let Some(&definition) = self.added.get(&list) else {
            return self.have.kind(list, level);
        };
        match OURS.iter().zip(self.ours).find(|x| x.1 == Some(definition)) {
            Some(((kind, _), _)) => Some(kind),
            None => {
                self.have
                    .abstracts
                    .get(&definition)?
                    .levels
                    .get(&level)?
                    .kind
            }
        }
    }

    /// A new list. A numbered one starts at 1 and looks like `like`.
    fn add(&mut self, kind: &str, like: Option<u32>) -> u32 {
        let numbered = kind == "number";
        if let (false, Some(list)) = (numbered, self.bullets) {
            return list;
        }
        let like = like.and_then(|l| {
            let had = self.have.nums.get(&l).map(|n| n.0);
            had.or_else(|| self.added.get(&l).copied())
        });
        let definition = like.unwrap_or_else(|| {
            let slot = usize::from(numbered);
            self.ours[slot].unwrap_or_else(|| {
                let n = self.next_definition;
                self.next_definition += 1;
                self.definitions.push_str(&definition_xml(n, kind));
                self.ours[slot] = Some(n);
                n
            })
        });
        let list = self.next_list;
        self.next_list += 1;
        let restart: String = (0..=DEEPEST_LEVEL)
            .filter(|_| numbered)
            .map(|l| {
                format!(
                    r#"<w:lvlOverride w:ilvl="{l}"><w:startOverride w:val="1"/></w:lvlOverride>"#
                )
            })
            .collect();
        self.lists.push_str(&format!(
            r#"<w:num w:numId="{list}"><w:abstractNumId w:val="{definition}"/>{restart}</w:num>"#
        ));
        self.added.insert(list, definition);
        if !numbered {
            self.bullets = Some(list);
        }
        list
    }

    /// Chooses a list for every paragraph: the one it has when that still fits,
    /// else that of its neighbours in the same list, else a new one. A numbered
    /// list ends where the editor starts counting again.
    pub fn assign(&mut self, items: &mut [Item]) {
        for item in items.iter_mut() {
            item.chosen = (item.state == State::Kept)
                .then_some(item.own)
                .flatten()
                .filter(|_| item.list.is_some());
        }
        let mut start = 0;
        while start < items.len() {
            // Bullets and numbers each end at their own places.
            let ends = |i: &Item| i.list.is_none_or(|l| l.level == 0 && l.kind != "number");
            let end = items[start + 1..]
                .iter()
                .position(ends)
                .map_or(items.len(), |n| start + 1 + n);
            self.assign_numbers(&mut items[start..end]);
            start = end;
        }
        for i in 0..items.len() {
            let Some(list) = items[i].list.filter(|l| l.kind != "number") else {
                continue;
            };
            if items[i].state == State::Kept {
                continue;
            }
            let level = list.level.min(DEEPEST_LEVEL);
            let fits = |n: &u32| self.kind(*n, level) == Some("bullet");
            let near = |x: &Item| x.chosen.filter(fits);
            let before = items[..i].iter().rev().take_while(|x| x.list.is_some());
            let after = items[i + 1..].iter().take_while(|x| x.list.is_some());
            let found = items[i]
                .own
                .filter(fits)
                .or_else(|| before.take(50).find_map(near))
                .or_else(|| after.take(50).find_map(near));
            items[i].chosen = Some(found.unwrap_or_else(|| self.add("bullet", None)));
        }
    }

    fn assign_numbers(&mut self, span: &mut [Item]) {
        // The lists in use here, by level, so that long lists stay quick.
        let mut used: Vec<u32> = Vec::new();
        let note = |used: &mut Vec<u32>, n: u32| {
            used.retain(|&x| x != n);
            used.push(n);
            if used.len() > 16 {
                used.remove(0);
            }
        };
        let numbered = |i: &Item| i.list.is_some_and(|l| l.kind == "number");
        for item in span.iter().filter(|i| numbered(i)) {
            if let Some(n) = item.chosen {
                note(&mut used, n);
            }
        }
        for item in span.iter_mut().filter(|i| numbered(i)) {
            if item.chosen.is_some() && item.state == State::Kept {
                continue;
            }
            let level = item.list.map_or(0, |l| l.level.min(DEEPEST_LEVEL));
            let fits = |n: &u32| self.kind(*n, level) == Some("number");
            let own = item.own.filter(fits);
            let chosen = own
                .filter(|n| item.state == State::Changed || used.contains(n))
                .or_else(|| used.iter().rev().copied().find(fits));
            let chosen = chosen.unwrap_or_else(|| self.add("number", own));
            note(&mut used, chosen);
            item.chosen = Some(chosen);
        }
    }

    /// `numbering.xml` with what was added; `None` when nothing was. Fails on a
    /// part that cannot be added to.
    pub fn part(&self, original: Option<&str>) -> Option<Option<String>> {
        if self.lists.is_empty() {
            return Some(None);
        }
        let original = original.unwrap_or(EMPTY);
        let doc = parse_xml(original).ok()?;
        let root = doc.root_element();
        if root.lookup_prefix(W) != Some("w") {
            return None;
        }
        let first = |name| root.children().find(|c| c.has_tag_name((W, name)));
        let mut out = super::package::insert_last(original, "w:numbering", "")?;
        // Definitions come before the lists, and Word insists on it.
        let end = first("numIdMacAtCleanup").map(|n| n.range().start);
        let end = end.or_else(|| out.rfind("</w:numbering>"))?;
        out.insert_str(end, &self.lists);
        let at = first("num")
            .or_else(|| first("numIdMacAtCleanup"))
            .map(|n| n.range().start);
        let at = at.or_else(|| out.find(&self.lists))?;
        out.insert_str(at, &self.definitions);
        Some(Some(out))
    }
}
