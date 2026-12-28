//! The client of `vocalink-assistant`, the small language model: whether a
//! doubtful phrase was a command, what an instruction asks for, and new text.
//! It runs in its own process, without network.

use crate::{
    models::{Kv, CATALOG},
    speech::commands::Doubt,
    worker::Helper,
};
use anyhow::{Context, Result};
use serde_json::{json, Value};
use std::{
    path::{Path, PathBuf},
    process::Command,
    sync::Mutex,
    time::Duration,
};

pub struct Assistant {
    program: Option<PathBuf>,
    loaded: Mutex<Option<(PathBuf, Helper)>>,
    load_timeout: Duration,
    ask_timeout: Duration,
    write_timeout: Duration,
}

/// The program sits next to our executable.
pub fn program() -> Option<PathBuf> {
    let name = format!("vocalink-assistant{}", std::env::consts::EXE_SUFFIX);
    Some(std::env::current_exe().ok()?.with_file_name(name))
}

impl Assistant {
    pub fn new(program: Option<PathBuf>) -> Assistant {
        Assistant {
            program,
            loaded: Mutex::new(None),
            load_timeout: Duration::from_secs(300),
            // The first question of a kind also reads its fixed prompt, which
            // takes most of a minute on a slow computer.
            ask_timeout: Duration::from_secs(180),
            // A long passage is written word by word.
            write_timeout: Duration::from_secs(600),
        }
    }

    pub fn available(&self) -> bool {
        self.program.as_ref().is_some_and(|p| p.is_file())
    }

    pub fn judge(&self, model: &Path, doubt: &Doubt<'_>) -> Result<bool> {
        let question = json!({
            "op": "judge",
            "lang": doubt.lang,
            "before": doubt.before,
            "phrase": doubt.phrase,
            "after": doubt.after,
            "meaning": doubt.meaning,
        });
        self.ask(model, &question, self.ask_timeout, |reply| {
            reply["command"].as_bool()
        })
    }

    /// Loads the model and reads the fixed part of the prompt for these tools.
    pub fn prepare(&self, model: &Path, tools: &Value) -> Result<()> {
        let question = json!({ "op": "prepare", "tools": tools });
        self.ask(model, &question, self.ask_timeout, |reply| {
            reply["prepared"].as_bool().map(drop)
        })
    }

    /// The parts of what was heard, see `docs/architecture.md`, with unchecked
    /// calls. `sure`: the user made clear that it is an instruction.
    pub fn decide(
        &self,
        model: &Path,
        lang: &str,
        utterance: &str,
        sure: bool,
        tools: &Value,
        context: &Value,
    ) -> Result<Value> {
        let question = json!({
            "op": "decide",
            "lang": lang,
            "utterance": utterance,
            "sure": sure,
            "tools": tools,
            "context": context,
        });
        self.ask(model, &question, self.ask_timeout, |reply| {
            reply["parts"].is_array().then(|| reply["parts"].clone())
        })
    }

    /// New text: `text` changed as told, or written when `text` is empty.
    pub fn write(
        &self,
        model: &Path,
        lang: &str,
        instruction: &str,
        text: &str,
        context: &Value,
    ) -> Result<String> {
        let question = json!({
            "op": "write",
            "lang": lang,
            "instruction": instruction,
            "text": text,
            "context": context,
        });
        self.ask(model, &question, self.write_timeout, |reply| {
            reply["text"].as_str().map(str::to_string)
        })
    }

    /// Starts the program if needed and keeps it, with one model loaded. On a
    /// crash or silence it is killed and dropped, so the next question starts a
    /// fresh one.
    pub(crate) fn ask<T>(
        &self,
        model: &Path,
        question: &Value,
        timeout: Duration,
        read: impl FnOnce(&Value) -> Option<T>,
    ) -> Result<T> {
        let mut loaded = self.loaded.lock().unwrap_or_else(|e| e.into_inner());
        // Taken out, so that it is only put back after an answer. Another
        // model's program is dropped before the next one loads.
        let current = loaded
            .take()
            .filter(|(path, _)| path == model)
            .and_then(|(_, mut h)| h.alive().then_some(h));
        let mut helper = match current {
            Some(h) => h,
            None => {
                let program = self.program.as_ref().context("the program is missing")?;
                let mut command = Command::new(program);
                command.arg(model);
                if wants_q8(model) {
                    command.args(["--kv", "q8"]);
                }
                Helper::start(&mut command, self.load_timeout)?
            }
        };
        let reply = helper.ask(question, timeout)?;
        let answer = read(&reply).with_context(|| {
            reply["error"]
                .as_str()
                .unwrap_or("it gave no answer")
                .to_string()
        })?;
        *loaded = Some((model.to_path_buf(), helper));
        Ok(answer)
    }

