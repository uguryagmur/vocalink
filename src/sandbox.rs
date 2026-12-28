//! Cuts a process off from the network. The AI workers call this before they
//! load a model, so nothing they hold can be sent anywhere. The operating system
//! enforces it: a library that tried to connect would simply be refused.
//!
//! On a Mac the rule is given as profile text. Apple's named profiles
//! ("no-network") are gone: macOS 27 kills the process that asks for one.

use anyhow::{bail, Result};
use std::{
    io::ErrorKind,
    net::{SocketAddr, TcpStream, UdpSocket},
    time::Duration,
};

/// The macOS sandbox rule for a process without network, as profile text.
#[cfg(target_os = "macos")]
pub const NO_NETWORK: &std::ffi::CStr = c"(version 1)(allow default)(deny network*)";

/// Forbids every new internet socket, for all threads of this process.
#[cfg(target_os = "linux")]
pub fn cut_network() -> Result<()> {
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
        (libc::SYS_socket, vec![not_local]),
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

#[cfg(not(any(target_os = "linux", target_os = "macos")))]
pub fn cut_network() -> Result<()> {
    bail!("cannot switch networking off on this system")
}

/// For the security tests: succeeds only if this process really cannot reach
/// out. A timeout or "no route" does not count, the refusal has to come from
/// the operating system's permission check.
pub fn prove_no_network() -> Result<()> {
    let outside = SocketAddr::from(([1, 1, 1, 1], 443));
    match TcpStream::connect_timeout(&outside, Duration::from_secs(3)) {
        Ok(_) => bail!("a TCP connection to the internet succeeded"),
        Err(e) if e.kind() == ErrorKind::PermissionDenied => {}
        Err(e) => bail!("TCP failed, but not because it is forbidden: {e}"),
    }
    match UdpSocket::bind("0.0.0.0:0").and_then(|s| s.send_to(b"x", outside)) {
        Ok(_) => bail!("a UDP packet to the internet was sent"),
        Err(e) if e.kind() == ErrorKind::PermissionDenied => Ok(()),
        Err(e) => bail!("UDP failed, but not because it is forbidden: {e}"),
    }
}
