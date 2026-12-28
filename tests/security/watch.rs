//! Looks at the running program from outside: its process tree, the filter on
//! each process and every internet socket it holds (Linux, from /proc).

use std::{
    collections::{BTreeSet, HashMap, HashSet},
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc,
    },
    thread::JoinHandle,
    time::Duration,
};

const TABLES: [&str; 8] = ["tcp", "tcp6", "udp", "udp6", "raw", "raw6", "icmp", "icmp6"];

#[derive(Default)]
pub struct Seen {
    pub samples: u64,
    /// Command lines of every process that was looked at.
    pub processes: BTreeSet<String>,
    /// Sockets that could reach past this computer.
    pub outside: BTreeSet<String>,
    /// How many of its sockets on this computer were seen: proof of looking.
    pub local: HashSet<u64>,
}

/// `pid` and everything it started.
pub fn tree(pid: u32) -> Vec<u32> {
    let parents: Vec<(u32, u32)> = std::fs::read_dir("/proc")
        .unwrap()
        .filter_map(|e| e.ok()?.file_name().to_str()?.parse().ok())
        .filter_map(|p| Some((p, crate::common::parent(p)?)))
        .collect();
    let mut all = vec![pid];
    let mut i = 0;
    while i < all.len() {
        let parent = all[i];
        all.extend(parents.iter().filter(|(_, pp)| *pp == parent).map(|p| p.0));
        i += 1;
    }
    all
}

pub fn command_line(pid: u32) -> String {
    let raw = std::fs::read(format!("/proc/{pid}/cmdline")).unwrap_or_default();
    String::from_utf8_lossy(&raw).replace('\0', " ")
}

/// Is the process under a system call filter (seccomp mode 2)?
pub fn filtered(pid: u32) -> bool {
    std::fs::read_to_string(format!("/proc/{pid}/status"))
        .is_ok_and(|s| s.lines().any(|l| l == "Seccomp:\t2"))
}

/// An address from /proc/net: hex, in groups of four bytes in host order.
fn address(hex: &str) -> std::net::IpAddr {
    let bytes: Vec<u8> = (0..hex.len() / 8)
        .flat_map(|i| {
            u32::from_str_radix(&hex[i * 8..i * 8 + 8], 16)
                .unwrap()
                .to_ne_bytes()
        })
        .collect();
    match <[u8; 4]>::try_from(bytes.as_slice()) {
        Ok(v4) => v4.into(),
        Err(_) => std::net::Ipv6Addr::from(<[u8; 16]>::try_from(bytes).unwrap()).to_canonical(),
    }
}

pub fn sample(pid: u32, seen: &mut Seen) {
    let mut held: HashMap<u64, String> = HashMap::new();
    for p in tree(pid) {
        let name = command_line(p);
        let Ok(fds) = std::fs::read_dir(format!("/proc/{p}/fd")) else {
            continue;
        };
        for fd in fds.flatten() {
            let Ok(link) = std::fs::read_link(fd.path()) else {
                continue;
            };
            let inode = link
                .to_str()
                .and_then(|l| l.strip_prefix("socket:[")?.strip_suffix(']')?.parse().ok());
            if let Some(inode) = inode {
                held.insert(inode, name.clone());
            }
        }
        if !name.is_empty() {
            seen.processes.insert(name);
        }
    }
    for table in TABLES {
        let Ok(text) = std::fs::read_to_string(format!("/proc/net/{table}")) else {
            continue;
        };
        for line in text.lines().skip(1) {
            let fields: Vec<&str> = line.split_whitespace().collect();
            let Some(name) = fields
                .get(9)
                .and_then(|i| held.get(&i.parse().unwrap_or(0)))
            else {
                continue;
            };
            let end = |f: &str| address(f.split_once(':').unwrap().0);
            let (here, there) = (end(fields[1]), end(fields[2]));
            if here.is_loopback() && (there.is_loopback() || there.is_unspecified()) {
                seen.local.insert(fields[9].parse().unwrap());
            } else {
                seen.outside
                    .insert(format!("{table} {here} -> {there} held by {name}"));
            }
        }
    }
    seen.samples += 1;
}

/// Samples the tree of `pid` again and again until stopped.
pub struct Watch {
    stop: Arc<AtomicBool>,
    thread: JoinHandle<Seen>,
}

impl Watch {
    pub fn start(pid: u32) -> Watch {
        let stop = Arc::new(AtomicBool::new(false));
        let stopped = stop.clone();
        let thread = std::thread::spawn(move || {
            let mut seen = Seen::default();
            while !stopped.load(Ordering::Relaxed) {
                sample(pid, &mut seen);
                std::thread::sleep(Duration::from_millis(1));
            }
            seen
        });
        Watch { stop, thread }
    }

    pub fn finish(self) -> Seen {
        self.stop.store(true, Ordering::Relaxed);
        self.thread.join().unwrap()
    }
}
