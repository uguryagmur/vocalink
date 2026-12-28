//! The one door to the internet. Every connection that leaves this computer
//! shows the user's IP address to someone, so nothing may connect without a
//! [`Permit`], and a permit is only given when the user's network switch is on
//! or the user allowed this one use. No other module may use an HTTP client.
//! A service on this computer (loopback) needs no switch: nothing leaves.

use crate::{
    fault::{Fault, OFFLINE},
    models::download::HOST,
};
use anyhow::{anyhow, bail, Result};
use serde_json::Value;
use std::{
    io::{self, Read},
    net::{SocketAddr, ToSocketAddrs},
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc,
    },
    time::{Duration, SystemTime, UNIX_EPOCH},
};

/// How long a service may take for one answer.
const ANSWER_WITHIN: Duration = Duration::from_secs(180);
/// No answer is anywhere near this long.
const LONGEST_ANSWER: u64 = 8 << 20;

/// Does `host` mean this computer?
pub fn loopback(host: &str) -> bool {
    matches!(host, "localhost" | "127.0.0.1" | "::1" | "[::1]")
}

/// Scheme, host and port of an address VocalInk may be pointed at: encrypted,
/// or on this computer. Read by the same parser that later connects, so that
/// what the user is told and what is contacted cannot differ.
pub fn address(url: &str) -> Result<(String, String, Option<u16>)> {
    let odd = |c: char| c.is_whitespace() || c.is_control() || "@?#\\".contains(c);
    let parsed = ureq::get(url)
        .request_url()
        .ok()
        .filter(|_| !url.contains(odd))
        .ok_or_else(|| anyhow!("this is not a web address"))?;
    let (scheme, host) = (parsed.scheme(), parsed.host());
    if scheme != "https" && !(scheme == "http" && loopback(host)) {
        bail!("the address must use https (http only for a service on this computer)");
    }
    Ok((scheme.to_string(), host.to_string(), parsed.port()))
}

/// The hosts a permit for `permitted` covers. Model downloads are sent on from
/// Hugging Face to its own download servers.
fn covers(permitted: &str, host: &str) -> bool {
    host.eq_ignore_ascii_case(permitted)
        || (permitted == HOST && (host.ends_with(".hf.co") || host.ends_with(".huggingface.co")))
}

#[derive(Clone)]
pub struct Net {
    on: Arc<AtomicBool>,
}

/// Leave to talk to one host. Long jobs call [`Permit::check`] as they go, so
/// that switching the network off stops them too.
#[derive(Clone)]
pub struct Permit {
    net: Net,
    once: bool,
    host: String,
}

impl Net {
    pub fn new(on: bool) -> Net {
        Net {
            on: Arc::new(AtomicBool::new(on)),
        }
    }

    pub fn set(&self, on: bool) {
        self.on.store(on, Ordering::Relaxed);
    }

    pub fn is_on(&self) -> bool {
        self.on.load(Ordering::Relaxed)
    }

    /// `once`: the user was asked about this one use and said yes.
    pub fn permit(&self, host: &str, once: bool) -> Result<Permit> {
        let permit = Permit {
            net: self.clone(),
            once,
            host: host.to_string(),
        };
        permit.check()?;
        Ok(permit)
    }
}

impl Permit {
    pub fn check(&self) -> Result<()> {
        if self.once || self.net.is_on() || loopback(&self.host) {
            return Ok(());
        }
        let message = format!(
            "the network is switched off, so {} was not contacted",
            self.host
        );
        Err(Fault::new(OFFLINE, message).into())
    }

    /// The HTTP client for this permit. It connects to nothing the permit does
    /// not cover, whatever a redirect says, ignores proxy settings of the
    /// environment, and says no more about us than the name.
    pub fn agent(&self) -> ureq::Agent {
        let permit = self.clone();
        let redirects = if self.host == HOST { 5 } else { 0 };
        ureq::AgentBuilder::new()
            .timeout_connect(Duration::from_secs(30))
            .timeout_read(Duration::from_secs(60))
            .user_agent("VocalInk")
            .try_proxy_from_env(false)
            .https_only(!loopback(&self.host))
            .redirects(redirects)
            .resolver(move |netloc: &str| permit.resolve(netloc))
            .build()
    }

    /// Every connection looks its address up here first.
    fn resolve(&self, netloc: &str) -> io::Result<Vec<SocketAddr>> {
        let refused = |why: String| io::Error::new(io::ErrorKind::PermissionDenied, why);
        self.check().map_err(|e| refused(e.to_string()))?;
        let host = netloc.rsplit_once(':').map_or(netloc, |(host, _)| host);
        if !covers(&self.host, host) {
            return Err(refused(format!("{host} was not permitted")));
        }
        let mut found: Vec<SocketAddr> = netloc.to_socket_addrs()?.collect();
        if loopback(host) {
            found.retain(|a| a.ip().is_loopback());
        }
        Ok(found)
    }

