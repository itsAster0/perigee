//! Sockets that keep themselves alive. Each has one thread that connects, reads and reports, and a
//! second one, during a connection, that writes and watches the time.

use std::collections::VecDeque;
use std::fs::File;
use std::io::Read;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError, Weak};
use std::thread;
use std::time::Duration;

use perigee_sdk::{
    AfterClose, SocketError, SocketErrorKind, SocketEvent, SocketEvents, SocketMessage,
    SocketReconnect, SocketRequest, WebSocket, WebSockets, current_call, enter_call,
};
use perigee_types::Clock;

use crate::frame::{self, Decoder, Incoming, MAX_REASON};
use crate::handshake;
use crate::transport::{SocketStream, SocketTarget, SocketTransport, StreamError};
use crate::url::{HostPolicy, SocketUrl};

/// How long the server may take to agree to a close.
const CLOSE_TIMEOUT_MS: u64 = 5_000;
/// A connection that lasted this long was a good one, so the next failure starts over.
const STEADY_MS: u64 = 10_000;
/// Closed without a reason from either side.
const LOST: u16 = 1006;
const GOING_AWAY: u16 = 1001;

pub(crate) struct Config {
    pub transport: Arc<dyn SocketTransport>,
    pub clock: Arc<dyn Clock>,
    pub policy: HostPolicy,
    pub max_sockets: usize,
    pub connect_timeout_ms: u64,
    pub ping_interval_ms: u64,
    pub pong_timeout_ms: u64,
    pub write_timeout_ms: u64,
    pub default_message_bytes: usize,
    pub max_message_bytes: usize,
    pub max_send_bytes: usize,
    pub max_queued_bytes: usize,
}

/// The app's WebSocket client. Give a clone to every plugin that needs connections.
#[derive(Clone)]
pub struct WebSocketClient(Arc<Shared>);

struct Shared {
    config: Config,
    /// Threads count until they end, also after their socket was dropped.
    running: AtomicUsize,
    sockets: Mutex<Vec<Weak<Socket>>>,
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

fn error(kind: SocketErrorKind, message: &'static str) -> SocketError {
    SocketError::new(kind, message)
}

fn invalid(message: &'static str) -> SocketError {
    error(SocketErrorKind::Invalid, message)
}

impl WebSocketClient {
    pub(crate) fn new(config: Config) -> Self {
        Self(Arc::new(Shared {
            config,
            running: AtomicUsize::new(0),
            sockets: Mutex::default(),
        }))
    }

    pub(crate) fn config(&self) -> &Config {
        &self.0.config
    }

    /// Looks at every deadline again, after a test has moved its clock.
    pub fn time_changed(&self) {
        for socket in lock(&self.0.sockets).iter().filter_map(Weak::upgrade) {
            drop(socket.state());
            socket.changed.notify_all();
        }
    }

    /// Sockets whose thread hasn't ended.
    pub fn running(&self) -> usize {
        self.0.running.load(Ordering::Acquire)
    }

