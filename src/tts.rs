//! Reading aloud: the Mac's `say` command, or `espeak-ng` elsewhere (a robotic
//! stand-in for the prototype). Both write a WAV the page plays.

use crate::{store::now_ms, worker::offline_command};
use anyhow::{bail, Context, Result};
use serde::Serialize;
use std::{
    fs,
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

pub fn speak(text: &str, lang: &str, voice: Option<&str>, rate: f32) -> Result<Vec<u8>> {
    static SEQ: AtomicU64 = AtomicU64::new(0);
    let lang = if lang == "tr" { "tr" } else { "en" };
    let base = std::env::temp_dir().join(format!(
        "vocalink-{}-{}-{}",
        std::process::id(),
        now_ms(),
        SEQ.fetch_add(1, Ordering::Relaxed)
    ));
    let (input, output) = (base.with_extension("txt"), base.with_extension("wav"));
    fs::write(&input, text)?;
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
    let result = (|| {
        let status = cmd.output().context("the speech program is missing")?;
        if !status.status.success() {
            bail!(
                "reading aloud failed: {}",
                String::from_utf8_lossy(&status.stderr).trim()
            );
        }
        Ok(fs::read(&output)?)
    })();
    let _ = fs::remove_file(input);
    let _ = fs::remove_file(output);
    result
}

#[cfg(test)]
mod tests {
    #[test]
    fn parses_say_voice_lines() {
        assert_eq!(
            super::parse_voice("Yelda (Enhanced)    tr_TR    # Merhaba, benim adım Yelda."),
            Some(("Yelda (Enhanced)", "tr_TR"))
        );
    }
}
