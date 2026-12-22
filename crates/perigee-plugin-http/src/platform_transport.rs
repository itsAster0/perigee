//! Native single-hop HTTP with Rust-owned redirects, session cookies and file streaming.
use crate::{
    CookieStore, DownloadProgressFn, HttpFeatures, HttpMethod, HttpPolicy, HttpPolicyRequest,
    HttpTransport, HttpTransportError as Error, MemoryCookieStore, ParsedUrl,
    TransportDownloadResponse, TransportRequest, TransportResponse, format_cookie_header,
};
use perigee_sdk::{CancelFlag, FileStoreError, FileWriteSink};
use std::sync::{
    Arc,
    atomic::{AtomicI64, Ordering},
};

#[cfg(test)]
#[path = "platform_tests.rs"]
mod tests;

pub struct PlatformHttpHead {
    pub status: u16,
    pub headers: Vec<(String, String)>,
}

/// Each successful prepare reserves one ID without starting network I/O.
/// Open blocks for headers. Read returns bounded decoded chunks, empty at EOF.
/// Cancel can race any operation after prepare. Close releases even unread bodies.
pub trait PlatformHttpClient: Send + Sync {
    fn features(&self) -> HttpFeatures {
        HttpFeatures::default()
    }
    fn prepare(
        &self,
        id: i64,
        request: &TransportRequest,
        extra_ca_pems: &[Vec<u8>],
    ) -> Result<(), Error>;
    fn open(&self, id: i64) -> Result<PlatformHttpHead, Error>;
    fn read(&self, id: i64) -> Result<Vec<u8>, Error>;
    fn cancel(&self, id: i64);
    fn close(&self, id: i64);
}

static NEXT_ID: AtomicI64 = AtomicI64::new(1);

struct Hop {
    client: Arc<dyn PlatformHttpClient>,
    id: i64,
}
impl Drop for Hop {
    fn drop(&mut self) {
        self.client.close(self.id);
    }
}

/// Follows same-origin redirects by default, or cross-origin redirects when opted in via
/// [`Self::allow_cross_origin_redirects`]. The plugin binds one jar per session.
/// Direct calls outside the plugin use a temporary jar for the redirect chain.
#[derive(Clone)]
pub struct PlatformHttpTransport {
    client: Arc<dyn PlatformHttpClient>,
    extra_ca_pems: Arc<[Vec<u8>]>,
    allow_cross_origin_redirects: bool,
    session: Option<(Arc<dyn HttpPolicy>, Arc<dyn CookieStore>)>,
}

fn network(message: &str) -> Error {
    Error::Network(message.into())
}

fn check<T>(cancel: &CancelFlag, result: Result<T, Error>) -> Result<T, Error> {
    if cancel.is_cancelled() {
        Err(Error::Cancelled)
    } else {
        result
    }
}

fn effective_port(url: &ParsedUrl) -> u16 {
    url.port.unwrap_or(if url.is_https() { 443 } else { 80 })
}

fn same_origin(a: &ParsedUrl, b: &ParsedUrl) -> bool {
    a.scheme == b.scheme && a.host == b.host && effective_port(a) == effective_port(b)
}

fn format_origin(url: &ParsedUrl) -> String {
    let host = if url.host.contains(':') {
        format!("[{}]", url.host)
    } else {
        url.host.clone()
    };
    match url.port {
        Some(port) => format!("{}://{host}:{port}", url.scheme),
        None => format!("{}://{host}", url.scheme),
    }
}

fn is_sensitive_redirect_header(name: &str) -> bool {
    name.eq_ignore_ascii_case("authorization")
        || name.eq_ignore_ascii_case("cookie")
        || name.eq_ignore_ascii_case("proxy-authorization")
}