    fn check(&self, request: &SocketRequest) -> Result<SocketUrl, SocketError> {
        let url = SocketUrl::parse(&request.url)?;
        self.config().policy.check(&url)?;
        let names = request.protocols.iter();
        let unique = names.clone().collect::<std::collections::BTreeSet<_>>();
        if unique.len() != request.protocols.len()
            || !names.clone().all(|name| handshake::is_token(name))
        {
            return Err(invalid("invalid protocol name"));
        }
        for (name, value) in &request.headers {
            if handshake::is_reserved(name) {
                return Err(invalid("a header that the connection sets itself"));
            }
            let clean = |byte: u8| byte == b'\t' || (byte >= 0x20 && byte != 0x7F);
            if !handshake::is_token(name) || !value.bytes().all(clean) {
                return Err(invalid("invalid header"));
            }
        }
        if let Some(reconnect) = request.reconnect
            && (reconnect.min_delay_ms == 0 || reconnect.max_delay_ms < reconnect.min_delay_ms)
        {
            return Err(invalid("invalid reconnect delays"));
        }
        if request.connect_timeout_ms == Some(0) || request.max_message_bytes == Some(0) {
            return Err(invalid("a limit must be positive"));
        }
        Ok(url)
    }
}

impl WebSockets for WebSocketClient {
    fn connect(
        &self,
        request: SocketRequest,
        events: SocketEvents,
    ) -> Result<Arc<dyn WebSocket>, SocketError> {
        let url = self.check(&request)?;
        let shared = self.0.clone();
        let slot = Slot::take(&shared)?;
        let socket = Arc::new(Socket {
            shared: shared.clone(),
            url,
            state: Mutex::new(State {
                paused: request.paused,
                ..State::default()
            }),
            request,
            changed: Condvar::new(),
        });
        {
            let mut sockets = lock(&shared.sockets);
            sockets.retain(|socket| socket.strong_count() > 0);
            sockets.push(Arc::downgrade(&socket));
        }
        let call = current_call();
        let work = socket.clone();
        thread::Builder::new()
            .name("perigee-websocket".to_owned())
            .spawn(move || {
                let _slot = slot;
                let _call = enter_call(call);
                work.run(events);
            })
            .map_err(|_| error(SocketErrorKind::Limit, "no thread for a socket"))?;
        Ok(Arc::new(Handle(socket)))
    }
}

/// One of the sockets that a client may run at once.
struct Slot(Arc<Shared>);

impl Slot {
    fn take(shared: &Arc<Shared>) -> Result<Self, SocketError> {
        let max = shared.config.max_sockets;
        let more = |running: usize| (running < max).then_some(running + 1);
        (shared.running)
            .try_update(Ordering::AcqRel, Ordering::Acquire, more)
            .map_err(|_| error(SocketErrorKind::Limit, "too many sockets"))?;
        Ok(Self(shared.clone()))
    }
}

impl Drop for Slot {
    fn drop(&mut self) {
        self.0.running.fetch_sub(1, Ordering::AcqRel);
    }
}

/// What the caller holds. The threads only hold the socket itself, so dropping this ends them.
struct Handle(Arc<Socket>);

impl WebSocket for Handle {
    fn send(&self, message: SocketMessage) -> Result<bool, SocketError> {
        let config = &self.0.shared.config;
        let bytes = message.bytes();
        if bytes > config.max_send_bytes {
            return Err(error(SocketErrorKind::Limit, "message too large"));
        }
        let mut state = self.0.state();
        if state.phase != Phase::Open || state.unwanted().is_some() {
            return Ok(false);
        }
        if state.queued_bytes + bytes > config.max_queued_bytes || state.queue.len() >= MAX_QUEUED {
            return Err(error(SocketErrorKind::Limit, "too much waits to be sent"));
        }
        state.queued_bytes += bytes;
        state.queue.push_back(message);
        drop(state);
        self.0.changed.notify_all();
        Ok(true)
    }

    fn close(&self, code: u16, reason: &str) -> Result<(), SocketError> {
        if !matches!(code, 1000 | 3000..=4999) || reason.len() > MAX_REASON {
            return Err(invalid("invalid close code or reason"));
        }
        self.0.change(|state| {
            state
                .stop
                .get_or_insert_with(|| Stop::Asked(code, reason.to_owned()));
        });
        Ok(())
    }

    fn pause(&self) {
        self.0.change(|state| state.paused = true);
    }

    fn resume(&self) {
        self.0.change(|state| state.paused = false);
    }
}

impl Drop for Handle {
    fn drop(&mut self) {
        self.0.change(|state| state.stop = Some(Stop::Dropped));
    }
}

/// Bounds small messages, which the byte limit alone doesn't.
const MAX_QUEUED: usize = 4_096;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum Phase {
    /// No connection, or not yet.
    #[default]
    Down,
    Connecting,
    Open,
    /// One side has sent its close frame. Nothing may follow it.
    Closing,
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum Stop {
    Asked(u16, String),
    /// Nobody listens any more.
    Dropped,
}

/// Why this side ended a connection.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Cause {
    Stopped,
    Paused,
    ConnectTimeout,
    Silence,
    WriteFailed(StreamError),
}

#[derive(Default)]
struct State {
    phase: Phase,
    stop: Option<Stop>,
    paused: bool,
    queue: VecDeque<SocketMessage>,
    queued_bytes: usize,
    /// Only the last ping needs an answer.
    pong: Option<Vec<u8>>,
    /// The close frame, until it is written.
    close: Option<Vec<u8>>,
    /// Nothing more to expect once the close frame is out.
    close_last: bool,
    /// When to give up on the handshake or on the server's close frame.
    deadline: u64,
    /// The reader waits for the network. Otherwise silence says nothing about the server.
    reading: bool,
    heard_at: u64,
    /// When a ping went out that nothing has answered yet.
    pinged_at: Option<u64>,
    cause: Option<Cause>,
}

impl State {
    /// Why a connection shouldn't go on, if the caller has changed its mind.
    fn unwanted(&self) -> Option<Cause> {
        if self.stop.is_some() {
            Some(Cause::Stopped)
        } else {
            self.paused.then_some(Cause::Paused)
        }
    }

