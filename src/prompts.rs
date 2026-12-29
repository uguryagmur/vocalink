//! What the assistant is told, shared by the local helper (`llm/`, which
//! includes this file) and the cloud services. Only std and serde_json.
//!
//! The tools are the page's list, `[{name, description, parameters}]` with
//! `parameters` as a JSON schema. An answer is a list of calls,
//! `[{"tool", "args"}]`; an empty list means that what was heard is dictation.

// The app and the helper each use their own part of this file.
#![allow(dead_code)]

use serde_json::{json, Map, Value};

/// More instructions than this in one breath is a mistake of the model.
pub const MAX_CALLS: usize = 5;

/// How much of the text around the cursor the model sees, in characters: more
/// costs seconds on a computer without a graphics chip.
const BEFORE: usize = 200;
const AFTER: usize = 100;
const SELECTION: usize = 200;

const DECIDE: &str = "You are the voice assistant of a writing app. The user dictates \
a book or another text, and now and then tells the app to do something with that text. \
You get what was just heard and decide which of the two it is.
- Dictation: the words belong in the text. Answer []. This is the usual case.
- Instruction: the user talks to the app and wants it to act on the text or the \
document right now. Answer with the calls.
Stories are full of words that sound like instructions. They are dictation: anything \
with \"he said\", \"she whispered\" or another speaker; sentences about I, he, she, we or \
they doing or wanting something; things that happened; questions and orders between \
people, about their own world (doors, beds, lives, faces); steps of recipes, manuals and \
contracts. An instruction is short, addressed to the app, and about the writing itself. \
When in doubt, answer [].
In an instruction, ignore small talk such as \"okay now\" or \"please\". When the user \
corrects themselves, follow the last wish. Two wishes are two calls. The speech \
recogniser adds punctuation and sometimes mishears a word: read through that. When \
several numbered sentences were heard, answer for each of them after its number.";

