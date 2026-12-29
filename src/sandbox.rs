//! Cuts a process off from the network. The AI workers call this before they
//! load a model, so nothing they hold can be sent anywhere. The operating system
//! enforces it: a library that tried to connect would simply be refused.
//!
//! On a Mac the rule is given as profile text. Apple's named profiles
//! ("no-network") are gone: macOS 27 kills the process that asks for one.
//!
//! Windows cannot take the network from a running process, so there the process
//! starts itself again in an AppContainer without network rights and only
//! stands by (`sandbox/windows.rs`).

#[cfg(windows)]
#[path = "sandbox/windows.rs"]
mod windows;
// The assistant helper includes this file and needs only the first.
#[cfg(windows)]
#[allow(unused_imports)]
pub use windows::{allow_read, cut_network, random, tie_to_us};

use anyhow::{bail, Result};
use std::{
    io::ErrorKind,
    net::{SocketAddr, TcpStream, ToSocketAddrs, UdpSocket},
    time::Duration,
};

/// All files of a model that comes in parts ("NAME-00001-of-00002.gguf"): only
/// the first is named to the helper, which then opens the others beside it.
#[cfg(any(windows, test))]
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

/// The macOS sandbox rule for a process without network, as profile text.
#[cfg(target_os = "macos")]
pub const NO_NETWORK: &std::ffi::CStr = c"(version 1)(allow default)(deny network*)";

/// Forbids every new socket, for all threads of this process: also those to
/// services on this computer, which would look up a name, and with it send it
/// away, for whoever asks.
#[cfg(target_os = "linux")]
#[allow(dead_code)]
pub fn cut_network() -> Result<()> {
    forbid_sockets(false)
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
    use seccompiler::{
        apply_filter_all_threads, BpfProgram, SeccompAction, SeccompCmpArgLen, SeccompCmpOp,
        SeccompCondition, SeccompFilter, SeccompRule,
    };
    let not_local = SeccompRule::new(vec![SeccompCondition::new(
        0,
        SeccompCmpArgLen::Dword,
        SeccompCmpOp::Ne,
        libc::AF_UNIX as u64,
    )?])?;
    let rules = [
        // No condition means always.
        (
            libc::SYS_socket,
            if but_local { vec![not_local] } else { vec![] },
        ),
        // io_uring can open sockets without the call above.
        (libc::SYS_io_uring_setup, vec![]),
    ];
    let filter = SeccompFilter::new(
        rules.into_iter().collect(),
        SeccompAction::Allow,
        SeccompAction::Errno(libc::EACCES as u32),
        std::env::consts::ARCH.try_into()?,
    )?;
    let program: BpfProgram = filter.try_into()?;
    apply_filter_all_threads(&program)?;
    Ok(())
}

#[cfg(target_os = "macos")]
pub fn cut_network() -> Result<()> {
    use std::ffi::{c_char, c_int, CStr};
    extern "C" {
        fn sandbox_init(profile: *const c_char, flags: u64, error: *mut *mut c_char) -> c_int;
    }
    let mut error = std::ptr::null_mut();
    // Flag 0: the string is the profile itself, not the name of one.
    if unsafe { sandbox_init(NO_NETWORK.as_ptr(), 0, &mut error) } != 0 {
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
    Ok(())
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
