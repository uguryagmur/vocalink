//! Who may ask, how recordings are kept, and how the program ends. No model is
//! loaded.

mod common;

use common::*;
use serde_json::{json, Value};
#[cfg(unix)]
use std::{
    path::PathBuf,
    time::{Duration, Instant},
};

fn secret(server: &Server) -> String {
    server.cookie.rsplit('=').next().unwrap().to_string()
}

/// A request with these headers besides the host's.
fn with(server: &Server, method: &str, path: &str, headers: &[&str], body: &[u8]) -> Response {
    let host = format!("Host: 127.0.0.1:{}", server.port);
    let mut all = vec![host.as_str()];
    all.extend_from_slice(headers);
    send(server.port, method, path, &all, body)
}

/// A request as the page makes it.
fn ask(server: &Server, method: &str, path: &str, body: &[u8]) -> Response {
    let secret = format!("x-vocalink: {}", secret(server));
    let mut headers = vec![secret.as_str()];
    if matches!(body.first(), Some(b'{' | b'[')) {
        headers.push("Content-Type: application/json");
    }
    with(server, method, path, &headers, body)
}

fn new_doc(server: &Server) -> String {
    let r = ask(
        server,
        "POST",
        "/api/docs",
        br#"{"title":"Book","blocks":[]}"#,
    );
    r.json()["id"].as_str().unwrap().to_string()
}

#[test]
fn only_the_secret_in_a_header_opens_the_api() {
    let server = Server::start();
    let secret = secret(&server);
    let cookie = format!("Cookie: vocalink-{}={secret}", server.port);
    for headers in [
        vec![],
        vec![cookie.as_str(), "x-vocalink: 1"],
        vec!["x-vocalink: 1"],
    ] {
        let r = with(&server, "GET", "/api/docs", &headers, b"");
        assert_eq!(r.status, 403, "{headers:?}");
        assert!(r.head.contains("cache-control: no-store"), "{}", r.head);
    }
    let page = with(&server, "GET", &format!("/?k={secret}"), &[], b"");
    assert_eq!(page.status, 303);
    assert!(
        page.head.contains(&format!("location: /#s={secret}")),
        "{}",
        page.head
    );
    assert!(!page.head.contains("set-cookie"));
    for (path, api) in [("/api/docs", true), ("/js/main.js", false), ("/", false)] {
        let r = ask(&server, "GET", path, b"");
        assert_eq!(r.status, 200, "{path}");
        for header in [
            "x-content-type-options: nosniff",
            "cross-origin-resource-policy: same-origin",
            "referrer-policy: no-referrer",
        ] {
            assert!(r.head.contains(header), "{path}: {header}");
        }
        assert_eq!(r.head.contains("cache-control: no-store"), api, "{path}");
    }
    // Another website may send the user here, but not load anything.
    let site = "Sec-Fetch-Site: cross-site";
    let image = [site, "Sec-Fetch-Mode: no-cors", "Sec-Fetch-Dest: image"];
    assert_eq!(with(&server, "GET", "/icon.png", &image, b"").status, 403);
    let frame = [site, "Sec-Fetch-Mode: navigate", "Sec-Fetch-Dest: iframe"];
    assert_eq!(with(&server, "GET", "/", &frame, b"").status, 403);
    let visit = [site, "Sec-Fetch-Mode: navigate", "Sec-Fetch-Dest: document"];
    assert_eq!(with(&server, "GET", "/", &visit, b"").status, 200);
}

#[test]
fn the_page_learns_where_it_is_and_which_version() {
    let server = Server::start();
    let settings = ask(&server, "GET", "/api/settings", b"").json();
    assert_eq!(settings["window"], false, "{settings}");
    assert_eq!(settings["version"], env!("CARGO_PKG_VERSION"));
}