    /// Sends `body` to a service and waits for the whole answer, also when that
    /// is a refusal.
    pub fn post(&self, url: &str, headers: &[(&str, &str)], body: Body) -> Result<Reply> {
        self.check()?;
        let (kind, data) = body.encode()?;
        let mut request = self
            .agent()
            .post(url)
            .timeout(ANSWER_WITHIN)
            .set("Content-Type", &kind);
        for (name, value) in headers {
            request = request.set(name, value);
        }
        // The library's own error texts are not passed on: they are no help to
        // the user and could repeat a header, which holds the key.
        let unreachable = || {
            if loopback(&self.host) {
                anyhow!("cannot connect to the service on this computer; is it running?")
            } else {
                anyhow!(
                    "cannot connect to {}; check your internet connection",
                    self.host
                )
            }
        };
        let response = match request.send_bytes(&data) {
            Ok(response) | Err(ureq::Error::Status(_, response)) => response,
            Err(ureq::Error::Transport(_)) => return Err(unreachable()),
        };
        let status = response.status();
        let mut body = Vec::new();
        response
            .into_reader()
            .take(LONGEST_ANSWER)
            .read_to_end(&mut body)
            .map_err(|_| unreachable())?;
        Ok(Reply { status, body })
    }
}

/// What a service answered.
pub struct Reply {
    pub status: u16,
    pub body: Vec<u8>,
}

impl Reply {
    /// What the service says went wrong, in the places services put it, without
    /// `secret`: masked before the text is cut, or part of it could stay.
    pub fn error_message(&self, secret: &str) -> String {
        let Ok(body) = serde_json::from_slice::<Value>(&self.body) else {
            return String::new();
        };
        let error = &body["error"];
        let text = [error, &body["message"], &body["detail"]]
            .into_iter()
            .find_map(Value::as_str)
            .or_else(|| error["message"].as_str())
            .unwrap_or_default();
        // Words such as "insufficient_quota" are often only in the code.
        let code = [&error["code"], &error["type"]]
            .into_iter()
            .filter_map(Value::as_str)
            .collect::<Vec<_>>()
            .join(" ");
        let mut said = format!("{text} {code}");
        if !secret.is_empty() {
            said = said.replace(secret, "…");
        }
        said.trim().chars().take(300).collect()
    }
}

/// What is sent to a service.
pub enum Body<'a> {
    Json(&'a Value),
    /// A form with text fields and one file, `file`.
    Form {
        fields: &'a [(&'a str, &'a str)],
        name: &'a str,
        kind: &'a str,
        data: &'a [u8],
    },
}

impl Body<'_> {
    /// The content type and the bytes.
    fn encode(&self) -> Result<(String, Vec<u8>)> {
        match *self {
            Body::Json(value) => Ok(("application/json".into(), serde_json::to_vec(value)?)),
            Body::Form {
                fields,
                name,
                kind,
                data,
            } => {
                // Nothing sent can be guessed to contain the time in nanoseconds.
                let now = SystemTime::now().duration_since(UNIX_EPOCH)?;
                let boundary = format!("vocalink-{}", now.as_nanos());
                let mut out = Vec::new();
                for (field, value) in fields {
                    let part = format!(
                        "--{boundary}\r\nContent-Disposition: form-data; name=\"{field}\"\r\n\r\n{value}\r\n"
                    );
                    out.extend(part.into_bytes());
                }
                let head = format!(
                    "--{boundary}\r\nContent-Disposition: form-data; name=\"file\"; filename=\"{name}\"\r\nContent-Type: {kind}\r\n\r\n"
                );
                out.extend(head.into_bytes());
                out.extend(data);
                out.extend(format!("\r\n--{boundary}--\r\n").into_bytes());
                Ok((format!("multipart/form-data; boundary={boundary}"), out))
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn nothing_goes_out_unless_allowed() {
        let net = Net::new(false);
        let refused = net.permit("example.org", false).err().unwrap();
        assert_eq!(refused.downcast_ref::<Fault>().unwrap().code, OFFLINE);
        assert!(net.permit("example.org", true).is_ok());
        net.set(true);
        let permit = net.permit("example.org", false).unwrap();
        assert!(permit.check().is_ok());
        net.set(false);
        assert!(permit.check().is_err(), "a running job has to stop");
    }

    #[test]
    fn this_computer_needs_no_switch() {
        let net = Net::new(false);
        for host in ["localhost", "127.0.0.1", "::1", "[::1]"] {
            assert!(net.permit(host, false).is_ok(), "{host}");
        }
        for host in ["127.0.0.1.example.org", "localhost.example.org", "0.0.0.0"] {
            assert!(net.permit(host, false).is_err(), "{host}");
        }
    }

    #[test]
    fn only_the_model_download_may_be_sent_on() {
        assert!(covers(HOST, "us.aws.cdn.hf.co"));
        assert!(covers(HOST, "cdn-lfs.huggingface.co"));
        assert!(!covers(HOST, "evilhf.co"));
        assert!(!covers(HOST, "example.org"));
        assert!(!covers("api.example.org", "us.aws.cdn.hf.co"));
        assert!(!covers("example.org", "cdn.example.org"));
    }

    #[test]
    fn a_permit_reaches_only_its_own_host_and_only_while_allowed() {
        let net = Net::new(true);
        let permit = net.permit("example.invalid", false).unwrap();
        assert!(permit.resolve("other.invalid:443").is_err());
        assert!(permit.resolve("127.0.0.1:443").is_err());
        net.set(false);
        let refused = permit.resolve("example.invalid:443").unwrap_err();
        assert_eq!(refused.kind(), io::ErrorKind::PermissionDenied);
    }
}
