//! Reads the source: the only addresses outside this computer are the model
//! download, which only pressing Download starts, and the AI services the
//! settings suggest, which nothing contacts unless the user chooses one.

use sha2::{Digest as _, Sha256};
use std::path::{Path, PathBuf};

fn root() -> &'static Path {
    Path::new(env!("CARGO_MANIFEST_DIR"))
}

/// The files under `dir` whose names end in `extension`, with their text.
fn sources(dir: &str, extension: &str) -> Vec<(String, String)> {
    let mut found = Vec::new();
    let mut folders: Vec<PathBuf> = vec![root().join(dir)];
    while let Some(folder) = folders.pop() {
        for entry in std::fs::read_dir(folder).unwrap() {
            let path = entry.unwrap().path();
            if path.is_dir() {
                folders.push(path);
            } else if path.to_string_lossy().ends_with(extension) {
                let name = path.strip_prefix(root()).unwrap().to_string_lossy();
                found.push((
                    name.replace('\\', "/"),
                    std::fs::read_to_string(&path).unwrap(),
                ));
            }
        }
    }
    assert!(!found.is_empty(), "nothing in {dir}");
    found
}

/// The page's own code. The editor library in `ui/vendor` has a test of its own.
fn page(extension: &str) -> Vec<(String, String)> {
    let mut files = sources("ui", extension);
    files.retain(|(name, _)| !name.starts_with("ui/vendor/"));
    files
}

/// The library is third-party code: it must not be able to reach out, and not
/// change without anybody noticing.
#[test]
fn the_editor_library_is_the_reviewed_one() {
    let path = root().join("ui/vendor/prosemirror.js");
    let text = std::fs::read_to_string(path).unwrap();
    for word in [
        "fetch(",
        "XMLHttpRequest",
        "WebSocket",
        "EventSource",
        "sendBeacon",
        "RTCPeerConnection",
        "import(",
        "eval(",
        "new Function",
        "window.open",
    ] {
        assert!(!text.contains(word), "the library contains {word}");
    }
    let sum: String = Sha256::digest(text.as_bytes())
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect();
    // Made by tools/vendor-prosemirror.sh; look at the difference before changing.
    assert_eq!(
        sum,
        "26d38e091483032fcdf2d6f60fa3566f3e5cb51f521d9aa6d84ebede547ca602"
    );
}

/// Without the unit tests at the end of a file.
fn shipped(text: &str) -> &str {
    let end = ["#[cfg(test)]", "#[cfg(all(test"]
        .iter()
        .filter_map(|m| text.find(m))
        .min();
    &text[..end.unwrap_or(text.len())]
}

#[test]
fn the_only_outside_addresses_are_reviewed_ones() {
    let mut files = sources("src", ".rs");
    files.extend(sources("llm/src", ".rs"));
    files.extend(page(".js"));
    files.extend(page(".html"));
    files.extend(page(".css"));
    files.extend(sources("mac", ".swift"));
    files.extend(sources("mac", ".sh"));
    let mut downloads = Vec::new();
    for (name, text) in &files {
        for (at, _) in text.match_indices("://") {
            let start = text[..at]
                .rfind(|c: char| !c.is_ascii_alphabetic())
                .map_or(0, |i| i + 1);
            let url: String = text[start..]
                .chars()
                .take_while(|c| !c.is_whitespace() && !"\"'`<>)\\".contains(*c))
                .collect();
            let local = url.starts_with("http://localhost") || url.starts_with("http://127.0.0.1");
            // The names of Word's XML formats; never opened.
            let format = url.starts_with("http://schemas.openxmlformats.org/")
                || url.starts_with("http://schemas.microsoft.com/")
                || url.starts_with("http://www.w3.org/");
            // The page of Rust's installer, printed as advice to the builder.
            let advice = name == "mac/build-app.sh" && url.starts_with("https://rustup.rs");
            // LibreOffice wants its private profile folder as a file address.
            let file = ["src/formats/convert.rs", "src/worker.rs"].contains(&name.as_str())
                && url == "file://";
            if !local && !file && !format && !advice {
                downloads.push(format!("{name}: {url}"));
            }
        }
    }
    // The table of suggestions; `key_url` is shown as text.
    let services = [
        "https://api.openai.com/v1",
        "https://platform.openai.com/api-keys",
        "https://api.groq.com/openai/v1",
        "https://console.groq.com/keys",
        "https://api.mistral.ai/v1",
        "https://console.mistral.ai/api-keys",
        "https://openrouter.ai/api/v1",
        "https://openrouter.ai/settings/keys",
        "https://api.anthropic.com/v1",
        "https://platform.claude.com/settings/keys",
    ];
    let mut reviewed = vec!["src/models/mod.rs: https://{}/{}/resolve/{}/{}".to_string()];
    // An example in a question, and what is put before an address without it.
    reviewed.push("ui/js/actions/format.js: https://example.com,".into());
    reviewed.push("ui/js/editor/format.js: https://".into());
    reviewed
        .push("ui/js/shell/settings.js: https://github.com/uguryagmur/vocalink/releases".into());
    reviewed.extend(services.map(|url| format!("src/web/settings.rs: {url}")));
    downloads.sort();
    reviewed.sort();
    assert_eq!(downloads, reviewed);
}

