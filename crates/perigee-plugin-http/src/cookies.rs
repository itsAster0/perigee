//! Pluggable HTTP cookie jar (`CookieStore`) and built-in RFC-aware [`MemoryCookieStore`].

use std::collections::BTreeMap;
use std::fmt;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::{SystemTime, UNIX_EPOCH};

use perigee_types::Clock;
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
    /// Only for the exact host in `domain`, because the server named no `Domain`.
    #[serde(default)]
    pub host_only: bool,
    /// When it ends, in Unix milliseconds. `None` lasts as long as the session.
    #[serde(default)]
    pub expires_ms: Option<i64>,
}

impl CookieEntry {
    fn is_expired(&self, now_ms: i64) -> bool {
        self.expires_ms.is_some_and(|at| at <= now_ms)
    }
}

/// Pluggable cookie jar trait used by [`crate::HttpPlugin`] sessions.
pub trait CookieStore: Send + Sync {
    /// Returns cookies eligible to be sent on a request to `url`.
    fn cookies_for_url(&self, url: &ParsedUrl) -> Vec<CookieEntry>;

    /// Parses and ingests `Set-Cookie` response headers returned by `url`.
    fn store_set_cookies(&self, url: &ParsedUrl, set_cookie_headers: &[String]);

    /// Exports the stored cookies that haven't expired, in deterministic order.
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
pub struct MemoryCookieStore {
    max_cookies: usize,
    /// The device's clock unless set.
    clock: Option<Arc<dyn Clock>>,
    entries: Mutex<BTreeMap<(String, String, String), CookieEntry>>,
}

impl fmt::Debug for MemoryCookieStore {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("MemoryCookieStore")
            .field("max_cookies", &self.max_cookies)
            .finish_non_exhaustive()
    }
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
            clock: None,
            entries: Mutex::new(BTreeMap::new()),
        }
    }

    /// Takes the time by which cookies expire from `clock`.
    pub fn with_clock(mut self, clock: Arc<dyn Clock>) -> Self {
        self.clock = Some(clock);
        self
    }

    #[allow(clippy::disallowed_methods)]
    fn now_ms(&self) -> i64 {
        match &self.clock {
            Some(clock) => clock.wall_ms(),
            None => SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .map_or(0, |time| time.as_millis() as i64),
        }
    }

    /// The jar without what has expired.
    fn live(&self) -> MutexGuard<'_, BTreeMap<(String, String, String), CookieEntry>> {
        let now_ms = self.now_ms();
        let mut map = lock(&self.entries);
        map.retain(|_, cookie| !cookie.is_expired(now_ms));
        map
    }
}

impl CookieStore for MemoryCookieStore {
    fn cookies_for_url(&self, url: &ParsedUrl) -> Vec<CookieEntry> {
        let map = self.live();
        map.values()
            .filter(|c| {
                if c.secure && !url.is_https() {
                    return false;
                }
                let host = if c.host_only {
                    url.host.eq_ignore_ascii_case(&c.domain)
                } else {
                    domain_matches(&url.host, &c.domain)
                };
                host && path_matches(&url.path, &c.path)
            })
            .cloned()
            .collect()
    }

    fn store_set_cookies(&self, url: &ParsedUrl, set_cookie_headers: &[String]) {
        let now_ms = self.now_ms();
        let mut map = self.live();
        for raw in set_cookie_headers {
            let Some(entry) = parse_set_cookie(url, raw, now_ms) else {
                continue;
            };
            let key = (entry.domain.clone(), entry.path.clone(), entry.name.clone());
            if entry.is_expired(now_ms) {
                map.remove(&key);
            } else if map.contains_key(&key) || map.len() < self.max_cookies {
                map.insert(key, entry);
            }
        }
    }

    fn export_all(&self) -> Vec<CookieEntry> {
        self.live().values().cloned().collect()
    }

