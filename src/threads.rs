//! How many threads the AI models get. Where the processor has two kinds of
//! cores, one per fast core: the slow ones are left for the editor and the
//! voice. Otherwise 70 % of the computer's cores, which leaves the rest for
//! them. Never more than 8, because more made the speech models slower when
//! measured (8 cores, 16 threads: 11 and 16 threads were both behind 8), and
//! never more than one for each physical core: a second thread on a core does
//! not make a model faster (experiments/assistant: 4B, 6, 8 and 11 threads).
//! `VOCALINK_THREADS` overrides it.
//!
//! The assistant helper includes this file too, so it uses nothing else of ours.

pub fn for_ai() -> i32 {
    let wanted = std::env::var("VOCALINK_THREADS")
        .ok()
        .and_then(|v| v.parse().ok());
    wanted.filter(|&n| n > 0).unwrap_or_else(|| {
        let cores = std::thread::available_parallelism().map_or(4, |n| n.get());
        share(cores, fast_cores(), physical_cores())
    })
}

/// For `cores` that may be used, `fast` of the machine's being the fast kind.
fn share(cores: usize, fast: Option<usize>, physical: Option<usize>) -> i32 {
    // 70 %, rounded to the nearest whole thread.
    let wanted = fast.map_or((cores * 7 + 5) / 10, |fast| fast.min(cores));
    wanted.min(physical.unwrap_or(8)).clamp(1, 8) as i32
}

/// The computer's cores, not counting the second thread of one.
#[cfg(target_os = "macos")]
fn physical_cores() -> Option<usize> {
    let bytes = sysctl(c"hw.physicalcpu")?.try_into().ok()?;
    Some(u32::from_ne_bytes(bytes) as usize)
}

/// The computer's cores, not counting the second thread of one.
#[cfg(windows)]
fn physical_cores() -> Option<usize> {
    Some(core_strengths().len()).filter(|&n| n > 0)
}

/// The computer's cores, not counting the second thread of one.
#[cfg(not(any(target_os = "macos", windows)))]
fn physical_cores() -> Option<usize> {
    let read = |path: String| std::fs::read_to_string(path).ok();
    let all = numbers(&read("/sys/devices/system/cpu/present".into())?);
    let mut cores: Vec<String> = all
        .into_iter()
        .filter_map(|n| {
            read(format!(
                "/sys/devices/system/cpu/cpu{n}/topology/thread_siblings_list"
            ))
        })
        .collect();
    cores.sort();
    cores.dedup();
    Some(cores.len()).filter(|&n| n > 0)
}

/// The number of fast cores, on a processor that has two kinds.
#[cfg(target_os = "macos")]
pub fn fast_cores() -> Option<usize> {
    let number = |name| Some(u32::from_ne_bytes(sysctl(name)?.try_into().ok()?) as usize);
    if number(c"hw.nperflevels")? < 2 {
        return None;
    }
    number(c"hw.perflevel0.physicalcpu")
}

/// What macOS knows under `name`.
#[cfg(target_os = "macos")]
pub fn sysctl(name: &std::ffi::CStr) -> Option<Vec<u8>> {
    use std::ffi::{c_char, c_int, c_void};
    extern "C" {
        fn sysctlbyname(
            name: *const c_char,
            old: *mut c_void,
            old_len: *mut usize,
            new: *mut c_void,
            new_len: usize,
        ) -> c_int;
    }
    let mut value = vec![0u8; 256];
    let mut len = value.len();
    // SAFETY: the name ends in a zero, `len` is the size of `value`, and nothing
    // is written to the system.
    let failed = unsafe {
        sysctlbyname(
            name.as_ptr(),
            value.as_mut_ptr().cast(),
            &mut len,
            std::ptr::null_mut(),
            0,
        )
    };
    value.truncate(len);
    (failed == 0).then_some(value)
}

/// How strong each core is, as Windows ranks them: one entry per core, not per
/// thread.
#[cfg(windows)]
pub fn core_strengths() -> Vec<u32> {
    use windows_sys::Win32::System::SystemInformation::{
        GetLogicalProcessorInformationEx, RelationProcessorCore,
    };
    let mut len = 0;
    // SAFETY: the first call only asks for the size.
    unsafe {
        GetLogicalProcessorInformationEx(RelationProcessorCore, std::ptr::null_mut(), &mut len)
    };
    let mut buffer = vec![0u64; (len as usize).div_ceil(8)];
    // SAFETY: the buffer is aligned and at least `len` bytes long.
    let ok = unsafe {
        GetLogicalProcessorInformationEx(
            RelationProcessorCore,
            buffer.as_mut_ptr().cast(),
            &mut len,
        )
    };
    if ok == 0 {
        return Vec::new();
    }
    let bytes: Vec<u8> = buffer.iter().flat_map(|w| w.to_ne_bytes()).collect();
    records(&bytes[..len as usize])
}

