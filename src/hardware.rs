//! What this computer can run: memory, processor, graphics.

use crate::threads;
use serde::Serialize;
use std::{path::Path, sync::OnceLock};

/// What the computer's makers call a gigabyte.
pub const GB: u64 = 1 << 30;

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Hardware {
    /// All of the computer's memory, in bytes.
    pub memory: u64,
    /// Memory the system does not see: what an integrated graphics chip keeps
    /// for itself. Counted only for the size of the computer.
    pub reserved: u64,
    pub cpu: String,
    /// Cores worth using for AI: the fast ones where there are two kinds.
    pub cores: usize,
    /// The graphics chip the models run on; empty when they run on the processor.
    pub gpu: String,
    /// Memory that the models may hold together, in bytes.
    pub budget: u64,
    /// One line for people.
    pub summary: String,
}

impl Hardware {
    /// From what was found out about a computer. `cores` counts all of them,
    /// `fast` the fast ones where there are two kinds.
    pub fn new(
        memory: u64,
        cpu: String,
        cores: usize,
        fast: Option<usize>,
        gpu: String,
    ) -> Hardware {
        let mut hardware = Hardware {
            memory,
            reserved: 0,
            budget: budget(memory, !gpu.is_empty()),
            cores: fast.unwrap_or(cores),
            summary: String::new(),
            cpu,
            gpu,
        };
        let mut parts = vec![hardware.cpu.clone(), format!("{cores} cores")];
        parts.retain(|p| !p.is_empty());
        parts.push(format!("{} GB memory", hardware.size_gb()));
        hardware.summary = parts.join(" · ");
        hardware
    }

    /// With `bytes` that the system does not see.
    pub fn with_reserved(mut self, bytes: u64) -> Hardware {
        self.reserved = bytes;
        // The line ends with the size.
        let end = self.summary.rfind(" · ").unwrap_or(0);
        self.summary.truncate(end);
        let size = format!(" · {} GB memory", self.size_gb());
        self.summary.push_str(&size);
        self
    }

    /// The size the computer is sold as. A Mac names it; others keep a little of
    /// the memory back: a 16 GB computer shows some 15.4, one with 48 GB 46.9.
    pub fn size_gb(&self) -> u64 {
        let gb = (self.memory + self.reserved).div_ceil(GB);
        match self.gpu.is_empty() && gb > 8 {
            true => gb.next_multiple_of(4),
            false => gb,
        }
    }
}

/// A Mac's graphics chip may use about two thirds of the memory, three quarters
/// above 36 GB; elsewhere the models may have half.
fn budget(memory: u64, gpu: bool) -> u64 {
    match gpu {
        false => memory / 2,
        true if memory > 36 * GB => memory / 4 * 3,
        true => memory / 3 * 2,
    }
}

/// `VOCALINK_MEMORY_GB`, for tests and for people who know better.
fn told(value: Option<String>) -> Option<u64> {
    let gb: f64 = value?.trim().parse().ok()?;
    (1.0..=4096.0)
        .contains(&gb)
        .then_some((gb * GB as f64) as u64)
}

pub fn get() -> &'static Hardware {
    static FOUND: OnceLock<Hardware> = OnceLock::new();
    FOUND.get_or_init(|| {
        let mut found = found();
        if let Some(memory) = told(std::env::var("VOCALINK_MEMORY_GB").ok()) {
            found.memory = memory;
            found.reserved = 0;
        }
        Hardware::new(
            found.memory,
            found.cpu,
            found.cores,
            threads::fast_cores(),
            found.gpu,
        )
        .with_reserved(found.reserved)
    })
}

/// Bytes this user may still write to the disk that holds `dir`, which need not
/// exist yet. `None` when the system does not say.
pub fn free_space(dir: &Path) -> Option<u64> {
    let dir = std::path::absolute(dir).ok()?;
    // Asking follows links, so this is the disk the files will be on.
    free(dir.ancestors().find(|p| p.is_dir())?)
}

#[cfg(unix)]
fn free(dir: &Path) -> Option<u64> {
    use std::os::unix::ffi::OsStrExt;
    let dir = std::ffi::CString::new(dir.as_os_str().as_bytes()).ok()?;
    // SAFETY: a structure of numbers only.
    let mut disk: libc::statvfs = unsafe { std::mem::zeroed() };
    // SAFETY: `dir` ends in zero, and `disk` is the structure that is filled.
    let told = unsafe { libc::statvfs(dir.as_ptr(), &mut disk) } == 0;
    // The numbers have other types on a Mac than on Linux.
    #[allow(clippy::unnecessary_cast)]
    told.then(|| (disk.f_bavail as u64).saturating_mul(disk.f_frsize as u64))
}

