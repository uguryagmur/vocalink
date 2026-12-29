//! Nothing she writes or says can leave the computer. `tests/README.md` says
//! what each of these proves. Run with `--nocapture` to see what was skipped.

mod common;

#[path = "security/code.rs"]
mod code;
// The whole use of the program is watched on Linux only.
#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
#[path = "security/flow.rs"]
mod flow;
#[path = "security/keys.rs"]
mod keys;
#[cfg(target_os = "linux")]
#[path = "security/watch.rs"]
mod watch;

use common::*;
use flow::App;
use std::{path::Path, process::Command};

/// Set for the copy of this test that runs without any network.
#[cfg(target_os = "linux")]
const INSIDE: &str = "VOCALINK_TEST_NETNS";

#[cfg(target_os = "linux")]
fn succeeds(program: &str, args: &[&str]) -> bool {
    Command::new(program)
        .args(args)
        .output()
        .is_ok_and(|o| o.status.success())
}

/// `program`, to run where only loopback exists, if the system allows that: a
/// broken network cut then still sends nothing anywhere.
#[cfg(target_os = "linux")]
fn contained(program: &Path, args: &[&str]) -> std::process::Output {
    command(program, args).output().unwrap()
}

fn command(program: &Path, args: &[&str]) -> Command {
    #[cfg(target_os = "linux")]
    if succeeds("unshare", &["-rn", "true"]) {
        let mut command = Command::new("unshare");
        command.arg("-rn").arg(program).args(args);
        return command;
    }
    let mut command = Command::new(program);
    command.args(args);
    command
}

/// Tests that load models take turns: side by side on a few cores, none of them
/// is answered in time.
#[cfg(target_os = "linux")]
fn one_at_a_time() -> std::sync::MutexGuard<'static, ()> {
    static TURN: std::sync::Mutex<()> = std::sync::Mutex::new(());
    TURN.lock().unwrap_or_else(|e| e.into_inner())
}

#[test]
fn both_ai_helpers_are_shut_in() {
    let judge = Path::new(BIN).with_file_name("vocalink-assistant");
    let speech: (&Path, &[&str]) = (Path::new(BIN), &["stt-worker", "--probe"]);
    let mut helpers = vec![speech];
    if judge.is_file() {
        helpers.push((&judge, &["--probe"]));
    } else {
        eprintln!("SKIPPED the judge probe: {} is not built", judge.display());
    }
    // The probes also refuse a name lookup, which says something only where one
    // works outside.
    if std::net::ToSocketAddrs::to_socket_addrs(&("example.com", 443)).is_err() {
        eprintln!("SKIPPED not proven that no name is looked up: this computer cannot look one up");
    }
    // A stand-in home folder with a data folder, for the probes to be refused.
    let home = Temp::new();
    let text = home.0.join("VocalInk/text.json");
    std::fs::create_dir_all(text.parent().unwrap()).unwrap();
    std::fs::write(&text, "The secret chapter.").unwrap();
    // Also when it is not the usual folder but the one of `--data`, which the
    // assistant is told; the speech helper is told where the recordings are.
    let elsewhere = home.0.join("elsewhere/text.json");
    std::fs::create_dir_all(home.0.join("elsewhere/audio")).unwrap();
    std::fs::write(&elsewhere, "The secret chapter.").unwrap();
    let cases = helpers.iter().flat_map(|h| [(h, &text), (h, &elsewhere)]);
    for ((program, args), text) in cases {
        let folder = text.parent().unwrap();
        let mut command = command(program, args);
        command
            .env("HOME", &home.0)
            .env("USERPROFILE", &home.0)
            .env("VOCALINK_PROBE", text);
        if text == &elsewhere {
            match args.contains(&"stt-worker") {
                true => command.env("VOCALINK_RECORDINGS", folder.join("audio")),
                false => command.env("VOCALINK_DATA", folder),
            };
        }
        let out = command.output().unwrap();
        assert!(
            out.status.success() && String::from_utf8_lossy(&out.stdout).trim() == "blocked",
            "{} is not shut in: {}{}",
            program.display(),
            String::from_utf8_lossy(&out.stdout),
            String::from_utf8_lossy(&out.stderr)
        );
    }
}

