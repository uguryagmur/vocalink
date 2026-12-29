//! Cuts a process off from the network. The AI workers call this before they
//! load a model, so nothing they hold can be sent anywhere. The operating system
//! enforces it: a library that tried to connect would simply be refused.
//!
//! The same call shuts the worker in: a model or a recording that took it over
//! finds no texts to read, nowhere to write and no program to start (Linux:
//! `sandbox/linux.rs`; macOS: the profile below; Windows: the AppContainer).
//!
//! On a Mac the rule is given as profile text. Apple's named profiles
//! ("no-network") are gone: macOS 27 kills the process that asks for one.
//!
//! Windows cannot take the network from a running process, so there the process
//! starts itself again in an AppContainer without network rights and only
//! stands by (`sandbox/windows.rs`).

#[cfg(target_os = "linux")]
#[path = "sandbox/linux.rs"]
pub mod linux;
#[cfg(windows)]
#[path = "sandbox/windows.rs"]
mod windows;
// The assistant helper includes this file and needs only the first.
#[cfg(windows)]
#[allow(unused_imports)]
pub use windows::{allow_read, cut_network, random, tie_to_us};

#[cfg(target_os = "macos")]
use anyhow::Context;
use anyhow::{bail, Result};
use std::{
    io::ErrorKind,
    net::{SocketAddr, TcpStream, ToSocketAddrs, UdpSocket},
    time::Duration,
};

/// Tells the speech worker where the recordings are: all it may read of the
/// user's besides the models.
// The app sets it; the assistant, which includes this file, has none to read.
#[cfg_attr(windows, allow(dead_code))]
pub const RECORDINGS: &str = "VOCALINK_RECORDINGS";
/// Tells the assistant's helper where the data folder is, for the rules of macOS.
#[allow(dead_code)]
pub const DATA: &str = "VOCALINK_DATA";

/// All files of a model that comes in parts ("NAME-00001-of-00002.gguf"): only
/// the first is named to the helper, which then opens the others beside it.
fn parts(first: &std::path::Path) -> Vec<std::path::PathBuf> {
    let count = || {
        let (name, count) = first.to_str()?.strip_suffix(".gguf")?.rsplit_once("-of-")?;
        let name = name.strip_suffix("-00001")?;
        Some((name, count, count.parse::<u32>().ok().filter(|n| *n <= 99)?))
    };
    match count() {
        Some((name, count, n)) => (1..=n)
            .map(|i| format!("{name}-{i:05}-of-{count}.gguf").into())
            .collect(),
        None => vec![first.into()],
    }
}

/// What a worker's command line names for it to read, links resolved: its model
/// (with all parts), or the models folder. None for `vocalink transcribe`, which
/// is the user's own command and opens what the user names.
#[cfg(any(target_os = "linux", target_os = "macos"))]
fn named(arguments: impl Iterator<Item = std::ffi::OsString>) -> Option<Vec<std::path::PathBuf>> {
    let mut arguments = arguments.peekable();
    match arguments.peek().and_then(|a| a.to_str()) {
        Some("transcribe") => return None,
        // Not a path, even if a folder here has that name.
        Some("stt-worker") => drop(arguments.next()),
        _ => {}
    }
    let mut found = Vec::new();
    for path in arguments.map(std::path::PathBuf::from) {
        if path.is_dir() {
            // What a link in the models folder leads to is read too.
            let inside = std::fs::read_dir(&path).into_iter().flatten().flatten();
            found.extend(
                inside
                    .filter(|e| e.file_type().is_ok_and(|t| t.is_symlink()))
                    .map(|e| e.path()),
            );
            found.push(path);
        } else if path.is_file() {
            found.extend(parts(&path));
        }
    }
    Some(found.iter().filter_map(|p| p.canonicalize().ok()).collect())
}

#[cfg(any(target_os = "linux", target_os = "macos"))]
fn recordings() -> Option<std::path::PathBuf> {
    std::path::PathBuf::from(std::env::var_os(RECORDINGS)?)
        .canonicalize()
        .ok()
}

