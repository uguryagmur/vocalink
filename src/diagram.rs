//! Diagrams from a text. A language model only fills a small form; the Mermaid
//! text is written here from it, so it is always valid and nothing in the text
//! can become part of the syntax.

use crate::assistant::{Assistant, Job};
use anyhow::Result;
use serde_json::{json, Value};
use std::{collections::HashSet, path::Path};

/// More than this cannot be read at a glance.
pub const MAX_NODES: usize = 20;

/// Longest names and notes, links and steps, in characters.
const NAME: usize = 40;
const LINK: usize = 30;
const STEP: usize = 60;

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Kind {
    Characters,
    Story,
    Timeline,
    Mindmap,
}

impl Kind {
    pub fn parse(id: &str) -> Option<Kind> {
        Some(match id {
            "characters" => Kind::Characters,
            "story" => Kind::Story,
            "timeline" => Kind::Timeline,
            "mindmap" => Kind::Mindmap,
            _ => return None,
        })
    }

    /// The heading of the diagram, for a document called `title`.
    pub fn title(self, title: &str) -> String {
        let what = match self {
            Kind::Characters => "Characters",
            Kind::Story => "Story",
            Kind::Timeline => "Timeline",
            Kind::Mindmap => "Mind map",
        };
        match title.trim() {
            "" => what.into(),
            title => format!("{what} of {title}"),
        }
    }

    /// What to say when the text has nothing to draw.
    pub fn nothing(self) -> &'static str {
        match self {
            Kind::Characters => "I found no characters in this text, so there is nothing to draw.",
            Kind::Story => "I found no steps of a story in this text, so there is nothing to draw.",
            Kind::Timeline => "I found no events in this text, so there is nothing to draw.",
            Kind::Mindmap => "I found nothing to put in a mind map in this text.",
        }
    }

    /// What the model is told. `about`: the user's own words, may be empty.
    pub fn instruction(self, about: &str, language: &str) -> String {
        let task = match self {
            Kind::Characters => {
                "List the people and other characters of the text and how they are related. \
                \"people\": each one once, with \"name\" exactly as the text calls them, \
                \"note\" at most five words about who they are, \"team\" the family or group \
                they belong to, or \"\". \"relations\": every tie the text states between two \
                of them: family, love, friendship, work, debts, quarrels. \"label\" is one or \
                two words for what \"from\" is or does to \"to\": {\"from\":\"Ann\",\"label\":\"mother\",\
                \"to\":\"Tom\"} means Ann is Tom's mother; {\"from\":\"Tom\",\"label\":\"owes money\",\
                \"to\":\"Eve\"} means Tom owes Eve money."
            }
            Kind::Story => {
                "List the main steps of what happens in the text, in order. \"steps\": each \
                with \"event\" a short phrase, \"follows\" the numbers (the first step is 1) of \
                the earlier steps it comes after when the story splits or joins, else [], and \
                \"label\" the choice or reason that leads to it, or \"\"."
            }
            Kind::Timeline => {
                "List the events of the text in the order of time. \"events\": each with \
                \"date\" the time as the text gives it (a year, a day, \"that evening\"), or \
                \"\", and \"event\" a short phrase."
            }
            Kind::Mindmap => {
                "Make a mind map of the text. \"about\": its subject in one to three words. \
                \"branches\": the main themes, each with \"name\" and \"parts\", a few short \
                details."
            }
        };
        let mut out = format!(
            "You read a piece of a text and fill in a form as JSON. {task} Use only what is in \
             the text; never invent anything. If it has nothing of the kind, give empty lists. \
             Keep every entry short. Write in the language of the text ({language})."
        );
        if !about.trim().is_empty() {
            let about = json!(cut(about.trim(), 200));
            out.push_str(&format!(" The user asked for this: {about}."));
        }
        out
    }

    /// The shape of the form. Its properties are written in the order of
    /// their names, which is why they have these.
    pub fn schema(self) -> Value {
        let text = |max: usize| json!({ "type": "string", "maxLength": max });
        let object = |properties: Value| {
            let required: Vec<&String> = properties
                .as_object()
                .into_iter()
                .flatten()
                .map(|(k, _)| k)
                .collect();
            json!({ "type": "object", "required": required, "properties": properties,
                    "additionalProperties": false })
        };
        let list =
            |items: Value, max: usize| json!({ "type": "array", "items": items, "maxItems": max });
        match self {
            Kind::Characters => object(json!({
                // Room to finish a phrase; it is shortened afterwards.
                "people": list(object(json!({
                    "name": text(NAME), "note": text(STEP), "team": text(NAME) })), 14),
                "relations": list(object(json!({
                    "from": text(NAME), "label": text(LINK), "to": text(NAME) })), 20),
            })),
            Kind::Story => object(json!({
                "steps": list(object(json!({
                    "event": text(STEP),
                    "follows": list(json!({ "type": "integer", "minimum": 1, "maximum": 30 }), 4),
                    "label": text(LINK) })), 12),
            })),
            Kind::Timeline => object(json!({
                "events": list(object(json!({ "date": text(LINK), "event": text(STEP) })), 14),
            })),
            Kind::Mindmap => object(json!({
                "about": text(NAME),
                "branches": list(object(json!({
                    "name": text(NAME), "parts": list(text(NAME), 5) })), 6),
            })),
        }
    }
}

