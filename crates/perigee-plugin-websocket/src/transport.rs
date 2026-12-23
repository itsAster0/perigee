//! The bytes below a WebSocket. A host supplies them, so that names, certificates and proxies are
//! the platform's.

use std::fmt;
use std::sync::Arc;
use std::sync::atomic::{AtomicI64, Ordering};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SocketTarget {
    pub host: String,
    pub port: u16,
    /// Check the certificate against `host`, and offer no other protocol than HTTP/1.1.
    pub tls: bool,
    /// How long `write` may take without progress.
    pub write_timeout_ms: u64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StreamError {
    Network,
    Timeout,
}

impl fmt::Display for StreamError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Network => "network error",
            Self::Timeout => "timed out",
        })
    }
}

impl std::error::Error for StreamError {}

/// Makes byte streams. The fake one is [`crate::testing::FakeServer`].
pub trait SocketTransport: Send + Sync {
    /// Prepares a stream without any I/O.
    fn stream(&self, target: &SocketTarget) -> Result<Arc<dyn SocketStream>, StreamError>;
}

/// One connection. `read` and `write` may run at the same time, on two threads.
pub trait SocketStream: Send + Sync {
    /// Connects, with TLS if asked for. The caller limits the time by calling `close`.
    fn open(&self) -> Result<(), StreamError>;
    /// Waits for the next bytes. None at all mean the end.
    fn read(&self) -> Result<Vec<u8>, StreamError>;
    /// Waits until the network has taken all bytes.
    fn write(&self, bytes: &[u8]) -> Result<(), StreamError>;
    /// Ends the calls above at once, from any thread. It may come first, twice or not at all.
    fn close(&self);
}

/// The same for a native host, which knows its streams by number. `prepare` reserves one without
/// any I/O. After `close` the number is gone, and every call for it fails.
pub trait PlatformSockets: Send + Sync {
    fn prepare(&self, id: i64, target: &SocketTarget) -> Result<(), StreamError>;
    fn open(&self, id: i64) -> Result<(), StreamError>;
    fn read(&self, id: i64) -> Result<Vec<u8>, StreamError>;
    fn write(&self, id: i64, bytes: &[u8]) -> Result<(), StreamError>;
    fn close(&self, id: i64);
}

/// [`SocketTransport`] over a native host.
pub struct PlatformTransport(Arc<dyn PlatformSockets>);

impl PlatformTransport {
    pub fn new(host: Arc<dyn PlatformSockets>) -> Self {
        Self(host)
    }
}

impl SocketTransport for PlatformTransport {
    fn stream(&self, target: &SocketTarget) -> Result<Arc<dyn SocketStream>, StreamError> {
        static NEXT: AtomicI64 = AtomicI64::new(1);
        let id = NEXT.fetch_add(1, Ordering::Relaxed);
        self.0.prepare(id, target)?;
        Ok(Arc::new(PlatformStream {
            host: self.0.clone(),
            id,
        }))
    }
}

struct PlatformStream {
    host: Arc<dyn PlatformSockets>,
    id: i64,
}

impl SocketStream for PlatformStream {
    fn open(&self) -> Result<(), StreamError> {
        self.host.open(self.id)
    }

    fn read(&self) -> Result<Vec<u8>, StreamError> {
        self.host.read(self.id)
    }

    fn write(&self, bytes: &[u8]) -> Result<(), StreamError> {
        self.host.write(self.id, bytes)
    }

    fn close(&self) {
        self.host.close(self.id);
    }
}

impl Drop for PlatformStream {
    fn drop(&mut self) {
        self.close();
    }
}