#[cfg(windows)]
fn free(dir: &Path) -> Option<u64> {
    use std::os::windows::ffi::OsStrExt;
    use windows_sys::Win32::Storage::FileSystem::GetDiskFreeSpaceExW;
    let dir: Vec<u16> = dir.as_os_str().encode_wide().chain([0]).collect();
    let mut bytes = 0;
    let none = std::ptr::null_mut();
    // SAFETY: `dir` ends in zero; the two numbers not wanted may be left out.
    let told = unsafe { GetDiskFreeSpaceExW(dir.as_ptr(), &mut bytes, none, none) } != 0;
    told.then_some(bytes)
}

struct Found {
    memory: u64,
    reserved: u64,
    cpu: String,
    cores: usize,
    gpu: String,
}

/// When the system does not say, a modest computer is assumed.
const UNKNOWN_MEMORY: u64 = 8 * GB;

fn logical_cores() -> usize {
    std::thread::available_parallelism().map_or(4, |n| n.get())
}

#[cfg(target_os = "macos")]
fn found() -> Found {
    let number = |name| Some(u64::from_ne_bytes(threads::sysctl(name)?.try_into().ok()?));
    let cpu = threads::sysctl(c"machdep.cpu.brand_string")
        .map(|b| {
            String::from_utf8_lossy(&b)
                .trim_end_matches('\0')
                .to_string()
        })
        .unwrap_or_default();
    let cores = threads::sysctl(c"hw.physicalcpu")
        .and_then(|b| Some(u32::from_ne_bytes(b.try_into().ok()?) as usize));
    Found {
        memory: number(c"hw.memsize").unwrap_or(UNKNOWN_MEMORY),
        reserved: 0,
        // The models use Metal; on an Intel Mac they have no chip to count on.
        gpu: if cpu.starts_with("Apple") {
            cpu.clone()
        } else {
            String::new()
        },
        cores: cores.unwrap_or_else(logical_cores),
        cpu,
    }
}

#[cfg(windows)]
fn found() -> Found {
    use windows_sys::Win32::System::{
        Registry::{RegGetValueW, HKEY_LOCAL_MACHINE, RRF_RT_REG_SZ},
        SystemInformation::{GlobalMemoryStatusEx, MEMORYSTATUSEX},
    };
    let wide = |text: &str| -> Vec<u16> { text.encode_utf16().chain([0]).collect() };
    let mut status = MEMORYSTATUSEX {
        dwLength: size_of::<MEMORYSTATUSEX>() as u32,
        // SAFETY: a structure of numbers only.
        ..unsafe { std::mem::zeroed() }
    };
    // SAFETY: `status` says its own size.
    let told = unsafe { GlobalMemoryStatusEx(&mut status) } != 0;
    let mut name = [0u16; 128];
    let mut len = size_of_val(&name) as u32;
    // SAFETY: the strings end in zero and `len` is the size of `name`.
    let code = unsafe {
        RegGetValueW(
            HKEY_LOCAL_MACHINE,
            wide("HARDWARE\\DESCRIPTION\\System\\CentralProcessor\\0").as_ptr(),
            wide("ProcessorNameString").as_ptr(),
            RRF_RT_REG_SZ,
            std::ptr::null_mut(),
            name.as_mut_ptr().cast(),
            &mut len,
        )
    };
    let cpu = match code {
        0 => String::from_utf16_lossy(&name[..(len as usize / 2).saturating_sub(1)]),
        _ => String::new(),
    };
    let cores = threads::core_strengths().len();
    Found {
        reserved: 0,
        memory: if told {
            status.ullTotalPhys
        } else {
            UNKNOWN_MEMORY
        },
        cpu: cpu.trim().to_string(),
        cores: if cores > 0 { cores } else { logical_cores() },
        // Built without GPU support: everything runs on the processor.
        gpu: String::new(),
    }
}

#[cfg(not(any(target_os = "macos", windows)))]
fn found() -> Found {
    let read = |path| std::fs::read_to_string(path).unwrap_or_default();
    let cpuinfo = read("/proc/cpuinfo");
    // A container may be given less than the computer has: version 2 of the
    // kernel's control groups, then version 1.
    let limits = [
        read("/sys/fs/cgroup/memory.max"),
        read("/sys/fs/cgroup/memory/memory.limit_in_bytes"),
    ];
    let memory = linux::memory(&read("/proc/meminfo"), &limits).unwrap_or(UNKNOWN_MEMORY);
    // A container with a share of the memory has that and no more.
    let whole = linux::memory(&read("/proc/meminfo"), &[]) == Some(memory);
    Found {
        memory,
        reserved: if whole {
            linux::reserved(Path::new("/sys/class/drm"))
        } else {
            0
        },
        cpu: linux::cpu_name(&cpuinfo),
        cores: linux::cores(&cpuinfo).unwrap_or_else(logical_cores),
        // Built without GPU support: everything runs on the processor.
        gpu: String::new(),
    }
}

