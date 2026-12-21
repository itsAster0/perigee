//! Pluggable wall clock ([`WallClock`]), pure-Rust TZif local offset detection, calendar math,
//! ISO-8601 parsing/formatting, and RFC 7231 HTTP date parsing.

use std::fmt;
use std::sync::Arc;
use std::time::{SystemTime, UNIX_EPOCH};

/// Pluggable wall-clock and timezone offset provider for [`crate::UtilPlugin`].
pub trait WallClock: Send + Sync {
    /// Current Unix timestamp in milliseconds since `1970-01-01T00:00:00Z`.
    fn now_unix_ms(&self) -> i64;

    /// Local UTC offset in minutes at `unix_ms` (east of UTC is positive, e.g. `+330` for IST).
    fn local_utc_offset_minutes(&self, unix_ms: i64) -> i32;
}

/// Pluggable timezone offset callback `(unix_ms) -> utc_offset_minutes`.
pub type UtcOffsetProvider = Arc<dyn Fn(i64) -> i32 + Send + Sync>;

/// System wall clock backed by `std::time::SystemTime`.
///
/// Local timezone offset resolution order:
/// 1. Explicit `offset_provider` (if configured by the host app, e.g. Android `TimeZone.getDefault()`
///    or iOS `TimeZone.current`).
/// 2. Explicit `fixed_offset_minutes` (if configured).
/// 3. `TZ` environment variable or `/etc/localtime` TZif binary file (pure-Rust RFC 8536 parser).
/// 4. Falls back to `0` (UTC) if neither is available.
#[derive(Clone, Default)]
pub struct SystemWallClock {
    fixed_offset_minutes: Option<i32>,
    offset_provider: Option<UtcOffsetProvider>,
}

impl fmt::Debug for SystemWallClock {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("SystemWallClock")
            .field("fixed_offset_minutes", &self.fixed_offset_minutes)
            .field("has_offset_provider", &self.offset_provider.is_some())
            .finish()
    }
}

impl SystemWallClock {
    pub fn new() -> Self {
        Self::default()
    }

    /// Creates a system wall clock using a fixed UTC offset in minutes.
    pub fn with_fixed_utc_offset(offset_minutes: i32) -> Self {
        Self {
            fixed_offset_minutes: Some(offset_minutes.clamp(-14 * 60, 14 * 60)),
            offset_provider: None,
        }
    }

    /// Creates a system wall clock delegating local offset lookup to a host callback.
    pub fn with_offset_provider<F>(provider: F) -> Self
    where
        F: Fn(i64) -> i32 + Send + Sync + 'static,
    {
        Self {
            fixed_offset_minutes: None,
            offset_provider: Some(Arc::new(provider)),
        }
    }
}

impl WallClock for SystemWallClock {
    #[expect(
        clippy::disallowed_methods,
        reason = "SystemWallClock is the designated wall-clock boundary for @perigee/util"
    )]
    fn now_unix_ms(&self) -> i64 {
        match SystemTime::now().duration_since(UNIX_EPOCH) {
            Ok(dur) => i64::try_from(dur.as_millis()).unwrap_or(i64::MAX),
            Err(err) => -(i64::try_from(err.duration().as_millis()).unwrap_or(i64::MAX)),
        }
    }

    fn local_utc_offset_minutes(&self, unix_ms: i64) -> i32 {
        if let Some(provider) = &self.offset_provider {
            return provider(unix_ms).clamp(-MAX_OFFSET_MINUTES, MAX_OFFSET_MINUTES);
        }
        if let Some(fixed) = self.fixed_offset_minutes {
            return fixed;
        }
        if let Some(host_offset) = perigee_types::host_utc_offset_minutes() {
            return host_offset.clamp(-MAX_OFFSET_MINUTES, MAX_OFFSET_MINUTES);
        }
        detect_local_utc_offset_minutes(unix_ms).unwrap_or(0)
    }
}

/// Deterministic [`WallClock`] for reproducible headless tests.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FixedWallClock {
    pub unix_ms: i64,
    pub utc_offset_minutes: i32,
}

