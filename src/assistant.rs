//! The client of `vocalink-assistant`, the small model that says whether a doubtful
//! phrase was a command. It runs in its own process, without network.

use crate::{speech::commands::Doubt, worker::Helper};
use anyhow::{Context, Result};
use serde_json::json;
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
            ask_timeout: Duration::from_secs(90),
        }
    }

    pub fn available(&self) -> bool {
        self.program.as_ref().is_some_and(|p| p.is_file())
    }

    /// Starts the program if needed and keeps it. On any failure it is killed
    /// and dropped, so the next question starts a fresh one.
    pub fn judge(&self, model: &Path, doubt: &Doubt<'_>) -> Result<bool> {
        let mut loaded = self.loaded.lock().unwrap_or_else(|e| e.into_inner());
        // Taken out, so that it is only put back after a good answer.
        let current = loaded
            .take()
            .filter(|(path, _)| path == model)
            .and_then(|(_, mut h)| h.alive().then_some(h));
        let mut helper = match current {
            Some(h) => h,
            None => {
                let program = self.program.as_ref().context("the program is missing")?;
                Helper::start(Command::new(program).arg(model), self.load_timeout)?
            }
        };
        let question = json!({
            "op": "judge",
            "lang": doubt.lang,
            "before": doubt.before,
            "phrase": doubt.phrase,
            "after": doubt.after,
            "meaning": doubt.meaning,
        });
        let reply = helper.ask(&question, self.ask_timeout)?;
        let command = reply["command"].as_bool().with_context(|| {
            reply["error"]
                .as_str()
                .unwrap_or("it gave no answer")
                .to_string()
        })?;
        *loaded = Some((model.to_path_buf(), helper));
        Ok(command)
    }

    pub fn unload(&self, model: &Path) {
        let mut loaded = self.loaded.lock().unwrap_or_else(|e| e.into_inner());
        if loaded.as_ref().is_some_and(|(path, _)| path == model) {
            *loaded = None;
        }
    }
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
