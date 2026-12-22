//! Pluggable HTTP execution transport (`HttpTransport`) and deterministic [`MockHttpTransport`].

use std::fmt;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use perigee_sdk::{CancelFlag, FileWriteSink};

/// Standard HTTP verbs supported by [`HttpTransport`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HttpMethod {
    Get,
    Post,
    Put,
    Patch,
    Delete,
    Head,
}

impl HttpMethod {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Get => "GET",
            Self::Post => "POST",
            Self::Put => "PUT",
            Self::Patch => "PATCH",
            Self::Delete => "DELETE",
            Self::Head => "HEAD",
        }
    }
}

/// The HTTP stack that carries a session.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum HttpStack {
    /// `HttpURLConnection` on Android, `URLSession` on iOS.
    #[default]
    Platform,
    /// Android's `HttpEngine`, with HTTP/3.
    HttpEngine,
}

/// How a session reaches the network. A transport only gets what its
/// [`HttpTransport::features`] offer.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct HttpSessionOptions {
    /// Also trust the CAs that the user installed.
    pub inspect: bool,
    pub stack: HttpStack,
}

/// What a transport can do beyond plain requests.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct HttpFeatures {
    pub inspect: bool,
    pub http_engine: bool,
}

/// Outbound HTTP request handed to [`HttpTransport::execute`] and [`HttpTransport::download`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TransportRequest {
    pub method: HttpMethod,
    pub url: String,
    pub headers: Vec<(String, String)>,
    pub body: Vec<u8>,
    pub timeout_ms: u64,
    pub follow_redirects: bool,
    pub max_redirects: u32,
    pub max_response_bytes: usize,
    pub options: HttpSessionOptions,
}

/// Raw HTTP response returned by [`HttpTransport::execute`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TransportResponse {
    pub status: u16,
    pub final_url: String,
    pub headers: Vec<(String, String)>,
    pub body: Vec<u8>,
}

/// Metadata returned by [`HttpTransport::download`] once streaming finishes.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TransportDownloadResponse {
    pub status: u16,
    pub final_url: String,
    pub headers: Vec<(String, String)>,
    pub total_bytes: Option<u64>,
}

/// Errors produced by an [`HttpTransport`] implementation.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum HttpTransportError {
    Network(String),
    Timeout(String),
    Cancelled,
    ResponseTooLarge(usize),
}

impl fmt::Display for HttpTransportError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Network(msg) => write!(f, "HTTP transport error: {msg}"),
            Self::Timeout(msg) => write!(f, "HTTP request timed out: {msg}"),
            Self::Cancelled => f.write_str("HTTP request cancelled"),
            Self::ResponseTooLarge(limit) => {
                write!(f, "HTTP response exceeded limit of {limit} bytes")
            }
        }
    }
}

impl std::error::Error for HttpTransportError {}

/// Progress callback invoked as chunks arrive during [`HttpTransport::download`].
pub type DownloadProgressFn<'a> = &'a mut dyn FnMut(u64, Option<u64>);

/// Pluggable HTTP execution backend.
///
/// Host apps implement this trait once to connect Perigee to `reqwest`, `ureq`, Android
/// `HttpURLConnection`/OkHttp over FFI, iOS `URLSession`, or [`MockHttpTransport`] in tests.
pub trait HttpTransport: Send + Sync {
    /// Which [`HttpSessionOptions`] this transport honors. None unless it says so.
    fn features(&self) -> HttpFeatures {
        HttpFeatures::default()
    }

    /// Opt into managing cookies per hop. A bound transport owns cookie injection
    /// and storage for this session and must validate redirects against policy.
    fn bind_session(
        &self,
        _policy: Arc<dyn crate::HttpPolicy>,
        _cookies: Arc<dyn crate::CookieStore>,
    ) -> Option<Arc<dyn HttpTransport>> {
        None
    }

    fn execute(
        &self,
        request: &TransportRequest,
        cancel: &CancelFlag,
    ) -> Result<TransportResponse, HttpTransportError>;