/// (language, for each sentence the words and its calls). An example is shown
/// only when the page's tools can express its calls.
type Example = (&'static str, &'static [(&'static str, &'static str)]);
const EXAMPLES: &[Example] = &[
    (
        "en",
        &[(
            "Cut the previous two sentences.",
            r#"[{"tool":"delete","args":{"target":{"unit":"sentence","which":"last","count":2}}}]"#,
        )],
    ),
    (
        "en",
        &[(
            "Cut the previous two sentences, the old man told his barber.",
            "[]",
        )],
    ),
    (
        "en",
        &[(
            "um, could you make the first paragraph bold please",
            r#"[{"tool":"format","args":{"target":{"unit":"paragraph","which":"first"},"mark":"bold"}}]"#,
        )],
    ),
    ("en", &[("She begged him to stop reading.", "[]")]),
    (
        "en",
        &[(
            "Erase the last five words. Actually, three.",
            r#"[{"tool":"delete","args":{"target":{"unit":"word","which":"last","count":3}}}]"#,
        )],
    ),
    (
        "en",
        &[(
            "Make that paragraph sound friendlier.",
            r#"[{"tool":"rewrite","args":{"target":{"unit":"paragraph","which":"current"},"instruction":"make it sound friendlier"}}]"#,
        )],
    ),
    ("en", &[("Who are you? he asked.", "[]")]),
    (
        "tr",
        &[(
            "İlk cümleyi sil.",
            r#"[{"tool":"delete","args":{"target":{"unit":"sentence","which":"first"}}}]"#,
        )],
    ),
    ("tr", &[("Işığı söndür, dedi babası.", "[]")]),
    (
        "de",
        &[(
            "Schreib einen kurzen Absatz über die Berge.",
            r#"[{"tool":"compose","args":{"instruction":"einen kurzen Absatz über die Berge"}}]"#,
        )],
    ),
    (
        "en",
        &[(
            "Remove the last paragraph and save.",
            r#"[{"tool":"delete","args":{"target":{"unit":"paragraph","which":"last"}}},{"tool":"save","args":{}}]"#,
        )],
    ),
    ("es", &[("Olvídalo todo, le pidió ella.", "[]")]),
    (
        "en",
        &[
            ("The boat was gone.", "[]"),
            (
                "Shorten the third sentence.",
                r#"[{"tool":"rewrite","args":{"target":{"unit":"sentence","which":3},"instruction":"shorten it"}}]"#,
            ),
        ],
    ),
    (
        "en",
        &[("Open the window, it is far too hot in here.", "[]")],
    ),
    ("en", &[("I could never delete those years.", "[]")]),
    (
        "en",
        &[
            ("Erase it.", "[]"),
            ("Erase every trace of him from this house.", "[]"),
            ("Sit down and listen to me.", "[]"),
        ],
    ),
    (
        "en",
        &[("He read the first line and put the letter away.", "[]")],
    ),
    (
        "tr",
        &[
            ("Geri al.", r#"[{"tool":"undo","args":{}}]"#),
            ("Sabah olmuştu.", "[]"),
        ],
    ),
    ("tr", &[("Ona kapıyı kapatmasını söyledim.", "[]")]),
    (
        "en",
        &[("Clause nine is removed and a new one is added.", "[]")],
    ),
    ("en", &[("Wash the rice, remove the lid and stir.", "[]")]),
];

/// The second question about a sentence that the first took for an instruction:
/// without the tools the model sees the story in it better, and both together
/// are right far more often than either (experiments/assistant/RESULTS.md).
pub const SECOND: &str =
    "An author dictates a book to a writing app. Nearly everything said is a line of \
the book. Sometimes the author stops dictating and speaks to the app, to change \
the text or the document. You see one thing that was said. Answer app if the \
author speaks to the app. Answer book if it is a line of the book: somebody in the \
story says it or is said to say it (he said, she whispered), it tells what \
happened, people talk to each other about their own world, or it is a step of a \
recipe, a manual or a contract.";

const SECOND_EXAMPLES: &[(&str, &str)] = &[
    ("Delete it all, she begged.", "book"),
    ("Delete all of it.", "app"),
    ("Take out the last two words.", "app"),
    ("She took out the last page.", "book"),
    ("Come here and sit down.", "book"),
    ("Read me the last page.", "app"),
    ("Read it, his father ordered.", "book"),
    ("um, make this one italic please", "app"),
    ("Bunu sil, dedi annem.", "book"),
    ("Bunu sil.", "app"),
    ("Remove the lid and stir.", "book"),
    ("Write a short scene about the lake.", "app"),
    ("Schreib mir bald.", "book"),
    ("Schreib den Satz neu.", "app"),
    ("Should I underline it? Never.", "book"),
    ("Where did I mention the lake?", "app"),
];

pub fn second_user(words: &str) -> String {
    format!("Said: {}", json!(words))
}

pub fn second_examples() -> Vec<(String, &'static str)> {
    SECOND_EXAMPLES
        .iter()
        .map(|(words, answer)| (second_user(words), *answer))
        .collect()
}

/// The second step, when the first chose `other_command`: which of the other
/// functions and settings was meant. Its tools are another list.
const OTHER: &str = "You are the voice assistant of a writing app. The user has \
asked the app for something. Choose the call that does it. A call named cannot_ is \
for what only the user may do: choose it for every wish of that kind. When no call \
fits, choose none_of_these; never choose one that does something else. Use only \
what the user said for names and texts, and keep their language.";

const OTHER_EXAMPLES: &[(&str, &str, &str)] = &[
    (
        "en",
        "Everything in sepia, please.",
        r#"[{"tool":"set_theme","args":{"value":"sepia"}}]"#,
    ),
    (
        "en",
        "Let the app connect to the web and use my online account.",
        r#"[{"tool":"cannot_network","args":{}}]"#,
    ),
    (
        "en",
        "Make the page smaller and show the library.",
        r#"[{"tool":"set_zoom","args":{"value":"smaller"}},{"tool":"library","args":{}}]"#,
    ),
    (
        "tr",
        "Daktilo gibi kaydırmayı kapat.",
        r#"[{"tool":"set_typewriter","args":{"value":"off"}}]"#,
    ),
    (
        "en",
        "Order me a pizza.",
        r#"[{"tool":"none_of_these","args":{}}]"#,
    ),
    (
        "de",
        "Exportier es als Markdown.",
        r#"[{"tool":"export","args":{"format":"markdown"}}]"#,
    ),
];

const WRITE: &str = "You write and change text in a writing app, exactly as the user \
asks. Answer with the new text only: no introduction, no explanation, no quotation \
marks around it. Keep the language of the passage unless you are asked to translate \
it. Keep its line breaks and Markdown marks. Change nothing you were not asked to.";

fn name_of(tool: &Value) -> &str {
    tool["name"].as_str().unwrap_or_default()
}

fn list(tools: &Value) -> &[Value] {
    tools.as_array().map_or(&[], Vec::as_slice)
}

/// Property names in the order they are written: the required ones as listed,
/// then the rest. serde_json itself sorts them by the alphabet.
fn ordered(schema: &Value) -> Vec<(&String, &Value, bool)> {
    let Some(properties) = schema["properties"].as_object() else {
        return Vec::new();
    };
    let required: Vec<&str> = list(&schema["required"])
        .iter()
        .filter_map(Value::as_str)
        .collect();
    let mut all: Vec<_> = properties
        .iter()
        .map(|(name, s)| (name, s, required.contains(&name.as_str())))
        .collect();
    all.sort_by_key(|(name, ..)| {
        required
            .iter()
            .position(|r| r == name)
            .unwrap_or(required.len())
    });
    all
}

/// A schema in a few words, for a small model.
fn kind(schema: &Value) -> String {
    let words = |v: &Value| v.as_str().map_or_else(|| v.to_string(), str::to_string);
    if let Some(values) = schema["enum"].as_array() {
        return values.iter().map(words).collect::<Vec<_>>().join("|");
    }
    for key in ["anyOf", "oneOf"] {
        if let Some(options) = schema[key].as_array() {
            return options.iter().map(kind).collect::<Vec<_>>().join("|");
        }
    }
    match schema["type"].as_str() {
        Some("string") => "text".to_string(),
        Some("integer" | "number") => "number".to_string(),
        Some("boolean") => "true|false".to_string(),
        Some("array") => format!("list of {}", kind(&schema["items"])),
        Some("object") => {
            let fields: Vec<String> = ordered(schema)
                .iter()
                .map(|(name, s, required)| field(name, s, *required, &kind(s)))
                .collect();
            format!("{{{}}}", fields.join(", "))
        }
        _ => "value".to_string(),
    }
}

fn field(name: &str, schema: &Value, required: bool, kind: &str) -> String {
    let mut out = format!("{name}{}: {kind}", if required { "" } else { "?" });
    if let Some(help) = schema["description"].as_str() {
        out.push_str(&format!(" ({help})"));
    }
    out
}

/// The tools as short signatures. An object used by several of them, such as
/// the target, is explained once.
fn describe(tools: &Value) -> String {
    let mut types: Vec<(&String, &Value)> = Vec::new();
    let mut lines = String::new();
    for tool in list(tools) {
        let parameters: Vec<String> = ordered(&tool["parameters"])
            .into_iter()
            .map(|(name, schema, required)| {
                let optional = if required { "" } else { "?" };
                if schema["type"] == "object" {
                    let known = types.iter().find(|(n, _)| *n == name);
                    if known.is_none_or(|(_, s)| *s == schema) {
                        if known.is_none() {
                            types.push((name, schema));
                        }
                        return format!("{name}{optional}");
                    }
                }
                field(name, schema, required, &kind(schema))
            })
            .collect();
        let description = tool["description"].as_str().unwrap_or_default();
        lines.push_str(&format!(
            "{}({}): {description}\n",
            name_of(tool),
            parameters.join(", ")
        ));
    }
    let mut out = String::new();
    for (name, schema) in types {
        let help = schema["description"].as_str().unwrap_or_default();
        out.push_str(&format!("{name} = {}\n{help}\n", kind(schema)));
    }
    out + &lines
}

pub fn decide_system(tools: &Value) -> String {
    format!(
        "{DECIDE}\n\nThe calls you can make:\n{}\nAnswer in JSON: [{{\"tool\": name, \"args\": {{...}}}}], or [] for dictation.",
        describe(tools)
    )
}

/// The tool of the first step that asks for the second.
pub const OTHER_TOOL: &str = "other_command";

/// `tools` without it.
pub fn without_other(tools: &Value) -> Value {
    let kept = list(tools).iter().filter(|t| name_of(t) != OTHER_TOOL);
    kept.cloned().collect()
}

/// Tells of it at the end of a question, for a model whose fixed start does not.
pub fn also(tools: &Value) -> String {
    let other = list(tools).iter().find(|t| name_of(t) == OTHER_TOOL);
    other.map_or_else(String::new, |tool| {
        format!(
            "\nWhen none of the calls fits, there is one more:\n{}",
            describe(&json!([tool])).trim_end()
        )
    })
}

pub fn other_system(tools: &Value) -> String {
    format!(
        "{OTHER}\n\nThe calls you can make:\n{}\nAnswer in JSON: [{{\"tool\": name, \"args\": {{...}}}}].",
        describe(tools)
    )
}

/// `what`: the wish as the first step put it; `state`: what is open and chosen now.
pub fn other_user(lang: &str, heard: &str, what: &str, state: &str) -> String {
    let mut out = String::new();
    if !state.is_empty() {
        out.push_str(&format!("Now: {state}\n"));
    }
    out.push_str(&format!("Heard ({lang}): {}\n", json!(heard)));
    if !what.is_empty() {
        out.push_str(&format!("Meant: {}\n", json!(what)));
    }
    out + "Which call?"
}

pub fn other_examples(tools: &Value) -> Vec<(String, String)> {
    OTHER_EXAMPLES
        .iter()
        .filter(|(_, _, calls)| allowed(calls, tools))
        .map(|(lang, heard, calls)| (other_user(lang, heard, "", ""), calls.to_string()))
        .collect()
}

/// For a service: one system text, and the answer is `{"run": [calls]}`.
pub fn cloud_other(tools: &Value) -> (String, Value) {
    let mut system = other_system(tools);
    system.push_str(" Put that list into the field \"run\" of one object.\n\nExamples:\n");
    for (question, calls) in other_examples(tools) {
        system.push_str(&format!("{question}\n-> {{\"run\":{calls}}}\n"));
    }
    let schema = json!({
        "type": "object",
        "properties": { "run": calls_shape(tools) },
        "required": ["run"],
        "additionalProperties": false,
    });
    (system, schema)
}

/// Added to the question when the user made clear that it is an instruction.
pub const SURE: &str = "\nThe user talks to the app: every sentence is for the app.";

/// The answer for a sentence that is dictation.
pub const NONE: &str = "[]";

/// What stands before the answer for sentence `i` (from 0) of `count`: its
/// number, when there are several.
pub fn number(i: usize, count: usize) -> String {
    match (i, count) {
        (_, 1) => String::new(),
        (0, _) => "1\n".to_string(),
        _ => format!("\n{}\n", i + 1),
    }
}

fn allowed(calls: &str, tools: &Value) -> bool {
    serde_json::from_str::<Value>(calls)
        .is_ok_and(|c| valid_calls(&c, tools).len() == list(&c).len())
}

/// The examples whose calls the tools allow.
fn shown(tools: &Value) -> impl Iterator<Item = &'static Example> + '_ {
    EXAMPLES
        .iter()
        .filter(move |(_, parts)| parts.iter().all(|(_, calls)| allowed(calls, tools)))
}

/// Those examples, as (question, answer).
pub fn examples(tools: &Value) -> Vec<(String, String)> {
    shown(tools)
        .map(|(lang, parts)| {
            let words: Vec<&str> = parts.iter().map(|(words, _)| *words).collect();
            let answer: String = parts
                .iter()
                .enumerate()
                .map(|(i, (_, calls))| number(i, parts.len()) + calls)
                .collect();
            (decide_user(lang, &words, &Value::Null), answer)
        })
        .collect()
}

/// Cuts what was heard into sentences, which together are all of it except the
/// spaces between them.
pub fn sentences(heard: &str) -> Vec<&str> {
    const WIDE: [char; 4] = ['。', '！', '？', '．'];
    let mut found = Vec::new();
    let mut start = 0;
    let mut ended = false;
    for (at, c) in heard.char_indices() {
        if WIDE.contains(&c) || matches!(c, '.' | '!' | '?' | '…' | '؟' | '।') {
            ended = true;
        } else if ended && !matches!(c, '"' | '”' | '’' | '»' | '“' | '」' | '』' | ')') {
            let before = &heard[start..at];
            let wide = before
                .trim_end()
                .ends_with(|c| WIDE.contains(&c) || matches!(c, '」' | '』'));
            if c.is_whitespace() {
                continue;
            }
            ended = false;
            // "Stop! he cried." and "delete. the last." are one; so is 3.5.
            if (wide || before.ends_with(char::is_whitespace)) && !c.is_lowercase() {
                found.push(before.trim());
                start = at;
            }
        }
    }
    found.push(heard[start..].trim());
    found.retain(|s| !s.is_empty());
    found
}

/// Neighbouring sentences as one text again. Chinese and Japanese have no space
/// between them, and none must get into the user's text.
pub fn joined(sentences: &[&str]) -> String {
    let mut out = String::new();
    for sentence in sentences {
        if !out.is_empty() && !out.ends_with(['。', '！', '？', '．', '」', '』']) {
            out.push(' ');
        }
        out.push_str(sentence);
    }
    out
}

fn cut_start(text: &str, keep: usize) -> String {
    let skip = text.chars().count().saturating_sub(keep);
    text.chars().skip(skip).collect()
}

fn cut_end(text: &str, keep: usize) -> String {
    text.chars().take(keep).collect()
}

/// The lines that tell the model where the cursor is.
fn surroundings(context: &Value) -> String {
    let mut out = String::new();
    let text = |key: &str| context[key].as_str().unwrap_or_default();
    for (label, value) in [
        ("Before the cursor", cut_start(text("before"), BEFORE)),
        ("Selected", cut_end(text("selection"), SELECTION)),
        ("After the cursor", cut_end(text("after"), AFTER)),
    ] {
        if !value.trim().is_empty() {
            out.push_str(&format!("{label}: {}\n", json!(value)));
        }
    }
    out
}

/// Asks about `parts` one by one; usually each is a sentence.
pub fn decide_user(lang: &str, parts: &[&str], context: &Value) -> String {
    let heard = match parts {
        [one] => format!(" {}", json!(one)),
        _ => parts
            .iter()
            .enumerate()
            .map(|(i, s)| format!("\n{} {}", i + 1, json!(s)))
            .collect(),
    };
    format!(
        "{}Heard ({lang}):{heard}\nFor the app, or part of the text?",
        surroundings(context),
    )
}

/// For a service that takes one system text: the examples are part of it, and
/// the answer is the object of [`reply_schema`].
pub fn cloud_system(tools: &Value) -> String {
    let mut out = decide_system(tools);
    out.push_str(
        "\nAsk two questions about each sentence: does it ask for one of these calls, and does \
the author say it to the app, or is it a line of the book? Answer with one object. Its \
field \"parts\" covers all sentences in order: \"end\" is the number of the last sentence \
of the part; \"for\" is app when both questions say so, maybe when they disagree or you \
are not sure, else text; \"run\" are the calls of a part that is not text.\n\nExamples:\n",
    );
    for (lang, parts) in shown(tools) {
        let words: Vec<&str> = parts.iter().map(|(words, _)| *words).collect();
        let mut last = 0;
        let parts: Vec<Value> = parts
            .iter()
            .map(|(words, calls)| {
                last += sentences(words).len();
                let kind = if *calls == NONE { "text" } else { "app" };
                let calls: Value = serde_json::from_str(calls).unwrap_or_else(|_| json!([]));
                json!({ "end": last, "for": kind, "run": calls })
            })
            .collect();
        let words = words.join(" ");
        let question = decide_user(lang, &sentences(&words), &Value::Null);
        out.push_str(&format!("{question}\n-> {}\n", json!({ "parts": parts })));
    }
    out
}

/// The parts of [`check_parts`] from the answer of a service. A sentence it
/// left out, or said nothing usable about, is text. `sure`: all of it is one
/// instruction.
pub fn cloud_parts(reply: &Value, utterance: &str, sure: bool) -> Value {
    if sure {
        let calls: Vec<Value> = list(&reply["parts"])
            .iter()
            .flat_map(|part| list(&part["run"]).to_vec())
            .collect();
        return json!([{ "heard": utterance, "calls": calls }]);
    }
    let sentences = sentences(utterance);
    let mut from = 0;
    let mut parts = Vec::new();
    for part in list(&reply["parts"]) {
        let last = part["end"].as_u64().unwrap_or(0) as usize;
        if last <= from || last > sentences.len() {
            continue;
        }
        let words = joined(&sentences[from..last]);
        parts.push(match part["for"].as_str() {
            Some("app") => json!({ "heard": words, "calls": part["run"] }),
            Some("maybe") => json!({ "text": words, "maybe": part["run"] }),
            _ => json!({ "text": words }),
        });
        from = last;
    }
    if from < sentences.len() {
        parts.push(json!({ "text": joined(&sentences[from..]) }));
    }
    Value::Array(parts)
}

/// What the page gets: `parts` with only calls that fit the tools, where a part
/// without any is text and neighbouring text is one part. `sure`: there is no
/// text, because the user said that this is an instruction. Also whether a call
/// was dropped.
pub fn check_parts(parts: &Value, tools: &Value, sure: bool) -> (Vec<Value>, bool) {
    let mut out: Vec<Value> = Vec::new();
    let mut dropped = false;
    for part in list(parts) {
        let doubt = part["calls"].is_null();
        let words = part["heard"].as_str().or(part["text"].as_str());
        let words = words.unwrap_or_default();
        let asked = &part[if doubt { "maybe" } else { "calls" }];
        let calls = valid_calls(asked, tools);
        // Half of what was asked for is not what was asked for.
        let whole = calls.len() == list(asked).len();
        dropped |= !whole;
        if sure {
            let calls = if whole { calls } else { Vec::new() };
            out.push(json!({ "heard": words, "calls": calls }));
        } else if whole && !calls.is_empty() {
            out.push(if doubt {
                json!({ "text": words, "maybe": calls })
            } else {
                json!({ "heard": words, "calls": calls })
            });
        } else if let Some(before) = out
            .last_mut()
            .filter(|p| p["text"].is_string() && p["maybe"].is_null())
        {
            before["text"] = json!(joined(&[before["text"].as_str().unwrap_or(""), words]));
        } else {
            out.push(json!({ "text": words }));
        }
    }
    (out, dropped)
}

/// Whether `parts` are what was heard, all of it and nothing else, apart from
/// spaces.
pub fn covers(parts: &[Value], heard: &str) -> bool {
    let words: String = parts
        .iter()
        .filter_map(|p| p["heard"].as_str().or(p["text"].as_str()))
        .collect();
    let plain = |s: &str| s.split_whitespace().collect::<String>();
    plain(&words) == plain(heard)
}

fn calls_shape(tools: &Value) -> Value {
    let calls: Vec<Value> = list(tools)
        .iter()
        .map(|tool| {
            let mut args = tool["parameters"].clone();
            if !args.is_object() {
                args = json!({ "type": "object", "properties": {} });
            }
            args["additionalProperties"] = json!(false);
            json!({
                "type": "object",
                "properties": { "tool": { "const": name_of(tool) }, "args": args },
                "required": ["tool", "args"],
                "additionalProperties": false,
            })
        })
        .collect();
    json!({ "type": "array", "items": { "oneOf": calls }, "maxItems": MAX_CALLS })
}

/// JSON text with the properties of every object schema in the order of
/// [`ordered`], because a grammar made from it forces that order.
fn write_schema(schema: &Value) -> String {
    match schema {
        Value::Object(map) => {
            let fields: Vec<String> = map
                .iter()
                .map(|(key, value)| {
                    let value = if key == "properties" && value.is_object() {
                        let properties: Vec<String> = ordered(schema)
                            .iter()
                            .map(|(name, s, _)| format!("{}:{}", json!(name), write_schema(s)))
                            .collect();
                        format!("{{{}}}", properties.join(","))
                    } else {
                        write_schema(value)
                    };
                    format!("{}:{value}", json!(key))
                })
                .collect();
            format!("{{{}}}", fields.join(","))
        }
        Value::Array(items) => {
            let items: Vec<String> = items.iter().map(write_schema).collect();
            format!("[{}]", items.join(","))
        }
        other => other.to_string(),
    }
}

/// The shape of a list of calls, to make a grammar from.
pub fn calls_schema(tools: &Value) -> String {
    write_schema(&calls_shape(tools))
}

/// What a service answers with, see [`cloud_system`]. Services write the fields
/// in this order, which serde_json makes alphabetical: the names are chosen so that
/// the decision comes before the calls.
pub fn reply_schema(tools: &Value) -> Value {
    json!({
        "type": "object",
        "properties": { "parts": { "type": "array", "items": {
            "type": "object",
            "properties": {
                "end": { "type": "integer" },
                "for": { "enum": ["text", "maybe", "app"] },
                "run": calls_shape(tools),
            },
            "required": ["end", "for", "run"],
            "additionalProperties": false,
        } } },
        "required": ["parts"],
        "additionalProperties": false,
    })
}

/// Whether `value` has the shape of `schema`, for the parts of JSON Schema that
/// tools use. Anything else fits nothing.
fn fits(value: &Value, schema: &Value) -> bool {
    let Some(rules) = schema.as_object() else {
        return false;
    };
    for key in ["anyOf", "oneOf"] {
        if let Some(options) = rules.get(key) {
            return list(options).iter().any(|s| fits(value, s));
        }
    }
    if let Some(values) = rules.get("enum") {
        return list(values).contains(value);
    }
    if let Some(wanted) = rules.get("const") {
        return value == wanted;
    }
    let within = |n: f64, low: &str, high: &str| {
        rules
            .get(low)
            .and_then(Value::as_f64)
            .is_none_or(|l| n >= l)
            && rules
                .get(high)
                .and_then(Value::as_f64)
                .is_none_or(|h| n <= h)
    };
    match rules.get("type").and_then(Value::as_str) {
        Some("string") => value
            .as_str()
            .is_some_and(|s| within(s.chars().count() as f64, "minLength", "maxLength")),
        Some("integer") => {
            (value.is_i64() || value.is_u64())
                && value
                    .as_f64()
                    .is_some_and(|n| within(n, "minimum", "maximum"))
        }
        Some("number") => value
            .as_f64()
            .is_some_and(|n| within(n, "minimum", "maximum")),
        Some("boolean") => value.is_boolean(),
        Some("array") => value.as_array().is_some_and(|items| {
            within(items.len() as f64, "minItems", "maxItems")
                && items.iter().all(|v| fits(v, &schema["items"]))
        }),
        Some("object") => value
            .as_object()
            .is_some_and(|object| object_fits(object, schema)),
        _ => false,
    }
}

fn object_fits(object: &Map<String, Value>, schema: &Value) -> bool {
    list(&schema["required"])
        .iter()
        .all(|r| r.as_str().is_some_and(|r| object.contains_key(r)))
        && object
            .iter()
            .all(|(key, value)| fits(value, &schema["properties"][key]))
}

/// The calls that name a known tool and have arguments that fit it, in order;
/// every other one is dropped.
pub fn valid_calls(calls: &Value, tools: &Value) -> Vec<Value> {
    list(calls)
        .iter()
        .filter_map(|call| {
            let name = call["tool"].as_str()?;
            let tool = list(tools).iter().find(|t| name_of(t) == name)?;
            let args = match &call["args"] {
                Value::Null => Map::new(),
                Value::Object(args) => args.clone(),
                _ => return None,
            };
            let parameters = &tool["parameters"];
            let fine = if parameters.is_object() {
                object_fits(&args, parameters)
            } else {
                args.is_empty()
            };
            fine.then(|| json!({ "tool": name, "args": args }))
        })
        .take(MAX_CALLS)
        .collect()
}

pub fn write_system() -> &'static str {
    WRITE
}

