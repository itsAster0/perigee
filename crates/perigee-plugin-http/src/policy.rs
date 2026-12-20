//! Pluggable HTTP security and resource policy (`HttpPolicy`) with host allowlist and caps.

use crate::transport::HttpMethod;
use crate::url::ParsedUrl;

/// Request details evaluated by [`HttpPolicy::validate_request`] before calling the transport.
#[derive(Clone, Debug)]
pub struct HttpPolicyRequest<'a> {
    pub method: HttpMethod,
    pub url: &'a ParsedUrl,
    pub headers: &'a [(String, String)],
    pub body_bytes: usize,
    pub timeout_ms: u64,
    pub follow_redirects: bool,
}

/// Pluggable security and bounds policy enforced before every HTTP call.
pub trait HttpPolicy: Send + Sync {
    /// Returns `Ok(())` if the request is allowed, or `Err(reason)` to reject it.
    fn validate_request(&self, request: &HttpPolicyRequest<'_>) -> Result<(), String>;

    /// Maximum allowed response body size in bytes.
    fn max_response_bytes(&self) -> usize;

    /// Maximum redirects allowed when `follow_redirects` is true.
    fn max_redirects(&self) -> u32;

    /// Effective timeout clamped by policy.
    fn clamp_timeout_ms(&self, requested_ms: Option<u64>) -> u64;
}

/// Safe-by-default [`HttpPolicy`] enforcing HTTPS, explicit host allowlists (exact or
/// `*.domain.tld` wildcard), request/response size ceilings, and bounded timeouts.
#[derive(Clone, Debug)]
pub struct DefaultHttpPolicy {
    pub allow_hosts: Vec<String>,
    pub allow_any_host: bool,
    pub require_https: bool,
    pub allow_http_localhost: bool,
    pub default_timeout_ms: u64,
    pub max_timeout_ms: u64,
    pub max_request_bytes: usize,
    pub max_response_bytes: usize,
    pub max_redirects: u32,
    pub blocked_headers: Vec<String>,
}

impl Default for DefaultHttpPolicy {
    fn default() -> Self {
        Self {
            allow_hosts: Vec::new(),
            allow_any_host: false,
            require_https: true,
            allow_http_localhost: false,
            default_timeout_ms: 15_000,
            max_timeout_ms: 60_000,
            max_request_bytes: 1024 * 1024,
            max_response_bytes: 2 * 1024 * 1024,
            max_redirects: 5,
            blocked_headers: vec![
                "host".to_owned(),
                "connection".to_owned(),
                "transfer-encoding".to_owned(),
                "content-length".to_owned(),
            ],
        }
    }
}

impl DefaultHttpPolicy {
    /// Checks if `host` matches any entry in `allow_hosts` (`example.com` or `*.example.com`).
    pub fn host_is_allowed(&self, host: &str) -> bool {
        if self.allow_any_host {
            return true;
        }
        let host = host.to_ascii_lowercase();
        self.allow_hosts.iter().any(|pattern| {
            let pat = pattern.trim().to_ascii_lowercase();
            if let Some(suffix) = pat.strip_prefix("*.") {
                host == suffix || host.ends_with(&format!(".{suffix}"))
            } else {
                host == pat
            }
        })
    }
}

impl HttpPolicy for DefaultHttpPolicy {
    fn validate_request(&self, request: &HttpPolicyRequest<'_>) -> Result<(), String> {
        if self.require_https
            && !request.url.is_https()
            && !(self.allow_http_localhost && request.url.is_localhost())
        {
            return Err("HTTPS is required by HTTP policy".into());
        }
        if !self.host_is_allowed(&request.url.host) {
            return Err(format!(
                "host `{}` is not allowed by policy",
                request.url.host
            ));
        }
        if request.body_bytes > self.max_request_bytes {
            return Err(format!(
                "request body exceeds {} bytes",
                self.max_request_bytes
            ));
        }
        for (name, value) in request.headers {
            let lower = name.trim().to_ascii_lowercase();
            if lower.is_empty()
                || lower.bytes().any(|b| b <= 0x20 || b == b':' || b == 0x7F)
                || value.bytes().any(|b| b == b'\r' || b == b'\n')
            {
                return Err(format!("invalid header `{name}`"));
            }
            if self.blocked_headers.iter().any(|b| b == &lower) {
                return Err(format!("header `{name}` is blocked by policy"));
            }
        }
        Ok(())
    }

    fn max_response_bytes(&self) -> usize {
        self.max_response_bytes
    }

    fn max_redirects(&self) -> u32 {
        self.max_redirects
    }

    fn clamp_timeout_ms(&self, requested_ms: Option<u64>) -> u64 {
        requested_ms
            .unwrap_or(self.default_timeout_ms)
            .clamp(100, self.max_timeout_ms.max(100))
    }
}