/// From that answer: records that each give their own size at byte 4 and, for a
/// core, its efficiency class at byte 9.
#[cfg(any(test, windows))]
fn records(mut rest: &[u8]) -> Vec<u32> {
    let mut found = Vec::new();
    while let Some(size) = rest.get(4..8) {
        let size = u32::from_le_bytes([size[0], size[1], size[2], size[3]]) as usize;
        if size < 10 || size > rest.len() {
            break;
        }
        found.push(u32::from(rest[9]));
        rest = &rest[size..];
    }
    found
}

/// The number of fast cores, on a processor that has two kinds.
#[cfg(windows)]
pub fn fast_cores() -> Option<usize> {
    stronger(&core_strengths())
}

/// The number of fast cores, on a processor that has two kinds.
#[cfg(not(any(target_os = "macos", windows)))]
pub fn fast_cores() -> Option<usize> {
    let read = |path: String| std::fs::read_to_string(path).ok();
    let cpu = |n: usize, file: &str| read(format!("/sys/devices/system/cpu/cpu{n}/{file}"));
    // Intel names its fast cores; each may show up twice (hyper-threading).
    if let Some(fast) = read("/sys/devices/cpu_core/cpus".into()) {
        let mut cores: Vec<String> = numbers(&fast)
            .into_iter()
            .filter_map(|n| cpu(n, "topology/thread_siblings_list"))
            .collect();
        cores.sort();
        cores.dedup();
        return (!cores.is_empty()).then_some(cores.len());
    }
    // ARM says how strong each core is.
    let all = numbers(&read("/sys/devices/system/cpu/present".into())?);
    let strength: Vec<u32> = all
        .into_iter()
        .filter_map(|n| cpu(n, "cpu_capacity")?.trim().parse().ok())
        .collect();
    stronger(&strength)
}

/// The cores that are not of the weakest kind; `None` when all are alike.
#[cfg(any(test, not(target_os = "macos")))]
fn stronger(strength: &[u32]) -> Option<usize> {
    let weakest = strength.iter().min()?;
    let fast = strength.iter().filter(|&s| s > weakest).count();
    (fast > 0).then_some(fast)
}

/// A list as Linux writes it: "0-3,8".
#[cfg(any(test, not(any(target_os = "macos", windows))))]
fn numbers(list: &str) -> Vec<usize> {
    list.trim()
        .split(',')
        .filter_map(|part| {
            let (from, to) = part.split_once('-').unwrap_or((part, part));
            Some(from.parse::<usize>().ok()?..=to.parse().ok()?)
        })
        .flatten()
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn seventy_percent_of_the_cores_up_to_eight() {
        let shares: Vec<i32> = [1, 2, 4, 8, 10, 12, 16]
            .map(|c| share(c, None, None))
            .to_vec();
        assert_eq!(shares, [1, 1, 3, 6, 7, 8, 8]);
    }

    #[test]
    fn never_more_than_one_for_each_physical_core() {
        assert_eq!(share(8, None, Some(4)), 4);
        assert_eq!(share(16, None, Some(8)), 8);
        assert_eq!(share(4, None, Some(4)), 3);
    }

    #[test]
    fn windows_lists_its_cores_in_records_of_their_own_sizes() {
        let record = |size: u8, class: u8| {
            let mut bytes = vec![0; usize::from(size)];
            bytes[4] = size;
            bytes[9] = class;
            bytes
        };
        let answer = [record(48, 1), record(56, 0), record(48, 1)].concat();
        assert_eq!(records(&answer), [1, 0, 1]);
        assert_eq!(records(&answer[..100]), [1]);
        assert!(records(&[0; 16]).is_empty());
    }

    #[test]
    fn fast_cores_are_used_where_there_are_two_kinds() {
        assert_eq!(share(8, Some(4), None), 4);
        assert_eq!(share(16, Some(12), None), 8);
        // A container may allow fewer than the machine has.
        assert_eq!(share(2, Some(6), None), 2);
        assert_eq!(numbers("0-3,8\n"), [0, 1, 2, 3, 8]);
        assert_eq!(stronger(&[446, 446, 1024, 871]), Some(2));
        assert_eq!(stronger(&[1024; 8]), None);
        assert_eq!(stronger(&[]), None);
    }
}