    fn start_closing(&mut self, code: u16, reason: &str, now: u64) {
        self.phase = Phase::Closing;
        self.close = Some(frame::close_payload(code, reason));
        self.deadline = now + CLOSE_TIMEOUT_MS;
    }
}

struct Socket {
    shared: Arc<Shared>,
    url: SocketUrl,
    request: SocketRequest,
    state: Mutex<State>,
    changed: Condvar,
}

/// How a connection ended.
struct Ended {
    code: u16,
    reason: String,
    error: Option<SocketError>,
    cause: Option<Cause>,
    /// How long it was open.
    lasted: u64,
}

impl Ended {
    fn failed(error: SocketError) -> Self {
        Self::with_code(LOST, error)
    }

    fn with_code(code: u16, error: SocketError) -> Self {
        Self {
            code,
            reason: String::new(),
            error: Some(error),
            cause: None,
            lasted: 0,
        }
    }
}

fn stream_error(failure: StreamError) -> SocketError {
    match failure {
        StreamError::Network => error(SocketErrorKind::Network, "network error"),
        StreamError::Timeout => error(SocketErrorKind::Timeout, "the server stopped answering"),
    }
}

/// Ends the writer and the stream however the reader ends, also after a panic.
struct Hangup<'a>(&'a Socket, &'a dyn SocketStream);

impl Drop for Hangup<'_> {
    fn drop(&mut self) {
        let mut state = self.0.state();
        // Otherwise the writer still owes the last close frame, and closes the stream itself.
        if !state.close_last {
            state.phase = Phase::Down;
            drop(state);
            self.1.close();
        }
        self.0.changed.notify_all();
    }
}

