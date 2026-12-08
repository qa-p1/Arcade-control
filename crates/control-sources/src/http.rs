//! HTTP GET for the registries named in SPEC §4.2 (AUR RPC, Flathub,
//! formulae.brew.sh, crates.io, PyPI, npm). Nothing else is contacted.

use std::collections::HashMap;
#[cfg(feature = "net")]
use std::time::Duration;

pub trait Http: Send + Sync {
    fn get(&self, url: &str) -> Result<String, String>;
    /// A Sparkle appcast an installed app names itself (`SUFeedURL`): the one
    /// case where Control contacts a host that is not a package registry, and
    /// only over HTTPS (SPEC §4.4).
    fn feed(&self, url: &str) -> Result<String, String> {
        self.get(url)
    }
}

pub struct UreqHttp {
    #[cfg(feature = "net")]
    agent: ureq::Agent,
}

impl UreqHttp {
    #[cfg(not(feature = "net"))]
    pub fn new() -> UreqHttp {
        UreqHttp {}
    }

    #[cfg(feature = "net")]
    pub fn new() -> UreqHttp {
        let config = ureq::Agent::config_builder()
            .timeout_global(Some(Duration::from_secs(20)))
            .user_agent(concat!("arcade-control/", env!("CARGO_PKG_VERSION"), " (+https://github.com/qa-p1/Arcade-control)"))
            .build();
        UreqHttp { agent: config.into() }
    }
}

impl Default for UreqHttp {
    fn default() -> Self {
        UreqHttp::new()
    }
}

/// Hosts Control may contact (SPEC §5: "Network use: package sources and registries only").
pub const ALLOWED_HOSTS: &[&str] = &[
    "aur.archlinux.org",
    "flathub.org",
    "dl.flathub.org",
    "formulae.brew.sh",
    "crates.io",
    "index.crates.io",
    "pypi.org",
    "registry.npmjs.org",
    "api.github.com",
    "github.com",
    "api.snapcraft.io",
];

pub fn host_allowed(url: &str) -> bool {
    let Some(rest) = url.strip_prefix("https://") else { return false };
    let host = rest.split(['/', '?', ':']).next().unwrap_or("");
    ALLOWED_HOSTS.contains(&host)
}

impl Http for UreqHttp {
    fn feed(&self, url: &str) -> Result<String, String> {
        if !url.starts_with("https://") {
            return Err(format!("{url}: update feeds are only read over HTTPS"));
        }
        self.fetch(url)
    }
    fn get(&self, url: &str) -> Result<String, String> {
        if !host_allowed(url) {
            return Err(format!("{url}: not a package registry Control uses"));
        }
        self.fetch(url)
    }
}

impl UreqHttp {
    #[cfg(not(feature = "net"))]
    fn fetch(&self, url: &str) -> Result<String, String> {
        Err(format!("{url}: built without network support"))
    }

    #[cfg(feature = "net")]
    fn fetch(&self, url: &str) -> Result<String, String> {
        let mut last = String::new();
        // Every network step has a timeout and a retry (REL-1 spirit, for the app too).
        for attempt in 0..2 {
            match self.agent.get(url).call() {
                Ok(mut r) => return r.body_mut().read_to_string().map_err(|e| e.to_string()),
                Err(ureq::Error::StatusCode(code)) if code < 500 => return Err(format!("{url}: HTTP {code}")),
                Err(e) => last = e.to_string(),
            }
            if attempt == 0 {
                std::thread::sleep(Duration::from_millis(400));
            }
        }
        Err(format!("{url}: {last}"))
    }
}

/// Answers from recorded bodies (tests).
#[derive(Default)]
pub struct FakeHttp(pub HashMap<String, String>);

impl FakeHttp {
    pub fn with(mut self, url: &str, body: &str) -> FakeHttp {
        self.0.insert(url.into(), body.into());
        self
    }
}

impl Http for FakeHttp {
    fn get(&self, url: &str) -> Result<String, String> {
        self.0.get(url).cloned().ok_or_else(|| format!("{url}: offline (test)"))
    }
}

/// Percent-encodes a query component.
pub fn enc(s: &str) -> String {
    let mut o = String::new();
    for b in s.bytes() {
        if b.is_ascii_alphanumeric() || b"-_.~".contains(&b) {
            o.push(b as char);
        } else {
            o.push_str(&format!("%{b:02X}"));
        }
    }
    o
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hosts() {
        assert!(host_allowed("https://aur.archlinux.org/rpc/v5/info?arg[]=x"));
        assert!(!host_allowed("http://aur.archlinux.org/"));
        assert!(!host_allowed("https://evil.example/aur.archlinux.org"));
        assert_eq!(enc("a b&c"), "a%20b%26c");
    }
}
