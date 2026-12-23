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
mod platform_transport;
mod policy;
pub use platform_transport::{PlatformHttpClient, PlatformHttpHead, PlatformHttpTransport};
mod transport;
mod url;

use std::collections::BTreeMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use perigee_sdk::{
    Call, ContextScope, FileStore, FileStoreError, Module, ModuleFactory, Plugin, PluginError,
    Registrar, Reply, SDK_VERSION, StreamControl, infer_mime_type,
};
use perigee_types::{
    HandleRef, ModuleFault, ModuleLimits, ModuleSpec, OpId, SessionGen, Value, VersionRange,
};

use crate::modules::{HttpAdapter, HttpModule, Pending, Sender, Stream, Update, http};

pub use crate::cookies::{CookieEntry, CookieStore, MemoryCookieStore, format_cookie_header};
pub use crate::policy::{DefaultHttpPolicy, HttpPolicy, HttpPolicyRequest};
pub use crate::transport::{
    DownloadProgressFn, HttpFeatures, HttpMethod, HttpSessionOptions, HttpStack, HttpTransport,
    HttpTransportError, MockHttpTransport, TransportDownloadResponse, TransportRequest,
    TransportResponse,
};
pub use crate::url::{
    ParsedUrl, decode_base64, encode_base64, encode_form_urlencoded,
    parse_content_disposition_filename, url_fallback_filename,
};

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
    file_store: Option<Arc<dyn FileStore>>,
    max_download_bytes: usize,
    max_sessions: usize,
    allow_inspection: bool,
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
            file_store: None,
            max_download_bytes: 64 * 1024 * 1024,
            max_sessions: 16,
            allow_inspection: false,
            max_arg_bytes_override: None,
            max_result_bytes_override: None,
        }
    }

    /// Attaches an app-owned [`FileStore`] enabling `http.download` to stream payloads directly
    /// to disk off-thread without passing raw bytes through Luau.
    pub fn file_store(mut self, store: Arc<dyn FileStore>) -> Self {
        self.file_store = Some(store);
        self
    }

    /// Sets the maximum size in bytes allowed for streaming `http.download` payloads (default: 64 MiB).
    pub fn max_download_bytes(mut self, max_bytes: usize) -> Self {
        self.max_download_bytes = max_bytes.max(1);
        self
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

    /// Lets packs open sessions with `inspect = true` (default: `false`). Whoever can install a CA
    /// on the device can then read those sessions, so offer it as a developer setting.
    pub fn allow_inspection(mut self, allow: bool) -> Self {
        self.allow_inspection = allow;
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
                file_store: self.file_store,
                max_download_bytes: self.max_download_bytes,
                max_sessions: self.max_sessions,
                allow_inspection: self.allow_inspection,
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
    file_store: Option<Arc<dyn FileStore>>,
    max_download_bytes: usize,
    max_sessions: usize,
    allow_inspection: bool,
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
            progress_subs: Arc::new(Mutex::new(Vec::new())),
        }))))
    }
}

struct SessionState {
    bound: Option<Arc<dyn HttpTransport>>,
    default_headers: Vec<(String, String)>,
    cookies: Arc<dyn CookieStore>,
    options: HttpSessionOptions,
}

struct ProgressSubscriber {
    id: u64,
    filter: Option<String>,
    sender: Sender<http::DownloadProgressResult>,
}

struct ProgressControl {
    id: u64,
    subs: Arc<Mutex<Vec<ProgressSubscriber>>>,
}

impl StreamControl for ProgressControl {
    fn cancel(&mut self) {
        lock(&self.subs).retain(|s| s.id != self.id);
    }
}

static PROGRESS_SUB_SEQ: AtomicU64 = AtomicU64::new(1);
static DOWNLOAD_ID_SEQ: AtomicU64 = AtomicU64::new(1);

