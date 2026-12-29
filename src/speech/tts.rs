//! Reading aloud: the Mac's `say` command, the installed voices of Windows, or
//! `espeak-ng` elsewhere (a robotic stand-in for the prototype). All of them make
//! a WAV the page plays, and none needs the network.

use crate::languages::{self, Language};
use anyhow::Result;
use serde::Serialize;
#[cfg(not(windows))]
use {
    super::run_within,
    crate::{store::now_ms, worker::offline_command},
    anyhow::{bail, Context},
    std::{
        fs,
        io::Write as _,
        path::PathBuf,
        process::Command,
        sync::atomic::{AtomicU64, Ordering},
        time::Duration,
    },
};

#[derive(Serialize)]
pub struct Voice {
    pub name: String,
}

#[cfg(any(test, not(windows)))]
/// Parses one line of `say -v ?`: `Name   en_US    # Sample sentence`.
fn parse_voice(line: &str) -> Option<(&str, &str)> {
    let head = line.split('#').next()?.trim_end();
    let (name, locale) = head.rsplit_once(char::is_whitespace)?;
    Some((name.trim_end(), locale))
}

/// Voices that carry a language's prefix but speak another: Hong Kong's read
/// Cantonese.
const OTHER_LANGUAGE: &[&str] = &["zh_HK"];

/// From the voices of Windows, as names with locales, those for a language:
/// the language's own country first.
#[cfg(any(test, windows))]
fn choose_windows(list: &[(String, String)], language: &Language) -> Vec<Voice> {
    let primary = |locale: &str| locale.split(['-', '_']).next().unwrap_or("").to_lowercase();
    let wanted = primary(language.locale);
    let mut found: Vec<(bool, &str)> = list
        .iter()
        .filter(|(_, l)| primary(l) == wanted && !OTHER_LANGUAGE.contains(&&*l.replace('-', "_")))
        .map(|(name, l)| (!l.eq_ignore_ascii_case(language.locale), name.as_str()))
        .collect();
    found.sort();
    let named = |(_, name): (bool, &str)| Voice {
        name: name.to_string(),
    };
    found.into_iter().map(named).collect()
}

/// The voices installed in Windows. They run on this computer.
#[cfg(windows)]
mod windows_voices {
    use super::{choose_windows, no_voice, Language};
    use anyhow::{Context, Result};
    use windows::{
        core::HSTRING,
        Media::SpeechSynthesis::{SpeechSynthesizer, VoiceInformation},
        Storage::Streams::DataReader,
    };

    fn installed() -> Result<Vec<(VoiceInformation, String, String)>> {
        let mut found = Vec::new();
        for voice in SpeechSynthesizer::AllVoices()? {
            let name = voice.DisplayName()?.to_string();
            let locale = voice.Language()?.to_string();
            found.push((voice, name, locale));
        }
        Ok(found)
    }

    pub fn voices(language: &Language) -> Result<Vec<super::Voice>> {
        let list: Vec<_> = installed()?.into_iter().map(|v| (v.1, v.2)).collect();
        Ok(choose_windows(&list, language))
    }

    pub fn speak(
        text: &str,
        language: &Language,
        voice: Option<&str>,
        rate: f32,
    ) -> Result<Vec<u8>> {
        let chosen = match voice.filter(|v| !v.is_empty()) {
            Some(v) => v.to_string(),
            None => match voices(language)?.into_iter().next() {
                Some(v) => v.name,
                None => anyhow::bail!(no_voice(language)),
            },
        };
        let (voice, ..) = installed()?
            .into_iter()
            .find(|v| v.1 == chosen)
            .with_context(|| no_voice(language))?;
        let synthesizer = SpeechSynthesizer::new()?;
        synthesizer.SetVoice(&voice)?;
        synthesizer.Options()?.SetSpeakingRate(f64::from(rate))?;
        let stream = synthesizer
            .SynthesizeTextToStreamAsync(&HSTRING::from(text))?
            .join()?;
        let size = u32::try_from(stream.Size()?)?;
        let reader = DataReader::CreateDataReader(&stream.GetInputStreamAt(0)?)?;
        reader.LoadAsync(size)?.join()?;
        let mut wav = vec![0; size as usize];
        reader.ReadBytes(&mut wav)?;
        Ok(wav)
    }
}

/// Voices for a language, best first.
#[cfg(windows)]
pub fn voices(lang: &str) -> Result<Vec<Voice>> {
    windows_voices::voices(languages::get(lang))
}

/// Voices for a language, best first.
#[cfg(not(windows))]
pub fn voices(lang: &str) -> Result<Vec<Voice>> {
    if !cfg!(target_os = "macos") {
        return Ok(Vec::new());
    }
    let mut list = offline_command("/usr/bin/say");
    let out =
        run_within(list.args(["-v", "?"]), b"", LIMIT)?.context("the voices did not answer")?;
    let text = String::from_utf8_lossy(&out.stdout);
    Ok(choose(&text, languages::get(lang)))
}

#[cfg(any(test, not(windows)))]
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
    let (computer, place) = match cfg!(windows) {
        true => ("computer", "Settings → Time & language → Speech"),
        false => ("Mac", "System Settings → Accessibility → Read & Speak"),
    };
    format!(
        "no {} voice on this {computer}: add one in {place}",
        language.name
    )
}

#[cfg(not(windows))]
/// Where one passage is turned into sound. Her sentence is in there, so only
/// she may read it, and it is removed however the job ends.
struct Scratch(PathBuf);

#[cfg(not(windows))]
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

#[cfg(not(windows))]
impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

/// The longest a speech program may take over one passage.
#[cfg(not(windows))]
const LIMIT: Duration = Duration::from_secs(120);

#[cfg(not(windows))]
/// Runs the speech program and returns the sound it wrote to `output`.
fn record(mut cmd: Command, output: &std::path::Path) -> Result<Vec<u8>> {
    let status = run_within(&mut cmd, b"", LIMIT)
        .context("the speech program is missing")?
        .context("reading aloud took too long")?;
    if !status.status.success() {
        bail!(
            "reading aloud failed: {}",
            String::from_utf8_lossy(&status.stderr).trim()
        );
    }
    Ok(fs::read(output)?)
}

#[cfg(windows)]
pub fn speak(text: &str, lang: &str, voice: Option<&str>, rate: f32) -> Result<Vec<u8>> {
    windows_voices::speak(text, languages::get(lang), voice, rate.clamp(0.5, 2.0))
}

/// The speech program writes the sound into a private folder.
#[cfg(not(windows))]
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
        cmd = offline_command("espeak-ng");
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
    fn windows_voices_go_by_the_language() {
        let list: Vec<(String, String)> = [
            ("David", "en-US"),
            ("Hazel", "en-GB"),
            ("Tracy", "zh-HK"),
            ("Huihui", "zh-CN"),
            ("Tolga", "tr-TR"),
        ]
        .map(|(n, l)| (n.to_string(), l.to_string()))
        .into();
        let names = |code| -> Vec<String> {
            let found = super::choose_windows(&list, crate::languages::get(code));
            found.into_iter().map(|v| v.name).collect()
        };
        assert_eq!(names("en"), ["David", "Hazel"]);
        assert_eq!(names("zh"), ["Huihui"]);
        assert_eq!(names("tr"), ["Tolga"]);
        assert!(names("de").is_empty());
    }

    #[test]
    fn parses_say_voice_lines() {
        assert_eq!(
            super::parse_voice("Yelda (Enhanced)    tr_TR    # Merhaba, benim adım Yelda."),
            Some(("Yelda (Enhanced)", "tr_TR"))
        );
    }
}
