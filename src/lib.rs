//! VocalInk: write by talking, listen to what you wrote. AGENTS.md explains how
//! the parts fit together and which rules hold between them.

pub mod assistant;
pub mod cloud;
pub mod diagram;
pub mod dialogs;
pub mod doc;
pub mod editing;
pub mod fault;
pub mod formats;
pub mod hardware;
pub mod languages;
pub mod models;
pub mod net;
pub mod prompts;
pub mod recordings;
pub mod sandbox;
pub mod settings;
pub mod speech;
pub mod store;
pub mod threads;
pub mod web;
#[cfg(target_os = "macos")]
pub mod window;
pub mod worker;
