//! The client of `vocalink-judge`, the small model that says whether a doubtful
//! phrase was a command. It runs in its own process, without network.

use crate::{commands::Doubt, worker::Helper};
use anyhow::{Context, Result};
use serde_json::json;
use std::{
    path::{Path, PathBuf},
    process::Command,
    sync::Mutex,
    time::Duration,
};

pub struct Judge {
    program: Option<PathBuf>,
    loaded: Mutex<Option<(PathBuf, Helper)>>,
    load_timeout: Duration,
    ask_timeout: Duration,
}

/// The program sits next to our executable.
pub fn program() -> Option<PathBuf> {
    let name = format!("vocalink-judge{}", std::env::consts::EXE_SUFFIX);
    Some(std::env::current_exe().ok()?.with_file_name(name))
}

impl Judge {
    pub fn new(program: Option<PathBuf>) -> Judge {
        Judge {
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
    pub fn ask(&self, model: &Path, doubt: &Doubt<'_>) -> Result<bool> {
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
    fn fake(name: &str, body: &str) -> (Judge, PathBuf) {
        let dir =
            std::env::temp_dir().join(format!("vocalink-judge-{}-{name}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let script = dir.join("judge.sh");
        std::fs::write(&script, body).unwrap();
        // Run through sh: executing a file just written can fail with "busy".
        let mut judge = Judge::new(Some("/bin/sh".into()));
        judge.load_timeout = Duration::from_secs(5);
        judge.ask_timeout = Duration::from_millis(500);
        (judge, script)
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
        let (judge, script) = fake(
            "good",
            r#"echo '{"ready":true}'; n=0
            while read -r line; do
                n=$((n+1))
                if [ $n = 1 ]; then echo '{"command":true}'; else echo '{"command":false}'; fi
            done"#,
        );
        assert!(judge.ask(&script, &DOUBT).unwrap());
        assert!(!judge.ask(&script, &DOUBT).unwrap());
        judge.unload(&script);
        assert!(judge.ask(&script, &DOUBT).unwrap());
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
            let (judge, script) = fake(name, body);
            let error = judge.ask(&script, &DOUBT).unwrap_err();
            if name == "vanishes" {
                assert!(format!("{error:#}").contains("signal: 9"), "{error:#}");
            }
            assert!(judge.loaded.lock().unwrap().is_none(), "{name}");
            remove(&script);
        }
        assert!(Judge::new(None).ask(Path::new("m"), &DOUBT).is_err());
    }
}
