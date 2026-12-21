//! Extensible first-party handle-scoped HTTP client plugin (`@perigee/http`).
//!
//! Apps plug in their own [`HttpTransport`] (e.g. `reqwest`, `ureq`, Android
//! `HttpURLConnection`/OkHttp over FFI, iOS `URLSession`, or [`MockHttpTransport`]), optional
//! [`CookieStore`] factory, and [`HttpPolicy`] (host allowlist, HTTPS enforcement, timeouts,
//! byte limits), while Perigee owns handle lifecycle, grant gating, cookie jar integration,
//! form/base64 encoding, and async worker execution with cancellation.

#![forbid(unsafe_code)]

#[rustfmt::skip]
#[path = "../generated/rust/modules.rs"]
pub mod modules;

mod cookies;
mod policy;
mod transport;
mod url;

use std::collections::BTreeMap;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use perigee_sdk::{
    Call, ContextScope, Module, ModuleFactory, Plugin, PluginError, Registrar, Reply, SDK_VERSION,
};
use perigee_types::{
    HandleRef, ModuleFault, ModuleLimits, ModuleSpec, OpId, SessionGen, Value, VersionRange,
};

use crate::modules::{HttpAdapter, HttpModule, Pending, http};

pub use crate::cookies::{CookieEntry, CookieStore, MemoryCookieStore, format_cookie_header};
pub use crate::policy::{DefaultHttpPolicy, HttpPolicy, HttpPolicyRequest};
pub use crate::transport::{
    HttpMethod, HttpTransport, HttpTransportError, MockHttpTransport, TransportRequest,
    TransportResponse,
};
pub use crate::url::{ParsedUrl, decode_base64, encode_base64, encode_form_urlencoded};

/// Factory creating a fresh [`CookieStore`] for each newly opened HTTP session.
pub type CookieStoreFactory = Arc<dyn Fn() -> Arc<dyn CookieStore> + Send + Sync>;

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Metadata headroom added on top of configured HTTP body limits when deriving module
/// `max_arg_bytes` / `max_result_bytes` ceilings (URL, headers, Set-Cookie list, record keys).
const HTTP_METADATA_HEADROOM_BYTES: usize = 64 * 1024;

/// Builder for [`HttpPlugin`].
pub struct HttpPluginBuilder {
    transport: Arc<dyn HttpTransport>,
    policy: Option<Arc<dyn HttpPolicy>>,
    default_policy: DefaultHttpPolicy,
    cookie_store_factory: CookieStoreFactory,
    max_sessions: usize,
    max_arg_bytes_override: Option<usize>,
    max_result_bytes_override: Option<usize>,
}

impl HttpPluginBuilder {
    pub fn new(transport: Arc<dyn HttpTransport>) -> Self {
        Self {
            transport,
            policy: None,
            default_policy: DefaultHttpPolicy::default(),
            cookie_store_factory: Arc::new(|| Arc::new(MemoryCookieStore::default())),
            max_sessions: 16,
            max_arg_bytes_override: None,
            max_result_bytes_override: None,
        }
    }

    /// Replaces the default policy with a custom [`HttpPolicy`] implementation.
    pub fn policy(mut self, policy: Arc<dyn HttpPolicy>) -> Self {
        self.policy = Some(policy);
        self
    }

    /// Adds a host or wildcard suffix (`*.example.com`) to the built-in [`DefaultHttpPolicy`].
    pub fn allow_host(mut self, host: impl Into<String>) -> Self {
        self.default_policy.allow_hosts.push(host.into());
        self
    }

    /// Allows any host in the built-in [`DefaultHttpPolicy`].
    pub fn allow_any_host(mut self) -> Self {
        self.default_policy.allow_any_host = true;
        self
    }

    /// Controls whether HTTPS is required by the built-in [`DefaultHttpPolicy`].
    pub fn require_https(mut self, require: bool) -> Self {
        self.default_policy.require_https = require;
        self
    }

