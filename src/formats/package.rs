//! The relationships of a Word file's text: where links lead, and which other
//! parts belong to it.

use super::docx::{esc, parse_xml};
use std::collections::{HashMap, HashSet};

const TYPES: &str = "http://schemas.openxmlformats.org/officeDocument/2006/relationships/";
const EMPTY: &str = r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?><Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"></Relationships>"#;

#[derive(Default)]
pub(super) struct Rels {
    xml: String,
    /// Targets outside the file, by id.
    pub external: HashMap<String, String>,
    /// Part names inside the file, by the last word of their type.
    parts: HashMap<String, String>,
    ids: HashSet<String>,
    links: HashMap<String, String>,
    added: String,
}

impl Rels {
    pub fn read(xml: Option<String>) -> Rels {
        let mut rels = Rels {
            xml: xml.unwrap_or_else(|| EMPTY.to_string()),
            ..Rels::default()
        };
        let Ok(doc) = parse_xml(&rels.xml) else {
            return rels;
        };
        for r in doc.root_element().children().filter(|n| n.is_element()) {
            let (Some(id), Some(kind), Some(target)) = (
                r.attribute("Id"),
                r.attribute("Type").and_then(|t| t.rsplit('/').next()),
                r.attribute("Target"),
            ) else {
                continue;
            };
            rels.ids.insert(id.to_string());
            if r.attribute("TargetMode") != Some("External") {
                rels.parts.insert(kind.to_string(), target.to_string());
            } else if kind == "hyperlink" {
                rels.external.insert(id.to_string(), target.to_string());
                rels.links.insert(target.to_string(), id.to_string());
            }
        }
        rels
    }

    /// The name of a related part, given the folder of the text.
    pub fn part(&self, kind: &str, folder: &str) -> Option<String> {
        let target = self.parts.get(kind)?;
        Some(match target.strip_prefix('/') {
            Some(whole) => whole.to_string(),
            None => format!("{folder}/{target}")
                .trim_start_matches('/')
                .to_string(),
        })
    }

    fn add(&mut self, kind: &str, target: &str, mode: &str) -> String {
        let mut n = self.ids.len() + 1;
        while self.ids.contains(&format!("rId{n}")) {
            n += 1;
        }
        let id = format!("rId{n}");
        self.added.push_str(&format!(
            r#"<Relationship Id="{id}" Type="{TYPES}{kind}" Target="{}"{mode}/>"#,
            esc(target)
        ));
        self.ids.insert(id.clone());
        id
    }

    pub fn add_part(&mut self, kind: &str, target: &str) {
        self.add(kind, target, "");
    }

    /// The id that leads to `url`, adding one if there is none.
    pub fn link(&mut self, url: &str) -> String {
        if let Some(id) = self.links.get(url) {
            return id.clone();
        }
        let id = self.add("hyperlink", url, r#" TargetMode="External""#);
        self.links.insert(url.to_string(), id.clone());
        id
    }

    /// The part as it has to be now; `None` when nothing was added.
    pub fn changed(&self) -> Option<String> {
        if self.added.is_empty() {
            return None;
        }
        insert_last(&self.xml, "Relationships", &self.added)
    }
}

/// `xml` with `entry` as the last child of its root element.
pub(super) fn insert_last(xml: &str, root: &str, entry: &str) -> Option<String> {
    if let Some(at) = xml.rfind(&format!("</{root}>")) {
        return Some(format!("{}{entry}{}", &xml[..at], &xml[at..]));
    }
    // An empty root written as one tag.
    let at = xml.rfind("/>")?;
    Some(format!("{}>{entry}</{root}>{}", &xml[..at], &xml[at + 2..]))
}
