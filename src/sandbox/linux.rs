//! Landlock: what a process may still do with files. The kernel enforces it for
//! this thread and everything it starts, so it is set before there is a second
//! thread. Only libc: the three calls are small.

use anyhow::{ensure, Context, Result};
use std::{
    fs::{File, OpenOptions},
    os::{fd::AsRawFd as _, unix::fs::OpenOptionsExt as _},
    path::{Path, PathBuf},
};

// From <linux/landlock.h>.
const EXECUTE: u64 = 1 << 0;
const WRITE_FILE: u64 = 1 << 1;
const READ_FILE: u64 = 1 << 2;
const READ_DIR: u64 = 1 << 3;
const REMOVE_FILE: u64 = 1 << 5;
const MAKE_SOCK: u64 = 1 << 9;
/// Removing and making files and folders (bits 4 to 12).
const CHANGE: u64 = 0x1ff0;
const REFER: u64 = 1 << 13;
const TRUNCATE: u64 = 1 << 14;
/// Connecting to a socket by its path, so to the user's session services.
const RESOLVE_UNIX: u64 = 1 << 16;
/// Abstract sockets and signals of processes outside.
const SCOPES: u64 = 0b11;

/// Where programs, libraries, fonts and settings of the system are; none of the
/// user's writing.
pub const SYSTEM: [&str; 10] = [
    "/usr",
    "/lib",
    "/lib64",
    "/lib32",
    "/bin",
    "/sbin",
    "/etc",
    "/proc",
    "/sys",
    "/var/cache/fontconfig",
];

/// What may be done below a path. The assistant helper only reads.
#[derive(Clone, Copy)]
#[allow(dead_code)]
pub enum Access {
    Read,
    /// Read, and start the programs there.
    Run,
    /// Everything but starting programs.
    Write,
    /// Make and remove sockets; nothing there can be read, written or made.
    Socket,
    /// `/dev/null` and its like.
    Device,
}

#[repr(C)]
struct Ruleset {
    files: u64,
    net: u64,
    scoped: u64,
}

#[repr(C, packed)]
struct Beneath {
    allowed: u64,
    parent: i32,
}

/// The kernel's version of Landlock; 0 where it has none or it is switched off.
pub fn version() -> i64 {
    // SAFETY: with flag 1 no memory is read; the kernel only says its version.
    let found = unsafe {
        libc::syscall(
            libc::SYS_landlock_create_ruleset,
            std::ptr::null::<Ruleset>(),
            0usize,
            1u32,
        )
    };
    found.max(0)
}

/// Forbids everything with files that `rules` do not allow. A path that is not
/// there is passed over. `false`: this kernel cannot, and nothing changed.
pub fn restrict(rules: &[(PathBuf, Access)]) -> Result<bool> {
    let version = version();
    if version == 0 {
        return Ok(false);
    }
    let mut handled = EXECUTE | WRITE_FILE | READ_FILE | READ_DIR | CHANGE;
    for (since, right) in [(2, REFER), (3, TRUNCATE), (9, RESOLVE_UNIX)] {
        if version >= since {
            handled |= right;
        }
    }
    let ruleset = Ruleset {
        files: handled,
        net: 0,
        scoped: if version >= 6 { SCOPES } else { 0 },
    };
    // Older kernels know only the first field.
    let size = if version >= 6 {
        size_of::<Ruleset>()
    } else {
        size_of::<u64>()
    };
    // SAFETY: `ruleset` is at least `size` long and lives through the call.
    let fd = unsafe { libc::syscall(libc::SYS_landlock_create_ruleset, &ruleset, size, 0u32) };
    ensure!(fd >= 0, "Landlock: {}", std::io::Error::last_os_error());
    // SAFETY: the kernel has just given us this descriptor, and nobody else has it.
    let set = unsafe { <File as std::os::fd::FromRawFd>::from_raw_fd(fd as i32) };
    for (path, access) in rules {
        allow(&set, path, *access, handled)
            .with_context(|| format!("Landlock: {}", path.display()))?;
    }
    // SAFETY: neither call takes a pointer.
    unsafe {
        ensure!(
            libc::prctl(libc::PR_SET_NO_NEW_PRIVS, 1, 0, 0, 0) == 0
                && libc::syscall(libc::SYS_landlock_restrict_self, set.as_raw_fd(), 0u32) == 0,
            "Landlock: {}",
            std::io::Error::last_os_error()
        );
    }
    Ok(true)
}

fn allow(set: &File, path: &Path, access: Access, handled: u64) -> Result<()> {
    let opened = OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_PATH)
        .open(path);
    let file = match opened {
        Ok(file) => file,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(()),
        Err(e) => return Err(e.into()),
    };
    let mut allowed = handled
        & match access {
            Access::Read => READ_FILE | READ_DIR,
            Access::Run => READ_FILE | READ_DIR | EXECUTE,
            Access::Write => !EXECUTE,
            Access::Socket => MAKE_SOCK | REMOVE_FILE,
            Access::Device => READ_FILE | WRITE_FILE,
        };
    // The kernel refuses a rule that gives a file the rights of a folder.
    if !file.metadata()?.is_dir() {
        allowed &= EXECUTE | WRITE_FILE | READ_FILE | TRUNCATE | RESOLVE_UNIX;
    }
    let rule = Beneath {
        allowed,
        parent: file.as_raw_fd(),
    };
    // SAFETY: `rule` is what rule type 1 takes, and both descriptors are open.
    let done = unsafe {
        libc::syscall(
            libc::SYS_landlock_add_rule,
            set.as_raw_fd(),
            1u32,
            &rule,
            0u32,
        )
    };
    ensure!(done == 0, "{}", std::io::Error::last_os_error());
    Ok(())
}