fn broadcast_progress(subs: &Mutex<Vec<ProgressSubscriber>>, event: &http::DownloadProgressResult) {
    let mut guard = lock(subs);
    guard.retain(|sub| {
        if let Some(filter) = &sub.filter
            && filter != &event.download_id
        {
            return true;
        }
        match sub.sender.try_send(Update::Item(event.clone())) {
            Ok(()) | Err(perigee_sdk::StreamSendError::Full) => true,
            Err(_) => false,
        }
    });
}

struct HttpInstance {
    shared: Arc<HttpShared>,
    sessions: Arc<Mutex<BTreeMap<HandleRef, Arc<SessionState>>>>,
    progress_subs: Arc<Mutex<Vec<ProgressSubscriber>>>,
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

    /// Refuses what this host can't do, so a session never quietly gets less than it asked for.
    fn options(&self, args: &http::CreateSessionArgs) -> Result<HttpSessionOptions, ModuleFault> {
        let options = HttpSessionOptions {
            inspect: args.inspect.unwrap_or(false),
            stack: match args.engine {
                Some(http::CreateSessionArgsEngine::HttpEngine) => HttpStack::HttpEngine,
                Some(http::CreateSessionArgsEngine::Platform) | None => HttpStack::Platform,
            },
        };
        if options.inspect && !self.shared.allow_inspection {
            return Err(ModuleFault::denied("this host doesn't allow inspection"));
        }
        if options == HttpSessionOptions::default() {
            return Ok(options);
        }
        if options.inspect && options.stack == HttpStack::HttpEngine {
            return Err(ModuleFault::invalid_argument(
                "`inspect` needs the platform engine",
            ));
        }
        let features = self.shared.transport.features();
        if options.inspect && !features.inspect {
            return Err(ModuleFault::unsupported("this transport can't inspect"));
        }
        if options.stack == HttpStack::HttpEngine && !features.http_engine {
            return Err(ModuleFault::unsupported("this device has no HttpEngine"));
        }
        Ok(options)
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

fn map_download_method(method: Option<http::DownloadArgsMethod>) -> HttpMethod {
    match method.unwrap_or(http::DownloadArgsMethod::Get) {
        http::DownloadArgsMethod::Get => HttpMethod::Get,
        http::DownloadArgsMethod::Post => HttpMethod::Post,
        http::DownloadArgsMethod::Put => HttpMethod::Put,
        http::DownloadArgsMethod::Patch => HttpMethod::Patch,
        http::DownloadArgsMethod::Delete => HttpMethod::Delete,
        http::DownloadArgsMethod::Head => HttpMethod::Head,
    }
}

fn map_file_store_error(err: FileStoreError) -> ModuleFault {
    match err {
        FileStoreError::InvalidArgument(_) | FileStoreError::NotFound(_) => {
            ModuleFault::invalid_argument("invalid download destination")
        }
        FileStoreError::LimitExceeded(_) => ModuleFault::limit("download exceeds file store limit"),
        FileStoreError::Unavailable(_) | FileStoreError::Io(_) => {
            ModuleFault::unavailable("failed to write downloaded file")
        }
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
        let options = self.options(&args)?;
        let default_headers: Vec<(String, String)> = args
            .default_headers
            .unwrap_or_default()
            .into_iter()
            .collect();
        let handle = cx.register_handle("session", &["http.request"])?;
        let cookies = (self.shared.cookie_store_factory)();
        let state = Arc::new(SessionState {
            bound: self
                .shared
                .transport
                .bind_session(self.shared.policy.clone(), cookies.clone()),
            default_headers,
            cookies,
            options,
        });
        lock(&self.sessions).insert(handle, state);
        Ok(handle)
    }

    fn features(
        &mut self,
        _: &mut Call<'_>,
        _: http::FeaturesArgs,
    ) -> Result<http::FeaturesResult, ModuleFault> {
        let features = self.shared.transport.features();
        Ok(http::FeaturesResult {
            inspect: features.inspect && self.shared.allow_inspection,
            http_engine: features.http_engine,
        })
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
        if session.bound.is_none() && !has_header(&headers, "cookie") {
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
            options: session.options,
        };
        let transport = Arc::clone(session.bound.as_ref().unwrap_or(&self.shared.transport));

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

            if session.bound.is_none() && !set_cookies.is_empty() {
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
                host_only: Some(c.host_only),
                expires_ms: c.expires_ms.map(|at| at as f64),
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
                host_only: c.host_only.unwrap_or(false),
                expires_ms: c.expires_ms.map(|at| at as i64),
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

    fn download(
        &mut self,
        cx: &mut Call<'_>,
        args: http::DownloadArgs,
    ) -> Result<Pending<http::DownloadResult>, ModuleFault> {
        let Some(file_store) = self.shared.file_store.clone() else {
            return Err(ModuleFault::unavailable(
                "HTTP file downloads require a configured FileStore on HttpPlugin",
            ));
        };
        let session = self.session_for(cx, args.session)?;
        let parsed_url = ParsedUrl::parse(&args.url)
            .map_err(|_| ModuleFault::invalid_argument("invalid URL"))?;
        let method = map_download_method(args.method);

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
            .map_err(|_| ModuleFault::denied("HTTP download rejected by policy"))?;

        if session.bound.is_none() && !has_header(&headers, "cookie") {
            let matching = session.cookies.cookies_for_url(&parsed_url);
            if let Some(cookie_header) = format_cookie_header(&matching) {
                headers.push(("Cookie".to_owned(), cookie_header));
            }
        }

        let folder = args.folder.unwrap_or_else(|| "downloads".to_owned());
        let explicit_name = args.name.filter(|s| !s.trim().is_empty());
        let initial_name = explicit_name
            .clone()
            .or_else(|| url_fallback_filename(&parsed_url.raw))
            .unwrap_or_else(|| "download".to_owned());
        let download_id = args
            .download_id
            .filter(|s| !s.trim().is_empty())
            .unwrap_or_else(|| format!("dl_{}", DOWNLOAD_ID_SEQ.fetch_add(1, Ordering::Relaxed)));

        let accept_status = args.accept.as_ref().and_then(|a| a.status.clone());
        let accept_reject_mime = args
            .accept
            .as_ref()
            .and_then(|a| a.reject_mime.clone())
            .unwrap_or_default();
        let accept_allow_mime = args
            .accept
            .as_ref()
            .and_then(|a| a.allow_mime.clone())
            .unwrap_or_default();

        let store_cap = usize::try_from(file_store.limits().max_file_bytes).unwrap_or(usize::MAX);
        let max_download_bytes = self.shared.max_download_bytes.min(store_cap);
        let max_redirects = self.shared.policy.max_redirects();
        let transport_req = TransportRequest {
            method,
            url: parsed_url.raw.clone(),
            headers,
            body,
            timeout_ms,
            follow_redirects,
            max_redirects,
            max_response_bytes: max_download_bytes,
            options: session.options,
        };
        let transport = Arc::clone(session.bound.as_ref().unwrap_or(&self.shared.transport));
        let progress_subs = Arc::clone(&self.progress_subs);

        Ok(Pending::worker(move |cancel| {
            if cancel.is_cancelled() {
                return Err(ModuleFault::cancelled("HTTP download cancelled"));
            }
            let mut sink = file_store
                .begin_write(&folder, &initial_name, "application/octet-stream")
                .map_err(map_file_store_error)?;

            let mut last_bytes = 0u64;
            let mut last_total: Option<u64> = None;
            let mut on_progress = |bytes_received: u64, total_bytes: Option<u64>| {
                last_bytes = bytes_received;
                last_total = total_bytes;
                broadcast_progress(
                    &progress_subs,
                    &http::DownloadProgressResult {
                        bytes_received: bytes_received as i64,
                        done: false,
                        download_id: download_id.clone(),
                        total_bytes: total_bytes.map(|n| n as i64),
                        url: transport_req.url.clone(),
                    },
                );
            };

            let response = match transport.download(
                &transport_req,
                sink.as_mut(),
                &mut on_progress,
                &cancel,
            ) {
                Ok(resp) => resp,
                Err(err) => {
                    sink.abort();
                    return Err(match err {
                        HttpTransportError::Cancelled => {
                            ModuleFault::cancelled("HTTP download cancelled")
                        }
                        HttpTransportError::Timeout(_) => {
                            ModuleFault::deadline("HTTP download timed out")
                        }
                        HttpTransportError::ResponseTooLarge(_) => {
                            ModuleFault::limit("HTTP download exceeded limit")
                        }
                        HttpTransportError::Network(_) => {
                            ModuleFault::unavailable("HTTP download transport error")
                        }
                    });
                }
            };

            if cancel.is_cancelled() {
                sink.abort();
                return Err(ModuleFault::cancelled("HTTP download cancelled"));
            }

            let mut headers_map: BTreeMap<String, String> = BTreeMap::new();
            let mut set_cookies = Vec::new();
            let mut content_disposition: Option<String> = None;
            let mut content_type: Option<String> = None;
            for (k, v) in &response.headers {
                let lower = k.to_ascii_lowercase();
                if lower == "set-cookie" {
                    set_cookies.push(v.clone());
                } else {
                    headers_map
                        .entry(lower.clone())
                        .and_modify(|existing| {
                            existing.push_str(", ");
                            existing.push_str(v);
                        })
                        .or_insert_with(|| v.clone());
                    if lower == "content-disposition" && content_disposition.is_none() {
                        content_disposition = Some(v.clone());
                    } else if lower == "content-type" && content_type.is_none() {
                        let base_mime = v.split(';').next().unwrap_or(v).trim();
                        if !base_mime.is_empty() {
                            content_type = Some(base_mime.to_owned());
                        }
                    }
                }
            }

            if session.bound.is_none() && !set_cookies.is_empty() {
                let cookie_url = ParsedUrl::parse(&response.final_url).unwrap_or(parsed_url);
                session.cookies.store_set_cookies(&cookie_url, &set_cookies);
            }

            let resolved_name = explicit_name
                .or_else(|| {
                    content_disposition
                        .as_deref()
                        .and_then(parse_content_disposition_filename)
                })
                .or_else(|| url_fallback_filename(&response.final_url))
                .unwrap_or_else(|| initial_name.clone());
            let resolved_mime =
                content_type.unwrap_or_else(|| infer_mime_type(&resolved_name).to_owned());

            if let Some(ref rule) = accept_status
                && !matches_status_rule(response.status, rule)
            {
                sink.abort();
                return Ok(http::DownloadResult {
                    final_url: response.final_url,
                    folder,
                    headers: headers_map,
                    id: String::new(),
                    mime_type: resolved_mime,
                    modified_ms: 0,
                    name: resolved_name,
                    reject_reason: Some("status".to_owned()),
                    rejected: Some(true),
                    size_bytes: 0,
                    status: i64::from(response.status),
                });
            }

            if matches_mime(&resolved_mime, &accept_reject_mime) {
                sink.abort();
                return Ok(http::DownloadResult {
                    final_url: response.final_url,
                    folder,
                    headers: headers_map,
                    id: String::new(),
                    mime_type: resolved_mime,
                    modified_ms: 0,
                    name: resolved_name,
                    reject_reason: Some("reject_mime".to_owned()),
                    rejected: Some(true),
                    size_bytes: 0,
                    status: i64::from(response.status),
                });
            }
            if !accept_allow_mime.is_empty() && !matches_mime(&resolved_mime, &accept_allow_mime) {
                sink.abort();
                return Ok(http::DownloadResult {
                    final_url: response.final_url,
                    folder,
                    headers: headers_map,
                    id: String::new(),
                    mime_type: resolved_mime,
                    modified_ms: 0,
                    name: resolved_name,
                    reject_reason: Some("allow_mime".to_owned()),
                    rejected: Some(true),
                    size_bytes: 0,
                    status: i64::from(response.status),
                });
            }
            if let Err(err) = sink.set_metadata(Some(&resolved_name), Some(&resolved_mime)) {
                sink.abort();
                return Err(map_file_store_error(err));
            }

            let info = sink.commit().map_err(map_file_store_error)?;
            broadcast_progress(
                &progress_subs,
                &http::DownloadProgressResult {
                    bytes_received: info.size_bytes as i64,
                    done: true,
                    download_id,
                    total_bytes: response
                        .total_bytes
                        .or(last_total)
                        .or(Some(info.size_bytes))
                        .map(|n| n as i64),
                    url: response.final_url.clone(),
                },
            );

            Ok(http::DownloadResult {
                final_url: response.final_url,
                folder: info.folder,
                headers: headers_map,
                id: info.id,
                mime_type: info.mime_type,
                modified_ms: info.modified_ms,
                name: info.name,
                reject_reason: None,
                rejected: None,
                size_bytes: info.size_bytes as i64,
                status: i64::from(response.status),
            })
        }))
    }

    fn download_progress(
        &mut self,
        _cx: &mut Call<'_>,
        args: http::DownloadProgressArgs,
    ) -> Result<Stream<http::DownloadProgressResult>, ModuleFault> {
        let subs = Arc::clone(&self.progress_subs);
        let filter = args.download_id.filter(|s| !s.trim().is_empty());
        Ok(Stream::ordered(move |sender, _cancel| {
            let id = PROGRESS_SUB_SEQ.fetch_add(1, Ordering::Relaxed);
            lock(&subs).push(ProgressSubscriber { id, filter, sender });
            Box::new(ProgressControl { id, subs })
        }))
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

fn matches_status_rule(status: u16, rule: &str) -> bool {
    let trimmed = rule.trim();
    if trimmed.is_empty() {
        return true;
    }
    for token in trimmed.split(',').map(str::trim).filter(|s| !s.is_empty()) {
        let lower = token.to_ascii_lowercase();
        if lower.len() == 3 && lower.ends_with("xx") {
            if let Some(d) = lower.as_bytes()[0].checked_sub(b'0')
                && d <= 9
            {
                let base = u16::from(d) * 100;
                if status >= base && status < base + 100 {
                    return true;
                }
            }
        } else if let Some((lo, hi)) = lower.split_once('-') {
            if let (Ok(start), Ok(end)) = (lo.trim().parse::<u16>(), hi.trim().parse::<u16>())
                && status >= start
                && status <= end
            {
                return true;
            }
        } else if let Ok(exact) = lower.parse::<u16>()
            && status == exact
        {
            return true;
        }
    }
    false
}

/// Whether a pattern names this type, as `text/html`, or its family, as `image`, `image/` or
/// `image/*`. Parameters such as `charset` don't count.
fn matches_mime(mime: &str, patterns: &[String]) -> bool {
    let base = |text: &str| {
        let base = text.split(';').next().unwrap_or(text);
        base.trim().to_ascii_lowercase()
    };
    let mime = base(mime);
    let family = mime.split('/').next().unwrap_or(&mime);
    patterns.iter().any(|pattern| {
        let pattern = base(pattern);
        match pattern.split_once('/') {
            Some((of, "" | "*")) => of == family || of == "*",
            Some(_) => pattern == mime,
            None => !pattern.is_empty() && pattern == family,
        }
    })
}

#[cfg(test)]
mod tests {
    use super::matches_mime;

    #[test]
    fn mime_patterns_match_a_type_or_a_family() {
        let list = |pattern: &str| [pattern.to_owned()];
        for (mime, pattern) in [
            ("application/json", "application/json"),
            ("Text/HTML; charset=utf-8", " text/html "),
            ("text/html", "text/html; charset=utf-8"),
            ("image/png", "image/*"),
            ("image/png", "image/"),
            ("image/png", "image"),
            ("image/png", "*/*"),
        ] {
            assert!(matches_mime(mime, &list(pattern)), "{mime} {pattern}");
        }
        for (mime, pattern) in [
            ("application/json-seq", "application/json"),
            ("text/html-sandboxed", "text/html"),
            ("imagery/png", "image"),
            ("image/png", ""),
            ("image/png", "/"),
        ] {
            assert!(!matches_mime(mime, &list(pattern)), "{mime} {pattern}");
        }
    }
}