impl FixedWallClock {
    pub const fn new(unix_ms: i64, utc_offset_minutes: i32) -> Self {
        Self {
            unix_ms,
            utc_offset_minutes,
        }
    }
}

impl WallClock for FixedWallClock {
    fn now_unix_ms(&self) -> i64 {
        self.unix_ms
    }

    fn local_utc_offset_minutes(&self, _unix_ms: i64) -> i32 {
        self.utc_offset_minutes.clamp(-14 * 60, 14 * 60)
    }
}

/// Calendar date/time parts broken out at a specific UTC offset.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DateTimeParts {
    pub unix_ms: i64,
    pub year: i64,
    pub month: i64,
    pub day: i64,
    /// ISO weekday: `1` = Monday .. `7` = Sunday.
    pub weekday: i64,
    pub hour: i64,
    pub minute: i64,
    pub second: i64,
    pub utc_offset_minutes: i64,
}

const MS_PER_SECOND: i64 = 1_000;
const SECS_PER_MINUTE: i64 = 60;
const SECS_PER_HOUR: i64 = 3_600;
const SECS_PER_DAY: i64 = 86_400;
pub const MAX_OFFSET_MINUTES: i32 = 14 * 60;

/// Converts `unix_ms` + `utc_offset_minutes` into proleptic Gregorian calendar parts.
pub fn timestamp_parts(
    unix_ms: i64,
    utc_offset_minutes: i32,
) -> Result<DateTimeParts, &'static str> {
    if !(-MAX_OFFSET_MINUTES..=MAX_OFFSET_MINUTES).contains(&utc_offset_minutes) {
        return Err("utc_offset_minutes must be within -840..=840");
    }
    let total_secs = unix_ms.div_euclid(MS_PER_SECOND);
    let offset_secs = i64::from(utc_offset_minutes) * SECS_PER_MINUTE;
    let local_secs = total_secs
        .checked_add(offset_secs)
        .ok_or("timestamp out of range")?;
    let days = local_secs.div_euclid(SECS_PER_DAY);
    let secs_of_day = local_secs.rem_euclid(SECS_PER_DAY);
    let (year, month, day) = civil_from_days(days);
    // 1970-01-01 was a Thursday (ISO weekday 4).
    let weekday = (days + 3).rem_euclid(7) + 1;
    let hour = secs_of_day / SECS_PER_HOUR;
    let minute = (secs_of_day % SECS_PER_HOUR) / SECS_PER_MINUTE;
    let second = secs_of_day % SECS_PER_MINUTE;
    Ok(DateTimeParts {
        unix_ms,
        year,
        month,
        day,
        weekday,
        hour,
        minute,
        second,
        utc_offset_minutes: i64::from(utc_offset_minutes),
    })
}

/// Formats `unix_ms` as an ISO-8601 / RFC 3339 timestamp at `utc_offset_minutes`.
pub fn format_iso8601(unix_ms: i64, utc_offset_minutes: i32) -> Result<String, &'static str> {
    let parts = timestamp_parts(unix_ms, utc_offset_minutes)?;
    let millis = unix_ms.rem_euclid(MS_PER_SECOND);
    let frac = if millis == 0 {
        String::new()
    } else {
        format!(".{millis:03}")
    };
    let tz = if utc_offset_minutes == 0 {
        "Z".to_owned()
    } else {
        let sign = if utc_offset_minutes < 0 { '-' } else { '+' };
        let abs = utc_offset_minutes.unsigned_abs();
        format!("{sign}{:02}:{:02}", abs / 60, abs % 60)
    };
    Ok(format!(
        "{:04}-{:02}-{:02}T{:02}:{:02}:{:02}{frac}{tz}",
        parts.year, parts.month, parts.day, parts.hour, parts.minute, parts.second
    ))
}