/// The proof at every start, before a model is loaded: the port is closed or
/// not, the system's rule has to be what refuses the connection.
#[cfg(any(target_os = "linux", target_os = "macos"))]
fn check_cut() -> Result<()> {
    let here = SocketAddr::from(([127, 0, 0, 1], 9));
    match TcpStream::connect_timeout(&here, Duration::from_secs(1)) {
        Err(e) if e.kind() == ErrorKind::PermissionDenied => Ok(()),
        Ok(_) => bail!("networking is not switched off: a connection succeeded"),
        Err(e) => bail!("networking is not switched off: {e}"),
    }
}

/// The macOS sandbox rule for a process without network, as profile text.
#[cfg(target_os = "macos")]
pub const NO_NETWORK: &std::ffi::CStr = c"(version 1)(allow default)(deny network*)";

/// Forbids every new socket, for all threads of this process: also those to
/// services on this computer, which would look up a name, and with it send it
/// away, for whoever asks. Then closes the files, where the kernel can.
#[cfg(target_os = "linux")]
#[allow(dead_code)]
pub fn cut_network() -> Result<()> {
    forbid_sockets(false)?;
    if let Some(mut reads) = named(std::env::args_os().skip(1)) {
        use linux::Access::{Device, Read};
        reads.extend(recordings());
        let mut rules: Vec<_> = linux::SYSTEM.iter().map(|p| (p.into(), Read)).collect();
        rules.extend(reads.into_iter().map(|p| (p, Read)));
        rules.extend(["/dev/null", "/dev/urandom"].map(|p| (p.into(), Device)));
        if !linux::restrict(&rules)? {
            eprintln!(
                "this Linux has no Landlock: the helper has no network, but can open your files"
            );
        }
    }
    check_cut()
}

/// For programs of others that need local sockets to work (LibreOffice): no
/// internet.
#[cfg(target_os = "linux")]
#[allow(dead_code)]
pub fn cut_internet() -> Result<()> {
    forbid_sockets(true)
}

#[cfg(target_os = "linux")]
fn forbid_sockets(but_local: bool) -> Result<()> {
    seccompiler::apply_filter_all_threads(&filter(but_local)?)?;
    Ok(())
}

#[cfg(target_os = "linux")]
fn filter(but_local: bool) -> Result<seccompiler::BpfProgram> {
    use seccompiler::{
        SeccompAction, SeccompCmpArgLen, SeccompCmpOp, SeccompCondition, SeccompFilter, SeccompRule,
    };
    let not_local = SeccompRule::new(vec![SeccompCondition::new(
        0,
        SeccompCmpArgLen::Dword,
        SeccompCmpOp::Ne,
        libc::AF_UNIX as u64,
    )?])?;
    let mut rules = vec![
        // No condition means always.
        (
            libc::SYS_socket,
            if but_local { vec![not_local] } else { vec![] },
        ),
        // io_uring can open sockets without the call above.
        (libc::SYS_io_uring_setup, vec![]),
    ];
    // A kernel with the x32 interface takes the same calls under these numbers.
    if cfg!(target_arch = "x86_64") {
        let x32: Vec<_> = rules
            .iter()
            .map(|(call, when)| (call | 0x4000_0000, when.clone()))
            .collect();
        rules.extend(x32);
    }
    let filter = SeccompFilter::new(
        rules.into_iter().collect(),
        SeccompAction::Allow,
        SeccompAction::Errno(libc::EACCES as u32),
        std::env::consts::ARCH.try_into()?,
    )?;
    Ok(filter.try_into()?)
}

/// The stricter rule for the AI helpers: besides the network, no programs, no
/// way to have another program act (opening an address, starting a job, Apple
/// events), nothing written below the home folder, and nothing read of the data
/// folders but `reads`. Not `(deny default)`: Metal needs too many services,
/// and writes its shader cache under /private/var/folders.
#[cfg(any(target_os = "macos", test))]
fn helper_profile(
    home: Option<&std::path::Path>,
    data: &[std::path::PathBuf],
    reads: &[std::path::PathBuf],
) -> Vec<u8> {
    fn quoted(path: &std::path::Path) -> Vec<u8> {
        let mut out = vec![b'"'];
        for &b in path.as_os_str().as_encoded_bytes() {
            if matches!(b, b'"' | b'\\') {
                out.push(b'\\');
            }
            out.push(b);
        }
        out.push(b'"');
        out
    }
    let mut profile = b"(version 1)(allow default)(deny network*)\
        (deny process-exec*)(deny process-fork)(deny lsopen)(deny job-creation)\
        (deny appleevent-send)"
        .to_vec();
    let mut rule = |action: &str, path: &std::path::Path| {
        profile.extend_from_slice(format!("({action} (subpath ").as_bytes());
        profile.extend(quoted(path));
        profile.extend_from_slice(b"))");
    };
    if let Some(home) = home {
        rule("deny file-write*", home);
    }
    for folder in data {
        rule("deny file-read-data", folder);
        rule("deny file-write*", folder);
    }
    // Later rules win: the models may be inside the data folder.
    for path in reads {
        rule("allow file-read-data", path);
    }
    profile
}