impl Socket {
    fn state(&self) -> MutexGuard<'_, State> {
        lock(&self.state)
    }

    fn config(&self) -> &Config {
        &self.shared.config
    }

    fn now(&self) -> u64 {
        self.config().clock.monotonic_ms()
    }

    fn change(&self, change: impl FnOnce(&mut State)) {
        change(&mut self.state());
        self.changed.notify_all();
    }

    fn wait<'a>(&self, state: MutexGuard<'a, State>, until: Option<u64>) -> MutexGuard<'a, State> {
        let Some(until) = until else {
            return (self.changed.wait(state)).unwrap_or_else(PoisonError::into_inner);
        };
        let left = Duration::from_millis(until.saturating_sub(self.now()));
        (self.changed.wait_timeout(state, left))
            .unwrap_or_else(PoisonError::into_inner)
            .0
    }

    /// Waits until a connection is wanted, and not before `at`. `Err` holds the reason to end.
    fn wait_for_turn(&self, mut at: u64) -> Result<(), Stop> {
        let mut state = self.state();
        loop {
            if let Some(stop) = &state.stop {
                return Err(stop.clone());
            }
            let now = self.now();
            if state.paused {
                // The app is back when this ends, and shouldn't wait any longer.
                at = now;
                state = self.wait(state, None);
            } else if now < at {
                state = self.wait(state, Some(at));
            } else {
                return Ok(());
            }
        }
    }

    fn run(&self, mut events: SocketEvents) {
        let mut failures = 0;
        let mut at = 0;
        loop {
            let ended = match self.wait_for_turn(at) {
                Ok(()) => self.connect_once(&mut events),
                // Nothing was open, so the caller's own words are all there is to say.
                Err(Stop::Asked(code, reason)) => Ended {
                    code,
                    reason,
                    error: None,
                    cause: Some(Cause::Stopped),
                    lasted: 0,
                },
                Err(Stop::Dropped) => return,
            };
            if self.state().stop == Some(Stop::Dropped) {
                return;
            }
            if ended.lasted >= STEADY_MS {
                failures = 0;
            }
            let next = match (ended.cause, self.request.reconnect) {
                (Some(Cause::Stopped), _) => AfterClose::End,
                (Some(Cause::Paused), _) => AfterClose::WhenResumed,
                (_, Some(reconnect))
                    if ended.error.is_none_or(may_retry)
                        && reconnect.max_attempts.is_none_or(|max| failures < max) =>
                {
                    failures += 1;
                    let in_ms = delay(reconnect, failures, random_u32());
                    AfterClose::Retry { in_ms }
                }
                _ => AfterClose::End,
            };
            at = match next {
                AfterClose::Retry { in_ms } => self.now().saturating_add(in_ms),
                _ => 0,
            };
            if let Some(error) = ended.error {
                events(SocketEvent::Error(error));
            }
            events(SocketEvent::Closed {
                code: ended.code,
                reason: ended.reason,
                next,
            });
            if next == AfterClose::End {
                return;
            }
        }
    }

    fn connect_once(&self, events: &mut SocketEvents) -> Ended {
        let config = self.config();
        let target = SocketTarget {
            host: self.url.host.clone(),
            port: self.url.port,
            tls: self.url.tls,
            write_timeout_ms: config.write_timeout_ms,
        };
        let stream = match config.transport.stream(&target) {
            Ok(stream) => stream,
            Err(failure) => return Ended::failed(stream_error(failure)),
        };
        let stream = &*stream;
        let timeout = (self.request.connect_timeout_ms).unwrap_or(config.connect_timeout_ms);
        {
            let mut state = self.state();
            *state = State {
                phase: Phase::Connecting,
                deadline: self.now().saturating_add(timeout),
                stop: state.stop.take(),
                paused: state.paused,
                ..State::default()
            };
        }
        let mut opened_at = None;
        let result = thread::scope(|scope| {
            let hangup = Hangup(self, stream);
            let call = current_call();
            let writer = thread::Builder::new()
                .name("perigee-websocket-writer".to_owned())
                .spawn_scoped(scope, move || {
                    let _call = enter_call(call);
                    self.write(stream);
                });
            if writer.is_err() {
                return Err(Ended::failed(error(
                    SocketErrorKind::Limit,
                    "no thread for a socket",
                )));
            }
            let result = self.read(stream, events, &mut opened_at);
            drop(hangup);
            result
        });
        let mut ended = match result {
            Ok(ended) | Err(ended) => ended,
        };
        let mut state = self.state();
        state.phase = Phase::Down;
        state.queue.clear();
        state.queued_bytes = 0;
        ended.lasted = opened_at.map_or(0, |at| self.now().saturating_sub(at));
        ended.cause = state.cause;
        let stopped = match state.cause {
            Some(Cause::Stopped | Cause::Paused) => true,
            Some(Cause::ConnectTimeout) => {
                let message = "the server took too long to connect";
                ended.error = Some(error(SocketErrorKind::Timeout, message));
                false
            }
            Some(Cause::Silence) => {
                ended.error = Some(stream_error(StreamError::Timeout));
                false
            }
            Some(Cause::WriteFailed(failure)) => {
                if ended.code == LOST {
                    ended.error = Some(stream_error(failure));
                }
                false
            }
            None => false,
        };
        if stopped {
            ended.error = None;
        }
        match (&state.cause, &state.stop) {
            (Some(Cause::Paused), _) => {
                ended.code = GOING_AWAY;
                ended.reason = "paused".to_owned();
            }
            (Some(Cause::Stopped), Some(Stop::Asked(code, reason))) if opened_at.is_none() => {
                (ended.code, ended.reason) = (*code, reason.clone());
            }
            _ => {}
        }
        ended
    }

    /// Runs until the connection is gone. `Err` only makes the early exits shorter.
    fn read(
        &self,
        stream: &dyn SocketStream,
        events: &mut SocketEvents,
        opened_at: &mut Option<u64>,
    ) -> Result<Ended, Ended> {
        let failed = |failure| Ended::failed(stream_error(failure));
        let lost = || Ended::failed(error(SocketErrorKind::Network, "the connection was lost"));
        stream.open().map_err(failed)?;
        let mut nonce = [0; 16];
        random(&mut nonce);
        let key = handshake::base64(&nonce);
        let (protocols, headers) = (&self.request.protocols, &self.request.headers);
        let request = handshake::request(&self.url, &key, protocols, headers);
        stream.write(&request).map_err(failed)?;

        let mut answer = Vec::new();
        let (protocol, rest) = loop {
            let bytes = stream.read().map_err(failed)?;
            if bytes.is_empty() {
                return Err(lost());
            }
            answer.extend_from_slice(&bytes);
            if let Some((head, rest)) = handshake::split_head(&answer) {
                let protocol = handshake::check(head, &key, protocols).map_err(Ended::failed)?;
                break (protocol, rest.to_vec());
            }
            if answer.len() > handshake::MAX_HEAD {
                let message = "the server's answer is too long";
                return Err(Ended::failed(error(SocketErrorKind::Protocol, message)));
            }
        };
        {
            let mut state = self.state();
            if state.cause.is_none() {
                state.cause = state.unwanted();
            }
            if state.cause.is_some() {
                return Err(lost());
            }
            state.phase = Phase::Open;
            state.heard_at = self.now();
        }
        *opened_at = Some(self.now());
        self.changed.notify_all();
        events(SocketEvent::Open { protocol });

        let config = self.config();
        let limit = (self.request.max_message_bytes)
            .unwrap_or(config.default_message_bytes)
            .min(config.max_message_bytes);
        let mut decoder = Decoder::new(false, limit);
        let mut found = Vec::new();
        let mut bytes = rest;
        loop {
            let decoded = decoder.push(&bytes, &mut found);
            for incoming in found.drain(..) {
                if let Some(ended) = self.handle(incoming, events) {
                    return Ok(ended);
                }
            }
            if let Err(violation) = decoded {
                return Ok(self.reject(violation));
            }
            self.state().reading = true;
            let result = stream.read();
            {
                let mut state = self.state();
                state.reading = false;
                state.heard_at = self.now();
                state.pinged_at = None;
            }
            bytes = result.map_err(failed)?;
            if bytes.is_empty() {
                return Err(lost());
            }
        }
    }

    fn handle(&self, incoming: Incoming, events: &mut SocketEvents) -> Option<Ended> {
        match incoming {
            Incoming::Message(message) => {
                // After a close, only the server's close frame matters.
                let state = self.state();
                let wanted = state.phase == Phase::Open && state.stop != Some(Stop::Dropped);
                drop(state);
                if wanted {
                    events(SocketEvent::Message(message));
                }
                None
            }
            Incoming::Ping(payload) => {
                self.change(|state| state.pong = Some(payload));
                None
            }
            Incoming::Pong(_) => None,
            Incoming::Close(close) => {
                let (code, reason) = close.unwrap_or((1005, String::new()));
                self.last_close(if code == 1005 { 1000 } else { code });
                Some(Ended {
                    code,
                    reason,
                    error: None,
                    cause: None,
                    lasted: 0,
                })
            }
        }
    }

    /// Answers the server's close frame or an error of its own making. Then the connection ends.
    fn last_close(&self, code: u16) {
        let now = self.now();
        self.change(|state| {
            if state.phase == Phase::Open {
                state.start_closing(code, "", now);
            }
            // The other side reads no more messages.
            state.queue.clear();
            state.close_last = true;
        });
    }

    fn reject(&self, violation: frame::Violation) -> Ended {
        self.last_close(violation.code());
        let error = match violation {
            frame::Violation::Protocol(message) => error(SocketErrorKind::Protocol, message),
            frame::Violation::NotText => {
                error(SocketErrorKind::Protocol, "a text message that isn't UTF-8")
            }
            frame::Violation::TooLarge => {
                error(SocketErrorKind::TooLarge, "a message over the limit")
            }
        };
        Ended::with_code(violation.code(), error)
    }

    fn write(&self, stream: &dyn SocketStream) {
        let config = self.config();
        let ping_after = (self.request.ping_interval_ms).unwrap_or(config.ping_interval_ms);
        let mut out = Vec::new();
        let mut state = self.state();
        let cause = loop {
            let now = self.now();
            if state.phase == Phase::Down {
                return;
            }
            if state.phase != Phase::Closing
                && let Some(cause) = state.unwanted()
            {
                if state.phase == Phase::Connecting {
                    break cause;
                }
                state.cause = Some(cause);
                let (code, reason) = match &state.stop {
                    Some(Stop::Asked(code, reason)) => (*code, reason.clone()),
                    _ => (GOING_AWAY, String::new()),
                };
                state.start_closing(code, &reason, now);
            }

            out.clear();
            if state.phase != Phase::Connecting {
                if let Some(pong) = state.pong.take() {
                    frame::encode(&mut out, frame::PONG, &pong, Some(mask()));
                } else if let Some(message) = state.queue.pop_front() {
                    state.queued_bytes -= message.bytes();
                    let (opcode, bytes) = match &message {
                        SocketMessage::Text(text) => (frame::TEXT, text.as_bytes()),
                        SocketMessage::Binary(bytes) => (frame::BINARY, &bytes[..]),
                    };
                    frame::encode(&mut out, opcode, bytes, Some(mask()));
                } else if let Some(payload) = state.close.take() {
                    frame::encode(&mut out, frame::CLOSE, &payload, Some(mask()));
                } else if state.close_last {
                    stream.close();
                    return;
                }
            }
            let until = match state.phase {
                Phase::Open if !out.is_empty() => None,
                Phase::Open if ping_after == 0 => None,
                Phase::Open => {
                    if !state.reading {
                        state.heard_at = now;
                        state.pinged_at = None;
                    }
                    let ping_at = state.heard_at.saturating_add(ping_after);
                    match state.pinged_at {
                        Some(at) if now >= at + config.pong_timeout_ms => break Cause::Silence,
                        Some(at) => Some(at + config.pong_timeout_ms),
                        None if now >= ping_at => {
                            state.pinged_at = Some(now);
                            frame::encode(&mut out, frame::PING, b"", Some(mask()));
                            None
                        }
                        None => Some(ping_at),
                    }
                }
                _ if now >= state.deadline => {
                    break if state.phase == Phase::Connecting {
                        Cause::ConnectTimeout
                    } else {
                        // Only the server's agreement is missing.
                        Cause::Stopped
                    };
                }
                _ => Some(state.deadline),
            };
            if out.is_empty() {
                state = self.wait(state, until);
                continue;
            }
            drop(state);
            let written = stream.write(&out);
            // Don't keep the room of a large message.
            out.shrink_to(64 * 1024);
            state = self.state();
            if let Err(failure) = written {
                break Cause::WriteFailed(failure);
            }
        };
        state.cause.get_or_insert(cause);
        drop(state);
        stream.close();
    }
}

