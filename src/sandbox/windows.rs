//! The AI helpers on Windows. A process cannot give up the network there, so
//! `cut_network` starts the same program again in an AppContainer that has no
//! capability at all, hands it its own pipes, and waits. The copy inside makes
//! sure of where it is before anything is loaded. No administrator rights are
//! needed for any of this.
//!
//! An AppContainer may read almost nothing of the user's, so the files a helper
//! needs are opened to it one by one.

use anyhow::{anyhow, bail, ensure, Context, Result};
use std::{
    ffi::{c_void, OsStr},
    net::{TcpListener, TcpStream, UdpSocket},
    os::windows::{ffi::OsStrExt as _, io::AsRawHandle as _},
    path::Path,
    ptr::{null, null_mut},
    time::Duration,
};
use windows_sys::Win32::{
    Foundation::{CloseHandle, LocalFree, SetHandleInformation, HANDLE, HANDLE_FLAG_INHERIT},
    Security::{
        Authorization::{
            GetNamedSecurityInfoW, SetEntriesInAclW, SetNamedSecurityInfoW, EXPLICIT_ACCESS_W,
            GRANT_ACCESS, SE_FILE_OBJECT, TRUSTEE_IS_SID, TRUSTEE_IS_WELL_KNOWN_GROUP,
        },
        Cryptography::{BCryptGenRandom, BCRYPT_USE_SYSTEM_PREFERRED_RNG},
        GetTokenInformation,
        Isolation::{CreateAppContainerProfile, DeriveAppContainerSidFromAppContainerName},
        TokenCapabilities, TokenIsAppContainer, ACL, DACL_SECURITY_INFORMATION, NO_INHERITANCE,
        PSECURITY_DESCRIPTOR, PSID, SECURITY_CAPABILITIES, SUB_CONTAINERS_AND_OBJECTS_INHERIT,
        TOKEN_INFORMATION_CLASS, TOKEN_QUERY,
    },
    Storage::FileSystem::{FILE_GENERIC_EXECUTE, FILE_GENERIC_READ},
    System::{
        Console::{GetStdHandle, STD_ERROR_HANDLE, STD_INPUT_HANDLE, STD_OUTPUT_HANDLE},
        JobObjects::{
            AssignProcessToJobObject, CreateJobObjectW, JobObjectExtendedLimitInformation,
            SetInformationJobObject, JOBOBJECT_EXTENDED_LIMIT_INFORMATION,
            JOB_OBJECT_LIMIT_ACTIVE_PROCESS, JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE,
        },
        Threading::{
            CreateProcessW, DeleteProcThreadAttributeList, GetCurrentProcess, GetExitCodeProcess,
            InitializeProcThreadAttributeList, OpenProcessToken, ResumeThread, TerminateProcess,
            UpdateProcThreadAttribute, WaitForSingleObject, CREATE_SUSPENDED,
            EXTENDED_STARTUPINFO_PRESENT, INFINITE, PROCESS_INFORMATION,
            PROC_THREAD_ATTRIBUTE_HANDLE_LIST, PROC_THREAD_ATTRIBUTE_SECURITY_CAPABILITIES,
            STARTF_USESTDHANDLES, STARTUPINFOEXW,
        },
    },
};

/// Says that this is the copy inside, and where the one outside listens. It is
/// only believed together with what the system says about the process.
const OUTSIDE_PORT: &str = "VOCALINK_CONTAINED";

fn wide(text: impl AsRef<OsStr>) -> Vec<u16> {
    text.as_ref().encode_wide().chain([0]).collect()
}

/// Fails with the system's last error when `ok` is zero.
fn check(ok: i32, what: &str) -> Result<()> {
    ensure!(ok != 0, "{what}: {}", std::io::Error::last_os_error());
    Ok(())
}

// The assistant helper includes this file and has no use for it.
#[allow(dead_code)]
pub fn random(bytes: &mut [u8]) -> std::io::Result<()> {
    let len = u32::try_from(bytes.len()).map_err(std::io::Error::other)?;
    // SAFETY: the pointer and the length are those of `bytes`.
    let status = unsafe {
        BCryptGenRandom(
            null_mut(),
            bytes.as_mut_ptr(),
            len,
            BCRYPT_USE_SYSTEM_PREFERRED_RNG,
        )
    };
    match status {
        0 => Ok(()),
        _ => Err(std::io::Error::other("no random numbers from Windows")),
    }
}