    fn import_all(&self, cookies: Vec<CookieEntry>) -> usize {
        let now_ms = self.now_ms();
        let mut map = self.live();
        let mut imported = 0usize;
        for mut cookie in cookies {
            if cookie.name.trim().is_empty()
                || cookie.domain.trim().is_empty()
                || cookie.is_expired(now_ms)
            {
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
    // An address has no subdomains. A name can't end in a number, and an IPv6 host has a `:`.
    let last = host.rsplit('.').next().unwrap_or(&host);
    let is_address = host.contains(':') || last.bytes().all(|b| b.is_ascii_digit());
    !is_address && host.ends_with(&format!(".{domain}"))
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

/// Reads a `Set-Cookie` header by RFC 6265, section 5.2. A cookie to delete comes back expired.
/// One for a domain that `url` isn't in comes back as `None`.
fn parse_set_cookie(url: &ParsedUrl, header: &str, now_ms: i64) -> Option<CookieEntry> {
    let mut parts = header.split(';');
    let pair = parts.next()?.trim();
    let (name_raw, value_raw) = pair.split_once('=')?;
    let name = name_raw.trim();
    if name.is_empty() {
        return None;
    }
    let value = value_raw.trim().to_owned();
    let mut domain: Option<String> = None;
    let mut path = default_cookie_path(&url.path);
    let mut secure = false;
    let mut http_only = false;
    let mut max_age_end: Option<i64> = None;
    let mut expires: Option<i64> = None;

    for attr in parts {
        let (key, v) = attr.split_once('=').unwrap_or((attr, ""));
        let v = v.trim();
        match key.trim().to_ascii_lowercase().as_str() {
            "domain" => {
                let named = v.strip_prefix('.').unwrap_or(v);
                domain = (!named.is_empty()).then(|| named.to_ascii_lowercase());
            }
            "path" => {
                if v.starts_with('/') {
                    path = v.to_owned();
                }
            }
            "max-age" => max_age_end = max_age_end_ms(v, now_ms).or(max_age_end),
            "expires" => expires = parse_cookie_date(v).or(expires),
            "secure" => secure = true,
            "httponly" => http_only = true,
            _ => {}
        }
    }
    if let Some(domain) = &domain
        && !domain_matches(&url.host, domain)
    {
        return None;
    }

    Some(CookieEntry {
        name: name.to_owned(),
        value,
        host_only: domain.is_none(),
        domain: domain.unwrap_or_else(|| url.host.clone()),
        path,
        secure,
        http_only,
        expires_ms: max_age_end.or(expires),
    })
}

/// When a cookie with this `Max-Age` ends. `None` for what isn't a whole number.
fn max_age_end_ms(value: &str, now_ms: i64) -> Option<i64> {
    let digits = value.strip_prefix('-').unwrap_or(value);
    if digits.is_empty() || !digits.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    if digits.len() < value.len() {
        return Some(i64::MIN);
    }
    // Only too many digits can fail here.
    match digits.parse::<i64>().unwrap_or(i64::MAX) {
        0 => Some(i64::MIN),
        seconds => Some(
            now_ms
                .saturating_add(seconds.saturating_mul(1_000))
                .min(MAX_EXPIRES_MS),
        ),
    }
}

/// The start of the year 10000. Later ends say nothing more, and Luau numbers hold this exactly.
const MAX_EXPIRES_MS: i64 = 253_402_300_800_000;

/// Reads the forms of a date that servers send, by RFC 6265, section 5.1.1, as Unix milliseconds.
fn parse_cookie_date(text: &str) -> Option<i64> {
    const MONTHS: [&str; 12] = [
        "jan", "feb", "mar", "apr", "may", "jun", "jul", "aug", "sep", "oct", "nov", "dec",
    ];
    let leading = |token: &str, least: usize, most: usize| -> Option<i64> {
        let digits = token.bytes().take_while(u8::is_ascii_digit).count();
        (least..=most)
            .contains(&digits)
            .then(|| token[..digits].parse().ok())?
    };
    let clock_time = |token: &str| -> Option<[i64; 3]> {
        let mut fields = token.splitn(3, ':');
        let hour = fields.next()?;
        let minute = fields.next()?;
        let whole = |field: &str| field.bytes().all(|b| b.is_ascii_digit());
        if !whole(hour) || !whole(minute) {
            return None;
        }
        Some([
            leading(hour, 1, 2)?,
            leading(minute, 1, 2)?,
            leading(fields.next()?, 1, 2)?,
        ])
    };
    let (mut time, mut day, mut month, mut year) = (None, None, None, None);
    let separates = |c: char| c.is_ascii() && !c.is_ascii_alphanumeric() && c != ':';
    for token in text.split(separates).filter(|token| !token.is_empty()) {
        if time.is_none()
            && let Some(found) = clock_time(token)
        {
            time = Some(found);
        } else if day.is_none()
            && let Some(found) = leading(token, 1, 2)
        {
            day = Some(found);
        } else if month.is_none()
            && let Some(start) = token.get(..3)
            && let Some(found) = MONTHS
                .iter()
                .position(|name| start.eq_ignore_ascii_case(name))
        {
            month = Some(found as i64 + 1);
        } else if year.is_none()
            && let Some(found) = leading(token, 2, 4)
        {
            year = Some(found);
        }
    }
    let ([hour, minute, second], day, month) = (time?, day?, month?);
    let year = match year? {
        short @ 70..=99 => short + 1900,
        short @ 0..=69 => short + 2000,
        full => full,
    };
    let leap = year % 4 == 0 && (year % 100 != 0 || year % 400 == 0);
    let days_in_month = match month {
        2 => 28 + i64::from(leap),
        4 | 6 | 9 | 11 => 30,
        _ => 31,
    };
    if year < 1601 || !(1..=days_in_month).contains(&day) || hour > 23 || minute > 59 || second > 59
    {
        return None;
    }
    // Days since 1970, counted in years that start in March, so a leap day comes last.
    let shifted = if month > 2 { year } else { year - 1 };
    let month_from_march = (month + 9) % 12;
    let day_of_year = (153 * month_from_march + 2) / 5 + day - 1;
    let days = shifted * 365 + shifted / 4 - shifted / 100 + shifted / 400 + day_of_year - 719_468;
    Some((((days * 24 + hour) * 60 + minute) * 60 + second) * 1_000)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cookie_dates_in_every_common_form() {
        for (text, expected) in [
            ("Thu, 01 Jan 1970 00:00:00 GMT", Some(0)),
            ("Sun, 06 Nov 1994 08:49:37 GMT", Some(784_111_777_000)),
            ("Sunday, 06-Nov-94 08:49:37 GMT", Some(784_111_777_000)),
            ("Sun Nov  6 08:49:37 1994", Some(784_111_777_000)),
            ("Thu, 29-Feb-2024 23:59:59 GMT", Some(1_709_251_199_000)),
            ("Fri, 01 Mar 2024 00:00:00 GMT", Some(1_709_251_200_000)),
            (
                "Fri, 31 Dec 9999 23:59:59 GMT",
                Some(MAX_EXPIRES_MS - 1_000),
            ),
            ("Wed, 31 Dec 1969 23:59:59 GMT", Some(-1_000)),
            ("29 Feb 2023 00:00:00", None),
            ("31 Apr 2024 00:00:00", None),
            ("01 Jan 2024 24:00:00", None),
            ("01 Jan 1600 00:00:00", None),
            ("01 Jan 2024", None),
            ("é1 Jän 2024 00:00:00", None),
            ("soon", None),
            ("", None),
        ] {
            assert_eq!(parse_cookie_date(text), expected, "{text}");
        }
    }

    #[test]
    fn max_age_is_a_whole_number() {
        assert_eq!(max_age_end_ms("5", 1_000), Some(6_000));
        assert_eq!(max_age_end_ms("0", 1_000), Some(i64::MIN));
        assert_eq!(max_age_end_ms("-5", 1_000), Some(i64::MIN));
        let huge = "9".repeat(40);
        assert_eq!(max_age_end_ms(&huge, 1_000), Some(MAX_EXPIRES_MS));
        for text in ["", "-", "+5", "5s", "1.5"] {
            assert_eq!(max_age_end_ms(text, 1_000), None, "{text}");
        }
    }
}