/// Trying again won't change these.
fn may_retry(error: SocketError) -> bool {
    match error.kind {
        SocketErrorKind::Protocol | SocketErrorKind::TooLarge => false,
        SocketErrorKind::Refused(status) => {
            !(400..500).contains(&status) || matches!(status, 408 | 429)
        }
        _ => true,
    }
}

/// `random` spreads the result over the upper half of the delay.
fn delay(reconnect: SocketReconnect, failures: u32, random: u32) -> u64 {
    let doubled = 1u64.checked_shl(failures - 1).unwrap_or(u64::MAX);
    let full = (reconnect.min_delay_ms)
        .saturating_mul(doubled)
        .min(reconnect.max_delay_ms);
    let half = full / 2;
    full - ((u128::from(half) * u128::from(random)) >> 32) as u64
}

/// Keys and masks only have to be hard to guess for a script, so a device without this source may
/// go on with what is there.
fn random(bytes: &mut [u8]) {
    static SOURCE: Mutex<Option<File>> = Mutex::new(None);
    let mut source = lock(&SOURCE);
    if source.is_none() {
        *source = File::open("/dev/urandom").ok();
    }
    let read = (source.as_mut()).is_some_and(|file| file.read_exact(bytes).is_ok());
    if !read {
        use std::hash::{BuildHasher, RandomState};
        for (n, byte) in bytes.iter_mut().enumerate() {
            *byte = RandomState::new().hash_one(n) as u8;
        }
    }
}

fn random_u32() -> u32 {
    let mut bytes = [0; 4];
    random(&mut bytes);
    u32::from_ne_bytes(bytes)
}

fn mask() -> [u8; 4] {
    random_u32().to_ne_bytes()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn delays_double_up_to_the_limit_and_vary() {
        let reconnect = SocketReconnect {
            min_delay_ms: 1_000,
            max_delay_ms: 10_000,
            max_attempts: None,
        };
        let longest: Vec<u64> = (1..=6).map(|n| delay(reconnect, n, 0)).collect();
        assert_eq!(longest, [1_000, 2_000, 4_000, 8_000, 10_000, 10_000]);
        assert_eq!(delay(reconnect, 1, u32::MAX), 501);
        assert_eq!(delay(reconnect, 3, 1 << 31), 3_000);
        assert_eq!(delay(reconnect, 5_000, 0), 10_000);
    }
}