    /// Allows `http://localhost` / `http://127.0.0.1` / `http://[::1]` even when `require_https` is true.
    pub fn allow_http_localhost(mut self, allow: bool) -> Self {
        self.default_policy.allow_http_localhost = allow;
        self
    }

    /// Sets the maximum response size in bytes on the built-in [`DefaultHttpPolicy`].
    /// Also scales the `@perigee/http` module's `max_result_bytes` allowance automatically (covering
    /// base64 expansion and response headers/cookies metadata) unless overridden via
    /// [`Self::max_result_bytes`].
    pub fn max_response_bytes(mut self, max_bytes: usize) -> Self {
        self.default_policy.max_response_bytes = max_bytes;
        self
    }

    /// Sets the maximum request body size in bytes on the built-in [`DefaultHttpPolicy`].
    /// Also scales the `@perigee/http` module's `max_arg_bytes` allowance automatically unless
    /// overridden via [`Self::max_arg_bytes`].
    pub fn max_request_bytes(mut self, max_bytes: usize) -> Self {
        self.default_policy.max_request_bytes = max_bytes;
        self
    }

    /// Explicitly overrides the `@perigee/http` module descriptor's `max_result_bytes` ceiling.
    pub fn max_result_bytes(mut self, max_bytes: usize) -> Self {
        self.max_result_bytes_override = Some(max_bytes.max(1));
        self
    }

    /// Explicitly overrides the `@perigee/http` module descriptor's `max_arg_bytes` ceiling.
    pub fn max_arg_bytes(mut self, max_bytes: usize) -> Self {
        self.max_arg_bytes_override = Some(max_bytes.max(1));
        self
    }

    /// Sets the default per-request timeout in milliseconds on the built-in [`DefaultHttpPolicy`].
    pub fn default_timeout_ms(mut self, timeout_ms: u64) -> Self {
        self.default_policy.default_timeout_ms = timeout_ms.max(1);
        self
    }

    /// Sets the maximum per-request timeout in milliseconds on the built-in [`DefaultHttpPolicy`].
    pub fn max_timeout_ms(mut self, timeout_ms: u64) -> Self {
        self.default_policy.max_timeout_ms = timeout_ms.max(1);
        self
    }

    /// Sets a custom [`CookieStoreFactory`] for sessions opened by this plugin.
    pub fn cookie_store_factory<F>(mut self, factory: F) -> Self
    where
        F: Fn() -> Arc<dyn CookieStore> + Send + Sync + 'static,
    {
        self.cookie_store_factory = Arc::new(factory);
        self
    }

    /// Sets the maximum number of live HTTP session handles allowed per VM context.
    pub fn max_sessions(mut self, max_sessions: usize) -> Self {
        self.max_sessions = max_sessions.max(1);
        self
    }

    pub fn build(self) -> HttpPlugin {
        let default_request_bytes = self.default_policy.max_request_bytes;
        let max_timeout_ms = self.default_policy.max_timeout_ms;
        let policy: Arc<dyn HttpPolicy> =
            self.policy.unwrap_or_else(|| Arc::new(self.default_policy));
        let configured_response_bytes = policy.max_response_bytes();
        let derived_result_bytes = configured_response_bytes
            .saturating_add(configured_response_bytes.div_ceil(3))
            .saturating_add(HTTP_METADATA_HEADROOM_BYTES)
            .max(ModuleLimits::DEFAULT_RESULT_BYTES);
        let derived_arg_bytes = default_request_bytes
            .saturating_add(HTTP_METADATA_HEADROOM_BYTES)
            .max(ModuleLimits::DEFAULT_ARG_BYTES);
        HttpPlugin {
            shared: Arc::new(HttpShared {
                transport: self.transport,
                policy,
                cookie_store_factory: self.cookie_store_factory,
                max_sessions: self.max_sessions,
                max_arg_bytes: self.max_arg_bytes_override.unwrap_or(derived_arg_bytes),
                max_result_bytes: self
                    .max_result_bytes_override
                    .unwrap_or(derived_result_bytes),
                default_timeout_ms: max_timeout_ms.max(ModuleLimits::DEFAULT_TIMEOUT_MS),
            }),
        }
    }
}