/// Reading what Linux says.
#[cfg(any(test, not(any(target_os = "macos", windows))))]
mod linux {
    /// The memory of the computer, or the container's share of it.
    pub fn memory(meminfo: &str, limits: &[String]) -> Option<u64> {
        let total = meminfo.lines().find_map(|l| l.strip_prefix("MemTotal:"))?;
        let total: u64 = total.split_whitespace().next()?.parse().ok()?;
        // "max", or a number beyond any computer, means no limit.
        let limit = limits.iter().filter_map(|l| l.trim().parse::<u64>().ok());
        limit.chain([total * 1024]).min()
    }

    /// What integrated AMD graphics chips keep of the memory for themselves.
    /// Only such a chip measures `vddnb`, the voltage of the processor's memory
    /// controller side; a graphics card has memory of its own.
    pub fn reserved(drm: &std::path::Path) -> u64 {
        let entries = |dir: std::path::PathBuf| {
            std::fs::read_dir(dir)
                .into_iter()
                .flatten()
                .filter_map(|e| e.ok().map(|e| e.path()))
        };
        let read = |path| std::fs::read_to_string(path).unwrap_or_default();
        let integrated = |device: &std::path::PathBuf| {
            entries(device.join("hwmon")).any(|h| read(h.join("in1_label")).trim() == "vddnb")
        };
        entries(drm.into())
            // Not the connectors, "card1-DP-1".
            .filter(|p| {
                let name = p.file_name().and_then(|n| n.to_str()).unwrap_or("");
                name.starts_with("card") && !name.contains('-')
            })
            .map(|card| card.join("device"))
            .filter(integrated)
            .filter_map(|d| {
                read(d.join("mem_info_vram_total"))
                    .trim()
                    .parse::<u64>()
                    .ok()
            })
            .sum()
    }