struct Person {
    name: String,
    note: String,
    team: String,
}

struct Step {
    event: String,
    label: String,
    /// Positions of earlier steps.
    follows: Vec<usize>,
}

/// The forms of all pieces of a text, put together.
pub struct Form {
    kind: Kind,
    people: Vec<Person>,
    relations: Vec<(usize, String, usize)>,
    steps: Vec<Step>,
    events: Vec<(String, String)>,
    about: String,
    branches: Vec<(String, Vec<String>)>,
}

/// For comparing: case does not count, nor which of the four i's it is.
fn fold(text: &str) -> String {
    text.replace(['İ', 'I', 'ı'], "i").to_lowercase()
}

fn words(text: &str) -> impl Iterator<Item = &str> {
    text.split(|c: char| !c.is_alphanumeric())
        .filter(|w| !w.is_empty())
}

fn cut(text: &str, max: usize) -> String {
    if text.chars().count() <= max {
        return text.to_string();
    }
    let kept: String = text.chars().take(max - 1).collect();
    let end = kept.rfind(' ').filter(|&i| i > kept.len() / 2);
    format!("{}…", kept[..end.unwrap_or(kept.len())].trim_end())
}

/// One line of plain words, no longer than `max`.
fn tidy(value: &Value, max: usize) -> String {
    let text = value.as_str().unwrap_or_default();
    let line: String = text
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .chars()
        .filter(|c| !c.is_control())
        .collect();
    cut(&line, max)
}

fn items(value: &Value) -> &[Value] {
    value.as_array().map_or(&[], Vec::as_slice)
}

/// Every word of the name starts a word of the text: a name the model made up
/// does not pass, and one with an ending ("Ali'nin", "Tom's") does.
fn named_in(name: &str, text: &HashSet<String>) -> bool {
    let name = fold(name);
    let mut any = false;
    let all = words(&name).all(|w| {
        any = true;
        text.contains(w) || (w.chars().count() > 2 && text.iter().any(|t| t.starts_with(w)))
    });
    any && all
}

impl Form {
    pub fn new(kind: Kind) -> Form {
        Form {
            kind,
            people: Vec::new(),
            relations: Vec::new(),
            steps: Vec::new(),
            events: Vec::new(),
            about: String::new(),
            branches: Vec::new(),
        }
    }