struct HttpShared {
    transport: Arc<dyn HttpTransport>,
    policy: Arc<dyn HttpPolicy>,
    cookie_store_factory: CookieStoreFactory,
    max_sessions: usize,
    max_arg_bytes: usize,
    max_result_bytes: usize,
    default_timeout_ms: u64,
}

/// First-party pluggable HTTP plugin registering the `@perigee/http` Luau module.
#[derive(Clone)]
pub struct HttpPlugin {
    shared: Arc<HttpShared>,
}

impl HttpPlugin {
    pub fn builder(transport: Arc<dyn HttpTransport>) -> HttpPluginBuilder {
        HttpPluginBuilder::new(transport)
    }
}

impl Plugin for HttpPlugin {
    fn id(&self) -> &'static str {
        "@perigee/http"
    }

    fn api(&self) -> VersionRange {
        VersionRange::compatible(SDK_VERSION)
    }

    fn register(&self, registrar: &mut Registrar) -> Result<(), PluginError> {
        let mut spec = http::spec();
        spec.limits.max_arg_bytes = self.shared.max_arg_bytes;
        spec.limits.max_result_bytes = self.shared.max_result_bytes;
        spec.limits.default_timeout_ms = self.shared.default_timeout_ms;
        registrar.module(Arc::new(HttpFactory {
            spec,
            shared: Arc::clone(&self.shared),
        }));
        registrar.script(http::SCRIPT);
        Ok(())
    }
}

struct HttpFactory {
    spec: ModuleSpec,
    shared: Arc<HttpShared>,
}

impl ModuleFactory for HttpFactory {
    fn spec(&self) -> &ModuleSpec {
        &self.spec
    }

    fn open(&self, _scope: ContextScope) -> Result<Box<dyn Module>, ModuleFault> {
        Ok(Box::new(HttpModuleInstance(HttpAdapter(HttpInstance {
            shared: Arc::clone(&self.shared),
            sessions: Arc::new(Mutex::new(BTreeMap::new())),
        }))))
    }
}

struct SessionState {
    default_headers: Vec<(String, String)>,
    cookies: Arc<dyn CookieStore>,
}

struct HttpInstance {
    shared: Arc<HttpShared>,
    sessions: Arc<Mutex<BTreeMap<HandleRef, Arc<SessionState>>>>,
}

impl HttpInstance {
    fn session_for(
        &self,
        cx: &Call<'_>,
        handle: HandleRef,
    ) -> Result<Arc<SessionState>, ModuleFault> {
        cx.verify_handle(handle, "session")?;
        lock(&self.sessions)
            .get(&handle)
            .cloned()
            .ok_or_else(|| ModuleFault::stale_handle("HTTP session not found or already closed"))
    }
}

fn map_method(method: http::RequestArgsMethod) -> HttpMethod {
    match method {
        http::RequestArgsMethod::Get => HttpMethod::Get,
        http::RequestArgsMethod::Post => HttpMethod::Post,
        http::RequestArgsMethod::Put => HttpMethod::Put,
        http::RequestArgsMethod::Patch => HttpMethod::Patch,
        http::RequestArgsMethod::Delete => HttpMethod::Delete,
        http::RequestArgsMethod::Head => HttpMethod::Head,
    }
}

fn has_header(headers: &[(String, String)], name: &str) -> bool {
    headers.iter().any(|(k, _)| k.eq_ignore_ascii_case(name))
}

fn merge_headers(
    defaults: &[(String, String)],
    overrides: Option<&BTreeMap<String, String>>,
) -> Vec<(String, String)> {
    let mut out: Vec<(String, String)> = defaults.to_vec();
    if let Some(map) = overrides {
        for (k, v) in map {
            out.retain(|(existing, _)| !existing.eq_ignore_ascii_case(k));
            out.push((k.clone(), v.clone()));
        }
    }
    out
}