/// Who may ask to talk to a host. Each asks the switch for one thing the user
/// started.
#[test]
fn only_reviewed_code_asks_for_a_permit() {
    let reviewed = [
        "src/web/assistant.rs",
        "src/web/models.rs",
        "src/web/speech.rs",
    ];
    for (name, text) in &sources("src", ".rs") {
        assert!(
            !shipped(text).contains(".permit(") || reviewed.contains(&name.as_str()),
            "{name} asks for a permit"
        );
    }
}

/// macOS 27 kills a process that asks for one of Apple's named profiles, which
/// stopped every dictation. The rule has to be given as profile text.
#[test]
fn no_named_sandbox_profile_is_used() {
    let mut files = sources("src", ".rs");
    files.extend(sources("llm/src", ".rs"));
    files.extend(sources("mac", ".sh"));
    for (name, text) in &files {
        // Comments may name them to explain why not.
        let code: String = text
            .lines()
            .filter(|l| !l.trim_start().starts_with("//"))
            .collect();
        for profile in [
            "\"no-network\"",
            "\"no-internet\"",
            "\"no-write\"",
            "\"no-write-except-temporary\"",
            "\"pure-computation\"",
            "sandbox-exec -n",
        ] {
            assert!(!code.contains(profile), "{name} uses {profile}");
        }
    }
    let sandbox = &files.iter().find(|(n, _)| n == "src/sandbox.rs").unwrap().1;
    assert!(sandbox.contains("sandbox_init(profile.as_ptr(), 0,"));
}

#[test]
fn nothing_else_uses_the_network() {
    let mut files = sources("src", ".rs");
    files.extend(sources("llm/src", ".rs"));
    for (name, text) in &files {
        let code = shipped(text);
        for word in [
            "ureq",
            "reqwest",
            "hyper::",
            "TcpStream",
            "UdpSocket",
            "TcpListener",
            "to_socket_addrs",
            "libc::socket",
            "libc::connect",
            "\"curl\"",
            "\"wget\"",
        ] {
            let allowed: &[&str] = match word {
                // The one door: every connection needs a permit.
                "ureq" => &["src/net.rs"],
                "TcpStream" => &[
                    "src/main.rs",
                    "src/single.rs",
                    "src/sandbox.rs",
                    "src/sandbox/windows.rs",
                ],
                "UdpSocket" => &["src/sandbox.rs", "src/sandbox/windows.rs"],
                // On Windows the helper's own proof: something to be refused.
                "TcpListener" => &["src/main.rs", "src/sandbox/windows.rs"],
                // Where every connection of a permit is checked.
                // The second is the helper's own proof: a name that must not be looked up.
                "to_socket_addrs" => &["src/net.rs", "src/sandbox.rs"],
                _ => &[],
            };
            assert!(
                !code.contains(word) || allowed.contains(&name.as_str()),
                "{name} uses {word}"
            );
        }
        // The server connects to and listens on this computer only.
        let listed = ["src/main.rs", "src/single.rs", "src/sandbox/windows.rs"];
        if listed.contains(&name.as_str()) {
            for call in ["TcpStream::connect", "TcpListener::bind"] {
                for (at, _) in code.match_indices(call) {
                    let rest = &code[at + call.len()..];
                    assert!(
                        rest.starts_with("((\"127.0.0.1\"")
                            || rest.starts_with("_timeout(&([127, 0, 0, 1]")
                            || rest.starts_with("(\"127.0.0.1:0\")"),
                        "{call} in {name}"
                    );
                }
            }
        }
    }
}