/// `text` is the passage to change; empty when new text is wanted.
pub fn write_user(lang: &str, instruction: &str, text: &str, context: &Value) -> String {
    let passage = if text.is_empty() {
        "Write the new text. It goes where the cursor is.".to_string()
    } else {
        format!("The passage to change:\n{text}")
    };
    format!(
        "The user dictates in the language \"{lang}\".\n{}Instruction: {instruction}\n{passage}",
        surroundings(context)
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tools() -> Value {
        serde_json::from_str(include_str!("../experiments/assistant/tools.json")).unwrap()
    }

    #[test]
    fn the_prompt_names_every_tool_and_explains_the_target_once() {
        let system = decide_system(&tools());
        for tool in list(&tools()) {
            assert!(
                system.contains(&format!("\n{}(", name_of(tool))),
                "{system}"
            );
        }
        assert!(system.contains("delete(target): "), "{system}");
        assert_eq!(system.matches("target = {unit: word|").count(), 1);
        assert!(system.contains("count?: number"), "{system}");
        assert!(
            system.contains("format(target, mark: bold|italic|underline|strikethrough|subscript|superscript|plain): Make text bold")
        );
    }

    #[test]
    fn examples_use_only_the_tools_there_are() {
        assert_eq!(examples(&tools()).len(), EXAMPLES.len());
        let story = |e: &&Example| e.1.iter().all(|(_, calls)| *calls == NONE);
        let only_stories = EXAMPLES.iter().filter(story).count();
        assert_eq!(examples(&json!([])).len(), only_stories);
        let several = examples(&tools())
            .into_iter()
            .find(|(question, _)| question.contains("boat"))
            .unwrap();
        assert!(several
            .0
            .contains("\n1 \"The boat was gone.\"\n2 \"Shorten"));
        assert!(several.1.starts_with("1\n[]\n2\n[{\"tool\":\"rewrite\""));
    }

    #[test]
    fn the_second_step_has_its_own_list_and_every_example_fits_it() {
        let others: Value =
            serde_json::from_str(include_str!("../experiments/assistant/others.json")).unwrap();
        assert_eq!(other_examples(&others).len(), OTHER_EXAMPLES.len());
        let system = other_system(&others);
        assert!(system.contains("\nset_theme(value: auto|light|dark|sepia): "));
        assert!(!system.contains("\ndelete("), "{system}");
        let user = other_user("en", "Go \"dark\".", "", "theme=light");
        assert_eq!(
            user,
            "Now: theme=light\nHeard (en): \"Go \\\"dark\\\".\"\nWhich call?"
        );
        let (system, _) = cloud_other(&others);
        assert!(system.contains(r#"-> {"run":[{"tool":"cannot_network","args":{}}]}"#));
    }

    #[test]
    fn a_model_can_be_told_of_the_second_step_in_the_question() {
        let (all, first) = (tools(), without_other(&tools()));
        assert_eq!(list(&first).len() + 1, list(&all).len());
        assert!(!decide_system(&first).contains(OTHER_TOOL));
        assert!(also(&all).contains("\nother_command(what: text): Anything else"));
        assert_eq!(also(&first), "");
    }

    #[test]
    fn a_grammar_gets_the_properties_in_their_order() {
        let schema = calls_schema(&tools());
        assert!(schema.contains(r#""properties":{"tool":{"const":"delete"},"args":{"#));
        let unit = schema.find(r#""unit":{"#).unwrap();
        let which = schema.find(r#""which":{"#).unwrap();
        let count = schema.find(r#""count":{"#).unwrap();
        assert!(unit < which && which < count, "{schema}");
        let read: Value = serde_json::from_str(&schema).unwrap();
        assert_eq!(read, calls_shape(&tools()));
    }

    #[test]
    fn calls_that_do_not_fit_are_dropped() {
        let good = json!({ "tool": "delete", "args": { "target":
            { "unit": "sentence", "which": 2, "containing": "dog" } } });
        let bad = [
            json!({ "tool": "format_disk", "args": {} }),
            json!({ "tool": "delete", "args": {} }),
            json!({ "tool": "delete", "args": { "target": { "unit": "book", "which": "last" } } }),
            json!({ "tool": "delete", "args": { "target": { "unit": "word", "which": 0 } } }),
            json!({ "tool": "delete", "args": { "target": { "unit": "word", "which": 1.5 } } }),
            json!({ "tool": "save", "args": { "path": "/etc/passwd" } }),
            json!({ "tool": "save", "args": "now" }),
            json!("save"),
        ];
        for call in bad {
            assert!(valid_calls(&json!([call]), &tools()).is_empty(), "{call}");
        }
        let calls = json!([good, { "tool": "delete" }, { "tool": "save" }]);
        let kept = valid_calls(&calls, &tools());
        assert_eq!(kept, [good, json!({ "tool": "save", "args": {} })]);
        let many = Value::Array(vec![json!({ "tool": "save" }); 9]);
        assert_eq!(valid_calls(&many, &tools()).len(), MAX_CALLS);
    }

    #[test]
    fn the_model_sees_the_text_next_to_the_cursor() {
        let context =
            json!({ "before": "x".repeat(900) + "END", "after": "", "selection": "a\"b" });
        let user = decide_user("en", &["Delete it."], &context);
        assert!(user.len() < 400, "{user}");
        assert!(user.contains("xEND\"\nSelected: \"a\\\"b\"\nHeard (en): \"Delete it.\"\n"));
        assert!(!user.contains("After"));
        assert!(write_user("en", "a poem", "", &Value::Null).contains("new text"));
    }

    #[test]
    fn a_passage_is_cut_into_sentences_without_losing_anything() {
        for (heard, wanted) in [
            ("He left. Delete that.", vec!["He left.", "Delete that."]),
            (
                "Stop! he cried. Then “Go.” Done",
                vec!["Stop! he cried.", "Then “Go.”", "Done"],
            ),
            (
                "delete. the last. sentence.",
                vec!["delete. the last. sentence."],
            ),
            (
                "Version 3.5 is out… Save?",
                vec!["Version 3.5 is out…", "Save?"],
            ),
            (
                "他关上了门。删除最后一句。",
                vec!["他关上了门。", "删除最后一句。"],
            ),
            ("「行け。」彼は言った。", vec!["「行け。」", "彼は言った。"]),
            ("वह गया। इसे हटाओ।", vec!["वह गया।", "इसे हटाओ।"]),
            ("¿Quién? ¡Vete!", vec!["¿Quién?", "¡Vete!"]),
            ("no end", vec!["no end"]),
            ("  ", vec![]),
        ] {
            assert_eq!(sentences(heard), wanted);
            let plain = |s: &str| s.split_whitespace().collect::<String>();
            assert_eq!(plain(&sentences(heard).concat()), plain(heard));
        }
    }

    #[test]
    fn the_page_gets_only_parts_it_can_use() {
        let save = json!({ "tool": "save", "args": {} });
        let odd = json!({ "tool": "shell", "args": {} });
        let parts = json!([
            { "text": "A." },
            { "heard": "Do it.", "calls": [odd] },
            { "heard": "Save.", "calls": [save], "score": 3.0 },
            { "text": "Save me.", "maybe": [save], "score": 0.5 },
            { "text": "B.", "maybe": [] },
        ]);
        let (kept, dropped) = check_parts(&parts, &tools(), false);
        assert!(dropped);
        assert_eq!(
            Value::Array(kept),
            json!([
                { "text": "A. Do it." },
                { "heard": "Save.", "calls": [save] },
                { "text": "Save me.", "maybe": [save] },
                { "text": "B." },
            ])
        );
        // The user said that it is an instruction: nothing of it is text.
        let odd = json!([{ "heard": "Hm.", "calls": [odd] }]);
        let (kept, dropped) = check_parts(&odd, &tools(), true);
        assert!(dropped);
        assert_eq!(kept, [json!({ "heard": "Hm.", "calls": [] })]);
    }

    #[test]
    fn sentences_are_joined_as_they_were_said() {
        for heard in [
            "He left. Save.",
            "天は暗かった。雨が降った。",
            "「行け。」彼は言った。",
        ] {
            assert_eq!(joined(&sentences(heard)), heard);
        }
        let parts = json!([{ "text": "暗かった。" }, { "heard": "消して。", "calls": [] }]);
        let (kept, _) = check_parts(&parts, &tools(), false);
        assert_eq!(kept, [json!({ "text": "暗かった。消して。" })]);
    }

    #[test]
    fn a_service_cannot_lose_a_sentence() {
        let save = json!({ "tool": "save", "args": {} });
        let reply = json!({ "parts": [
            { "end": 1, "for": "text", "run": [] },
            { "end": 2, "for": "maybe", "run": [save] },
            { "end": 2, "for": "app", "run": [save] },
            { "end": 9, "for": "app", "run": [save] },
        ] });
        assert_eq!(
            cloud_parts(&reply, "One. Two. Three. Four.", false),
            json!([
                { "text": "One." },
                { "text": "Two.", "maybe": [save] },
                { "text": "Three. Four." },
            ])
        );
        let whole = cloud_parts(&json!({}), "One. Two.", false);
        assert_eq!(whole, json!([{ "text": "One. Two." }]));
        let system = cloud_system(&tools());
        assert!(
            system.contains(r#"{"end":1,"for":"text","run":[]}"#),
            "{system}"
        );
    }
}
