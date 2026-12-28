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
people, about their own world (doors, beds, lives, faces). An instruction is short, \
addressed to the app, and about the writing itself. When in doubt, answer [].
In an instruction, ignore small talk such as \"okay now\" or \"please\". When the user \
corrects themselves, follow the last wish. Two wishes are two calls. The speech \
recogniser adds punctuation and sometimes mishears a word: read through that.";

/// (language, heard, the calls). An example is shown only when the page's tools
/// can express its calls.
const EXAMPLES: &[(&str, &str, &str)] = &[
    (
        "en",
        "Cut the previous two sentences.",
        r#"[{"tool":"delete","args":{"target":{"unit":"sentence","which":"last","count":2}}}]"#,
    ),
    (
        "en",
        "Cut the previous two sentences, the old man told his barber.",
        "[]",
    ),
    (
        "en",
        "um, could you make the first paragraph bold please",
        r#"[{"tool":"format","args":{"target":{"unit":"paragraph","which":"first"},"mark":"bold"}}]"#,
    ),
    ("en", "She begged him to stop reading.", "[]"),
    (
        "en",
        "Erase the last five words. Actually, three.",
        r#"[{"tool":"delete","args":{"target":{"unit":"word","which":"last","count":3}}}]"#,
    ),
    (
        "en",
        "Make that paragraph sound friendlier.",
        r#"[{"tool":"rewrite","args":{"target":{"unit":"paragraph","which":"current"},"instruction":"make it sound friendlier"}}]"#,
    ),
    ("en", "Who are you? he asked.", "[]"),
    (
        "tr",
        "İlk cümleyi sil.",
        r#"[{"tool":"delete","args":{"target":{"unit":"sentence","which":"first"}}}]"#,
    ),
    ("tr", "Işığı söndür, dedi babası.", "[]"),
    (
        "de",
        "Schreib einen kurzen Absatz über die Berge.",
        r#"[{"tool":"compose","args":{"instruction":"einen kurzen Absatz über die Berge"}}]"#,
    ),
    (
        "en",
        "Remove the last paragraph and save.",
        r#"[{"tool":"delete","args":{"target":{"unit":"paragraph","which":"last"}}},{"tool":"save","args":{}}]"#,
    ),
    ("es", "Olvídalo todo, le pidió ella.", "[]"),
    (
        "en",
        "Shorten the third sentence.",
        r#"[{"tool":"rewrite","args":{"target":{"unit":"sentence","which":3},"instruction":"shorten it"}}]"#,
    ),
    ("en", "Open the window, it is far too hot in here.", "[]"),
    ("en", "I could never delete those years.", "[]"),
    ("en", "Sit down and listen to me.", "[]"),
    (
        "en",
        "He read the first line and put the letter away.",
        "[]",
    ),
    ("tr", "Ona kapıyı kapatmasını söyledim.", "[]"),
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

/// The examples the tools allow, as (question, answer).
pub fn examples(tools: &Value) -> Vec<(String, &'static str)> {
    EXAMPLES
        .iter()
        .filter(|(_, _, answer)| {
            serde_json::from_str::<Value>(answer).is_ok_and(|calls| {
                valid_calls(&calls, tools).len() == calls.as_array().map_or(0, Vec::len)
            })
        })
        .map(|&(lang, heard, answer)| (decide_user(lang, heard, &Value::Null), answer))
        .collect()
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

pub fn decide_user(lang: &str, utterance: &str, context: &Value) -> String {
    format!(
        "{}Heard ({lang}): {}\nFor the app, or part of the text?",
        surroundings(context),
        json!(utterance)
    )
}

/// For a service that takes one system text: the examples are part of it, and
/// the answer is the object of [`reply_schema`].
pub fn cloud_system(tools: &Value) -> String {
    let mut out = decide_system(tools);
    out.push_str("\nGive the list as the field \"calls\" of one object.\n\nExamples:\n");
    for (question, answer) in examples(tools) {
        out.push_str(&format!("{question} -> {{\"calls\": {answer}}}\n"));
    }
    out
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

/// The same for a service that wants an object: `{"calls": [...]}`.
pub fn reply_schema(tools: &Value) -> Value {
    json!({
        "type": "object",
        "properties": { "calls": calls_shape(tools) },
        "required": ["calls"],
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
        let only_stories = EXAMPLES.iter().filter(|e| e.2 == "[]").count();
        assert_eq!(examples(&json!([])).len(), only_stories);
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
        let user = decide_user("en", "Delete it.", &context);
        assert!(user.len() < 400, "{user}");
        assert!(user.contains("xEND\"\nSelected: \"a\\\"b\"\nHeard (en): \"Delete it.\"\n"));
        assert!(!user.contains("After"));
        assert!(write_user("en", "a poem", "", &Value::Null).contains("new text"));
    }
}
