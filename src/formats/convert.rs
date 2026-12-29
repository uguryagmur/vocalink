//! Formats another program knows: it turns them into Word files and back, and
//! `docx.rs` does the rest. On a Mac that program is `textutil`, which comes
//! with it; elsewhere LibreOffice. Both work offline, on a private copy, with a
//! time limit.

use super::{docx, looks, markdown, Format, Opened, Saved};
use crate::{doc::Doc, doc::Mode, store::now_ms, worker};
use anyhow::{bail, Context, Result};
use std::{
    fs,
    io::{Cursor, Read as _, Write as _},
    path::{Path, PathBuf},
    process::Stdio,
    sync::atomic::{AtomicU64, Ordering},
    time::{Duration, Instant},
};
use zip::{write::SimpleFileOptions, ZipArchive, ZipWriter};

/// Starting LibreOffice on a slow computer and reading a long book, with room.
const LIMIT: Duration = Duration::from_secs(180);

macro_rules! converted {
    ($id:literal, $name:literal, $extensions:expr) => {
        Format {
            id: $id,
            name: $name,
            extensions: $extensions,
            mode: Mode::Rich,
            rich: true,
            available,
            open: |bytes, title| open($id, bytes, title),
            save: |doc, original| save($id, $name, doc, original),
        }
    };
}

pub const DOC: Format = converted!("doc", "Word 97–2004", &["doc"]);
pub const ODT: Format = converted!("odt", "OpenDocument", &["odt"]);
pub const RTF: Format = converted!("rtf", "Rich Text", &["rtf"]);
pub const HTML: Format = converted!("html", "Web page", &["html", "htm"]);

const TEXTUTIL: &str = "/usr/bin/textutil";
/// textutil knows no named styles, so headings would come back as normal text.
const DROPS_STYLES: bool = cfg!(target_os = "macos");

fn soffice() -> Option<PathBuf> {
    worker::program("soffice").or_else(|| worker::program("libreoffice"))
}

fn available() -> Result<(), &'static str> {
    if cfg!(target_os = "macos") {
        if Path::new(TEXTUTIL).is_file() {
            return Ok(());
        }
        return Err("this Mac has no textutil, which is needed for this kind of file");
    }
    if cfg!(windows) {
        // LibreOffice is there on many computers, but could not be kept offline.
        return Err("not possible on Windows yet: save it as a Word file (.docx) first");
    }
    match soffice() {
        Some(_) => Ok(()),
        None => Err("install LibreOffice to open and save this kind of file"),
    }
}

/// LibreOffice takes anything it does not know for plain text, so a file has to
/// look like what its name says. Word's `.doc` is often one of the others.
fn looks_right(format: &str, bytes: &[u8]) -> bool {
    let word = bytes.starts_with(b"\xd0\xcf\x11\xe0");
    let rtf = bytes.starts_with(b"{\\rtf");
    let zip = bytes.starts_with(b"PK");
    match format {
        "doc" => word || rtf || zip,
        "odt" => zip,
        "rtf" => rtf,
        _ => bytes.is_empty() || (bytes.contains(&b'<') && !bytes.contains(&0)),
    }
}

fn open(format: &str, bytes: &[u8], title: &str) -> Result<Opened> {
    if !looks_right(format, bytes) {
        bail!("this file is damaged or is not what its name says");
    }
    let (mut doc, notes) = docx::read(&to_word(bytes, format)?, title)?;
    if DROPS_STYLES {
        doc = looks::recognised(doc);
    }
    Ok(Opened { doc, notes })
}

fn save(format: &str, name: &str, doc: &Doc, original: Option<&[u8]>) -> Result<Saved> {
    // Building on the old file keeps what the editor does not show.
    let base = original
        .filter(|bytes| !bytes.is_empty())
        .map(|bytes| to_word(bytes, format))
        .transpose()?;
    let mut doc = markdown::as_rich(doc).into_owned();
    if DROPS_STYLES {
        doc = looks::spelled_out(doc);
    }
    let (word, mut notes) = docx::write(&doc, base.as_deref())?;
    notes.push(format!(
        "Saved as {name}. Some layout, footnotes or pictures may be lost."
    ));
    Ok(Saved {
        bytes: convert(&word, "docx", format)?,
        notes,
    })
}

fn to_word(bytes: &[u8], format: &str) -> Result<Vec<u8>> {
    let word = convert(bytes, format, "docx")?;
    match format {
        "html" if !cfg!(target_os = "macos") => scripts(&word),
        _ => Ok(word),
    }
}

/// LibreOffice reads `<sub>` and `<sup>` of a web page as smaller text that is
/// moved down or up. Word's own way of saying it is put in its place.
fn scripts(word: &[u8]) -> Result<Vec<u8>> {
    let mut zip = ZipArchive::new(Cursor::new(word))?;
    let mut out = ZipWriter::new(Cursor::new(Vec::new()));
    for i in 0..zip.len() {
        let file = zip.by_index_raw(i)?;
        if file.name()? != "word/document.xml" {
            out.raw_copy_file(file)?;
            continue;
        }
        drop(file);
        let mut xml = String::new();
        zip.by_index(i)?.take(64 << 20).read_to_string(&mut xml)?;
        out.start_file("word/document.xml", SimpleFileOptions::default())?;
        out.write_all(as_scripts(&xml).as_bytes())?;
    }
    Ok(out.finish()?.into_inner())
}

