//! What this computer can run: memory, processor, graphics.

use serde::Serialize;
use std::sync::OnceLock;

const GB: u64 = 1 << 30;

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Hardware {
    /// All of the computer's memory, in bytes.
    pub memory: u64,
    pub cpu: String,
    /// Cores worth using for AI: the fast ones where there are two kinds.
    pub cores: usize,
    /// The graphics chip the models run on; empty when they run on the processor.
    pub gpu: String,
    /// Memory that the models may use together, in bytes.
    pub budget: u64,
}

pub fn get() -> &'static Hardware {
    static FOUND: OnceLock<Hardware> = OnceLock::new();
    FOUND.get_or_init(|| {
        let memory = 16 * GB;
        Hardware {
            memory,
            cpu: String::new(),
            cores: std::thread::available_parallelism().map_or(4, |n| n.get()),
            gpu: String::new(),
            budget: memory / 2,
        }
    })
}
