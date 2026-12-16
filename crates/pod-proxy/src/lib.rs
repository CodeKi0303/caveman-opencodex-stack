//! A proxy proposed in Hub is deliberately a server address only.
//! Keep the same parser on the Windows and Linux sides of the SSH connection.
pub mod ca;
pub mod config;

use std::net::{IpAddr, Ipv4Addr, Ipv6Addr};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Invalid {
    Credentials,
    Local,
    Scheme,
    Address,
}

fn usable(ip: Ipv4Addr) -> bool {
    !ip.is_loopback()
        && !ip.is_link_local()
        && !ip.is_multicast()
        && !ip.is_broadcast()
        && ip.octets()[0] != 0
        && ip.octets()[0] < 224
}

fn host(text: &str) -> Result<String, Invalid> {
    use Invalid::*;
    if let Ok(addr) = text.parse::<IpAddr>() {
        let safe = match addr {
            IpAddr::V4(v) => usable(v),
            IpAddr::V6(v) => {
                !v.is_unspecified()
                    && !v.is_loopback()
                    && !v.is_unicast_link_local()
                    && !v.is_multicast()
                    && v.to_ipv4().is_none_or(usable)
            }
        };
        return safe
            .then(|| match addr {
                IpAddr::V4(v) => v.to_string(),
                IpAddr::V6(v) => format!("[{v}]"),
            })
            .ok_or(Local);
    }
    let text = text.to_ascii_lowercase();
    if text == "localhost" || text.ends_with(".localhost") {
        return Err(Local);
    }
    // Reject alternate numeric IPv4 spellings understood by URL parsers.
    if text.len() > 253
        || text.split('.').any(|label| {
            label.is_empty()
                || label.len() > 63
                || label.starts_with('-')
                || label.ends_with('-')
                || !label
                    .bytes()
                    .all(|c| c.is_ascii_alphanumeric() || c == b'-')
        })
        || text.rsplit('.').next().is_none_or(|last| {
            last.bytes().all(|c| c.is_ascii_digit())
                || last
                    .strip_prefix("0x")
                    .is_some_and(|s| s.bytes().all(|c| c.is_ascii_hexdigit()))
        })
    {
        return Err(Address);
    }
    Ok(text)
}

/// Reject userinfo, paths, controls, query strings and shell syntax.
/// HTTP is the default for a conventional host:port HTTPS tunnel proxy.
pub fn endpoint(value: &str) -> Result<String, Invalid> {
    use Invalid::*;
    if value.contains('@') {
        return Err(Credentials);
    }
    if value.is_empty() || value.len() > 512 || !value.bytes().all(|c| c.is_ascii_graphic()) {
        return Err(Address);
    }
    let (scheme, rest) = value.split_once("://").unwrap_or(("http", value));
    let scheme = scheme.to_ascii_lowercase();
    if !matches!(scheme.as_str(), "http" | "https") {
        return Err(Scheme);
    }
    let raw = rest.strip_suffix('/').unwrap_or(rest);
    let (hostname, port) = if let Some(bracket) = raw.strip_prefix('[') {
        let (v, tail) = bracket.split_once(']').ok_or(Address)?;
        v.parse::<Ipv6Addr>().map_err(|_| Address)?;
        (
            v,
            if tail.is_empty() {
                None
            } else {
                Some(tail.strip_prefix(':').ok_or(Address)?)
            },
        )
    } else if let Some((v, port)) = raw.split_once(':') {
        (v, Some(port))
    } else {
        (raw, None)
    };
    let host = host(hostname)?;
    let port = match port {
        None => String::new(),
        Some(s) if s.len() <= 5 && s.bytes().all(|c| c.is_ascii_digit()) => {
            let n = s.parse::<std::num::NonZeroU16>().map_err(|_| Address)?;
            format!(":{n}")
        }
        _ => return Err(Address),
    };
    Ok(format!("{scheme}://{host}{port}"))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn accepts_proxy_endpoints_only() {
        for (value, want) in [
            ("office-proxy:3128", "http://office-proxy:3128"),
            ("HTTP://Proxy.Example:8080/", "http://proxy.example:8080"),
            ("https://10.0.2.10", "https://10.0.2.10"),
            ("https://[fd00::1]:443", "https://[fd00::1]:443"),
        ] {
            assert_eq!(endpoint(value).as_deref(), Ok(want));
            assert_eq!(endpoint(want).as_deref(), Ok(want));
        }
        for bad in [
            "",
            "http://",
            "http://a:0",
            "https://a:65536",
            "http://u:p@proxy:80",
            "a:8080/b",
            "https://a?q",
            "https://a#b",
            "socks5://a:1080",
            "http://proxy%40x",
            "a\nENV=x",
            "http://[::1]",
            "0.0.0.0",
            "127.0.0.1",
            "127.1:80",
            "0x7f000001",
            "2130706433",
            "http://LOCALHOST/",
            "http://169.254.169.254",
            "[::ffff:127.0.0.1]",
            "[fe80::1]",
            "x:00",
            "https://example.com//",
            "http://x:123;id",
            "http://[fd00::1]x",
            "http://x\\y",
            "https://a: 89",
            "https://-a",
            "[::]",
            "proxy:80%0a",
        ] {
            assert!(endpoint(bad).is_err(), "{bad}")
        }
    }
}

/// Diagnostics never include userinfo, the contents of environment files, or response bodies.
/// Only a validated, credential-free endpoint can be shown in the approval dialog.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Mode {
    None,
    Available,
    Protected,
    Local,
    Unsupported,
    Custom,
    Managed,
    Conflict,
}

#[derive(Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Plan {
    pub mode: Mode,
    pub address: Option<String>,
    pub review: [u8; 32],
}

impl std::fmt::Debug for Plan {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Plan")
            .field("mode", &self.mode)
            .finish_non_exhaustive()
    }
}

impl Plan {
    pub fn valid(&self) -> bool {
        match self.mode {
            Mode::Available | Mode::Managed => self
                .address
                .as_deref()
                .is_some_and(|s| endpoint(s).is_ok_and(|v| v == s)),
            _ => self.address.is_none(),
        }
    }
    pub fn can_set(&self) -> bool {
        self.valid()
            && matches!(
                self.mode,
                Mode::None | Mode::Local | Mode::Unsupported | Mode::Available | Mode::Protected
            )
    }
    pub fn can_undo(&self) -> bool {
        self.valid() && self.mode == Mode::Managed
    }
}

#[cfg(test)]
mod plan_tests {
    use super::*;
    #[test]
    fn addresses_must_match_the_disposition_and_stay_out_of_diagnostics() {
        let mut p = Plan {
            mode: Mode::Available,
            address: Some("http://proxy.example:8080".into()),
            review: [42; 32],
        };
        assert!(p.can_set() && !p.can_undo());
        assert!(!format!("{p:?}").contains("proxy.example"));
        p.mode = Mode::Managed;
        assert!(p.can_undo() && !p.can_set());
        p.address = Some("http://user@proxy.example".into());
        assert!(!p.valid() && !p.can_undo());
        p.mode = Mode::Custom;
        assert!(!p.valid());
        p.address = None;
        assert!(p.valid() && !p.can_set() && !p.can_undo());
    }
}