    /// The same person under one name: "Ann" and "Ann Marsh" are one when only
    /// one person fits.
    fn person(&self, name: &str) -> Option<usize> {
        let wanted = fold(name);
        let same = |p: &Person| fold(&p.name) == wanted;
        if let Some(i) = self.people.iter().position(same) {
            return Some(i);
        }
        let wanted: HashSet<&str> = words(&wanted).collect();
        let mut fits = self.people.iter().enumerate().filter(|(_, p)| {
            let name = fold(&p.name);
            let has: HashSet<&str> = words(&name).collect();
            !has.is_empty()
                && !wanted.is_empty()
                && (has.is_subset(&wanted) || wanted.is_subset(&has))
        });
        match (fits.next(), fits.next()) {
            (Some((i, _)), None) => Some(i),
            _ => None,
        }
    }

    fn add_person(&mut self, name: String, note: String, team: String) -> usize {
        let Some(i) = self.person(&name) else {
            self.people.push(Person { name, note, team });
            return self.people.len() - 1;
        };
        let p = &mut self.people[i];
        if name.chars().count() > p.name.chars().count() {
            p.name = name;
        }
        if p.note.is_empty() {
            p.note = note;
        }
        if p.team.is_empty() {
            p.team = team;
        }
        i
    }

    /// Takes in what the model filled in for one piece of the text.
    pub fn add(&mut self, value: &Value, piece: &str) {
        match self.kind {
            Kind::Characters => {
                let folded = fold(piece);
                let text: HashSet<String> = words(&folded).map(str::to_string).collect();
                for p in items(&value["people"]) {
                    let name = tidy(&p["name"], NAME);
                    if named_in(&name, &text) {
                        self.add_person(name, tidy(&p["note"], NAME), tidy(&p["team"], NAME));
                    }
                }
                for r in items(&value["relations"]) {
                    let ends = [tidy(&r["from"], NAME), tidy(&r["to"], NAME)];
                    let [from, to] = ends.map(|name| {
                        self.person(&name).or_else(|| {
                            named_in(&name, &text)
                                .then(|| self.add_person(name, String::new(), String::new()))
                        })
                    });
                    let (Some(from), Some(to)) = (from, to) else {
                        continue;
                    };
                    let label = tidy(&r["label"], LINK);
                    let known = self.relations.iter().any(|(a, l, b)| {
                        (*a, *b) == (from, to) || (*a, *b) == (to, from) && fold(l) == fold(&label)
                    });
                    if from != to && !known {
                        self.relations.push((from, label, to));
                    }
                }
            }
            Kind::Story => {
                // The model counts its own steps, also those left out here.
                let mut places = Vec::new();
                for s in items(&value["steps"]) {
                    let event = tidy(&s["event"], STEP);
                    if event.is_empty() {
                        places.push(None);
                        continue;
                    }
                    let mut follows: Vec<usize> = items(&s["follows"])
                        .iter()
                        .filter_map(|n| n.as_u64())
                        .filter_map(|n| *places.get((n as usize).checked_sub(1)?)?)
                        .collect();
                    follows.sort_unstable();
                    follows.dedup();
                    let here = self.steps.len();
                    if follows.is_empty() && here > 0 {
                        follows.push(here - 1);
                    }
                    places.push(Some(here));
                    let label = tidy(&s["label"], LINK);
                    self.steps.push(Step {
                        event,
                        label,
                        follows,
                    });
                }
            }
            Kind::Timeline => {
                for e in items(&value["events"]) {
                    let (date, event) = (tidy(&e["date"], LINK), tidy(&e["event"], STEP));
                    let new = !self.events.iter().any(|(_, x)| fold(x) == fold(&event));
                    if !event.is_empty() && new {
                        self.events.push((date, event));
                    }
                }
            }
            Kind::Mindmap => {
                if self.about.is_empty() {
                    self.about = tidy(&value["about"], NAME);
                }
                for b in items(&value["branches"]) {
                    let name = tidy(&b["name"], NAME);
                    if name.is_empty() {
                        continue;
                    }
                    let found = self
                        .branches
                        .iter()
                        .position(|(n, _)| fold(n) == fold(&name));
                    let at = found.unwrap_or_else(|| {
                        self.branches.push((name, Vec::new()));
                        self.branches.len() - 1
                    });
                    for part in items(&b["parts"]) {
                        let part = tidy(part, NAME);
                        let parts = &mut self.branches[at].1;
                        if !part.is_empty() && !parts.iter().any(|p| fold(p) == fold(&part)) {
                            parts.push(part);
                        }
                    }
                }
            }
        }
    }