/// Parses an ISO-8601 / RFC 3339 date or timestamp (`YYYY-MM-DD`, `YYYY-MM-DDTHH:MM:SS[.fff][Z|±HH:MM]`)
/// into Unix milliseconds. Returns `None` if malformed or out of calendar bounds.
pub fn parse_iso8601(text: &str) -> Option<i64> {
    let s = text.trim();
    let bytes = s.as_bytes();
    if bytes.len() < 10 || bytes[4] != b'-' || bytes[7] != b'-' {
        return None;
    }
    let year = parse_u32_exact(&s[0..4])? as i64;
    let month = parse_u32_exact(&s[5..7])? as i64;
    let day = parse_u32_exact(&s[8..10])? as i64;
    if !is_valid_ymd(year, month, day) {
        return None;
    }
    if bytes.len() == 10 {
        let days = days_from_civil(year, month, day);
        return days.checked_mul(SECS_PER_DAY)?.checked_mul(MS_PER_SECOND);
    }
    let sep = bytes[10];
    if sep != b'T' && sep != b't' && sep != b' ' {
        return None;
    }
    let rest = &s[11..];
    let rb = rest.as_bytes();
    if rb.len() < 8 || rb[2] != b':' || rb[5] != b':' {
        return None;
    }
    let hour = parse_u32_exact(&rest[0..2])? as i64;
    let minute = parse_u32_exact(&rest[3..5])? as i64;
    let second = parse_u32_exact(&rest[6..8])? as i64;
    if hour > 23 || minute > 59 || second > 60 {
        return None;
    }
    let effective_second = second.min(59);
    let mut tail = &rest[8..];

    let mut millis: i64 = 0;
    if let Some(after_dot) = tail.strip_prefix('.') {
        let digit_len = after_dot.bytes().take_while(u8::is_ascii_digit).count();
        if digit_len == 0 {
            return None;
        }
        let frac = &after_dot[..digit_len];
        let mut scale = 100i64;
        for &b in frac.as_bytes().iter().take(3) {
            millis += i64::from(b - b'0') * scale;
            scale /= 10;
        }
        tail = &after_dot[digit_len..];
    }

    let offset_minutes: i64 = if tail.is_empty() || tail == "Z" || tail == "z" {
        0
    } else {
        let sign = match tail.as_bytes().first()? {
            b'+' => 1i64,
            b'-' => -1i64,
            _ => return None,
        };
        let tz_body = &tail[1..];
        let (off_h, off_m) = if tz_body.len() == 5 && tz_body.as_bytes()[2] == b':' {
            (
                parse_u32_exact(&tz_body[0..2])? as i64,
                parse_u32_exact(&tz_body[3..5])? as i64,
            )
        } else if tz_body.len() == 4 {
            (
                parse_u32_exact(&tz_body[0..2])? as i64,
                parse_u32_exact(&tz_body[2..4])? as i64,
            )
        } else {
            return None;
        };
        if off_h > 23 || off_m > 59 {
            return None;
        }
        sign * (off_h * 60 + off_m)
    };

    let days = days_from_civil(year, month, day);
    let local_secs = days
        .checked_mul(SECS_PER_DAY)?
        .checked_add(hour * SECS_PER_HOUR + minute * SECS_PER_MINUTE + effective_second)?;
    let utc_secs = local_secs.checked_sub(offset_minutes * SECS_PER_MINUTE)?;
    utc_secs.checked_mul(MS_PER_SECOND)?.checked_add(millis)
}

/// Parses an HTTP-date (RFC 7231 IMF-fixdate, obsolete RFC 850, or ANSI C `asctime()`) into Unix
/// seconds. Returns `None` if malformed.
pub fn parse_http_date(text: &str) -> Option<i64> {
    let s = text.trim();
    if let Some(secs) = parse_imf_fixdate(s) {
        return Some(secs);
    }
    if let Some(secs) = parse_rfc850_date(s) {
        return Some(secs);
    }
    parse_asctime_date(s)
}

fn parse_imf_fixdate(s: &str) -> Option<i64> {
    // e.g. "Sun, 06 Nov 1994 08:49:37 GMT"
    let (dow, rest) = s.split_once(", ")?;
    if !is_short_weekday(dow) {
        return None;
    }
    let parts: Vec<&str> = rest.split(' ').collect();
    if parts.len() != 5 || parts[4] != "GMT" {
        return None;
    }
    let day = parse_u32_exact(parts[0])? as i64;
    let month = parse_month_abbr(parts[1])?;
    let year = parse_u32_exact(parts[2])? as i64;
    if parts[2].len() != 4 {
        return None;
    }
    let (h, m, sec) = parse_hms(parts[3])?;
    ymd_hms_to_unix_secs(year, month, day, h, m, sec)
}

