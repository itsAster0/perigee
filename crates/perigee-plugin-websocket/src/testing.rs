//! A server in memory, for tests without a network.

use std::collections::VecDeque;
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

pub use crate::frame::Incoming;
use crate::frame::{self, Decoder};
use crate::handshake;
use crate::transport::{SocketStream, SocketTarget, SocketTransport, StreamError};

/// How long a test waits for the other side before it fails.
const PATIENCE: Duration = Duration::from_secs(10);

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

/// How the network behaves for the next connections.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Network {
    #[default]
    Up,
    /// Every connection fails at once.
    Down,
    /// No connection ever succeeds or fails.
    Silent,
}

#[derive(Default)]
struct ServerState {
    network: Network,
    waiting: VecDeque<(SocketTarget, Arc<Wire>)>,
}

/// Stands in for every server. Its clones are the same server.
#[derive(Clone, Default)]
pub struct FakeServer(Arc<(Mutex<ServerState>, Condvar)>);

impl FakeServer {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn set_network(&self, network: Network) {
        lock(&self.0.0).network = network;
    }

    /// The next connection with its request. Waits for it.
    pub fn next(&self) -> FakeRequest {
        self.next_where(|_| true)
    }

    /// The next connection to this host. Others keep waiting.
    pub fn next_to(&self, host: &str) -> FakeRequest {
        self.next_where(|target| target.host == host)
    }

    fn next_where(&self, wanted: impl Fn(&SocketTarget) -> bool) -> FakeRequest {
        let (state, changed) = &*self.0;
        let find = |state: &ServerState| (state.waiting.iter()).position(|(to, _)| wanted(to));
        let (mut state, _) = changed
            .wait_timeout_while(lock(state), PATIENCE, |state| find(state).is_none())
            .unwrap_or_else(PoisonError::into_inner);
        let found = find(&state).and_then(|at| state.waiting.remove(at));
        let (target, wire) = found.expect("a connection");
        drop(state);
        let mut bytes = Vec::new();
        let head = loop {
            let more = wire.to_server.take(PATIENCE).expect("a request");
            assert!(!more.is_empty(), "a request");
            bytes.extend_from_slice(&more);
            if let Some((head, _)) = handshake::split_head(&bytes) {
                break String::from_utf8(head.to_vec()).expect("a request in ASCII");
            }
        };
        FakeRequest { target, head, wire }
    }

    /// Accepts the next connection without a protocol.
    pub fn accept(&self) -> FakePeer {
        self.next().accept(None)
    }

    /// Whether nobody has tried to connect since the last [`Self::next`].
    pub fn is_quiet(&self) -> bool {
        lock(&self.0.0).waiting.is_empty()
    }
}

impl SocketTransport for FakeServer {
    fn stream(&self, target: &SocketTarget) -> Result<Arc<dyn SocketStream>, StreamError> {
        Ok(Arc::new(FakeStream {
            server: self.clone(),
            target: target.clone(),
            wire: Arc::default(),
        }))
    }
}

/// A connection that waits for an answer.
pub struct FakeRequest {
    pub target: SocketTarget,
    /// The first line and the headers.
    pub head: String,
    wire: Arc<Wire>,
}

impl FakeRequest {
    pub fn header(&self, name: &str) -> Option<&str> {
        handshake::headers(&self.head)
            .find(|(header, _)| header.eq_ignore_ascii_case(name))
            .map(|(_, value)| value)
    }

    pub fn accept(self, protocol: Option<&str>) -> FakePeer {
        let key = self.header("sec-websocket-key").expect("a key");
        let mut answer = format!(
            "HTTP/1.1 101 Switching Protocols\r\nUpgrade: websocket\r\nConnection: Upgrade\r\n\
             Sec-WebSocket-Accept: {}\r\n",
            handshake::accept(key)
        );
        if let Some(protocol) = protocol {
            answer += &format!("Sec-WebSocket-Protocol: {protocol}\r\n");
        }
        answer += "\r\n";
        self.wire.to_client.put(answer.as_bytes());
        FakePeer {
            wire: self.wire,
            decoder: Decoder::new(true, usize::MAX),
            found: VecDeque::new(),
        }
    }

    pub fn refuse(self, status: u16) {
        let answer = format!("HTTP/1.1 {status} No\r\n\r\n");
        self.wire.to_client.put(answer.as_bytes());
    }
}