/// The identity of VocalInk's container; the same at every start.
fn container() -> Result<PSID> {
    let name = wide("VocalInk.helpers");
    let mut sid: PSID = null_mut();
    // SAFETY: the strings end in zero and `sid` receives the answer. It is
    // never freed: it is needed until the process ends.
    unsafe {
        let made = CreateAppContainerProfile(
            name.as_ptr(),
            name.as_ptr(),
            name.as_ptr(),
            null(),
            0,
            &mut sid,
        );
        // It is there already from an earlier start.
        if made != 0 {
            let found = DeriveAppContainerSidFromAppContainerName(name.as_ptr(), &mut sid);
            ensure!(found == 0, "no app container ({found:#x})");
        }
    }
    Ok(sid)
}

/// Lets the helpers read and run this file, or what is and will be in this
/// folder. The copy inside can change no rights and need not.
pub fn allow_read(path: &Path) -> Result<()> {
    if std::env::var_os(OUTSIDE_PORT).is_some() {
        return Ok(());
    }
    let path = std::path::absolute(path)?;
    let inherit = match path.is_dir() {
        true => SUB_CONTAINERS_AND_OBJECTS_INHERIT,
        false => NO_INHERITANCE,
    };
    let name = wide(&path);
    let sid = container()?;
    let cannot = |step: &str, code: u32| {
        anyhow!(
            "cannot open {} to the helper ({step} {code})",
            path.display()
        )
    };
    let (mut old, mut new): (*mut ACL, *mut ACL) = (null_mut(), null_mut());
    let mut descriptor: PSECURITY_DESCRIPTOR = null_mut();
    // SAFETY: `name` ends in zero; the system allocates `descriptor` (which
    // holds `old`) and `new`, and both are freed once.
    unsafe {
        let code = GetNamedSecurityInfoW(
            name.as_ptr(),
            SE_FILE_OBJECT,
            DACL_SECURITY_INFORMATION,
            null_mut(),
            null_mut(),
            &mut old,
            null_mut(),
            &mut descriptor,
        );
        ensure!(code == 0, cannot("read", code));
        // No list: everybody may do everything, the container too. A list made
        // now would hold the container alone and lock the user out.
        if old.is_null() {
            LocalFree(descriptor);
            return Ok(());
        }
        let mut access: EXPLICIT_ACCESS_W = std::mem::zeroed();
        access.grfAccessPermissions = FILE_GENERIC_READ | FILE_GENERIC_EXECUTE;
        access.grfAccessMode = GRANT_ACCESS;
        access.grfInheritance = inherit;
        access.Trustee.TrusteeForm = TRUSTEE_IS_SID;
        access.Trustee.TrusteeType = TRUSTEE_IS_WELL_KNOWN_GROUP;
        access.Trustee.ptstrName = sid.cast();
        let mut code = SetEntriesInAclW(1, &access, old, &mut new);
        if code == 0 {
            code = SetNamedSecurityInfoW(
                name.as_ptr(),
                SE_FILE_OBJECT,
                DACL_SECURITY_INFORMATION,
                null_mut(),
                null_mut(),
                new,
                null(),
            );
            LocalFree(new.cast());
        }
        LocalFree(descriptor);
        ensure!(code == 0, cannot("write", code));
    }
    Ok(())
}

/// A job whose processes end when its last handle is closed, which the system
/// does when this process ends.
/// `alone`: the one process in it can start no other.
fn job(alone: bool) -> Result<HANDLE> {
    // SAFETY: no name and no attributes; `limits` is of the size given.
    unsafe {
        let job = CreateJobObjectW(null(), null());
        ensure!(!job.is_null(), "no job object");
        let mut limits: JOBOBJECT_EXTENDED_LIMIT_INFORMATION = std::mem::zeroed();
        limits.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
        if alone {
            limits.BasicLimitInformation.LimitFlags |= JOB_OBJECT_LIMIT_ACTIVE_PROCESS;
            limits.BasicLimitInformation.ActiveProcessLimit = 1;
        }
        let ok = SetInformationJobObject(
            job,
            JobObjectExtendedLimitInformation,
            (&raw const limits).cast(),
            size_of_val(&limits) as u32,
        );
        check(ok, "cannot set up the job object")?;
        Ok(job)
    }
}

/// Makes a child end with this program, however this program ends.
#[allow(dead_code)]
pub fn tie_to_us(child: &std::process::Child) {
    static JOB: std::sync::OnceLock<Option<usize>> = std::sync::OnceLock::new();
    let job = *JOB.get_or_init(|| job(false).ok().map(|j| j as usize));
    if let Some(job) = job {
        // SAFETY: both handles are open.
        unsafe { AssignProcessToJobObject(job as HANDLE, child.as_raw_handle()) };
    }
}

