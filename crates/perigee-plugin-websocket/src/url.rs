//! `ws` and `wss` addresses, and which of them a host allows.

use perigee_sdk::{SocketError, SocketErrorKind};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SocketUrl {
    pub tls: bool,
    /// Lower case, and an IPv6 address without its brackets.
    pub host: String,
    pub port: u16,
    /// The path with its query.
    pub target: String,
}

impl SocketUrl {
    pub fn parse(raw: &str) -> Result<Self, SocketError> {
        Self::split(raw).ok_or(SocketError::new(SocketErrorKind::Invalid, "invalid URL"))
    }

    fn split(raw: &str) -> Option<Self> {
        if raw.len() > 8 * 1024 || !raw.bytes().all(|byte| byte.is_ascii_graphic()) {
            return None;
        }
        let (scheme, rest) = raw.split_once("://")?;
        let tls = match &*scheme.to_ascii_lowercase() {
            "wss" => true,
            "ws" => false,
            _ => return None,
        };
        // The protocol forbids a fragment. A backslash means different things to different parsers.
        if rest.contains(['#', '\\']) {
            return None;
        }
        let end = rest.find(['/', '?']).unwrap_or(rest.len());
        let (authority, target) = rest.split_at(end);
        let (host, port) = match authority.strip_prefix('[') {
            Some(rest) => {
                let (host, port) = rest.split_once(']')?;
                host.parse::<std::net::Ipv6Addr>().ok()?;
                (
                    host,
                    port.strip_prefix(':').or(port.is_empty().then_some("")),
                )
            }
            None => match authority.split_once(':') {
                Some((host, port)) => (is_name(host).then_some(host)?, Some(port)),
                None => (is_name(authority).then_some(authority)?, Some("")),
            },
        };
        let port = match port? {
            "" if authority.ends_with(':') => return None,
            "" => {
                if tls {
                    443
                } else {
                    80
                }
            }
            digits if digits.bytes().all(|byte| byte.is_ascii_digit()) => digits.parse().ok()?,
            _ => return None,
        };
        Some(Self {
            tls,
            host: host.to_ascii_lowercase(),
            port,
            target: if target.starts_with('/') {
                target.to_owned()
            } else {
                format!("/{target}")
            },
        })
    }

    /// What the `Host` header says.
    pub fn authority(&self) -> String {
        let host = if self.host.contains(':') {
            format!("[{}]", self.host)
        } else {
            self.host.clone()
        };
        match (self.tls, self.port) {
            (true, 443) | (false, 80) => host,
            (_, port) => format!("{host}:{port}"),
        }
    }

    pub fn is_localhost(&self) -> bool {
        matches!(&*self.host, "localhost" | "127.0.0.1" | "::1")
    }
}

fn is_name(host: &str) -> bool {
    host.len() <= 253
        && host.split('.').all(|label| {
            (1..=63).contains(&label.len())
                && (label.bytes())
                    .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_'))
        })
}

/// Which servers packs and plugins may reach.
#[derive(Clone, Debug, Default)]
pub struct HostPolicy {
    /// Exact names, or `*.example.com` for a name and everything below it.
    pub hosts: Vec<String>,
    pub any_host: bool,
    /// Allows `ws://` to this device, for development.
    pub ws_localhost: bool,
}

impl HostPolicy {
    pub fn check(&self, url: &SocketUrl) -> Result<(), SocketError> {
        let denied = |message| Err(SocketError::new(SocketErrorKind::Denied, message));
        if !url.tls {
            return if self.ws_localhost && url.is_localhost() {
                Ok(())
            } else {
                denied("this host only allows wss")
            };
        }
        let listed = (self.hosts.iter()).any(|pattern| {
            let pattern = pattern.trim().to_ascii_lowercase();
            match pattern.strip_prefix("*.") {
                None => url.host == pattern,
                Some(parent) => (url.host.strip_suffix(parent))
                    .is_some_and(|before| before.is_empty() || before.ends_with('.')),
            }
        });
        if self.any_host || listed {
            Ok(())
        } else {
            denied("this host doesn't allow that server")
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn splits_addresses() {
        for (raw, tls, host, port, target, authority) in [
            (
                "wss://Example.org",
                true,
                "example.org",
                443,
                "/",
                "example.org",
            ),
            (
                "ws://localhost:3210/a?b=c@d",
                false,
                "localhost",
                3210,
                "/a?b=c@d",
                "localhost:3210",
            ),
            (
                "wss://example.org?x",
                true,
                "example.org",
                443,
                "/?x",
                "example.org",
            ),
            ("wss://[::1]:8443/", true, "::1", 8443, "/", "[::1]:8443"),
            ("wss://[::1]", true, "::1", 443, "/", "[::1]"),
        ] {
            let url = SocketUrl::parse(raw).unwrap();
            assert_eq!(url.authority(), authority);
            let (host, target) = (host.into(), target.into());
            assert_eq!(
                url,
                SocketUrl {
                    tls,
                    host,
                    port,
                    target
                }
            );
        }
    }

    #[test]
    fn refuses_anything_ambiguous() {
        for raw in [
            "",
            "example.org",
            "https://example.org",
            "wss://",
            "wss:///path",
            "wss://user:pass@example.org",
            "wss://example.org#part",
            "wss://example.org\\@evil.org",
            "wss://example.org/ x",
            "wss://example.org/\r\nHost: evil",
            "wss://exämple.org",
            "wss://example..org",
            "wss://example.org:",
            "wss://example.org:+1",
            "wss://example.org:70000",
            "wss://[::1",
            "wss://[::1]x",
            "wss://[name]",
        ] {
            assert!(SocketUrl::parse(raw).is_err(), "{raw:?}");
        }
    }

    #[test]
    fn only_listed_servers_over_tls() {
        let allows =
            |policy: &HostPolicy, raw| policy.check(&SocketUrl::parse(raw).unwrap()).is_ok();
        let mut policy = HostPolicy {
            hosts: vec!["api.example.org".into(), "*.Example.com".into()],
            ..HostPolicy::default()
        };
        for raw in [
            "wss://api.example.org",
            "wss://example.com",
            "wss://a.b.example.com",
        ] {
            assert!(allows(&policy, raw), "{raw}");
        }
        for raw in [
            "wss://example.org",
            "wss://x.api.example.org",
            "wss://notexample.com",
            "ws://api.example.org",
            "ws://localhost",
            "wss://localhost",
        ] {
            assert!(!allows(&policy, raw), "{raw}");
        }
        policy.ws_localhost = true;
        assert!(allows(&policy, "ws://localhost:1"));
        assert!(allows(&policy, "ws://[::1]:1"));
        assert!(!allows(&policy, "ws://localhost.example.com"));
        policy.any_host = true;
        assert!(allows(&policy, "wss://anything.net"));
        assert!(!allows(&policy, "ws://anything.net"));
    }
}