    pub fn unload(&self, model: &Path) {
        let mut loaded = self.loaded.lock().unwrap_or_else(|e| e.into_inner());
        if loaded.as_ref().is_some_and(|(path, _)| path == model) {
            *loaded = None;
        }
    }
}

/// Whether the catalog says to keep this model's working memory in 8 bits.
fn wants_q8(model: &Path) -> bool {
    let name = model.file_name().and_then(|n| n.to_str());
    CATALOG
        .iter()
        .any(|m| m.kv == Kv::Q8 && m.files.first().map(|f| f.name()) == name)
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;

    /// A stand-in judge: a shell script that speaks the protocol.
    fn fake(name: &str, body: &str) -> (Assistant, PathBuf) {
        let dir =
            std::env::temp_dir().join(format!("vocalink-assistant-{}-{name}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let script = dir.join("judge.sh");
        std::fs::write(&script, body).unwrap();
        // Run through sh: executing a file just written can fail with "busy".
        let mut assistant = Assistant::new(Some("/bin/sh".into()));
        assistant.load_timeout = Duration::from_secs(5);
        assistant.ask_timeout = Duration::from_millis(500);
        assistant.write_timeout = Duration::from_millis(500);
        (assistant, script)
    }

    fn remove(script: &Path) {
        std::fs::remove_dir_all(script.parent().unwrap()).unwrap();
    }

    const DOUBT: Doubt<'static> = Doubt {
        lang: "en",
        before: "the",
        phrase: "period",
        after: "",
        meaning: "period",
    };

    #[test]
    fn answers_and_stays_loaded() {
        let (assistant, script) = fake(
            "good",
            r#"echo '{"ready":true}'; n=0
            while read -r line; do
                n=$((n+1))
                if [ $n = 1 ]; then echo '{"command":true}'; else echo '{"command":false}'; fi
            done"#,
        );
        assert!(assistant.judge(&script, &DOUBT).unwrap());
        assert!(!assistant.judge(&script, &DOUBT).unwrap());
        assistant.unload(&script);
        assert!(assistant.judge(&script, &DOUBT).unwrap());
        remove(&script);
    }

    #[test]
    fn one_program_decides_and_writes() {
        let (assistant, script) = fake(
            "acts",
            r#"echo '{"ready":true}'
            while read -r line; do
                case $line in
                *'"op":"decide"'*) echo '{"parts":[{"heard":"Save.","calls":[{"tool":"save","args":{}}],"score":3}]}' ;;
                *'"op":"write"'*'"text":"long"'*) echo '{"error":"the passage is too long"}' ;;
                *'"op":"write"'*) echo '{"text":"New."}' ;;
                esac
            done"#,
        );
        let parts = assistant
            .decide(&script, "en", "Save.", false, &json!([]), &json!({}))
            .unwrap();
        assert_eq!(parts[0]["calls"], json!([{ "tool": "save", "args": {} }]));
        let write = |text| assistant.write(&script, "en", "shorter", text, &json!({}));
        assert_eq!(write("Old.").unwrap(), "New.");
        let error = write("long").unwrap_err();
        assert_eq!(error.to_string(), "the passage is too long");
        // After a refusal the next question starts a fresh one.
        assert!(assistant.loaded.lock().unwrap().is_none());
        remove(&script);
    }

    #[test]
    fn a_broken_or_silent_judge_is_dropped() {
        for (name, body) in [
            ("refuses", r#"echo '{"error":"no network cut"}'; exit 1"#),
            ("dies", r#"echo '{"ready":true}'"#),
            // As macOS 27 did to helpers it did not like.
            ("vanishes", "kill -9 $$"),
            ("hangs", r#"echo '{"ready":true}'; exec sleep 20"#),
            (
                "confused",
                r#"echo '{"ready":true}'; read -r l; echo '{"error":"x"}'; read -r l"#,
            ),
        ] {
            let (assistant, script) = fake(name, body);
            let error = assistant.judge(&script, &DOUBT).unwrap_err();
            if name == "vanishes" {
                assert!(format!("{error:#}").contains("signal: 9"), "{error:#}");
            }
            assert!(assistant.loaded.lock().unwrap().is_none(), "{name}");
            remove(&script);
        }
        assert!(Assistant::new(None).judge(Path::new("m"), &DOUBT).is_err());
    }
}