/// A new dependency could bring its own network code: look at it, then list it.
#[test]
fn no_unreviewed_dependency() {
    let known = [
        "anyhow",
        "axum",
        "tokio",
        "serde",
        "serde_json",
        "hound",
        "zip",
        "roxmltree",
        "similar",
        "ureq",
        "sha2",
        "transcribe-cpp",
        "wry",
        "tao",
        "muda",
        // macOS and Windows: the system's own open and save panels.
        "rfd",
        // Windows: the web view's environment, which wry would else make; the
        // same crate that wry is built on.
        "webview2-com",
        // Linux window: the toolkit under wry and tao, for the microphone and
        // the file dialogs.
        "gtk",
        "webkit2gtk",
        // Build only: puts the icon into the Windows program.
        "embed-resource",
        // Windows: the system's own functions (voices, app container).
        "windows",
        "windows-sys",
        "libc",
        "seccompiler",
        "llama-cpp-2",
    ];
    for manifest in ["Cargo.toml", "llm/Cargo.toml"] {
        let text = std::fs::read_to_string(root().join(manifest)).unwrap();
        let mut dependencies = false;
        for line in text.lines() {
            if line.starts_with('[') {
                dependencies = line.ends_with("dependencies]");
                assert!(
                    !line.contains("dependencies."),
                    "{manifest}: unreviewed table {line}"
                );
            } else if dependencies && !line.starts_with('#') {
                if let Some((name, _)) = line.split_once('=') {
                    let name = name.trim();
                    assert!(known.contains(&name), "{manifest}: new dependency {name}");
                }
            }
        }
    }
}

#[test]
fn only_the_download_route_starts_a_download() {
    let mut calls = Vec::new();
    for (name, text) in &sources("src", ".rs") {
        let code = shipped(text);
        calls.extend(
            code.match_indices(".download(")
                .map(|(at, _)| (name.clone(), code[..at].to_string())),
        );
    }
    assert_eq!(calls.len(), 1, "one caller of download()");
    let (name, before) = &calls[0];
    assert_eq!(name, "src/web/models.rs");
    let function = &before[before.rfind("async fn ").unwrap()..];
    assert!(function.starts_with("async fn download_model("));
    let web = std::fs::read_to_string(root().join("src/web/models.rs")).unwrap();
    assert_eq!(web.matches("download_model").count(), 2);
    assert!(web.contains("post(download_model)"));
    // It asks the network switch first.
    let permit = function.find("app.net.permit(HOST,").unwrap();
    assert!(function[..permit].matches(".await").count() == 0);
}

#[test]
fn the_page_loads_nothing_from_outside() {
    let mut files = page(".js");
    files.extend(page(".html"));
    files.extend(page(".css"));
    for (name, text) in &files {
        for word in [
            "XMLHttpRequest",
            "WebSocket",
            "EventSource",
            "sendBeacon",
            "RTCPeerConnection",
            "location.href",
            "location.assign",
            "location.replace",
            "importScripts",
            "@import",
            "\"//",
            "'//",
            "`//",
            "url(//",
        ] {
            assert!(!text.contains(word), "{name} contains {word}");
        }
        // A link of the user's text, after a click and naming who sees the address.
        let links = usize::from(name == "ui/js/actions/base.js");
        assert_eq!(text.matches("window.open(").count(), links, "{name}");
        for attribute in ["src=\"", "href=\""] {
            for (at, _) in text.match_indices(attribute) {
                let value = &text[at + attribute.len()..];
                assert!(value.starts_with('/'), "{name}: {attribute}{value:.40}");
            }
        }
        // The page asks the server in one place, and only by path.
        let fetches = usize::from(name == "ui/js/core/api.js");
        assert_eq!(text.matches("fetch(").count(), fetches, "{name}");
        for (at, _) in text.match_indices("api(") {
            let argument = &text[at + 4..];
            assert!(
                text[..at].ends_with("function ")
                    || argument.starts_with("\"/api/")
                    || argument.starts_with("`/api/"),
                "{name}: api({argument:.40}"
            );
        }
    }
}