impl HttpModule for HttpInstance {
    fn create_session(
        &mut self,
        cx: &mut Call<'_>,
        args: http::CreateSessionArgs,
    ) -> Result<http::CreateSessionResult, ModuleFault> {
        {
            let map = lock(&self.sessions);
            if map.len() >= self.shared.max_sessions {
                return Err(ModuleFault::limit("maximum active HTTP sessions reached"));
            }
        }
        let default_headers: Vec<(String, String)> = args
            .default_headers
            .unwrap_or_default()
            .into_iter()
            .collect();
        let handle = cx.register_handle("session", &["http.request"])?;
        let state = Arc::new(SessionState {
            default_headers,
            cookies: (self.shared.cookie_store_factory)(),
        });
        lock(&self.sessions).insert(handle, state);
        Ok(handle)
    }

    fn close_session(
        &mut self,
        cx: &mut Call<'_>,
        args: http::CloseSessionArgs,
    ) -> Result<http::CloseSessionResult, ModuleFault> {
        cx.verify_handle(args.session, "session")?;
        let removed = lock(&self.sessions).remove(&args.session).is_some();
        cx.close_handle(args.session)?;
        Ok(removed)
    }

    fn request(
        &mut self,
        cx: &mut Call<'_>,
        args: http::RequestArgs,
    ) -> Result<Pending<http::RequestResult>, ModuleFault> {
        let session = self.session_for(cx, args.session)?;
        let parsed_url = ParsedUrl::parse(&args.url)
            .map_err(|_| ModuleFault::invalid_argument("invalid URL"))?;
        let method = map_method(args.method);

        let body_sources = usize::from(args.body.is_some())
            + usize::from(args.body_base64.is_some())
            + usize::from(args.form.is_some());
        if body_sources > 1 {
            return Err(ModuleFault::invalid_argument(
                "specify at most one of `body`, `body_base64`, or `form`",
            ));
        }

        let mut headers = merge_headers(&session.default_headers, args.headers.as_ref());
        let body = if let Some(text) = args.body {
            text.into_bytes()
        } else if let Some(b64) = args.body_base64 {
            decode_base64(&b64).map_err(ModuleFault::invalid_argument)?
        } else if let Some(form) = args.form {
            if !has_header(&headers, "content-type") {
                headers.push((
                    "Content-Type".to_owned(),
                    "application/x-www-form-urlencoded".to_owned(),
                ));
            }
            encode_form_urlencoded(&form)
        } else {
            Vec::new()
        };

        let follow_redirects = args.follow_redirects.unwrap_or(true);
        let requested_timeout = args.timeout_ms.and_then(|ms| u64::try_from(ms).ok());
        let timeout_ms = self.shared.policy.clamp_timeout_ms(requested_timeout);

        let policy_req = HttpPolicyRequest {
            method,
            url: &parsed_url,
            headers: &headers,
            body_bytes: body.len(),
            timeout_ms,
            follow_redirects,
        };
        self.shared
            .policy
            .validate_request(&policy_req)
            .map_err(|_| ModuleFault::denied("HTTP request rejected by policy"))?;

        // Attach matching cookies from the session's CookieStore unless caller provided Cookie explicitly.
        if !has_header(&headers, "cookie") {
            let matching = session.cookies.cookies_for_url(&parsed_url);
            if let Some(cookie_header) = format_cookie_header(&matching) {
                headers.push(("Cookie".to_owned(), cookie_header));
            }
        }

        let max_response_bytes = self.shared.policy.max_response_bytes();
        let max_redirects = self.shared.policy.max_redirects();
        let force_base64 = matches!(
            args.response_encoding,
            Some(http::RequestArgsResponseEncoding::Base64)
        );
        let transport_req = TransportRequest {
            method,
            url: parsed_url.raw.clone(),
            headers,
            body,
            timeout_ms,
            follow_redirects,
            max_redirects,
            max_response_bytes,
        };
        let transport = Arc::clone(&self.shared.transport);

        Ok(Pending::worker(move |cancel| {
            if cancel.is_cancelled() {
                return Err(ModuleFault::cancelled("HTTP request cancelled"));
            }
            let response = transport
                .execute(&transport_req, &cancel)
                .map_err(|err| match err {
                    HttpTransportError::Cancelled => {
                        ModuleFault::cancelled("HTTP request cancelled")
                    }
                    HttpTransportError::Timeout(_) => {
                        ModuleFault::deadline("HTTP request timed out")
                    }
                    HttpTransportError::ResponseTooLarge(_) => {
                        ModuleFault::limit("HTTP response exceeded limit")
                    }
                    HttpTransportError::Network(_) => {
                        ModuleFault::unavailable("HTTP transport error")
                    }
                })?;
            if cancel.is_cancelled() {
                return Err(ModuleFault::cancelled("HTTP request cancelled"));
            }
            if response.body.len() > max_response_bytes {
                return Err(ModuleFault::limit("HTTP response exceeded limit"));
            }

            let mut headers_map: BTreeMap<String, String> = BTreeMap::new();
            let mut set_cookies: Vec<String> = Vec::new();
            for (k, v) in response.headers {
                let lower = k.to_ascii_lowercase();
                if lower == "set-cookie" {
                    set_cookies.push(v);
                } else {
                    headers_map
                        .entry(lower)
                        .and_modify(|existing| {
                            existing.push_str(", ");
                            existing.push_str(&v);
                        })
                        .or_insert(v);
                }
            }

            if !set_cookies.is_empty() {
                let cookie_url = ParsedUrl::parse(&response.final_url).unwrap_or(parsed_url);
                session.cookies.store_set_cookies(&cookie_url, &set_cookies);
            }

            let (body, is_base64) = if force_base64 {
                (encode_base64(&response.body), true)
            } else {
                match String::from_utf8(response.body) {
                    Ok(utf8) => (utf8, false),
                    Err(err) => (encode_base64(err.as_bytes()), true),
                }
            };

            Ok(http::RequestResult {
                status: i64::from(response.status),
                final_url: response.final_url,
                headers: headers_map,
                set_cookies,
                body,
                is_base64,
            })
        }))
    }