    /// The Mermaid text, or `None` when there is nothing to draw.
    pub fn mermaid(&self, title: &str) -> Option<String> {
        let lines = match self.kind {
            Kind::Characters => self.characters()?,
            Kind::Story => self.story()?,
            Kind::Timeline => self.timeline(title)?,
            Kind::Mindmap => self.mindmap(title)?,
        };
        Some(lines.join("\n"))
    }

    fn characters(&self) -> Option<Vec<String>> {
        // Those with the most relations stay, in the order they came.
        let mut kept: Vec<usize> = (0..self.people.len()).collect();
        let links = |i: &usize| {
            let of = |r: &&(usize, String, usize)| r.0 == *i || r.2 == *i;
            self.relations.iter().filter(of).count()
        };
        kept.sort_by_key(|i| std::cmp::Reverse(links(i)));
        kept.truncate(MAX_NODES);
        kept.sort_unstable();
        if kept.is_empty() {
            return None;
        }
        let node = |i: usize| {
            let p = &self.people[i];
            let mut label = escape(&p.name);
            if !p.note.is_empty() {
                label = format!("{label}<br>{}", escape(&p.note));
            }
            format!("p{}[\"{label}\"]", i + 1)
        };
        let mut teams: Vec<&str> = Vec::new();
        for &i in &kept {
            let team = self.people[i].team.as_str();
            let shared = kept
                .iter()
                .filter(|&&k| fold(&self.people[k].team) == fold(team));
            if !team.is_empty()
                && shared.count() > 1
                && !teams.iter().any(|t| fold(t) == fold(team))
            {
                teams.push(team);
            }
        }
        let mut out = vec!["flowchart LR".to_string()];
        let mut placed = HashSet::new();
        for (n, team) in teams.iter().enumerate() {
            out.push(format!("  subgraph g{}[\"{}\"]", n + 1, escape(team)));
            for &i in &kept {
                if fold(&self.people[i].team) == fold(team) {
                    out.push(format!("    {}", node(i)));
                    placed.insert(i);
                }
            }
            out.push("  end".into());
        }
        out.extend(
            kept.iter()
                .filter(|i| !placed.contains(i))
                .map(|&i| format!("  {}", node(i))),
        );
        for (from, label, to) in &self.relations {
            if kept.contains(from) && kept.contains(to) {
                out.push(arrow("p", *from, label, *to));
            }
        }
        Some(out)
    }

    fn story(&self) -> Option<Vec<String>> {
        if self.steps.len() < 2 {
            return None;
        }
        let kept = sample(self.steps.len());
        // A step that was left out stands for the last kept one before it.
        let near = |i: usize| kept.partition_point(|&k| k <= i).saturating_sub(1);
        let mut out = vec!["flowchart TD".to_string()];
        for (n, &i) in kept.iter().enumerate() {
            out.push(format!(
                "  s{}[\"{}\"]",
                n + 1,
                escape(&self.steps[i].event)
            ));
        }
        for (n, &i) in kept.iter().enumerate() {
            let step = &self.steps[i];
            let mut from: Vec<usize> = step.follows.iter().map(|&f| near(f)).collect();
            // What led to the steps left out leads here now.
            if n > 0 && kept[n - 1] + 1 < i {
                from = vec![n - 1];
            }
            from.dedup();
            for f in from {
                if f != n {
                    out.push(arrow("s", f, &step.label, n));
                }
            }
        }
        Some(out)
    }