/// Whether the system says that this process is in a container that has no
/// capability, so no network among others.
fn inside() -> Result<()> {
    let ask = |token: HANDLE, class: TOKEN_INFORMATION_CLASS| -> Result<u32> {
        // Room for the capabilities there should not be. Both answers begin
        // with a number: yes or no, and how many.
        let mut answer = [0u64; 512];
        let mut len = 0;
        // SAFETY: `answer` is of the size given and aligned for either answer.
        let ok = unsafe {
            GetTokenInformation(
                token,
                class,
                answer.as_mut_ptr().cast(),
                size_of_val(&answer) as u32,
                &mut len,
            )
        };
        check(ok, "cannot ask about this process")?;
        Ok(answer[0] as u32)
    };
    let mut token: HANDLE = null_mut();
    // SAFETY: the handle of this process needs no closing; the token is closed.
    unsafe {
        let ok = OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut token);
        check(ok, "cannot ask about this process")?;
    }
    let found =
        ask(token, TokenIsAppContainer).and_then(|yes| Ok((yes, ask(token, TokenCapabilities)?)));
    // SAFETY: opened above.
    unsafe { CloseHandle(token) };
    let (contained, capabilities) = found?;
    ensure!(
        contained != 0 && capabilities == 0,
        "not in a container without network"
    );
    Ok(())
}

pub fn listening_outside() -> Result<u16> {
    let port = std::env::var(OUTSIDE_PORT).context("not in a container")?;
    port.parse().context("not in a container")
}

/// Inside the container: returns once that is proven. Outside: runs the same
/// program inside and ends with it, so only a failure returns.
pub fn cut_network() -> Result<()> {
    if std::env::var_os(OUTSIDE_PORT).is_some() {
        inside()?;
        return super::prove_no_connections();
    }
    let status = run_inside()
        .context("cannot cut the helper off from the network, so it was not started")?;
    std::process::exit(status as i32)
}

/// One argument, quoted so that the program reads it back as it was.
fn quoted(argument: &OsStr, line: &mut Vec<u16>) {
    let mut backslashes = 0;
    line.push(u16::from(b'"'));
    for c in argument.encode_wide() {
        if c == u16::from(b'\\') {
            backslashes += 1;
        } else {
            // Before a quote, each backslash and the quote need one more.
            if c == u16::from(b'"') {
                line.extend(std::iter::repeat_n(u16::from(b'\\'), backslashes + 1));
            }
            backslashes = 0;
        }
        line.push(c);
    }
    line.extend(std::iter::repeat_n(u16::from(b'\\'), backslashes));
    line.push(u16::from(b'"'));
}

/// Sends back what arrives on `port`, so that a packet which gets through from
/// inside is noticed there. Fails unless that works from out here.
fn answer_packets(port: u16) -> Result<()> {
    let echo = UdpSocket::bind(("127.0.0.1", port))?;
    let control = UdpSocket::bind("127.0.0.1:0")?;
    control.set_read_timeout(Some(Duration::from_secs(2)))?;
    std::thread::spawn(move || {
        let mut packet = [0; 512];
        while let Ok((len, from)) = echo.recv_from(&mut packet) {
            let _ = echo.send_to(&packet[..len], from);
        }
    });
    control.send_to(b"?", ("127.0.0.1", port))?;
    control
        .recv_from(&mut [0; 1])
        .context("cannot reach this computer itself")?;
    Ok(())
}

