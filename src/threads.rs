//! How many threads the AI models get. Where the processor has two kinds of
//! cores, one per fast core: the slow ones are left for the editor and the
//! voice. Otherwise 70 % of the computer's cores, which leaves the rest for
//! them. Never more than 8, because more made the speech models slower when
//! measured (8 cores, 16 threads: 11 and 16 threads were both behind 8).
//! `VOCALINK_THREADS` overrides it.
//!
//! The assistant helper includes this file too, so it uses nothing else of ours.

pub fn for_ai() -> i32 {
    let wanted = std::env::var("VOCALINK_THREADS")
        .ok()
        .and_then(|v| v.parse().ok());
    wanted.filter(|&n| n > 0).unwrap_or_else(|| {
        let cores = std::thread::available_parallelism().map_or(4, |n| n.get());
        share(cores, fast_cores())
    })
}

/// For `cores` that may be used, `fast` of the machine's being the fast kind.
fn share(cores: usize, fast: Option<usize>) -> i32 {
    // 70 %, rounded to the nearest whole thread.
    let wanted = fast.map_or((cores * 7 + 5) / 10, |fast| fast.min(cores));
    wanted.clamp(1, 8) as i32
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

/// The number of fast cores, on a processor that has two kinds.
#[cfg(not(target_os = "macos"))]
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
#[cfg(any(test, not(target_os = "macos")))]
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
            .map(|c| share(c, None))
            .to_vec();
        assert_eq!(shares, [1, 1, 3, 6, 7, 8, 8]);
    }

    #[test]
    fn fast_cores_are_used_where_there_are_two_kinds() {
        assert_eq!(share(8, Some(4)), 4);
        assert_eq!(share(16, Some(12)), 8);
        // A container may allow fewer than the machine has.
        assert_eq!(share(2, Some(6)), 2);
        assert_eq!(numbers("0-3,8\n"), [0, 1, 2, 3, 8]);
        assert_eq!(stronger(&[446, 446, 1024, 871]), Some(2));
        assert_eq!(stronger(&[1024; 8]), None);
        assert_eq!(stronger(&[]), None);
    }
}