    fn timeline(&self, title: &str) -> Option<Vec<String>> {
        if self.events.is_empty() {
            return None;
        }
        let mut periods: Vec<(&str, Vec<&str>)> = Vec::new();
        for i in sample(self.events.len()) {
            let (date, event) = &self.events[i];
            match periods.last_mut() {
                Some((d, events)) if !date.is_empty() && d == date => events.push(event),
                _ if date.is_empty() => periods.push((event, Vec::new())),
                _ => periods.push((date, vec![event])),
            }
        }
        let mut out = vec!["timeline".to_string()];
        if !title.trim().is_empty() {
            out.push(format!("  title {}", word(&cut(title.trim(), STEP))));
        }
        for (date, events) in periods {
            let mut line = format!("  {}", word(date));
            for event in events {
                line.push_str(&format!(" : {}", word(event)));
            }
            out.push(line);
        }
        Some(out)
    }

    fn mindmap(&self, title: &str) -> Option<Vec<String>> {
        if self.branches.is_empty() {
            return None;
        }
        let about = if self.about.is_empty() {
            cut(title.trim(), NAME)
        } else {
            self.about.clone()
        };
        let branches = &self.branches[..self.branches.len().min(7)];
        // Parts are handed out in turns until the diagram is full.
        let mut room = MAX_NODES - 1 - branches.len();
        let mut parts = vec![0; branches.len()];
        for turn in 0.. {
            let mut any = false;
            for (n, (_, list)) in branches.iter().enumerate() {
                if turn < list.len() && room > 0 {
                    parts[n] += 1;
                    room -= 1;
                    any = true;
                }
            }
            if !any {
                break;
            }
        }
        let mut out = vec![
            "mindmap".to_string(),
            format!("  root((\"{}\"))", escape(&about)),
        ];
        let mut id = 0;
        for ((name, list), take) in branches.iter().zip(parts) {
            id += 1;
            out.push(format!("    n{id}[\"{}\"]", escape(name)));
            for part in &list[..take] {
                id += 1;
                out.push(format!("      n{id}[\"{}\"]", escape(part)));
            }
        }
        Some(out)
    }
}

/// At most [`MAX_NODES`] of `count` places, evenly, with the first and last.
fn sample(count: usize) -> Vec<usize> {
    if count <= MAX_NODES {
        return (0..count).collect();
    }
    (0..MAX_NODES)
        .map(|i| i * (count - 1) / (MAX_NODES - 1))
        .collect()
}

fn arrow(prefix: &str, from: usize, label: &str, to: usize) -> String {
    let label = match label {
        "" => String::new(),
        label => format!("|\"{}\"|", escape(label)),
    };
    format!("  {prefix}{} -->{label} {prefix}{}", from + 1, to + 1)
}

/// Words inside a quoted label: the characters that mean something to Mermaid
/// are replaced by ones that look like them.
fn escape(text: &str) -> String {
    let mut out = String::new();
    for c in text.chars() {
        match c {
            '"' => out.push('”'),
            '<' => out.push('‹'),
            '>' => out.push('›'),
            '#' => out.push('＃'),
            '`' => out.push('ˋ'),
            '\\' => out.push('⧵'),
            '&' => out.push_str("&amp;"),
            c if c.is_control() => out.push(' '),
            c => out.push(c),
        }
    }
    out
}

/// Words of a timeline, which has no quotes: a colon would start a new event,
/// and some words at the start of a line are commands.
fn word(text: &str) -> String {
    let out = escape(text).replace(':', "∶").replace("%%", "％％");
    let first = out.split_whitespace().next().unwrap_or_default();
    let command = ["title", "section", "acctitle", "accdescr"];
    if command.contains(&first.to_lowercase().as_str()) {
        // A character that is not seen keeps it a word.
        format!("\u{2060}{out}")
    } else {
        out
    }
}

/// The text in pieces of at most `size` characters, cut after paragraphs where
/// it can be, else after sentences or words.
pub fn pieces(text: &str, size: usize) -> Vec<&str> {
    let mut out = Vec::new();
    let mut rest = text.trim();
    while let Some((limit, _)) = rest.char_indices().nth(size) {
        let head = &rest[..limit];
        let end = ["\n", ". ", " "]
            .iter()
            .find_map(|mark| {
                let at = head.rfind(mark).filter(|&at| at > limit / 3)?;
                Some(at + mark.len())
            })
            .unwrap_or(limit);
        out.push(rest[..end].trim());
        rest = rest[end..].trim_start();
    }
    if !rest.is_empty() {
        out.push(rest);
    }
    out
}

