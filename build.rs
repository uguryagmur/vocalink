//! Lists every file in `ui/`, so that the program carries its own page and a
//! new file needs no entry anywhere.

// A build that cannot go on stops here.
#![allow(clippy::unwrap_used)]

use std::{fmt::Write as _, fs, path::Path};

fn walk(dir: &Path, out: &mut Vec<String>) {
    for entry in fs::read_dir(dir).unwrap() {
        let path = entry.unwrap().path();
        if path.is_dir() {
            walk(&path, out);
        } else {
            out.push(path.to_str().unwrap().replace('\\', "/"));
        }
    }
}

/// The icon and the version that Windows shows for the program.
fn windows_resource() {
    println!("cargo:rerun-if-changed=windows/vocalink.rc");
    println!("cargo:rerun-if-changed=windows/vocalink.ico");
    let version = std::env::var("CARGO_PKG_VERSION").unwrap();
    let numbers = format!("VERSION_NUMBERS={},0", version.replace('.', ","));
    let text = format!("VERSION_TEXT=\"{version}\"");
    embed_resource::compile_for("windows/vocalink.rc", ["vocalink"], [numbers, text])
        .manifest_optional()
        .unwrap();
}

fn main() {
    if std::env::var("CARGO_CFG_TARGET_OS").unwrap() == "windows" {
        windows_resource();
    }
    println!("cargo:rerun-if-changed=ui");
    let mut files = Vec::new();
    walk(Path::new("ui"), &mut files);
    files.sort();
    let mut code = String::from("pub static ASSETS: &[(&str, &str, &[u8])] = &[\n");
    for file in &files {
        let mime = match file.rsplit('.').next().unwrap() {
            "html" => "text/html; charset=utf-8",
            "css" => "text/css; charset=utf-8",
            "js" => "text/javascript; charset=utf-8",
            "svg" => "image/svg+xml",
            "png" => "image/png",
            "woff2" => "font/woff2",
            // Licences and notes are for people reading the source.
            _ => continue,
        };
        let url = &file[2..];
        writeln!(
            code,
            "    ({url:?}, {mime:?}, include_bytes!(concat!(env!(\"CARGO_MANIFEST_DIR\"), \"/{file}\"))),"
        )
        .unwrap();
    }
    code.push_str("];\n");
    let out = std::env::var("OUT_DIR").unwrap();
    fs::write(Path::new(&out).join("assets.rs"), code).unwrap();
}
