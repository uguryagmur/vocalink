//! Reading aloud: the Mac's `say` command, or `espeak-ng` elsewhere (a robotic
//! stand-in for the prototype). Both write a WAV the page plays.

use crate::{
    languages::{self, Language},
    store::now_ms,
    worker::offline_command,
};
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

/// Voices that carry a language's prefix but speak another: Hong Kong's read
/// Cantonese.
const OTHER_LANGUAGE: &[&str] = &["zh_HK"];

/// Voices for a language, best first.
pub fn voices(lang: &str) -> Result<Vec<Voice>> {
    if !cfg!(target_os = "macos") {
        return Ok(Vec::new());
    }
    let out = offline_command("/usr/bin/say").args(["-v", "?"]).output()?;
    let text = String::from_utf8_lossy(&out.stdout);
    Ok(choose(&text, languages::get(lang)))
}

/// From the list of `say -v ?`, the voices for a language.
fn choose(list: &str, language: &Language) -> Vec<Voice> {
    // macOS writes "nb_NO" where Apple's locale is "nb-NO".
    let locale = language.locale.replace('-', "_");
    let prefix = &locale[..locale.find('_').map_or(locale.len(), |i| i + 1)];
    let mut found: Vec<(u8, bool, String)> = list
        .lines()
        .filter_map(parse_voice)
        .filter(|(_, l)| l.starts_with(prefix) && !OTHER_LANGUAGE.contains(l))
        .map(|(name, l)| {
            let rank = if name.contains("Premium") {
                0
            } else if name.contains("Enhanced") {
                1
            } else if name.starts_with("Samantha") || name.starts_with("Yelda") {
                2
            } else {
                3
            };
            (rank, l != locale, name.to_string())
        })
        .collect();
    found.sort();
    found.into_iter().map(|(.., name)| Voice { name }).collect()
}

fn no_voice(language: &Language) -> String {
    format!(
        "no {} voice on this Mac: add one in System Settings → Accessibility → Read & Speak",
        language.name
    )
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
    let language = languages::get(lang);
    let scratch = Scratch::new()?;
    let input = scratch.file("say.txt", text.as_bytes())?;
    let output = scratch.file("say.wav", b"")?;
    let rate = rate.clamp(0.5, 2.0);

    let mut cmd;
    if cfg!(target_os = "macos") {
        cmd = offline_command("/usr/bin/say");
        let chosen = match voice.filter(|v| !v.is_empty()) {
            Some(v) => Some(v.to_string()),
            None => voices(language.code)?.into_iter().next().map(|v| v.name),
        };
        match chosen {
            Some(v) => {
                cmd.args(["-v", &v]);
            }
            // The system voice is English; it would garble another language.
            None if language.code != "en" => bail!(no_voice(language)),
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
        cmd.args([
            "-v",
            language.espeak,
            "-s",
            &((165.0 * rate) as u32).to_string(),
        ])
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
    fn voices_go_by_the_languages_locale() {
        let list = "Nora                nb_NO    # Hei!\n\
                    Sinji               zh_HK    # 你好\n\
                    Meijia              zh_TW    # 你好\n\
                    Tingting            zh_CN    # 你好\n\
                    Daniel              en_GB    # Hello\n\
                    Samantha            en_US    # Hello\n\
                    Zoe (Premium)       en_US    # Hello\n";
        let names = |code| -> Vec<String> {
            let found = super::choose(list, crate::languages::get(code));
            found.into_iter().map(|v| v.name).collect()
        };
        assert_eq!(names("no"), ["Nora"]);
        assert_eq!(names("zh"), ["Tingting", "Meijia"]);
        assert_eq!(names("en"), ["Zoe (Premium)", "Samantha", "Daniel"]);
        assert!(names("tr").is_empty());
        let turkish = super::no_voice(crate::languages::get("tr"));
        assert!(turkish.starts_with("no Turkish voice"), "{turkish}");
    }

    #[test]
    fn parses_say_voice_lines() {
        assert_eq!(
            super::parse_voice("Yelda (Enhanced)    tr_TR    # Merhaba, benim adım Yelda."),
            Some(("Yelda (Enhanced)", "tr_TR"))
        );
    }
}