fn parse_rfc850_date(s: &str) -> Option<i64> {
    // e.g. "Sunday, 06-Nov-94 08:49:37 GMT"
    let (_, rest) = s.split_once(", ")?;
    let parts: Vec<&str> = rest.split(' ').collect();
    if parts.len() != 3 || parts[2] != "GMT" {
        return None;
    }
    let dmy: Vec<&str> = parts[0].split('-').collect();
    if dmy.len() != 3 || dmy[2].len() != 2 {
        return None;
    }
    let day = parse_u32_exact(dmy[0])? as i64;
    let month = parse_month_abbr(dmy[1])?;
    let yy = parse_u32_exact(dmy[2])? as i64;
    let year = if yy >= 70 { 1900 + yy } else { 2000 + yy };
    let (h, m, sec) = parse_hms(parts[1])?;
    ymd_hms_to_unix_secs(year, month, day, h, m, sec)
}

fn parse_asctime_date(s: &str) -> Option<i64> {
    // e.g. "Sun Nov  6 08:49:37 1994"
    let parts: Vec<&str> = s.split_whitespace().collect();
    if parts.len() != 5 || !is_short_weekday(parts[0]) || parts[4].len() != 4 {
        return None;
    }
    let month = parse_month_abbr(parts[1])?;
    let day = parse_u32_exact(parts[2])? as i64;
    let (h, m, sec) = parse_hms(parts[3])?;
    let year = parse_u32_exact(parts[4])? as i64;
    ymd_hms_to_unix_secs(year, month, day, h, m, sec)
}

fn parse_hms(s: &str) -> Option<(i64, i64, i64)> {
    let b = s.as_bytes();
    if b.len() != 8 || b[2] != b':' || b[5] != b':' {
        return None;
    }
    let h = parse_u32_exact(&s[0..2])? as i64;
    let m = parse_u32_exact(&s[3..5])? as i64;
    let sec = parse_u32_exact(&s[6..8])? as i64;
    if h > 23 || m > 59 || sec > 60 {
        return None;
    }
    Some((h, m, sec.min(59)))
}

fn ymd_hms_to_unix_secs(
    year: i64,
    month: i64,
    day: i64,
    hour: i64,
    minute: i64,
    second: i64,
) -> Option<i64> {
    if !is_valid_ymd(year, month, day) {
        return None;
    }
    let days = days_from_civil(year, month, day);
    days.checked_mul(SECS_PER_DAY)?
        .checked_add(hour * SECS_PER_HOUR + minute * SECS_PER_MINUTE + second)
}

fn parse_u32_exact(s: &str) -> Option<u32> {
    if s.is_empty() || !s.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    s.parse::<u32>().ok()
}

fn is_short_weekday(s: &str) -> bool {
    matches!(s, "Mon" | "Tue" | "Wed" | "Thu" | "Fri" | "Sat" | "Sun")
}

fn parse_month_abbr(s: &str) -> Option<i64> {
    match s {
        "Jan" => Some(1),
        "Feb" => Some(2),
        "Mar" => Some(3),
        "Apr" => Some(4),
        "May" => Some(5),
        "Jun" => Some(6),
        "Jul" => Some(7),
        "Aug" => Some(8),
        "Sep" => Some(9),
        "Oct" => Some(10),
        "Nov" => Some(11),
        "Dec" => Some(12),
        _ => None,
    }
}

fn is_leap_year(year: i64) -> bool {
    (year % 4 == 0 && year % 100 != 0) || (year % 400 == 0)
}

fn days_in_month(year: i64, month: i64) -> i64 {
    match month {
        1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
        4 | 6 | 9 | 11 => 30,
        2 => {
            if is_leap_year(year) {
                29
            } else {
                28
            }
        }
        _ => 0,
    }
}

