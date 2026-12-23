//! WebSocket connections that one plugin offers to others. `@perigee/websocket` implements
//! [`WebSockets`], and an app hands that client to each plugin that needs a connection.

use std::fmt;
use std::sync::Arc;

/// Opens connections under the host's policy.
pub trait WebSockets: Send + Sync {
    /// Starts to connect and returns at once. `events` runs on a thread of the connection, one
    /// event at a time. While it blocks, nothing more is read, so the server slows down too.
    ///
    /// Dropping the returned socket closes it and ends the events.
    fn connect(
        &self,
        request: SocketRequest,
        events: SocketEvents,
    ) -> Result<Arc<dyn WebSocket>, SocketError>;
}

pub type SocketEvents = Box<dyn FnMut(SocketEvent) + Send>;

/// One socket, across all its reconnects. No call waits for the network.
pub trait WebSocket: Send + Sync {
    /// Queues a message on the open connection. Returns `false` when none is open: a message never
    /// moves on to a later connection, since only its sender knows whether that is right.
    fn send(&self, message: SocketMessage) -> Result<bool, SocketError>;

    /// Ends the socket for good, after the queued messages. `code` is 1000 or 3000 to 4999. The
    /// last event is [`SocketEvent::Closed`].
    fn close(&self, code: u16, reason: &str) -> Result<(), SocketError>;

    /// Closes the connection and opens no other until [`Self::resume`].
    fn pause(&self);

    fn resume(&self);
}

/// What to connect to. `None` leaves a choice to the host.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SocketRequest {
    pub url: String,
    pub protocols: Vec<String>,
    pub headers: Vec<(String, String)>,
    pub connect_timeout_ms: Option<u64>,
    /// How long the connection may be quiet before a ping. Zero sends none.
    pub ping_interval_ms: Option<u64>,
    /// The largest message to accept.
    pub max_message_bytes: Option<usize>,
    /// Without it, the first lost connection ends the socket.
    pub reconnect: Option<SocketReconnect>,
    /// Waits for [`WebSocket::resume`] before the first connection.
    pub paused: bool,
}

impl SocketRequest {
    pub fn new(url: impl Into<String>) -> Self {
        Self {
            url: url.into(),
            ..Self::default()
        }
    }
}

/// Delays double from `min_delay_ms` to `max_delay_ms`. Each is shortened by up to half at random,
/// so that clients don't return all at once.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SocketReconnect {
    pub min_delay_ms: u64,
    pub max_delay_ms: u64,
    /// Failures in a row before it gives up. `None` never does.
    pub max_attempts: Option<u32>,
}

impl Default for SocketReconnect {
    fn default() -> Self {
        Self {
            min_delay_ms: 1_000,
            max_delay_ms: 60_000,
            max_attempts: None,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SocketMessage {
    Text(String),
    Binary(Vec<u8>),
}

impl SocketMessage {
    pub fn bytes(&self) -> usize {
        match self {
            Self::Text(text) => text.len(),
            Self::Binary(bytes) => bytes.len(),
        }
    }
}

/// A connection sends `Open`, its messages, perhaps one `Error`, and then `Closed`. One that never
/// opened skips the first two.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SocketEvent {
    Open {
        /// The one of the requested protocols that the server picked.
        protocol: Option<String>,
    },
    Message(SocketMessage),
    Error(SocketError),
    Closed {
        /// 1006 if the connection ended without a reason from either side.
        code: u16,
        reason: String,
        next: AfterClose,
    },
}

/// What a socket does once a connection has closed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AfterClose {
    /// Nothing. This was the last event.
    End,
    Retry {
        in_ms: u64,
    },
    /// It is paused.
    WhenResumed,
}

/// Safe to log. The message never holds a URL, a header or anything that the server sent.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SocketError {
    pub kind: SocketErrorKind,
    pub message: &'static str,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SocketErrorKind {
    /// The request itself is wrong.
    Invalid,
    /// The host's policy forbids it.
    Denied,
    /// Too many sockets, or too much waits to be sent.
    Limit,
    /// The server didn't answer in time.
    Timeout,
    Network,
    /// The server answered with this HTTP status instead of a WebSocket.
    Refused(u16),
    /// The server broke the WebSocket protocol.
    Protocol,
    /// The server sent a message over the limit.
    TooLarge,
}

impl SocketError {
    pub const fn new(kind: SocketErrorKind, message: &'static str) -> Self {
        Self { kind, message }
    }
}

impl fmt::Display for SocketError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self.kind {
            SocketErrorKind::Refused(status) => write!(f, "{} ({status})", self.message),
            _ => f.write_str(self.message),
        }
    }
}

impl std::error::Error for SocketError {}
