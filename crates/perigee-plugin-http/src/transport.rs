//! Pluggable HTTP execution transport (`HttpTransport`) and deterministic [`MockHttpTransport`].

use std::fmt;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use perigee_sdk::CancelFlag;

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

/// Outbound HTTP request handed to [`HttpTransport::execute`].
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
}

/// Raw HTTP response returned by [`HttpTransport::execute`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TransportResponse {
    pub status: u16,
    pub final_url: String,
    pub headers: Vec<(String, String)>,
    pub body: Vec<u8>,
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

/// Pluggable HTTP execution backend.
///
/// Host apps implement this trait once to connect Perigee to `reqwest`, `ureq`, Android
/// `HttpURLConnection`/OkHttp over FFI, iOS `URLSession`, or [`MockHttpTransport`] in tests.
pub trait HttpTransport: Send + Sync {
    fn execute(
        &self,
        request: &TransportRequest,
        cancel: &CancelFlag,
    ) -> Result<TransportResponse, HttpTransportError>;
}

type MockHandler = dyn Fn(&TransportRequest, &CancelFlag) -> Result<TransportResponse, HttpTransportError>
    + Send
    + Sync;

/// In-memory [`HttpTransport`] recording every executed request for deterministic headless tests.
pub struct MockHttpTransport {
    handler: Arc<MockHandler>,
    recorded: Mutex<Vec<TransportRequest>>,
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
            recorded: Mutex::new(Vec::new()),
        }
    }

    pub fn recorded_requests(&self) -> Vec<TransportRequest> {
        let guard: MutexGuard<'_, Vec<TransportRequest>> =
            self.recorded.lock().unwrap_or_else(PoisonError::into_inner);
        guard.clone()
    }
}

impl HttpTransport for MockHttpTransport {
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
}