/// The data folders of the user as far as a worker can tell: the usual one, the
/// one it was told, the one the recordings are in, and one that holds the model.
#[cfg(any(target_os = "macos", all(test, target_os = "linux")))]
fn data_folders(
    home: Option<&std::path::Path>,
    told: Option<std::path::PathBuf>,
    recordings: Option<&std::path::Path>,
    reads: &[std::path::PathBuf],
) -> Vec<std::path::PathBuf> {
    // Rules hold for the real place only.
    let real = |p: std::path::PathBuf| p.canonicalize().ok();
    let above = reads
        .iter()
        .flat_map(|p| p.ancestors().skip(1))
        .filter(|p| p.join("docs").is_dir() && p.join("audio").is_dir())
        .map(Into::into);
    let usual = home.map(|h| h.join("VocalInk")).and_then(real);
    let of_recordings = recordings.and_then(|p| p.parent().map(Into::into));
    usual
        .into_iter()
        .chain(told.and_then(real))
        .chain(of_recordings)
        .chain(above)
        .collect()
}

#[cfg(target_os = "macos")]
pub fn cut_network() -> Result<()> {
    if let Some(mut reads) = named(std::env::args_os().skip(1)) {
        let home =
            std::env::var_os("HOME").and_then(|h| std::path::PathBuf::from(h).canonicalize().ok());
        let told = std::env::var_os(DATA).map(Into::into);
        let recordings = recordings();
        let data = data_folders(home.as_deref(), told, recordings.as_deref(), &reads);
        reads.extend(recordings);
        let profile = helper_profile(home.as_deref(), &data, &reads);
        let profile = std::ffi::CString::new(profile).context("a path with a zero byte")?;
        match apply(&profile) {
            Ok(()) => return check_cut(),
            // A word that this macOS does not know must not stop dictation.
            Err(why) => eprintln!("the helper keeps only its network cut: {why:#}"),
        }
    }
    apply(NO_NETWORK)?;
    check_cut()
}

#[cfg(target_os = "macos")]
fn apply(profile: &std::ffi::CStr) -> Result<()> {
    use std::ffi::{c_char, c_int, CStr};
    extern "C" {
        fn sandbox_init(profile: *const c_char, flags: u64, error: *mut *mut c_char) -> c_int;
    }
    let mut error = std::ptr::null_mut();
    // Flag 0: the string is the profile itself, not the name of one.
    if unsafe { sandbox_init(profile.as_ptr(), 0, &mut error) } != 0 {
        let why = if error.is_null() {
            String::new()
        } else {
            unsafe { CStr::from_ptr(error) }
                .to_string_lossy()
                .into_owned()
        };
        bail!("cannot switch networking off: {why}");
    }
    Ok(())
}

#[cfg(not(any(target_os = "linux", target_os = "macos", windows)))]
pub fn cut_network() -> Result<()> {
    bail!("cannot switch networking off on this system")
}

/// A UDP packet with a question that gets an answer when it arrives. Windows
/// lets a contained process "send" and drops the packet, so that there the
/// proof is that nothing comes back.
fn udp_blocked(to: SocketAddr) -> Result<()> {
    // Who is example.com? Sent to port 53, name servers answer.
    const QUESTION: &[u8] = b"\x12\x34\x01\0\0\x01\0\0\0\0\0\0\x07example\x03com\0\0\x01\0\x01";
    let sent = UdpSocket::bind("0.0.0.0:0").and_then(|s| {
        s.send_to(QUESTION, to)?;
        Ok(s)
    });
    match sent {
        #[cfg(windows)]
        Ok(socket) => {
            socket.set_read_timeout(Some(Duration::from_millis(500)))?;
            if socket.recv_from(&mut [0; 512]).is_ok() {
                bail!("a UDP packet to {to} was answered");
            }
            Ok(())
        }
        #[cfg(not(windows))]
        Ok(_) => bail!("a UDP packet to the internet was sent"),
        Err(e) if refused(&e) => Ok(()),
        Err(e) => bail!("UDP failed, but not because it is forbidden: {e}"),
    }
}