    /// Streams an HTTP response body directly into `sink`, invoking `on_progress(bytes_received, total_bytes)`.
    ///
    /// Native transports should override this to stream straight from the network socket to disk
    /// without buffering the entire payload in memory. The default implementation delegates to
    /// [`Self::execute`] and writes the body in 64 KiB chunks.
    fn download(
        &self,
        request: &TransportRequest,
        sink: &mut dyn FileWriteSink,
        on_progress: DownloadProgressFn<'_>,
        cancel: &CancelFlag,
    ) -> Result<TransportDownloadResponse, HttpTransportError> {
        let response = self.execute(request, cancel)?;
        let total = Some(response.body.len() as u64);
        let mut written = 0u64;
        for chunk in response.body.chunks(64 * 1024) {
            if cancel.is_cancelled() {
                return Err(HttpTransportError::Cancelled);
            }
            sink.write_chunk(chunk).map_err(|err| match err {
                perigee_sdk::FileStoreError::LimitExceeded(_) => {
                    HttpTransportError::ResponseTooLarge(request.max_response_bytes)
                }
                other => HttpTransportError::Network(other.to_string()),
            })?;
            written = written.saturating_add(chunk.len() as u64);
            on_progress(written, total);
        }
        Ok(TransportDownloadResponse {
            status: response.status,
            final_url: response.final_url,
            headers: response.headers,
            total_bytes: total,
        })
    }
}

type MockHandler = dyn Fn(&TransportRequest, &CancelFlag) -> Result<TransportResponse, HttpTransportError>
    + Send
    + Sync;

type MockDownloadHandler = dyn Fn(
        &TransportRequest,
        &mut dyn FileWriteSink,
        DownloadProgressFn<'_>,
        &CancelFlag,
    ) -> Result<TransportDownloadResponse, HttpTransportError>
    + Send
    + Sync;

/// In-memory [`HttpTransport`] recording every executed request for deterministic headless tests.
pub struct MockHttpTransport {
    handler: Arc<MockHandler>,
    download_handler: Option<Arc<MockDownloadHandler>>,
    recorded: Mutex<Vec<TransportRequest>>,
    features: HttpFeatures,
}

impl MockHttpTransport {
    pub fn new<F>(handler: F) -> Self
    where
        F: Fn(&TransportRequest, &CancelFlag) -> Result<TransportResponse, HttpTransportError>
            + Send
            + Sync
            + 'static,
    {
        Self {
            handler: Arc::new(handler),
            download_handler: None,
            recorded: Mutex::new(Vec::new()),
            features: HttpFeatures::default(),
        }
    }

    /// Pretends to run on a device with these features.
    pub fn with_features(mut self, features: HttpFeatures) -> Self {
        self.features = features;
        self
    }

    /// Configures an explicit streaming download handler for multi-chunk progress/cancel tests.
    pub fn with_download_handler<F>(mut self, handler: F) -> Self
    where
        F: Fn(
                &TransportRequest,
                &mut dyn FileWriteSink,
                DownloadProgressFn<'_>,
                &CancelFlag,
            ) -> Result<TransportDownloadResponse, HttpTransportError>
            + Send
            + Sync
            + 'static,
    {
        self.download_handler = Some(Arc::new(handler));
        self
    }

    pub fn recorded_requests(&self) -> Vec<TransportRequest> {
        let guard: MutexGuard<'_, Vec<TransportRequest>> =
            self.recorded.lock().unwrap_or_else(PoisonError::into_inner);
        guard.clone()
    }
}

impl HttpTransport for MockHttpTransport {
    fn features(&self) -> HttpFeatures {
        self.features
    }

    fn execute(
        &self,
        request: &TransportRequest,
        cancel: &CancelFlag,
    ) -> Result<TransportResponse, HttpTransportError> {
        {
            let mut guard = self.recorded.lock().unwrap_or_else(PoisonError::into_inner);
            guard.push(request.clone());
        }
        (self.handler)(request, cancel)
    }

    fn download(
        &self,
        request: &TransportRequest,
        sink: &mut dyn FileWriteSink,
        on_progress: DownloadProgressFn<'_>,
        cancel: &CancelFlag,
    ) -> Result<TransportDownloadResponse, HttpTransportError> {
        if let Some(custom) = &self.download_handler {
            {
                let mut guard = self.recorded.lock().unwrap_or_else(PoisonError::into_inner);
                guard.push(request.clone());
            }
            return custom(request, sink, on_progress, cancel);
        }
        let response = self.execute(request, cancel)?;
        let total = Some(response.body.len() as u64);
        let mut written = 0u64;
        for chunk in response.body.chunks(64 * 1024) {
            if cancel.is_cancelled() {
                return Err(HttpTransportError::Cancelled);
            }
            sink.write_chunk(chunk).map_err(|err| match err {
                perigee_sdk::FileStoreError::LimitExceeded(_) => {
                    HttpTransportError::ResponseTooLarge(request.max_response_bytes)
                }
                other => HttpTransportError::Network(other.to_string()),
            })?;
            written = written.saturating_add(chunk.len() as u64);
            on_progress(written, total);
        }
        Ok(TransportDownloadResponse {
            status: response.status,
            final_url: response.final_url,
            headers: response.headers,
            total_bytes: total,
        })
    }
}