/// Opens the program and what its command line names to the container, starts
/// the copy there and returns its exit code.
fn run_inside() -> Result<u32> {
    let program = std::env::current_exe()?;
    let folder = program.parent().context("no program folder")?;
    let opened = |path: &Path| {
        // Under Program Files everybody may read it already, and nobody may
        // change who does; a real lack of rights shows when it starts.
        if let Err(e) = allow_read(path) {
            eprintln!("{e:#}");
        }
    };
    opened(&program);
    for entry in std::fs::read_dir(folder)?.flatten() {
        let path = entry.path();
        if path
            .extension()
            .is_some_and(|e| e.eq_ignore_ascii_case("dll"))
        {
            opened(&path);
        }
    }
    let mut line = Vec::new();
    quoted(program.as_os_str(), &mut line);
    for argument in std::env::args_os().skip(1) {
        let path = Path::new(&argument);
        let argument = match path.exists() {
            // The copy starts in another folder.
            true => {
                super::parts(path).iter().for_each(|part| opened(part));
                std::path::absolute(path)?.into_os_string()
            }
            false => argument,
        };
        line.push(u16::from(b' '));
        quoted(&argument, &mut line);
    }
    line.push(0);

    let listener = TcpListener::bind("127.0.0.1:0")?;
    let port = listener.local_addr()?.port();
    // Or a refusal inside would prove nothing.
    TcpStream::connect(("127.0.0.1", port)).context("cannot reach this computer itself")?;
    answer_packets(port)?;
    std::env::set_var(OUTSIDE_PORT, port.to_string());

    let mut handles = Vec::new();
    // SAFETY: asks for this process's own handles.
    let [input, output, error] = [STD_INPUT_HANDLE, STD_OUTPUT_HANDLE, STD_ERROR_HANDLE]
        .map(|which| unsafe { GetStdHandle(which) });
    for handle in [input, output, error] {
        // One may be missing, or be the same as another; the list takes neither.
        // SAFETY: a handle that is not one is refused, not followed.
        let usable = !handle.is_null()
            && unsafe {
                SetHandleInformation(handle, HANDLE_FLAG_INHERIT, HANDLE_FLAG_INHERIT) != 0
            };
        if usable && !handles.contains(&handle) {
            handles.push(handle);
        }
    }
    let sid = container()?;
    let capabilities = SECURITY_CAPABILITIES {
        AppContainerSid: sid,
        Capabilities: null_mut(),
        CapabilityCount: 0,
        Reserved: 0,
    };
    let count = if handles.is_empty() { 1 } else { 2 };
    let mut size = 0;
    // SAFETY: the first call only asks for the size of the list.
    unsafe { InitializeProcThreadAttributeList(null_mut(), count, 0, &mut size) };
    let mut memory = vec![0u64; size.div_ceil(8)];
    let list = memory.as_mut_ptr().cast::<c_void>();
    let job = job(true)?;
    // SAFETY: `list` has the size asked for; what it points to (`capabilities`,
    // `handles`) and the strings live until the process has started. The
    // process is put into the job before it runs.
    unsafe {
        check(
            InitializeProcThreadAttributeList(list, count, 0, &mut size),
            "no attribute list",
        )?;
        check(
            UpdateProcThreadAttribute(
                list,
                0,
                PROC_THREAD_ATTRIBUTE_SECURITY_CAPABILITIES as usize,
                (&raw const capabilities).cast(),
                size_of_val(&capabilities),
                null_mut(),
                null(),
            ),
            "no app container",
        )?;
        if !handles.is_empty() {
            check(
                UpdateProcThreadAttribute(
                    list,
                    0,
                    PROC_THREAD_ATTRIBUTE_HANDLE_LIST as usize,
                    handles.as_ptr().cast(),
                    std::mem::size_of_val(handles.as_slice()),
                    null_mut(),
                    null(),
                ),
                "cannot pass the pipes on",
            )?;
        }
        let mut startup: STARTUPINFOEXW = std::mem::zeroed();
        startup.StartupInfo.cb = size_of::<STARTUPINFOEXW>() as u32;
        startup.StartupInfo.dwFlags = STARTF_USESTDHANDLES;
        startup.StartupInfo.hStdInput = input;
        startup.StartupInfo.hStdOutput = output;
        startup.StartupInfo.hStdError = error;
        startup.lpAttributeList = list;
        let mut child: PROCESS_INFORMATION = std::mem::zeroed();
        let started = CreateProcessW(
            wide(&program).as_ptr(),
            line.as_mut_ptr(),
            null(),
            null(),
            i32::from(!handles.is_empty()),
            EXTENDED_STARTUPINFO_PRESENT | CREATE_SUSPENDED,
            null(),
            wide(folder).as_ptr(),
            &startup.StartupInfo,
            &mut child,
        );
        let started = check(started, "cannot start in the app container");
        DeleteProcThreadAttributeList(list);
        started?;
        if AssignProcessToJobObject(job, child.hProcess) == 0 {
            TerminateProcess(child.hProcess, 1);
            bail!("cannot tie the helper to this process");
        }
        ResumeThread(child.hThread);
        WaitForSingleObject(child.hProcess, INFINITE);
        let mut status = 1;
        GetExitCodeProcess(child.hProcess, &mut status);
        CloseHandle(child.hThread);
        CloseHandle(child.hProcess);
        drop(listener);
        Ok(status)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_file_without_an_access_list_stays_the_users() {
        let path = std::env::temp_dir().join(format!("vocalink-open-{}", std::process::id()));
        std::fs::write(&path, "x").unwrap();
        let name = wide(&path);
        // SAFETY: the name ends in zero; a null list is what is being set.
        let code = unsafe {
            SetNamedSecurityInfoW(
                name.as_ptr(),
                SE_FILE_OBJECT,
                DACL_SECURITY_INFORMATION,
                null_mut(),
                null_mut(),
                null(),
                null(),
            )
        };
        assert_eq!(code, 0);
        allow_read(&path).unwrap();
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "x");
        std::fs::remove_file(path).unwrap();
    }
}