/// Whether the system refused to send. On Windows a computer without any way
/// out says that there is none before it looks at the rights; the refused
/// connection to this computer itself is the proof there.
fn refused(e: &std::io::Error) -> bool {
    let no_way_out = matches!(
        e.kind(),
        ErrorKind::NetworkUnreachable | ErrorKind::HostUnreachable
    );
    e.kind() == ErrorKind::PermissionDenied || (cfg!(windows) && no_way_out)
}

/// For `--probe`, which only our tests and workflows call: no connection, and
/// no name looked up either. A normal start must not ask for a name: were it
/// not stopped, that question would leave the computer unasked. It proves
/// nothing where the name cannot be looked up outside: the caller checks that.
pub fn prove_no_network() -> Result<()> {
    prove_no_connections()?;
    if ("example.com", 443).to_socket_addrs().is_ok() {
        bail!("a name was looked up on the internet");
    }
    prove_shut_in()
}

/// Also for `--probe`: no program starts, and a file of the data folder, named
/// in VOCALINK_PROBE, can neither be read nor get a neighbour.
fn prove_shut_in() -> Result<()> {
    #[cfg(target_os = "linux")]
    if linux::version() == 0 {
        eprintln!("SKIPPED files and programs: this Linux has no Landlock");
        return Ok(());
    }
    // Each system has its own error for this.
    let mut again = std::process::Command::new(std::env::current_exe()?);
    again.arg("--help").stdout(std::process::Stdio::null());
    if let Ok(mut child) = again.spawn() {
        let _ = child.kill();
        let _ = child.wait();
        bail!("a program could be started");
    }
    let Some(file) = std::env::var_os("VOCALINK_PROBE").map(std::path::PathBuf::from) else {
        eprintln!("SKIPPED files: VOCALINK_PROBE names no file of the data folder");
        return Ok(());
    };
    let denied = |e: &std::io::Error| e.kind() == ErrorKind::PermissionDenied;
    match std::fs::File::open(&file) {
        Err(e) if denied(&e) => {}
        Err(e) => bail!(
            "reading {} failed, but not as forbidden: {e}",
            file.display()
        ),
        Ok(_) => bail!("a file of the data folder could be read"),
    }
    let beside = file.with_extension("written");
    match std::fs::File::create_new(&beside) {
        Err(e) if denied(&e) => Ok(()),
        Err(e) => bail!("writing failed, but not as forbidden: {e}"),
        Ok(_) => {
            let _ = std::fs::remove_file(&beside);
            bail!("a file could be written in the data folder")
        }
    }
}