fn as_scripts(xml: &str) -> String {
    let mut parts = xml.split(r#"<w:position w:val=""#);
    let mut out = parts.next().unwrap_or_default().to_string();
    for part in parts {
        let moved = part.split_once(r#""/>"#).and_then(|(by, rest)| {
            let by: i32 = by.parse().ok().filter(|&n| n != 0)?;
            // The smaller size that came with it goes, too.
            let mut rest = rest;
            for size in [r#"<w:sz w:val=""#, r#"<w:szCs w:val=""#] {
                if let Some(after) = rest.strip_prefix(size) {
                    rest = after.split_once("/>")?.1;
                }
            }
            Some((if by < 0 { "subscript" } else { "superscript" }, rest))
        });
        match moved {
            Some((script, rest)) => {
                out.push_str(&format!(r#"<w:vertAlign w:val="{script}"/>{rest}"#));
            }
            None => {
                out.push_str(r#"<w:position w:val=""#);
                out.push_str(part);
            }
        }
    }
    out
}

/// A folder only the user can read, removed with the manuscript in it.
struct Scratch(PathBuf);

impl Scratch {
    fn new() -> Result<Scratch> {
        static SEQ: AtomicU64 = AtomicU64::new(0);
        let dir = std::env::temp_dir().join(format!(
            "vocalink-convert-{}-{}-{}",
            std::process::id(),
            now_ms(),
            SEQ.fetch_add(1, Ordering::Relaxed)
        ));
        #[cfg_attr(not(unix), allow(unused_mut))]
        let mut builder = fs::DirBuilder::new();
        #[cfg(unix)]
        std::os::unix::fs::DirBuilderExt::mode(&mut builder, 0o700);
        builder.create(&dir)?;
        Ok(Scratch(dir))
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn file_url(path: &Path) -> String {
    let mut url = String::from("file://");
    for &b in path.as_os_str().as_encoded_bytes() {
        if b.is_ascii_alphanumeric() || b"/-_.".contains(&b) {
            url.push(char::from(b));
        } else {
            url.push_str(&format!("%{b:02X}"));
        }
    }
    url
}

fn convert(bytes: &[u8], from: &str, to: &str) -> Result<Vec<u8>> {
    if let Err(why) = available() {
        bail!("{why}");
    }
    let scratch = Scratch::new()?;
    let input = scratch.0.join(format!("in.{from}"));
    fs::File::create_new(&input)?.write_all(bytes)?;
    let out = scratch.0.join("out");
    fs::create_dir(&out)?;
    let output = out.join(format!("in.{to}"));

    let mut command;
    if cfg!(target_os = "macos") {
        command = worker::offline_command_in(TEXTUTIL, &scratch.0);
        command
            .args(["-convert", to, "-format", from, "-noload", "-output"])
            .arg(&output);
    } else {
        let office = soffice().context("LibreOffice is missing")?;
        command = worker::offline_command_in(office, &scratch.0);
        let profile = file_url(&scratch.0.join("profile"));
        command
            .arg(format!("-env:UserInstallation={profile}"))
            .args(["--headless", "--norestore"]);
        if from == "html" {
            command.arg("--infilter=HTML (StarWriter)");
        }
        let filter = match to {
            "docx" => "docx:MS Word 2007 XML",
            "doc" => "doc:MS Word 97",
            "rtf" => "rtf:Rich Text Format",
            "odt" => "odt:writer8",
            _ => "html:HTML (StarWriter):EmbedImages",
        };
        command.args(["--convert-to", filter, "--outdir"]).arg(&out);
    }
    command
        .arg(&input)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    run(command).context("the file could not be converted")?;
    fs::read(&output).context("the file could not be converted; it may be damaged")
}

fn run(mut command: std::process::Command) -> Result<()> {
    // `soffice` is a script that starts the real program: the time limit has to
    // end both, so they get a group of their own.
    #[cfg(target_os = "linux")]
    std::os::unix::process::CommandExt::process_group(&mut command, 0);
    let mut child = command.spawn()?;
    let start = Instant::now();
    loop {
        if let Some(status) = child.try_wait()? {
            anyhow::ensure!(status.success(), "the converter failed ({status})");
            return Ok(());
        }
        if start.elapsed() > LIMIT {
            #[cfg(target_os = "linux")]
            // SAFETY: `kill` takes no pointers; the group is our child's.
            unsafe {
                libc::kill(-(child.id() as i32), libc::SIGKILL);
            }
            let _ = child.kill();
            let _ = child.wait();
            bail!("the converter took too long");
        }
        std::thread::sleep(Duration::from_millis(20));
    }
}
