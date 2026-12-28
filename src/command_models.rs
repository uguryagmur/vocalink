//! The small models that decide whether a doubtful phrase was a command.
//! Chosen by measurement: experiments/commands/RESULTS.md.

use crate::models::ModelSpec;

/// The first one is the default.
pub const COMMAND_MODELS: [ModelSpec; 3] = [
    ModelSpec {
        id: "qwen3.5-4b",
        name: "Qwen 3.5 4B",
        repo: "unsloth/Qwen3.5-4B-GGUF",
        file: "Qwen3.5-4B-Q4_K_M.gguf",
        bytes: 2_740_937_888,
        langs: &["en", "tr"],
        names: false,
        note: "Recommended. Uses about 4 GB of memory.",
    },
    ModelSpec {
        id: "qwen3.5-2b",
        name: "Qwen 3.5 2B (lighter)",
        repo: "unsloth/Qwen3.5-2B-GGUF",
        file: "Qwen3.5-2B-Q4_K_M.gguf",
        bytes: 1_280_835_840,
        langs: &["en", "tr"],
        names: false,
        note: "Uses about 2 GB of memory; a little less accurate.",
    },
    ModelSpec {
        id: "qwen3.5-9b",
        name: "Qwen 3.5 9B",
        repo: "unsloth/Qwen3.5-9B-GGUF",
        file: "Qwen3.5-9B-Q4_K_M.gguf",
        bytes: 5_680_522_464,
        langs: &["en", "tr"],
        names: false,
        note: "Uses about 8 GB of memory, for computers with 32 GB.",
    },
];