/// Succeeds only if this process really cannot reach out. A timeout does not
/// count, the refusal has to come from the operating system's permission check.
pub fn prove_no_connections() -> Result<()> {
    let outside = SocketAddr::from(([1, 1, 1, 1], 443));
    match TcpStream::connect_timeout(&outside, Duration::from_secs(3)) {
        Ok(_) => bail!("a TCP connection to the internet succeeded"),
        Err(e) if refused(&e) => {}
        Err(e) => bail!("TCP failed, but not because it is forbidden: {e}"),
    }
    udp_blocked(SocketAddr::from(([1, 1, 1, 1], 53)))?;
    // The process outside the container listens there, and has made sure that
    // it can be reached, so any failure here is the container's doing.
    #[cfg(windows)]
    {
        let here = SocketAddr::from(([127, 0, 0, 1], windows::listening_outside()?));
        if TcpStream::connect_timeout(&here, Duration::from_secs(1)).is_ok() {
            bail!("a connection to this computer succeeded");
        }
        udp_blocked(here)?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::parts;
    use std::path::{Path, PathBuf};

    #[test]
    #[cfg(any(target_os = "linux", target_os = "macos"))]
    fn the_start_check_is_not_fooled_by_a_closed_port() {
        // Nothing is cut here and nothing listens on port 9.
        assert!(super::check_cut().is_err());
    }

    #[test]
    #[cfg(any(target_os = "linux", target_os = "macos"))]
    fn a_helper_reads_what_its_command_line_names() {
        let dir = std::env::temp_dir().join(format!("vocalink-named-{}", std::process::id()));
        std::fs::create_dir_all(dir.join("models")).unwrap();
        std::fs::write(dir.join("elsewhere.gguf"), "").unwrap();
        std::os::unix::fs::symlink(dir.join("elsewhere.gguf"), dir.join("models/linked.gguf"))
            .unwrap();
        let real = dir.canonicalize().unwrap();
        let ask = |args: &[&std::ffi::OsStr]| super::named(args.iter().map(Into::into));
        let models = dir.join("models");
        assert_eq!(
            ask(&[
                "stt-worker".as_ref(),
                "--models".as_ref(),
                models.as_os_str()
            ]),
            Some(vec![real.join("elsewhere.gguf"), real.join("models")])
        );
        assert_eq!(
            ask(&[models.join("linked.gguf").as_os_str()]),
            Some(vec![real.join("elsewhere.gguf")])
        );
        assert_eq!(ask(&["transcribe".as_ref(), models.as_os_str()]), None);
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    #[cfg(any(target_os = "linux", target_os = "macos"))]
    fn a_data_folder_elsewhere_is_shut_as_well() {
        let dir = std::env::temp_dir().join(format!("vocalink-told-{}", std::process::id()));
        let model = dir.join("home/VocalInk/models/a.gguf");
        std::fs::create_dir_all(model.parent().unwrap()).unwrap();
        std::fs::create_dir_all(dir.join("elsewhere")).unwrap();
        std::os::unix::fs::symlink(dir.join("elsewhere"), dir.join("link")).unwrap();
        let real = dir.canonicalize().unwrap();
        let home = dir.join("home");
        let found = super::data_folders(Some(&home), Some(dir.join("link")), None, &[model]);
        assert_eq!(found, [real.join("home/VocalInk"), real.join("elsewhere")]);
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn the_mac_profile_keeps_the_data_folder_shut() {
        let profile = super::helper_profile(
            Some(Path::new("/Users/a")),
            &[PathBuf::from("/Users/a/My \"Ink\"")],
            &[PathBuf::from("/Users/a/My \"Ink\"/audio")],
        );
        let profile = String::from_utf8(profile).unwrap();
        let deny = profile
            .find(r#"(deny file-read-data (subpath "/Users/a/My \"Ink\""))"#)
            .unwrap();
        let allow = profile
            .find(r#"(allow file-read-data (subpath "/Users/a/My \"Ink\"/audio"))"#)
            .unwrap();
        assert!(deny < allow);
        for rule in [
            "(deny network*)",
            "(deny process-exec*)",
            "(deny process-fork)",
            "(deny lsopen)",
            r#"(deny file-write* (subpath "/Users/a"))"#,
        ] {
            assert!(profile.contains(rule), "{rule}");
        }
        assert!(!profile.contains("(deny default)"));
    }

    #[test]
    #[cfg(all(target_os = "linux", target_arch = "x86_64"))]
    fn the_x32_numbers_are_refused_too() {
        // On a thread of its own: the filter stays with it.
        std::thread::spawn(|| {
            seccompiler::apply_filter(&super::filter(false).unwrap()).unwrap();
            for call in [libc::SYS_socket, libc::SYS_io_uring_setup] {
                // SAFETY: refused by the filter before anything is looked at.
                let result = unsafe { libc::syscall(call | 0x4000_0000, 2, 1, 0) };
                let error = std::io::Error::last_os_error();
                assert_eq!(
                    (result, error.raw_os_error()),
                    (-1, Some(libc::EACCES)),
                    "{call}"
                );
            }
        })
        .join()
        .unwrap();
    }

    #[test]
    fn a_model_in_parts_is_opened_whole() {
        let all = |first: &str| parts(Path::new(first));
        assert_eq!(
            all("/m/Big-Q4-00001-of-00002.gguf"),
            [
                PathBuf::from("/m/Big-Q4-00001-of-00002.gguf"),
                PathBuf::from("/m/Big-Q4-00002-of-00002.gguf")
            ]
        );
        for single in [
            "/m/Small-Q4.gguf",
            "/m/a-of-b.gguf",
            "/m/x-00001-of-.gguf",
            "/m/voice.wav",
        ] {
            assert_eq!(all(single), [PathBuf::from(single)]);
        }
    }
}
