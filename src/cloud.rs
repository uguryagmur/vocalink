//! AI services on the internet, used only with the user's own key and only
//! through a [`Permit`].

use crate::{net::Permit, settings::Service};
use anyhow::{bail, Result};
use serde_json::Value;

/// The host that sees the user's IP address and data, for asking permission.
pub fn host(_service: &Service) -> Result<String> {
    bail!("cloud services are not built yet")
}

/// Writes down a 16 kHz mono WAV.
pub fn transcribe(
    _permit: &Permit,
    _service: &Service,
    _key: &str,
    _wav: &[u8],
    _lang: &str,
    _names: &[String],
) -> Result<String> {
    bail!("cloud services are not built yet")
}

/// Asks a language model for one JSON answer in the shape of `schema`.
pub fn ask(
    _permit: &Permit,
    _service: &Service,
    _key: &str,
    _system: &str,
    _user: &str,
    _schema: &Value,
) -> Result<Value> {
    bail!("cloud services are not built yet")
}