fn is_valid_ymd(year: i64, month: i64, day: i64) -> bool {
    (1..=12).contains(&month) && day >= 1 && day <= days_in_month(year, month)
}

/// Howard Hinnant's proleptic Gregorian `days_from_civil` (days since 1970-01-01).
fn days_from_civil(year: i64, month: i64, day: i64) -> i64 {
    let y = year - i64::from(month <= 2);
    let era = y.div_euclid(400);
    let yoe = y - era * 400;
    let m = month + if month > 2 { -3 } else { 9 };
    let doy = (153 * m + 2) / 5 + day - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + doe - 719_468
}

/// Howard Hinnant's proleptic Gregorian `civil_from_days` (days since 1970-01-01).
fn civil_from_days(z: i64) -> (i64, i64, i64) {
    let z = z + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1_460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = mp + if mp < 10 { 3 } else { -9 };
    let year = y + i64::from(m <= 2);
    (year, m, d)
}

/// Pure-Rust local UTC offset detection via `TZ` env var or `/etc/localtime` TZif file.
fn detect_local_utc_offset_minutes(unix_ms: i64) -> Option<i32> {
    let unix_secs = unix_ms.div_euclid(MS_PER_SECOND);
    if let Ok(tz) = std::env::var("TZ") {
        let trimmed = tz.trim();
        if trimmed == "UTC" || trimmed == "GMT" || trimmed == "Z" || trimmed == "UTC0" {
            return Some(0);
        }
        if let Some(path) = trimmed.strip_prefix(':')
            && let Ok(bytes) = std::fs::read(path)
            && let Some(off) = parse_tzif_offset_minutes(&bytes, unix_secs)
        {
            return Some(off);
        }
        if let Some(off) = parse_posix_fixed_tz_offset_minutes(trimmed) {
            return Some(off);
        }
    }
    let bytes = std::fs::read("/etc/localtime").ok()?;
    parse_tzif_offset_minutes(&bytes, unix_secs)
}

/// Parses fixed POSIX TZ strings like `IST-5:30`, `EST5`, `UTC+2`, or `<+0530>-5:30`.
/// Note POSIX TZ signs are inverted relative to ISO-8601 (`-5:30` means UTC+05:30).
fn parse_posix_fixed_tz_offset_minutes(tz: &str) -> Option<i32> {
    let rest = if let Some(after_lt) = tz.strip_prefix('<') {
        let (_, after_gt) = after_lt.split_once('>')?;
        after_gt
    } else {
        let alpha_len = tz.bytes().take_while(u8::is_ascii_alphabetic).count();
        if alpha_len < 3 {
            return None;
        }
        &tz[alpha_len..]
    };
    if rest.is_empty() {
        return None;
    }
    let (posix_sign, num_part) = match rest.as_bytes()[0] {
        b'-' => (1i32, &rest[1..]),
        b'+' => (-1i32, &rest[1..]),
        b'0'..=b'9' => (-1i32, rest),
        _ => return None,
    };
    let mut parts = num_part.split(':');
    let hours = parts.next()?.parse::<i32>().ok()?;
    let mins = match parts.next() {
        Some(m) => m.parse::<i32>().ok()?,
        None => 0,
    };
    if parts.next().is_some() || hours > 24 || mins > 59 {
        return None;
    }
    Some((posix_sign * (hours * 60 + mins)).clamp(-MAX_OFFSET_MINUTES, MAX_OFFSET_MINUTES))
}

