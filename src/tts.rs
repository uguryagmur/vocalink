//! Reading aloud: the Mac's `say` command, or `espeak-ng` elsewhere (a robotic
//! stand-in for the prototype). Both write a WAV the page plays.

use crate::{store::now_ms, worker::offline_command};
use anyhow::{bail, Context, Result};
use serde::Serialize;
use std::{
    fs,
    io::Write as _,
    path::PathBuf,
    process::Command,
    sync::atomic::{AtomicU64, Ordering},
};

#[derive(Serialize)]
pub struct Voice {
    pub name: String,
}

/// Parses one line of `say -v ?`: `Name   en_US    # Sample sentence`.
fn parse_voice(line: &str) -> Option<(&str, &str)> {
    let head = line.split('#').next()?.trim_end();
    let (name, locale) = head.rsplit_once(char::is_whitespace)?;
    Some((name.trim_end(), locale))
}

/// Voices for a language, best first.
pub fn voices(lang: &str) -> Result<Vec<Voice>> {
    if !cfg!(target_os = "macos") {
        return Ok(Vec::new());
    }
    let out = offline_command("/usr/bin/say").args(["-v", "?"]).output()?;
    let text = String::from_utf8_lossy(&out.stdout);
    let mut names: Vec<String> = text
        .lines()
        .filter_map(parse_voice)
        .filter(|(_, locale)| locale.starts_with(&format!("{lang}_")))
        .map(|(name, _)| name.to_string())
        .collect();
    names.sort_by_key(|n| {
        let rank = if n.contains("Premium") {
            0
        } else if n.contains("Enhanced") {
            1
        } else if n.starts_with("Samantha") || n.starts_with("Yelda") {
            2
        } else {
            3
        };
        (rank, n.clone())
    });
    Ok(names.into_iter().map(|name| Voice { name }).collect())
}

/// Where one passage is turned into sound. Her sentence is in there, so only
/// she may read it, and it is removed however the job ends.
struct Scratch(PathBuf);

impl Scratch {
    fn new() -> Result<Scratch> {
        static SEQ: AtomicU64 = AtomicU64::new(0);
        let dir = std::env::temp_dir().join(format!(
            "vocalink-{}-{}-{}",
            std::process::id(),
            now_ms(),
            SEQ.fetch_add(1, Ordering::Relaxed)
        ));
        let mut builder = fs::DirBuilder::new();
        #[cfg(unix)]
        std::os::unix::fs::DirBuilderExt::mode(&mut builder, 0o700);
        builder.create(&dir)?;
        Ok(Scratch(dir))
    }

    /// A new file in the folder, also private: the speech program writes into it.
    fn file(&self, name: &str, contents: &[u8]) -> Result<PathBuf> {
        let path = self.0.join(name);
        let mut options = fs::OpenOptions::new();
        options.write(true).create_new(true);
        #[cfg(unix)]
        std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
        options.open(&path)?.write_all(contents)?;
        Ok(path)
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

/// Runs the speech program and returns the sound it wrote to `output`.
fn record(mut cmd: Command, output: &std::path::Path) -> Result<Vec<u8>> {
    let status = cmd.output().context("the speech program is missing")?;
    if !status.status.success() {
        bail!(
            "reading aloud failed: {}",
            String::from_utf8_lossy(&status.stderr).trim()
        );
    }
    Ok(fs::read(output)?)
}

pub fn speak(text: &str, lang: &str, voice: Option<&str>, rate: f32) -> Result<Vec<u8>> {
    let lang = if lang == "tr" { "tr" } else { "en" };
    let scratch = Scratch::new()?;
    let input = scratch.file("say.txt", text.as_bytes())?;
    let output = scratch.file("say.wav", b"")?;
    let rate = rate.clamp(0.5, 2.0);

    let mut cmd;
    if cfg!(target_os = "macos") {
        cmd = offline_command("/usr/bin/say");
        let chosen = match voice.filter(|v| !v.is_empty()) {
            Some(v) => Some(v.to_string()),
            None => voices(lang)?.into_iter().next().map(|v| v.name),
        };
        match chosen {
            Some(v) => {
                cmd.args(["-v", &v]);
            }
            // The system voice is English; it would garble Turkish.
            None if lang == "tr" => bail!(
                "no Turkish voice on this Mac: add one in System Settings → Accessibility → Read & Speak"
            ),
            None => {}
        }
        cmd.args(["-r", &((180.0 * rate) as u32).to_string()])
            .arg("--data-format=LEI16@22050")
            .arg("-o")
            .arg(&output)
            .arg("-f")
            .arg(&input);
    } else {
        cmd = Command::new("espeak-ng");
        cmd.args(["-v", lang, "-s", &((165.0 * rate) as u32).to_string()])
            .arg("-w")
            .arg(&output)
            .arg("-f")
            .arg(&input);
    }
    record(cmd, &output)
}

#[cfg(test)]
mod tests {
    #[cfg(unix)]
    #[test]
    fn her_sentence_is_private_and_never_left_behind() {
        use std::os::unix::fs::PermissionsExt as _;
        let mode = |p: &std::path::Path| std::fs::metadata(p).unwrap().permissions().mode() & 0o777;
        // Found on the path: Linux and macOS keep these in different folders.
        for program in ["false", "/no/such/program", "true"] {
            let scratch = super::Scratch::new().unwrap();
            let folder = scratch.0.clone();
            let input = scratch.file("say.txt", b"The secret chapter.").unwrap();
            let output = scratch.file("say.wav", b"").unwrap();
            assert_eq!(
                (mode(&folder), mode(&input), mode(&output)),
                (0o700, 0o600, 0o600)
            );
            let result = {
                let _scratch = scratch;
                super::record(std::process::Command::new(program), &output)
            };
            assert_eq!(result.is_ok(), program == "true", "{program}");
            assert!(!folder.exists(), "{program}");
        }
    }

    #[test]
    fn parses_say_voice_lines() {
        assert_eq!(
            super::parse_voice("Yelda (Enhanced)    tr_TR    # Merhaba, benim adım Yelda."),
            Some(("Yelda (Enhanced)", "tr_TR"))
        );
    }
}
