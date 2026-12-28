//! The one door to the internet. Every connection that leaves this computer
//! shows the user's IP address to someone, so nothing may connect without a
//! [`Permit`], and a permit is only given when the user's network switch is on
//! or the user allowed this one use. No other module may use an HTTP client.

use crate::fault::{Fault, OFFLINE};
use anyhow::Result;
use std::{
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc,
    },
    time::Duration,
};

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
        if self.once || self.net.is_on() {
            return Ok(());
        }
        let message = format!(
            "the network is switched off, so {} was not contacted",
            self.host
        );
        Err(Fault::new(OFFLINE, message).into())
    }

    /// The HTTP client for this permit.
    pub fn agent(&self) -> ureq::Agent {
        ureq::AgentBuilder::new()
            .timeout_connect(Duration::from_secs(30))
            .timeout_read(Duration::from_secs(60))
            .build()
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
}