fn redirect(
    base: &ParsedUrl,
    location: &str,
    allow_cross_origin: bool,
) -> Result<ParsedUrl, Error> {
    let location = location.trim().split('#').next().unwrap_or_default();
    let origin = format_origin(base);
    let url = if location.starts_with("//") {
        format!("{}:{location}", base.scheme)
    } else if location
        .split(['/', '?'])
        .next()
        .is_some_and(|s| s.contains(':'))
    {
        location.to_owned()
    } else if location.starts_with('/') {
        format!("{origin}{location}")
    } else if location.starts_with('?') {
        format!("{origin}{}{location}", base.path)
    } else if location.is_empty() {
        base.raw.split('#').next().unwrap_or_default().into()
    } else {
        let dir = base.path.rsplit_once('/').map_or("", |(dir, _)| dir);
        format!("{origin}{dir}/{location}")
    };
    if location.contains('\\') || url.contains('\\') {
        return Err(network("cross-origin or ambiguous redirect"));
    }
    let parsed = ParsedUrl::parse(&url).map_err(Error::Network)?;
    if base.is_https() && !parsed.is_https() {
        return Err(network("protocol downgrade in redirect"));
    }
    if !allow_cross_origin && !same_origin(&parsed, base) {
        return Err(network("cross-origin or ambiguous redirect"));
    }
    let mut parts = Vec::new();
    for segment in parsed.path[1..].split('/') {
        match segment {
            "." => {}
            ".." => {
                parts.pop();
            }
            other => parts.push(other),
        }
    }
    if parsed.path.ends_with("/.") || parsed.path.ends_with("/..") {
        parts.push("");
    }
    let query = url.find('?').map_or("", |i| &url[i..]);
    let target_origin = format_origin(&parsed);
    ParsedUrl::parse(&format!("{target_origin}/{}{query}", parts.join("/"))).map_err(Error::Network)
}

impl PlatformHttpTransport {
    pub fn new(client: Arc<dyn PlatformHttpClient>) -> Self {
        Self {
            client,
            extra_ca_pems: Arc::default(),
            allow_cross_origin_redirects: false,
            session: None,
        }
    }
    pub fn with_extra_ca_pems(mut self, pems: Vec<Vec<u8>>) -> Self {
        self.extra_ca_pems = pems.into();
        self
    }
    /// Allows following redirects across origins (default: `false`, same-origin only).
    ///
    /// Even when enabled, ambiguous/backslash URLs and HTTPS-to-HTTP downgrades are rejected,
    /// `HttpPolicy::validate_request` still runs on every hop, sensitive headers
    /// (`Authorization`, `Cookie`, `Proxy-Authorization`) are stripped on cross-origin hops,
    /// and session cookie jars are neither injected into nor updated from foreign origins.
    pub fn allow_cross_origin_redirects(mut self, allow: bool) -> Self {
        self.allow_cross_origin_redirects = allow;
        self
    }
    fn run(
        &self,
        request: &TransportRequest,
        cancel: &CancelFlag,
        mut consume: impl FnMut(&[u8], u64, Option<u64>) -> Result<(), Error>,
    ) -> Result<TransportDownloadResponse, Error> {
        check(cancel, Ok(()))?;
        let local = MemoryCookieStore::default();
        let jar: &dyn CookieStore = self
            .session
            .as_ref()
            .map_or(&local as &dyn CookieStore, |(_, jar)| jar.as_ref());
        let mut req = request.clone();
        let initial_url = ParsedUrl::parse(&req.url).map_err(Error::Network)?;
        let mut url = initial_url.clone();
        if req.url.contains('\\') {
            return Err(network("ambiguous URL"));
        }
        let mut cookies = Vec::new();
        let mut remaining = req.max_redirects;
        let mut metadata_left = crate::HTTP_METADATA_HEADROOM_BYTES;
        req.follow_redirects = false;
        req.max_redirects = 0;
        loop {
            check(cancel, Ok(()))?;
            let is_initial_origin = same_origin(&url, &initial_url);
            let original_headers = req.headers.len();
            if is_initial_origin
                && !crate::has_header(&req.headers, "cookie")
                && let Some(value) = format_cookie_header(&jar.cookies_for_url(&url))
            {
                req.headers.push(("Cookie".into(), value));
            }
            let id = NEXT_ID.fetch_add(1, Ordering::Relaxed);
            self.client.prepare(id, &req, &self.extra_ca_pems)?;
            req.headers.truncate(original_headers);
            let hop = Arc::new(Hop {
                client: self.client.clone(),
                id,
            });
            let weak = Arc::downgrade(&hop);
            cancel.on_cancel(move || {
                if let Some(hop) = weak.upgrade() {
                    hop.client.cancel(id)
                }
            });
            check(cancel, Ok(()))?;
            let PlatformHttpHead {
                status,
                mut headers,
            } = check(cancel, self.client.open(id))?;
            if !(100..=599).contains(&status) {
                return Err(network("invalid HTTP status"));
            }
            // Charge metadata across hops, including discarded redirect headers.
            for (name, value) in &headers {
                metadata_left = metadata_left
                    .checked_sub(name.len().saturating_add(value.len()).saturating_add(4))
                    .ok_or_else(|| network("HTTP header limit exceeded"))?;
            }
            let start = cookies.len();
            headers.retain(|(name, value)| {
                if name.eq_ignore_ascii_case("set-cookie") {
                    if is_initial_origin {
                        cookies.push(value.clone());
                    }
                    false
                } else {
                    true
                }
            });
            if is_initial_origin && cookies.len() > start {
                jar.store_set_cookies(&url, &cookies[start..]);
            }
            let header = |name: &str| {
                headers
                    .iter()
                    .find(|(k, _)| k.eq_ignore_ascii_case(name))
                    .map(|(_, v)| v.as_str())
            };
            if request.follow_redirects
                && matches!(status, 301 | 302 | 303 | 307 | 308)
                && let Some(location) = header("location")
            {
                remaining = remaining
                    .checked_sub(1)
                    .ok_or_else(|| network("redirect limit exceeded"))?;
                let next_url = redirect(&url, location, self.allow_cross_origin_redirects)?;
                if !same_origin(&url, &next_url) {
                    req.headers
                        .retain(|(name, _)| !is_sensitive_redirect_header(name));
                }
                url = next_url;
                req.url = url.raw.clone();
                if (status == 303 && req.method != HttpMethod::Head)
                    || (matches!(status, 301 | 302) && req.method == HttpMethod::Post)
                {
                    req.method = HttpMethod::Get;
                    req.body.clear();
                    req.headers
                        .retain(|(name, _)| !name.to_ascii_lowercase().starts_with("content-"));
                }
                if let Some((policy, _)) = &self.session {
                    policy
                        .validate_request(&HttpPolicyRequest {
                            url: &url,
                            method: req.method,
                            headers: &req.headers,
                            body_bytes: req.body.len(),
                            timeout_ms: req.timeout_ms,
                            follow_redirects: true,
                        })
                        .map_err(Error::Network)?;
                }
                continue;
            }
            let total = header("content-length").and_then(|s| s.parse::<u64>().ok());
            let mut received = 0;
            if req.method != HttpMethod::Head && !matches!(status, 204 | 304) {
                loop {
                    check(cancel, Ok(()))?;
                    let chunk = check(cancel, self.client.read(id))?;
                    if chunk.is_empty() {
                        break;
                    }
                    if chunk.len() > req.max_response_bytes - received {
                        return Err(Error::ResponseTooLarge(req.max_response_bytes));
                    }
                    received += chunk.len();
                    consume(&chunk, received as u64, total)?;
                }
                if total.is_some_and(|length| length != received as u64) {
                    return Err(network("HTTP body length mismatch"));
                }
            }
            headers.extend(cookies.into_iter().map(|v| ("set-cookie".into(), v)));
            return Ok(TransportDownloadResponse {
                status,
                headers,
                final_url: req.url,
                total_bytes: Some(received as u64),
            });
        }
    }
}