#[test]
fn a_recording_is_stored_first_and_looked_after() {
    let server = Server::start();
    let id = new_doc(&server);
    let store = format!("/api/docs/{id}/recordings");
    let audio = wav(&[0; 16000]);
    let r = ask(&server, "POST", &store, &audio).json();
    assert_eq!(r["stored"], true, "{r}");
    let n = r["n"].as_u64().unwrap();
    let listed = || ask(&server, "GET", "/api/recordings", b"").json();
    let one = &listed()[0];
    assert_eq!(
        (&one["doc"], &one["n"], &one["at"], &one["title"]),
        (&json!(id), &json!(n), &json!(n), &json!("Book"))
    );
    assert_eq!(
        (&one["seconds"], &one["state"]),
        (&json!(1.0), &json!("waiting"))
    );
    let sound = format!("/api/recordings/{id}/{n}");
    assert_eq!(ask(&server, "GET", &sound, b"").body, audio);

    // An error after storing says that the words are safe.
    let transcribe = format!("/api/transcribe?doc={id}&n={n}&engine=local&lang=en&model=no");
    let r = ask(&server, "POST", &transcribe, b"");
    assert_eq!((r.status, &r.json()["stored"]), (400, &json!(true)));
    assert_eq!(listed()[0]["state"], "failed");
    // One that is not there does not.
    let other = format!("/api/transcribe?doc={id}&n=1&engine=local&lang=en");
    assert_eq!(
        ask(&server, "POST", &other, b"").json()["stored"],
        Value::Null
    );

    let done = json!({ "done": [n] }).to_string();
    let r = ask(&server, "POST", &format!("{store}/done"), done.as_bytes());
    assert_eq!(r.status, 200);
    assert_eq!(listed(), json!([]));
    assert_eq!(ask(&server, "DELETE", &sound, b"").status, 200);
    assert_eq!(ask(&server, "GET", &sound, b"").status, 400);
}

#[test]
fn a_recording_that_could_not_be_stored_is_not_called_kept() {
    let server = Server::start();
    let id = new_doc(&server);
    // Something else is where the folder would be.
    std::fs::write(server.data().join("data/audio").join(&id), b"").unwrap();
    let path = format!("/api/docs/{id}/recordings");
    let r = ask(&server, "POST", &path, &wav(&[0; 16]));
    assert_eq!((r.status, &r.json()["stored"]), (400, &Value::Null));
}

/// Some file systems refuse to sync a folder; the recording is stored all the
/// same. A folder that may not be read cannot be synced either.
#[cfg(unix)]
#[test]
fn a_folder_that_cannot_be_synced_loses_no_recording() {
    use std::os::unix::fs::PermissionsExt as _;
    let server = Server::start();
    let id = new_doc(&server);
    let audio = server.data().join("data/audio");
    let folders = [audio.join(&id), audio];
    std::fs::create_dir_all(&folders[0]).unwrap();
    let allow = |mode| {
        for folder in &folders {
            std::fs::set_permissions(folder, std::fs::Permissions::from_mode(mode)).unwrap();
        }
    };
    allow(0o300);
    let path = format!("/api/docs/{id}/recordings");
    let r = ask(&server, "POST", &path, &wav(&[0; 16]));
    allow(0o700);
    assert_eq!((r.status, &r.json()["stored"]), (200, &json!(true)));
}

/// A program with `script` in the place of the named one next to it.
#[cfg(target_os = "linux")]
fn program_with(name: &str, script: &str) -> (Temp, PathBuf) {
    use std::os::unix::fs::PermissionsExt as _;
    let dir = Temp::new();
    let file = dir.0.join(name);
    std::fs::write(&file, format!("#!/bin/sh\n{script}\n")).unwrap();
    std::fs::set_permissions(&file, std::fs::Permissions::from_mode(0o700)).unwrap();
    (dir, file)
}

/// The disk fills up in the middle: nothing is left under a recording's name.
#[cfg(target_os = "linux")]
#[test]
fn half_a_recording_is_never_left_as_one() {
    let script = format!("trap '' XFSZ\nulimit -f 64\nexec '{BIN}' \"$@\"");
    let (_dir, program) = program_with("limited", &script);
    let server = Server::start_program(&program, &[]);
    let id = new_doc(&server);
    let path = format!("/api/docs/{id}/recordings");
    let r = ask(&server, "POST", &path, &wav(&[0; 100_000]));
    assert_eq!((r.status, &r.json()["stored"]), (400, &Value::Null));
    let left: Vec<_> = std::fs::read_dir(server.data().join("data/audio").join(&id))
        .unwrap()
        .collect();
    assert!(left.is_empty(), "{left:?}");
}