impl Assistant {
    /// A form in the shape of `schema`, filled in from `text`.
    pub fn fill(
        &self,
        model: &Path,
        instruction: &str,
        text: &str,
        schema: &Value,
        job: &Job,
    ) -> Result<Value> {
        let question = json!({
            "op": "fill",
            "instruction": instruction,
            "text": text,
            "schema": schema,
        });
        let mut reply = self.ask(model, question, job)?;
        let value = reply["value"].take();
        anyhow::ensure!(value.is_object(), "it gave no answer");
        Ok(value)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn made(kind: Kind, value: Value, text: &str) -> Option<String> {
        let mut form = Form::new(kind);
        form.add(&value, text);
        form.mermaid("Book")
    }

    #[test]
    fn hostile_names_stay_words() {
        let names = [
            "Ann \"the\" [Great]",
            "end",
            "<img src=x onerror=alert(1)>",
            "Zoë 👩🏽‍🚀\n```\nclick p1 \"x\"",
            "a|b) #quot; `c` & \\n",
        ];
        let people: Vec<Value> = names
            .iter()
            .map(|n| json!({ "name": n, "note": n, "team": n }))
            .collect();
        let relations: Vec<Value> = names
            .windows(2)
            .map(|w| json!({ "from": w[0], "label": w[1], "to": w[1] }))
            .collect();
        let value = json!({ "people": people, "relations": relations });
        let text = names.join(" ");
        let out = made(Kind::Characters, value, &text).unwrap();
        for line in out.lines().skip(1) {
            assert!(!line.contains('`') && !line.contains('#'), "{line}");
            // Only our own quotes and line breaks.
            assert!(line.matches('"').count() % 2 == 0, "{line}");
            assert!(!line.replace("<br>", "").contains('<'), "{line}");
            let start = line.trim_start();
            assert!(
                start == "end"
                    || ["p", "subgraph g", "g"]
                        .iter()
                        .any(|s| start.starts_with(s)),
                "{line}"
            );
        }
        assert!(out.contains("p2[\"end<br>end\"]"), "{out}");
    }

    #[test]
    fn made_up_people_are_dropped_and_one_person_has_one_name() {
        let text = "Ann Marsh met Tom. Tom's dog is called Rex. Ali'nin evi.";
        let mut form = Form::new(Kind::Characters);
        let first = json!({
            "people": [{ "name": "Ann", "note": "", "team": "" },
                       { "name": "Gandalf", "note": "", "team": "" }],
            "relations": [{ "from": "Ann", "label": "friend of", "to": "Tom" },
                          { "from": "Gandalf", "label": "x", "to": "Ann" },
                          { "from": "Ann", "label": "x", "to": "Ann" }] });
        form.add(&first, text);
        let second = json!({
            "people": [{ "name": "Ann Marsh", "note": "a vet", "team": "" },
                       { "name": "ALİ", "note": "", "team": "" }],
            "relations": [{ "from": "Tom", "label": "friend of", "to": "Ann Marsh" }] });
        form.add(&second, text);
        let out = form.mermaid("").unwrap();
        assert_eq!(
            out,
            "flowchart LR\n  p1[\"Ann Marsh<br>a vet\"]\n  p2[\"Tom\"]\n  p3[\"ALİ\"]\n  p1 -->|\"friend of\"| p2"
        );
    }

    #[test]
    fn a_story_branches_joins_and_goes_on_in_the_next_piece() {
        let mut form = Form::new(Kind::Story);
        let step = |event: &str, follows: Value| json!({ "event": event, "follows": follows, "label": "" });
        form.add(
            &json!({ "steps": [step("a", json!([])), step("b", json!([1])),
            step("c", json!([1, 9])), step("d", json!([2, 3]))] }),
            "",
        );
        form.add(&json!({ "steps": [step("e", json!([]))] }), "");
        assert_eq!(
            form.mermaid("").unwrap(),
            "flowchart TD\n  s1[\"a\"]\n  s2[\"b\"]\n  s3[\"c\"]\n  s4[\"d\"]\n  s5[\"e\"]\n  \
             s1 --> s2\n  s1 --> s3\n  s2 --> s4\n  s3 --> s4\n  s4 --> s5"
        );
    }

    #[test]
    fn timelines_and_mind_maps() {
        let out = made(
            Kind::Timeline,
            json!({ "events": [{ "date": "1999", "event": "title: born" },
                { "date": "1999", "event": "section of time" }, { "date": "", "event": "gone" }] }),
            "",
        );
        assert_eq!(
            out.unwrap(),
            "timeline\n  title Book\n  1999 : title∶ born : \u{2060}section of time\n  gone"
        );
        let out = made(
            Kind::Mindmap,
            json!({ "about": "", "branches": [{ "name": "People", "parts": ["Ann", "ann", "Bo"] }] }),
            "",
        );
        assert_eq!(
            out.unwrap(),
            "mindmap\n  root((\"Book\"))\n    n1[\"People\"]\n      n2[\"Ann\"]\n      n3[\"Bo\"]"
        );
    }

    #[test]
    fn large_diagrams_are_kept_small_and_labels_short() {
        let long = "very long words ".repeat(20);
        let steps: Vec<Value> = (0..90)
            .map(|i| json!({ "event": format!("{i} {long}"), "follows": [], "label": "" }))
            .collect();
        let out = made(Kind::Story, json!({ "steps": steps }), "").unwrap();
        let nodes: Vec<&str> = out.lines().filter(|l| l.contains('[')).collect();
        assert_eq!(nodes.len(), MAX_NODES);
        assert!(nodes[0].contains("\"0 ") && nodes[19].contains("\"89 "));
        assert!(nodes.iter().all(|n| n.chars().count() < STEP + 12));
        assert_eq!(out.matches("-->").count(), MAX_NODES - 1);
        let branches: Vec<Value> = (0..9)
            .map(|i| json!({ "name": format!("b{i}"), "parts": ["1", "2", "3", "4", "5"] }))
            .collect();
        let out = made(
            Kind::Mindmap,
            json!({ "about": "x", "branches": branches }),
            "",
        );
        assert_eq!(out.unwrap().lines().count() - 1, MAX_NODES);
    }

    #[test]
    fn nothing_found_is_not_drawn() {
        let empty =
            json!({ "people": [], "relations": [], "steps": [], "events": [], "branches": [] });
        for kind in ["characters", "story", "timeline", "mindmap"] {
            let kind = Kind::parse(kind).unwrap();
            assert_eq!(made(kind, empty.clone(), "text"), None);
            let schema = kind.schema().to_string();
            assert!(schema.contains("\"additionalProperties\":false"));
        }
        assert_eq!(Kind::parse("flowchart"), None);
    }

    /// The library is third-party code: it must not change without anybody
    /// noticing. Look at the difference before changing the sum.
    #[test]
    fn the_diagram_library_is_the_reviewed_one() {
        use sha2::{Digest as _, Sha256};
        let file = concat!(env!("CARGO_MANIFEST_DIR"), "/ui/vendor/mermaid.min.js");
        let sum: String = Sha256::digest(std::fs::read(file).unwrap())
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect();
        assert_eq!(
            sum,
            "bf855332d909c8a5ec994c173e012110dea009ff1fc5d562cd736a76d4971bc5"
        );
    }

    #[test]
    fn long_texts_are_cut_between_paragraphs() {
        let text = format!("{}\n{}", "a ".repeat(30), "b. ".repeat(30));
        let cut = pieces(&text, 70);
        assert_eq!(cut[0], "a ".repeat(30).trim());
        assert!(cut.iter().all(|p| p.chars().count() <= 70));
        assert_eq!(cut.concat().matches('b').count(), 30);
        assert_eq!(pieces("ığ".repeat(50).as_str(), 30).len(), 4);
        assert!(pieces("  ", 30).is_empty());
    }
}