    fn export_cookies(
        &mut self,
        cx: &mut Call<'_>,
        args: http::ExportCookiesArgs,
    ) -> Result<http::ExportCookiesResult, ModuleFault> {
        let session = self.session_for(cx, args.session)?;
        Ok(session
            .cookies
            .export_all()
            .into_iter()
            .map(|c| http::ExportCookiesResultItem {
                name: c.name,
                value: c.value,
                domain: c.domain,
                path: c.path,
                secure: c.secure,
                http_only: c.http_only,
            })
            .collect())
    }

    fn import_cookies(
        &mut self,
        cx: &mut Call<'_>,
        args: http::ImportCookiesArgs,
    ) -> Result<http::ImportCookiesResult, ModuleFault> {
        let session = self.session_for(cx, args.session)?;
        let entries: Vec<CookieEntry> = args
            .cookies
            .into_iter()
            .map(|c| CookieEntry {
                name: c.name,
                value: c.value,
                domain: c.domain,
                path: c.path,
                secure: c.secure,
                http_only: c.http_only,
            })
            .collect();
        let count = session.cookies.import_all(entries);
        Ok(count as i64)
    }

    fn clear_cookies(
        &mut self,
        cx: &mut Call<'_>,
        args: http::ClearCookiesArgs,
    ) -> Result<http::ClearCookiesResult, ModuleFault> {
        let session = self.session_for(cx, args.session)?;
        session.cookies.clear();
        Ok(true)
    }
}

struct HttpModuleInstance(HttpAdapter<HttpInstance>);

impl Module for HttpModuleInstance {
    fn call(&mut self, cx: &mut Call<'_>, op: OpId, args: Value) -> Result<Reply, ModuleFault> {
        self.0.call(cx, op, args)
    }

    fn on_session_change(&mut self, session: SessionGen) {
        self.0.on_session_change(session);
    }

    fn release_handle(&mut self, handle: HandleRef) {
        lock(&self.0.0.sessions).remove(&handle);
    }
}