#[cfg(unix)]
fn ended(server: &mut Server, within: Duration) -> bool {
    let start = Instant::now();
    while start.elapsed() < within {
        if let Some(status) = server.child.try_wait().unwrap() {
            return status.success();
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    false
}

#[cfg(unix)]
#[test]
fn quit_does_not_wait_for_a_busy_assistant() {
    let dir = Temp::new();
    let program = dir.0.join("vocalink");
    // Beside the program under test, so that a link can be made.
    let beside = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join("busy");
    let _ = std::fs::remove_dir_all(&beside);
    std::fs::create_dir_all(&beside).unwrap();
    let program = beside.join(program.file_name().unwrap());
    std::fs::hard_link(BIN, &program).unwrap();
    let asked = beside.join("asked");
    let script = format!(
        "#!/bin/sh\necho '{{\"ready\":true}}'\nread -r line\n: > '{}'\nexec sleep 60",
        asked.display()
    );
    let helper = beside.join("vocalink-assistant");
    std::fs::write(&helper, script).unwrap();
    use std::os::unix::fs::PermissionsExt as _;
    std::fs::set_permissions(&helper, std::fs::Permissions::from_mode(0o700)).unwrap();

    let mut server = Server::start_program(&program, &[]);
    let spec = vocalink::models::spec("qwen3.5-4b").unwrap();
    let file = vocalink::models::Models::new(server.models()).path(spec);
    std::fs::create_dir_all(file.parent().unwrap()).unwrap();
    std::fs::File::create(&file)
        .unwrap()
        .set_len(spec.files[0].bytes)
        .unwrap();
    let (port, key) = (server.port, secret(&server));
    std::thread::spawn(move || {
        use std::io::{Read as _, Write as _};
        let body = r#"{"model":"qwen3.5-4b","tools":[{"name":"save"}]}"#;
        let mut s = std::net::TcpStream::connect(("127.0.0.1", port)).unwrap();
        write!(s, "POST /api/assistant/prepare HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nx-vocalink: {key}\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n{body}", body.len()).unwrap();
        let _ = s.read(&mut [0; 4096]);
    });
    let start = Instant::now();
    while !asked.exists() {
        assert!(start.elapsed() < Duration::from_secs(30), "never asked");
        std::thread::sleep(Duration::from_millis(20));
    }
    assert_eq!(ask(&server, "POST", "/api/quit", b"").status, 200);
    assert!(ended(&mut server, Duration::from_secs(10)));
    std::fs::remove_dir_all(beside).unwrap();
}

#[cfg(unix)]
#[test]
fn sigterm_ends_the_program_properly() {
    let mut server = Server::start();
    let pid = server.child.id().to_string();
    let kill = std::process::Command::new("kill").arg(&pid).status();
    assert!(kill.unwrap().success());
    assert!(ended(&mut server, Duration::from_secs(10)));
}

#[cfg(target_os = "linux")]
#[test]
fn no_core_dump_can_hold_the_manuscript() {
    let server = Server::start();
    let limits = std::fs::read_to_string(format!("/proc/{}/limits", server.child.id())).unwrap();
    let core = limits
        .lines()
        .find(|l| l.starts_with("Max core file size"))
        .unwrap();
    assert_eq!(
        core.split_whitespace().skip(4).take(2).collect::<Vec<_>>(),
        ["0", "0"]
    );
}

/// What goes into a log may be sent to anybody.
#[cfg(target_os = "linux")]
#[test]
fn the_key_is_not_printed_into_a_log() {
    use std::io::BufRead as _;
    let dir = Temp::new();
    let opener = dir.0.join("xdg-open");
    std::os::unix::fs::symlink("/bin/true", &opener).unwrap();
    let path = format!("{}:{}", dir.0.display(), std::env::var("PATH").unwrap());
    let mut child = std::process::Command::new(BIN)
        .args(["--browser", "--port", "0", "--data"])
        .arg(dir.0.join("data"))
        .env("PATH", path)
        .env("HOME", &dir.0)
        .stdout(std::process::Stdio::piped())
        .spawn()
        .unwrap();
    let mut line = String::new();
    std::io::BufReader::new(child.stdout.as_mut().unwrap())
        .read_line(&mut line)
        .unwrap();
    let _ = child.kill();
    let _ = child.wait();
    assert!(line.starts_with("VocalInk: http://127.0.0.1:"), "{line}");
    assert!(!line.contains("k="), "{line}");
}

/// What only Windows or a Mac can show is at least in the source.
#[test]
fn the_window_keeps_its_promises_on_every_system() {
    let native = include_str!("../src/window/native.rs");
    assert!(native.contains("set_is_custom_crash_reporting_enabled(true)"));
    assert!(native.contains("set_additional_browser_arguments(QUIET"));
    let window = include_str!("../src/window.rs");
    // Logging out on a Mac: the page saves, and nothing waits without an end.
    assert!(window.contains("native::save_before_the_end("));
    assert!(native.contains("ended.recv_timeout(LAST_MOMENT)"));
    assert!(
        !window.contains("!cfg!(target_os = \"macos\") && outside"),
        "links open on a Mac too"
    );
}