/// Minimal safe RFC 8536 TZif v1/v2/v3 parser returning UTC offset in minutes at `unix_secs`.
fn parse_tzif_offset_minutes(data: &[u8], unix_secs: i64) -> Option<i32> {
    if data.len() < 44 || &data[0..4] != b"TZif" {
        return None;
    }
    let version = data[4];
    let v1 = parse_tzif_header(&data[0..44])?;
    let v1_data_len = tzif_body_len(&v1, false)?;
    let v2_start = 44usize.checked_add(v1_data_len)?;

    if (version == b'2' || version == b'3')
        && data.len() >= v2_start + 44
        && &data[v2_start..v2_start + 4] == b"TZif"
    {
        let v2 = parse_tzif_header(&data[v2_start..v2_start + 44])?;
        if let Some(secs) = lookup_tzif_offset_secs(&data[v2_start + 44..], &v2, true, unix_secs) {
            return Some((secs / 60).clamp(-MAX_OFFSET_MINUTES, MAX_OFFSET_MINUTES));
        }
    }
    let secs = lookup_tzif_offset_secs(&data[44..], &v1, false, unix_secs)?;
    Some((secs / 60).clamp(-MAX_OFFSET_MINUTES, MAX_OFFSET_MINUTES))
}

struct TzifHeader {
    isutcnt: usize,
    isstdcnt: usize,
    leapcnt: usize,
    timecnt: usize,
    typecnt: usize,
    charcnt: usize,
}

fn read_be_u32(slice: &[u8]) -> Option<u32> {
    Some(u32::from_be_bytes(slice.get(0..4)?.try_into().ok()?))
}

fn read_be_i32(slice: &[u8]) -> Option<i32> {
    Some(i32::from_be_bytes(slice.get(0..4)?.try_into().ok()?))
}

fn read_be_i64(slice: &[u8]) -> Option<i64> {
    Some(i64::from_be_bytes(slice.get(0..8)?.try_into().ok()?))
}

fn parse_tzif_header(hdr: &[u8]) -> Option<TzifHeader> {
    if hdr.len() < 44 || &hdr[0..4] != b"TZif" {
        return None;
    }
    Some(TzifHeader {
        isutcnt: read_be_u32(&hdr[20..24])? as usize,
        isstdcnt: read_be_u32(&hdr[24..28])? as usize,
        leapcnt: read_be_u32(&hdr[28..32])? as usize,
        timecnt: read_be_u32(&hdr[32..36])? as usize,
        typecnt: read_be_u32(&hdr[36..40])? as usize,
        charcnt: read_be_u32(&hdr[40..44])? as usize,
    })
}

fn tzif_body_len(h: &TzifHeader, is_64: bool) -> Option<usize> {
    let time_size = if is_64 { 8usize } else { 4usize };
    let leap_size = if is_64 { 12usize } else { 8usize };
    h.timecnt
        .checked_mul(time_size)?
        .checked_add(h.timecnt)?
        .checked_add(h.typecnt.checked_mul(6)?)?
        .checked_add(h.charcnt)?
        .checked_add(h.leapcnt.checked_mul(leap_size)?)?
        .checked_add(h.isstdcnt)?
        .checked_add(h.isutcnt)
}

fn lookup_tzif_offset_secs(
    body: &[u8],
    h: &TzifHeader,
    is_64: bool,
    unix_secs: i64,
) -> Option<i32> {
    if h.typecnt == 0 {
        return None;
    }
    let time_size = if is_64 { 8usize } else { 4usize };
    let times_len = h.timecnt.checked_mul(time_size)?;
    let types_start = times_len;
    let ttinfo_start = types_start.checked_add(h.timecnt)?;
    let ttinfo_len = h.typecnt.checked_mul(6)?;
    let ttinfo_end = ttinfo_start.checked_add(ttinfo_len)?;
    if body.len() < ttinfo_end {
        return None;
    }

    let type_idx = if h.timecnt == 0 {
        0usize
    } else {
        // Find the last transition <= unix_secs.
        let mut chosen: Option<usize> = None;
        for i in 0..h.timecnt {
            let off = i * time_size;
            let t = if is_64 {
                read_be_i64(&body[off..off + 8])?
            } else {
                i64::from(read_be_i32(&body[off..off + 4])?)
            };
            if t <= unix_secs {
                chosen = Some(usize::from(body[types_start + i]));
            } else {
                break;
            }
        }
        chosen.unwrap_or(0)
    };
    if type_idx >= h.typecnt {
        return None;
    }
    let info_off = ttinfo_start + type_idx * 6;
    read_be_i32(&body[info_off..info_off + 4])
}