/// The converter reads whatever file the user was sent: shut in, it has no
/// network, finds no texts and writes only in its scratch folder.
#[cfg(target_os = "linux")]
#[test]
fn a_converter_stays_in_its_scratch_folder() {
    use vocalink::worker::offline_command_in;
    if vocalink::sandbox::linux::version() == 0 {
        eprintln!("SKIPPED the shut-in converter: this Linux has no Landlock");
        return;
    }
    let dir = Temp::new();
    let (scratch, data) = (dir.0.join("scratch"), dir.0.join("data"));
    std::fs::create_dir_all(&scratch).unwrap();
    std::fs::create_dir_all(&data).unwrap();
    std::fs::write(data.join("text.json"), "secret").unwrap();
    let sh = |script: &str| {
        let out = offline_command_in("sh", &scratch)
            .args(["-c", script, "sh"])
            .args([&scratch, &dir.0])
            .output()
            .unwrap();
        out.status.success()
    };
    assert!(sh(
        r#"echo x > "$1/in" && echo x > "$HOME/a" && echo x > "$TMPDIR/b""#
    ));
    assert!(sh(
        r#"case "$HOME,$TMPDIR" in "$1"/*,"$1"/*) ;; *) false ;; esac"#
    ));
    assert!(!sh(r#"echo x > "$2/beside""#));
    assert!(!sh(r#"cat "$2/data/text.json""#));
    assert!(!dir.0.join("beside").exists());
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    let connect = format!("exec 3<>/dev/tcp/127.0.0.1/{port}");
    let bash = offline_command_in("bash", &scratch)
        .args(["-c", &connect])
        .output()
        .unwrap();
    assert!(!bash.status.success());

    // A real conversion, shut in.
    let Some(soffice) =
        vocalink::worker::program("soffice").or_else(|| vocalink::worker::program("libreoffice"))
    else {
        eprintln!("SKIPPED a shut-in conversion: LibreOffice is missing");
        return;
    };
    std::fs::write(scratch.join("in.html"), "<p>The secret chapter.</p>").unwrap();
    let convert = |from: &str, to: &str| {
        let mut profile = std::ffi::OsString::from("-env:UserInstallation=file://");
        profile.push(scratch.join("profile"));
        let status = offline_command_in(&soffice, &scratch)
            .arg(profile)
            .args(["--headless", "--norestore", "--convert-to", to, "--outdir"])
            .arg(&scratch)
            .arg(scratch.join(from))
            .status()
            .unwrap();
        assert!(status.success(), "{status}");
    };
    convert("in.html", "odt:writer8");
    convert("in.odt", "docx:MS Word 2007 XML");
    let made = std::fs::read(scratch.join("in.docx")).unwrap();
    assert!(made.starts_with(b"PK"));
    // It ran shut in, not with the limits it would fall back to.
    let inside = offline_command_in(&soffice, &scratch);
    assert!(inside
        .get_envs()
        .any(|(name, value)| name == "HOME" && value.is_some_and(|v| !v.is_empty())));
}

#[test]
fn the_page_may_only_talk_to_this_program() {
    let app = App::start(&[]);
    for path in ["/", "/js/main.js", "/js/voice/recorder.js", "/api/engines"] {
        let head = app.request("GET", path, b"").head;
        let policy = head
            .lines()
            .find_map(|l| l.strip_prefix("content-security-policy: "))
            .unwrap_or_else(|| panic!("{path} has no policy"));
        assert!(policy.starts_with("default-src 'self';"), "{policy}");
        assert!(policy.contains("form-action 'self'"), "{policy}");
        for word in policy.split([' ', ';']).filter(|w| !w.is_empty()) {
            let local = [
                "'self'",
                "'none'",
                "'unsafe-inline'",
                "data:",
                "blob:",
                "default-src",
                "style-src",
                "media-src",
                "img-src",
                "object-src",
                "base-uri",
                "form-action",
                "frame-ancestors",
                "connect-src",
                "script-src",
            ];
            assert!(local.contains(&word), "{path}: {word} in {policy}");
        }
    }
}

/// `localhost` is `::1` to a browser first, where another program can listen:
/// the app is opened at the address it listens on, and nowhere else.
#[test]
fn the_page_is_opened_at_the_address_the_program_has_to_itself() {
    let app = App::start(&[]);
    let port = app.port;
    let secret = app.cookie.rsplit('=').next().unwrap();
    let get = |host: &str, path: &str| {
        let host = format!("Host: {host}:{port}");
        send(port, "GET", path, &[&host], b"")
    };
    for path in [format!("/?k={secret}"), "/js/main.js".into()] {
        let away = get("localhost", &path);
        assert_eq!(away.status, 307, "{path}");
        let head = away.head.to_lowercase();
        assert!(
            head.contains(&format!("location: http://127.0.0.1:{port}/\r\n")),
            "{head}"
        );
        assert!(
            !head.contains("set-cookie") && !head.contains(secret),
            "{head}"
        );
    }
    let page = get("127.0.0.1", &format!("/?k={secret}"));
    assert_eq!(page.status, 303);
    let head = page.head.to_lowercase();
    assert!(head.contains(&format!("location: /#s={secret}")) && !head.contains("set-cookie"));
}

/// The watcher itself: an open socket to anywhere else is noticed.
#[cfg(target_os = "linux")]
#[test]
fn the_socket_watcher_sees_an_open_door() {
    // Bound only: nothing is sent.
    let _open = std::net::UdpSocket::bind("0.0.0.0:0").unwrap();
    let mut seen = watch::Seen::default();
    watch::sample(std::process::id(), &mut seen);
    assert!(
        seen.outside.iter().any(|s| s.starts_with("udp 0.0.0.0")),
        "{:?}",
        seen.outside
    );
}

#[cfg(target_os = "linux")]
#[test]
fn the_running_app_holds_no_socket_to_outside() {
    let _turn = one_at_a_time();
    let app = App::start(&[]);
    let watch = watch::Watch::start(app.child.id());
    let mut helpers = std::collections::BTreeSet::new();
    let done = flow::full_flow(&app, &mut |done| {
        let mut running = Vec::new();
        for pid in watch::tree(app.child.id()) {
            let line = watch::command_line(pid);
            for helper in ["stt-worker", "vocalink-assistant"] {
                if line.contains(helper) {
                    assert!(watch::filtered(pid), "no network filter on {line}");
                    running.push(helper);
                }
            }
        }
        assert!(running.contains(&"stt-worker"), "no speech helper");
        assert!(
            !done.judge || running.contains(&"vocalink-assistant"),
            "the command helper was never started"
        );
        helpers.extend(running);
    });
    let seen = watch.finish();
    assert!(seen.outside.is_empty(), "{:#?}", seen.outside);
    assert!(
        !seen.local.is_empty() && seen.samples > 10,
        "nothing was watched"
    );
    eprintln!(
        "watched: {} samples, filtered helpers {helpers:?}, {} local sockets, {} processes; \
         speech model used: {}, command model used: {}",
        seen.samples,
        seen.local.len(),
        seen.processes.len(),
        done.speech,
        done.judge
    );
}

#[cfg(target_os = "linux")]
#[test]
fn everything_works_in_a_network_with_only_loopback() {
    let _turn = one_at_a_time();
    if std::env::var_os(INSIDE).is_some() {
        let interfaces = std::fs::read_to_string("/proc/net/dev").unwrap();
        let names: Vec<&str> = interfaces
            .lines()
            .filter_map(|l| Some(l.split_once(':')?.0.trim()))
            .collect();
        assert_eq!(names, ["lo"]);
        flow::full_flow(&App::start(&[]), &mut |_| {});
        eprintln!("the full flow ran with only loopback");
        return;
    }
    if !succeeds("unshare", &["-rn", "ip", "link", "set", "lo", "up"]) {
        eprintln!("SKIPPED the run without network: `unshare -rn` is not permitted here");
        return;
    }
    let out = Command::new("unshare")
        .args(["-rn", "sh", "-c", "ip link set lo up && exec \"$@\"", "sh"])
        .arg(std::env::current_exe().unwrap())
        .args([
            "--exact",
            "everything_works_in_a_network_with_only_loopback",
            "--nocapture",
        ])
        .env(INSIDE, "1")
        .output()
        .unwrap();
    let said = String::from_utf8_lossy(&out.stderr);
    assert!(
        out.status.success() && said.contains("the full flow ran"),
        "{}{said}",
        String::from_utf8_lossy(&out.stdout)
    );
    eprint!("{said}");
}

/// The lines of an strace log that reach for something outside this computer.
#[cfg(target_os = "linux")]
fn leaving(trace: &str) -> Vec<&str> {
    let outside = |line: &str| {
        line.match_indices("sa_family=").any(|(at, m)| {
            let rest = &line[at + m.len()..];
            let family: String = rest
                .chars()
                .take_while(|c| c.is_ascii_uppercase() || c.is_ascii_digit() || *c == '_')
                .collect();
            let marker = match family.as_str() {
                "AF_UNIX" | "AF_LOCAL" | "AF_NETLINK" | "AF_UNSPEC" => return false,
                "AF_INET" => "inet_addr(\"",
                "AF_INET6" => "inet_pton(AF_INET6, \"",
                _ => return true,
            };
            // An address that cannot be read counts as outside.
            !rest.split_once(marker).is_some_and(|(_, address)| {
                ["127.", "::1\"", "::ffff:127."]
                    .iter()
                    .any(|local| address.starts_with(local))
            })
        })
    };
    trace.lines().filter(|l| outside(l)).collect()
}

#[cfg(target_os = "linux")]
#[test]
fn strace_lines_are_read_correctly() {
    let local = r#"1 connect(3, {sa_family=AF_INET, sin_port=htons(80), sin_addr=inet_addr("127.0.0.1")}, 16) = 0
2 connect(4, {sa_family=AF_UNIX, sun_path="/run/nscd"}, 110) = -1 ENOENT
3 connect(5, {sa_family=AF_INET6, sin6_port=htons(9), sin6_flowinfo=htonl(0), inet_pton(AF_INET6, "::1", &sin6_addr)}, 28) = 0
4 sendto(5, ""..., 5, MSG_NOSIGNAL, NULL, 0) = 5"#;
    assert_eq!(leaving(local), [""; 0]);
    let away = r#"1 connect(3, {sa_family=AF_INET, sin_port=htons(443), sin_addr=inet_addr("1.1.1.1")}, 16) = -1 EACCES
2 sendmsg(4, {msg_name={sa_family=AF_INET6, sin6_port=htons(53), sin6_flowinfo=htonl(0), inet_pton(AF_INET6, "2001:db8::1", &sin6_addr)}}, 0) = 1
3 connect(5, {sa_family=AF_PACKET}, 20) = 0"#;
    assert_eq!(leaving(away).len(), 3);
}

#[cfg(target_os = "linux")]
#[test]
fn strace_sees_only_local_connections() {
    let _turn = one_at_a_time();
    const CALLS: &str = "trace=execve,connect,sendto,sendmsg,sendmmsg";
    if !succeeds("strace", &["-f", "-o", "/dev/null", "true"]) {
        eprintln!("SKIPPED strace: it is not installed or may not trace here");
        return;
    }
    let logs = Temp::new();
    let log = logs.0.join("trace");
    let path = log.to_str().unwrap();
    let wrapper = ["strace", "-f", "-qq", "-s", "0", "-e", CALLS, "-o", path];

    // First, that it would see an attempt. Connecting a UDP socket sends
    // nothing, and 192.0.2.1 is an address reserved for examples.
    let mut args = wrapper[1..].to_vec();
    args.extend(["bash", "-c", "exec 3<>/dev/udp/192.0.2.1/9"]);
    contained(Path::new("strace"), &args);
    let attempt = std::fs::read_to_string(&log).unwrap();
    assert!(!leaving(&attempt).is_empty(), "strace missed: {attempt}");

    let mut app = App::start(&wrapper);
    let done = flow::full_flow(&app, &mut |_| {});
    app.request("POST", "/api/quit", b"");
    // strace ends when the program and its helpers have.
    app.child.wait().unwrap();
    let trace = std::fs::read_to_string(&log).unwrap();
    // The whole tree was followed: the program and the speech helper it started.
    let started = format!("execve(\"{BIN}\"");
    assert!(trace.matches(&started).count() >= 2, "{trace}");
    assert!(leaving(&trace).is_empty(), "{:#?}", leaving(&trace));
    eprintln!(
        "strace: {} lines, no connect or send to outside; speech model used: {}, command model used: {}",
        trace.lines().count(),
        done.speech,
        done.judge
    );
}