    /// The value of the first `key : value` line.
    fn field<'a>(line: &'a str, key: &str) -> Option<&'a str> {
        let (name, value) = line.split_once(':')?;
        (name.trim() == key).then_some(value.trim())
    }

    pub fn cpu_name(cpuinfo: &str) -> String {
        let name = ["model name", "Model", "Processor"]
            .iter()
            .find_map(|key| cpuinfo.lines().find_map(|l| field(l, key)));
        name.unwrap_or_default().to_string()
    }

    /// Physical cores: hyper-threads of one core count once.
    pub fn cores(cpuinfo: &str) -> Option<usize> {
        let mut chip = "";
        let mut cores = std::collections::HashSet::new();
        for line in cpuinfo.lines() {
            if let Some(id) = field(line, "physical id") {
                chip = id;
            } else if let Some(core) = field(line, "core id") {
                cores.insert((chip, core));
            }
        }
        // ARM lists neither; there every processor is a core.
        let processors = cpuinfo.lines().filter_map(|l| field(l, "processor"));
        Some(match cores.len() {
            0 => processors.count(),
            n => n,
        })
        .filter(|&n| n > 0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const MEMINFO: &str = "MemTotal:       16197432 kB\nMemFree:         1000000 kB\n";

    #[test]
    fn a_computer_has_the_size_it_was_sold_with() {
        let size = |tenths: u64, gpu: &str| {
            Hardware::new(tenths * GB / 10, String::new(), 8, None, gpu.into()).size_gb()
        };
        for (shown, sold) in [
            (76, 8),
            (154, 16),
            (232, 24),
            (312, 32),
            (469, 48),
            (626, 64),
        ] {
            assert_eq!(size(shown, ""), sold);
        }
        assert_eq!(size(180, "Apple M3"), 18);
        assert_eq!(size(360, "Apple M4"), 36);
    }

    #[test]
    fn what_the_graphics_chip_keeps_is_part_of_the_size() {
        let drm = std::env::temp_dir().join(format!("vocalink-drm-{}", std::process::id()));
        let card = |name: &str, label: &str| {
            let device = drm.join(name).join("device");
            std::fs::create_dir_all(device.join("hwmon/hwmon3")).unwrap();
            std::fs::write(device.join("hwmon/hwmon3/in1_label"), label).unwrap();
            std::fs::write(device.join("mem_info_vram_total"), "4294967296\n").unwrap();
        };
        card("card0", "vddgfx2\n"); // a graphics card
        assert_eq!(linux::reserved(&drm), 0);
        card("card1", "vddnb\n");
        card("card1-DP-1", "vddnb\n");
        assert_eq!(linux::reserved(&drm), 4 * GB);
        std::fs::remove_dir_all(&drm).unwrap();

        let owner = Hardware::new(29_028_519_936, "x86".into(), 8, None, String::new());
        assert_eq!(owner.size_gb(), 28);
        let owner = owner.with_reserved(4 * GB);
        assert_eq!(owner.summary, "x86 · 8 cores · 32 GB memory");
        // The models get what the system has.
        assert_eq!(owner.budget, 29_028_519_936 / 2);
    }

    #[test]
    fn memory_is_the_computers_or_the_containers() {
        let total = Some(16_197_432 * 1024);
        let limits = |a: &str, b: &str| [a.to_string(), b.to_string()];
        assert_eq!(linux::memory(MEMINFO, &limits("", "")), total);
        assert_eq!(linux::memory(MEMINFO, &limits("max\n", "")), total);
        let v1_unlimited = limits("", "9223372036854771712\n");
        assert_eq!(linux::memory(MEMINFO, &v1_unlimited), total);
        let four = Some(4 * GB);
        assert_eq!(linux::memory(MEMINFO, &limits("4294967296\n", "")), four);
        assert_eq!(linux::memory(MEMINFO, &limits("", "4294967296\n")), four);
        assert_eq!(linux::memory("nothing", &limits("", "")), None);
    }

    #[test]
    fn hyper_threads_are_not_cores() {
        let one = |p: usize, chip: usize, core: usize| {
            format!(
                "processor\t: {p}\nmodel name\t: AMD Ryzen 7 5800X\n\
                 physical id\t: {chip}\ncore id\t\t: {core}\n\n"
            )
        };
        let text = [one(0, 0, 0), one(1, 0, 1), one(2, 0, 0), one(3, 0, 1)].concat();
        assert_eq!(linux::cores(&text), Some(2));
        assert_eq!(linux::cpu_name(&text), "AMD Ryzen 7 5800X");
        let two_chips = [one(0, 0, 0), one(1, 1, 0)].concat();
        assert_eq!(linux::cores(&two_chips), Some(2));
        let arm = "processor\t: 0\n\nprocessor\t: 1\n\nModel\t\t: Raspberry Pi 5\n";
        assert_eq!(linux::cores(arm), Some(2));
        assert_eq!(linux::cpu_name(arm), "Raspberry Pi 5");
        assert_eq!(linux::cores(""), None);
    }

    #[test]
    fn the_models_get_part_of_the_memory() {
        assert_eq!(budget(16 * GB, false), 8 * GB);
        assert_eq!(budget(24 * GB, true), 16 * GB);
        assert_eq!(budget(36 * GB, true), 24 * GB);
        assert_eq!(budget(48 * GB, true), 36 * GB);
    }

    #[test]
    fn the_summary_is_for_people() {
        let mac = Hardware::new(16 * GB, "Apple M1".into(), 8, Some(4), "Apple M1".into());
        assert_eq!(mac.summary, "Apple M1 · 8 cores · 16 GB memory");
        assert_eq!(mac.cores, 4);
        let linux = Hardware::new(16_197_432 * 1024, String::new(), 8, None, String::new());
        assert_eq!(linux.summary, "8 cores · 16 GB memory");
        assert_eq!(linux.size_gb(), 16);
        // It keeps some of its memory back and is still the computer sold.
        let big = Hardware::new(469 * GB / 10, String::new(), 16, None, String::new());
        assert_eq!(big.summary, "16 cores · 48 GB memory");
    }

    #[test]
    fn the_free_space_is_asked_of_the_nearest_folder() {
        let missing = std::env::temp_dir().join("vocalink-not-there/models");
        assert!(free_space(&missing).unwrap() > 0);
        assert!(free_space(Path::new("not-there-either")).is_some());
    }

    #[test]
    fn the_memory_can_be_told() {
        assert_eq!(told(Some("8".into())), Some(8 * GB));
        for nonsense in ["", "lots", "-8", "0", "1e99", "NaN"] {
            assert_eq!(told(Some(nonsense.into())), None, "{nonsense}");
        }
        assert_eq!(told(None), None);
    }
}