impl HttpTransport for PlatformHttpTransport {
    fn features(&self) -> HttpFeatures {
        self.client.features()
    }
    fn bind_session(
        &self,
        policy: Arc<dyn HttpPolicy>,
        cookies: Arc<dyn CookieStore>,
    ) -> Option<Arc<dyn HttpTransport>> {
        Some(Arc::new(Self {
            session: Some((policy, cookies)),
            ..self.clone()
        }))
    }
    fn execute(
        &self,
        request: &TransportRequest,
        cancel: &CancelFlag,
    ) -> Result<TransportResponse, Error> {
        let mut body = Vec::new();
        let meta = self.run(request, cancel, |chunk, _, _| {
            body.extend_from_slice(chunk);
            Ok(())
        })?;
        Ok(TransportResponse {
            status: meta.status,
            headers: meta.headers,
            final_url: meta.final_url,
            body,
        })
    }
    fn download(
        &self,
        request: &TransportRequest,
        sink: &mut dyn FileWriteSink,
        progress: DownloadProgressFn<'_>,
        cancel: &CancelFlag,
    ) -> Result<TransportDownloadResponse, Error> {
        self.run(request, cancel, |chunk, n, total| {
            sink.write_chunk(chunk).map_err(|e| match e {
                FileStoreError::LimitExceeded(_) => {
                    Error::ResponseTooLarge(request.max_response_bytes)
                }
                _ => network("file write failed"),
            })?;
            progress(n, total);
            Ok(())
        })
    }
}
