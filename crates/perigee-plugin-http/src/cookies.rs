//! Pluggable HTTP cookie jar (`CookieStore`) and built-in RFC-aware [`MemoryCookieStore`].

use std::collections::BTreeMap;
use std::sync::{Mutex, MutexGuard, PoisonError};

use serde::{Deserialize, Serialize};

use crate::url::ParsedUrl;

/// One stored HTTP cookie entry.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct CookieEntry {
    pub name: String,
    pub value: String,
    pub domain: String,
    pub path: String,
    pub secure: bool,
    pub http_only: bool,
}

/// Pluggable cookie jar trait used by [`crate::HttpPlugin`] sessions.
pub trait CookieStore: Send + Sync {
    /// Returns cookies eligible to be sent on a request to `url`.
    fn cookies_for_url(&self, url: &ParsedUrl) -> Vec<CookieEntry>;

    /// Parses and ingests `Set-Cookie` response headers returned by `url`.
    fn store_set_cookies(&self, url: &ParsedUrl, set_cookie_headers: &[String]);

    /// Exports all stored cookies in deterministic order.
    fn export_all(&self) -> Vec<CookieEntry>;

    /// Imports cookies into the jar and returns the count stored.
    fn import_all(&self, cookies: Vec<CookieEntry>) -> usize;

    /// Removes all cookies from the jar.
    fn clear(&self);
}

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Bounded in-memory [`CookieStore`] keyed by `(domain, path, name)`.
#[derive(Debug)]
pub struct MemoryCookieStore {
    max_cookies: usize,
    entries: Mutex<BTreeMap<(String, String, String), CookieEntry>>,
}

impl Default for MemoryCookieStore {
    fn default() -> Self {
        Self::new(256)
    }
}

impl MemoryCookieStore {
    pub fn new(max_cookies: usize) -> Self {
        Self {
            max_cookies: max_cookies.max(1),
            entries: Mutex::new(BTreeMap::new()),
        }
    }
}

impl CookieStore for MemoryCookieStore {
    fn cookies_for_url(&self, url: &ParsedUrl) -> Vec<CookieEntry> {
        let map = lock(&self.entries);
        map.values()
            .filter(|c| {
                if c.secure && !url.is_https() {
                    return false;
                }
                domain_matches(&url.host, &c.domain) && path_matches(&url.path, &c.path)
            })
            .cloned()
            .collect()
    }

    fn store_set_cookies(&self, url: &ParsedUrl, set_cookie_headers: &[String]) {
        let mut map = lock(&self.entries);
        for raw in set_cookie_headers {
            let Some((entry, expired)) = parse_set_cookie(url, raw) else {
                continue;
            };
            let key = (entry.domain.clone(), entry.path.clone(), entry.name.clone());
            if expired {
                map.remove(&key);
            } else if map.contains_key(&key) || map.len() < self.max_cookies {
                map.insert(key, entry);
            }
        }
    }

    fn export_all(&self) -> Vec<CookieEntry> {
        lock(&self.entries).values().cloned().collect()
    }

    fn import_all(&self, cookies: Vec<CookieEntry>) -> usize {
        let mut map = lock(&self.entries);
        let mut imported = 0usize;
        for mut cookie in cookies {
            if cookie.name.trim().is_empty() || cookie.domain.trim().is_empty() {
                continue;
            }
            cookie.domain = cookie
                .domain
                .trim()
                .trim_start_matches('.')
                .to_ascii_lowercase();
            if cookie.path.is_empty() {
                cookie.path = "/".to_owned();
            }
            let key = (
                cookie.domain.clone(),
                cookie.path.clone(),
                cookie.name.clone(),
            );
            if map.contains_key(&key) || map.len() < self.max_cookies {
                map.insert(key, cookie);
                imported += 1;
            }
        }
        imported
    }

    fn clear(&self) {
        lock(&self.entries).clear();
    }
}

/// Formats cookies into an RFC 6265 `Cookie` request header value (`k1=v1; k2=v2`).
pub fn format_cookie_header(cookies: &[CookieEntry]) -> Option<String> {
    if cookies.is_empty() {
        return None;
    }
    let parts: Vec<String> = cookies
        .iter()
        .map(|c| format!("{}={}", c.name, c.value))
        .collect();
    Some(parts.join("; "))
}

fn domain_matches(host: &str, cookie_domain: &str) -> bool {
    let host = host.to_ascii_lowercase();
    let domain = cookie_domain
        .trim()
        .trim_start_matches('.')
        .to_ascii_lowercase();
    if host == domain {
        return true;
    }
    host.ends_with(&format!(".{domain}"))
}

fn path_matches(req_path: &str, cookie_path: &str) -> bool {
    if cookie_path.is_empty() || cookie_path == "/" {
        return true;
    }
    if req_path == cookie_path {
        return true;
    }
    if let Some(rest) = req_path.strip_prefix(cookie_path) {
        return cookie_path.ends_with('/') || rest.starts_with('/');
    }
    false
}

fn default_cookie_path(req_path: &str) -> String {
    if !req_path.starts_with('/') {
        return "/".to_owned();
    }
    match req_path.rfind('/') {
        Some(0) | None => "/".to_owned(),
        Some(idx) => req_path[..idx].to_owned(),
    }
}

fn parse_set_cookie(url: &ParsedUrl, header: &str) -> Option<(CookieEntry, bool)> {
    let mut parts = header.split(';');
    let pair = parts.next()?.trim();
    let (name_raw, value_raw) = pair.split_once('=')?;
    let name = name_raw.trim();
    if name.is_empty() {
        return None;
    }
    let value = value_raw.trim().to_owned();
    let mut domain = url.host.clone();
    let mut path = default_cookie_path(&url.path);
    let mut secure = false;
    let mut http_only = false;
    let mut expired = false;

    for attr in parts {
        let attr = attr.trim();
        if attr.is_empty() {
            continue;
        }
        if let Some((k, v)) = attr.split_once('=') {
            let k = k.trim().to_ascii_lowercase();
            let v = v.trim();
            match k.as_str() {
                "domain" => {
                    let candidate = v.trim_start_matches('.').to_ascii_lowercase();
                    if !candidate.is_empty() && domain_matches(&url.host, &candidate) {
                        domain = candidate;
                    }
                }
                "path" => {
                    if v.starts_with('/') {
                        path = v.to_owned();
                    }
                }
                "max-age" => {
                    if let Ok(secs) = v.parse::<i64>()
                        && secs <= 0
                    {
                        expired = true;
                    }
                }
                _ => {}
            }
        } else {
            match attr.to_ascii_lowercase().as_str() {
                "secure" => secure = true,
                "httponly" => http_only = true,
                _ => {}
            }
        }
    }

    Some((
        CookieEntry {
            name: name.to_owned(),
            value,
            domain,
            path,
            secure,
            http_only,
        },
        expired,
    ))
}