/// The server's side of an open connection. It does nothing by itself, not even answer a ping.
pub struct FakePeer {
    wire: Arc<Wire>,
    decoder: Decoder,
    found: VecDeque<Incoming>,
}

impl FakePeer {
    /// What the client sent next. `None` once the connection is gone.
    pub fn recv(&mut self) -> Option<Incoming> {
        loop {
            if let Some(incoming) = self.found.pop_front() {
                return Some(incoming);
            }
            let bytes = self.wire.to_server.take(PATIENCE).expect("a frame");
            if bytes.is_empty() {
                return None;
            }
            let mut found = Vec::new();
            (self.decoder.push(&bytes, &mut found)).expect("a client that keeps to the protocol");
            self.found.extend(found);
        }
    }

    pub fn send_text(&self, text: &str) {
        self.send_frame(frame::TEXT, text.as_bytes());
    }

    pub fn send_binary(&self, bytes: &[u8]) {
        self.send_frame(frame::BINARY, bytes);
    }

    pub fn ping(&self, payload: &[u8]) {
        self.send_frame(frame::PING, payload);
    }

    pub fn pong(&self, payload: &[u8]) {
        self.send_frame(frame::PONG, payload);
    }

    /// Sends a close frame and leaves the connection open, as the client closes it.
    pub fn close(&self, code: u16, reason: &str) {
        self.send_frame(frame::CLOSE, &frame::close_payload(code, reason));
    }

    /// Sends bytes as they are, for servers that break the protocol.
    pub fn send_raw(&self, bytes: &[u8]) {
        self.wire.to_client.put(bytes);
    }

    /// The connection is lost, without a word.
    pub fn disconnect(self) {
        self.wire.end();
    }

    fn send_frame(&self, opcode: u8, payload: &[u8]) {
        let mut bytes = Vec::new();
        frame::encode(&mut bytes, opcode, payload, None);
        self.wire.to_client.put(&bytes);
    }
}

#[derive(Default)]
struct Wire {
    to_client: Pipe,
    to_server: Pipe,
}

impl Wire {
    fn end(&self) {
        self.to_client.end();
        self.to_server.end();
    }
}

#[derive(Default)]
struct Pipe {
    /// The bytes on their way, and whether no more follow.
    state: Mutex<(Vec<u8>, bool)>,
    changed: Condvar,
}

impl Pipe {
    fn put(&self, bytes: &[u8]) -> bool {
        let mut state = lock(&self.state);
        if !state.1 {
            state.0.extend_from_slice(bytes);
        }
        self.changed.notify_all();
        !state.1
    }

    /// Nothing at all at the end. `None` if it took too long.
    fn take(&self, patience: Duration) -> Option<Vec<u8>> {
        let idle = |state: &mut (Vec<u8>, bool)| state.0.is_empty() && !state.1;
        let (mut state, waited) = (self.changed)
            .wait_timeout_while(lock(&self.state), patience, idle)
            .unwrap_or_else(PoisonError::into_inner);
        (!waited.timed_out()).then(|| std::mem::take(&mut state.0))
    }

    fn end(&self) {
        lock(&self.state).1 = true;
        self.changed.notify_all();
    }

    fn wait_for_end(&self) {
        let state = lock(&self.state);
        drop(self.changed.wait_while(state, |state| !state.1));
    }
}

struct FakeStream {
    server: FakeServer,
    target: SocketTarget,
    wire: Arc<Wire>,
}

impl SocketStream for FakeStream {
    fn open(&self) -> Result<(), StreamError> {
        let (state, changed) = &*self.server.0;
        let mut state = lock(state);
        match state.network {
            Network::Up => {
                let connection = (self.target.clone(), self.wire.clone());
                state.waiting.push_back(connection);
                changed.notify_all();
                Ok(())
            }
            Network::Down => Err(StreamError::Network),
            Network::Silent => {
                drop(state);
                self.wire.to_client.wait_for_end();
                Err(StreamError::Network)
            }
        }
    }

    fn read(&self) -> Result<Vec<u8>, StreamError> {
        loop {
            if let Some(bytes) = self.wire.to_client.take(PATIENCE) {
                return Ok(bytes);
            }
        }
    }

    fn write(&self, bytes: &[u8]) -> Result<(), StreamError> {
        let sent = self.wire.to_server.put(bytes);
        sent.then_some(()).ok_or(StreamError::Network)
    }

    fn close(&self) {
        self.wire.end();
    }
}

impl Drop for FakeStream {
    fn drop(&mut self) {
        self.wire.end();
    }
}
