//! WebSocket connections for packs (`@perigee/websocket`) and for other Rust plugins
//! ([`WebSocketPlugin::client`]).
//!
//! The protocol lives here, once for all platforms. A host only supplies byte streams with TLS,
//! through a [`SocketTransport`]. Tests use [`testing::FakeServer`].

#![forbid(unsafe_code)]

#[rustfmt::skip]
#[path = "../generated/rust/modules.rs"]
pub mod modules;

mod client;
mod frame;
mod handshake;
pub mod testing;
mod transport;
mod url;

use std::collections::BTreeMap;
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError};

use perigee_sdk::{
    AfterClose, Call, ContextScope, Module, ModuleFactory, Plugin, PluginError, Registrar, Reply,
    SDK_VERSION, SocketError, SocketErrorKind, SocketEvent, SocketMessage, SocketReconnect,
    SocketRequest, StreamControl, StreamSendError, WebSocket, WebSockets,
};
use perigee_types::env::AppState;
use perigee_types::{Clock, HandleRef, ModuleFault, ModuleSpec, OpId, Value, VersionRange};

use crate::client::Config;
use crate::modules::{Sender, Stream, Update, WebsocketAdapter, WebsocketModule, websocket};
use crate::url::HostPolicy;

pub use crate::client::WebSocketClient;
pub use crate::transport::{
    PlatformSockets, PlatformTransport, SocketStream, SocketTarget, SocketTransport, StreamError,
};

/// What a message's record needs next to the message itself.
const RECORD_BYTES: usize = 64 * 1024;
/// Sockets that have ended keep their handles, so that a late `send` returns false. Only so many.
const MAX_ENDED: usize = 16;

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Allows no server until told otherwise.
pub struct WebSocketPluginBuilder(Config);

impl WebSocketPluginBuilder {
    /// Allows `wss://` to a host, or with `*.example.com` to a name and everything below it.
    pub fn allow_host(mut self, host: impl Into<String>) -> Self {
        self.0.policy.hosts.push(host.into());
        self
    }

    /// Allows `wss://` to every host.
    pub fn allow_any_host(mut self) -> Self {
        self.0.policy.any_host = true;
        self
    }

    /// Allows `ws://` without TLS to this device, for a development server. Pass the same flag as
    /// for `EngineConfig::debug`, so that no release has it.
    pub fn allow_ws_localhost(mut self, debug: bool) -> Self {
        self.0.policy.ws_localhost = debug;
        self
    }

    /// The largest message that anybody may choose to accept. 8 MiB unless set. A connection that
    /// doesn't choose accepts half of it. A pack also needs that much room in its VM.
    pub fn max_message_bytes(mut self, bytes: usize) -> Self {
        self.0.max_message_bytes = bytes.max(1);
        self.0.default_message_bytes = bytes.div_ceil(2).max(1);
        self
    }

    /// The largest message to send. 1 MiB unless set. Four of them may wait.
    pub fn max_send_bytes(mut self, bytes: usize) -> Self {
        self.0.max_send_bytes = bytes.max(1);
        self.0.max_queued_bytes = bytes.saturating_mul(4).max(4);
        self
    }

    /// Sockets at once, for all packs and plugins. Each has two threads. 8 unless set.
    pub fn max_sockets(mut self, sockets: usize) -> Self {
        self.0.max_sockets = sockets.max(1);
        self
    }

    pub fn build(self) -> WebSocketPlugin {
        WebSocketPlugin(WebSocketClient::new(self.0))
    }
}

/// Registers `@perigee/websocket`. Packs need the grant `websocket.connect`.
#[derive(Clone)]
pub struct WebSocketPlugin(WebSocketClient);

impl WebSocketPlugin {
    /// `clock` times pings, timeouts and reconnects.
    pub fn builder(
        transport: Arc<dyn SocketTransport>,
        clock: Arc<dyn Clock>,
    ) -> WebSocketPluginBuilder {
        WebSocketPluginBuilder(Config {
            transport,
            clock,
            policy: HostPolicy::default(),
            max_sockets: 8,
            connect_timeout_ms: 15_000,
            ping_interval_ms: 30_000,
            pong_timeout_ms: 10_000,
            write_timeout_ms: 15_000,
            default_message_bytes: 4 * 1024 * 1024,
            max_message_bytes: 8 * 1024 * 1024,
            max_send_bytes: 1024 * 1024,
            max_queued_bytes: 4 * 1024 * 1024,
        })
    }

    /// The same connections for another plugin, which takes them as `Arc<dyn WebSockets>`. The
    /// host's policy and limits apply. A plugin needs no grant.
    pub fn client(&self) -> WebSocketClient {
        self.0.clone()
    }
}

impl Plugin for WebSocketPlugin {
    fn id(&self) -> &'static str {
        "@perigee/websocket"
    }

    fn api(&self) -> VersionRange {
        VersionRange::compatible(SDK_VERSION)
    }

    fn register(&self, registrar: &mut Registrar) -> Result<(), PluginError> {
        let config = self.0.config();
        let mut spec = websocket::spec();
        let largest = config.max_message_bytes.saturating_add(RECORD_BYTES);
        spec.limits.max_arg_bytes = config.max_send_bytes.saturating_add(RECORD_BYTES);
        spec.limits.max_result_bytes = largest;
        spec.limits.max_queue_bytes = largest;
        registrar.module(Arc::new(Factory {
            spec,
            client: self.0.clone(),
        }));
        registrar.script(websocket::SCRIPT);
        Ok(())
    }
}

struct Factory {
    spec: ModuleSpec,
    client: WebSocketClient,
}

impl ModuleFactory for Factory {
    fn spec(&self) -> &ModuleSpec {
        &self.spec
    }

    fn open(&self, _scope: ContextScope) -> Result<Box<dyn Module>, ModuleFault> {
        Ok(Box::new(Instance(WebsocketAdapter(Sockets {
            client: self.client.clone(),
            links: BTreeMap::new(),
            in_background: false,
        }))))
    }
}

#[derive(Default)]
enum Listener {
    /// Events wait. The socket reads nothing more meanwhile.
    #[default]
    Awaited,
    Here(Sender<websocket::EventsResult>),
    Gone,
}

/// One socket of a pack, and who listens to it.
#[derive(Default)]
struct Link {
    socket: Mutex<Option<Arc<dyn WebSocket>>>,
    listener: Mutex<Listener>,
    changed: Condvar,
    pauses: bool,
}

impl Link {
    fn socket(&self) -> Option<Arc<dyn WebSocket>> {
        lock(&self.socket).clone()
    }

    /// Dropping the socket closes it.
    fn end(&self) {
        *lock(&self.listener) = Listener::Gone;
        self.changed.notify_all();
        let socket = lock(&self.socket).take();
        drop(socket);
    }

    /// Runs on the socket's thread, so waiting here slows the server down.
    fn deliver(&self, event: SocketEvent) {
        let last = matches!(
            event,
            SocketEvent::Closed {
                next: AfterClose::End,
                ..
            }
        );
        let listener = lock(&self.listener);
        let awaited = |listener: &mut Listener| matches!(listener, Listener::Awaited);
        let listener =
            (self.changed.wait_while(listener, awaited)).unwrap_or_else(PoisonError::into_inner);
        let Listener::Here(sender) = &*listener else {
            return;
        };
        let sender = sender.clone();
        drop(listener);
        let result = sender.send_blocking(Update::Item(record(event)));
        if result == Err(StreamSendError::TooLarge) {
            let fault = ModuleFault::limit("the message doesn't fit into the event queue");
            let _ = sender.try_send(Update::Closed(Some(fault)));
        } else if last {
            let _ = sender.try_send(Update::Closed(None));
        }
        if last || result.is_err() {
            self.end();
        }
    }
}

struct EndLink(Arc<Link>);

impl StreamControl for EndLink {
    fn cancel(&mut self) {
        self.0.end();
    }
}

fn record(event: SocketEvent) -> websocket::EventsResult {
    use websocket::{EventsResult, EventsResultError as Error, EventsResultType as Type};
    let empty = |r#type| EventsResult {
        code: None,
        data: None,
        error: None,
        protocol: None,
        reason: None,
        retry_in_ms: None,
        status: None,
        text: None,
        r#type,
        will_reconnect: None,
    };
    match event {
        SocketEvent::Open { protocol } => EventsResult {
            protocol,
            ..empty(Type::Open)
        },
        SocketEvent::Message(SocketMessage::Text(text)) => EventsResult {
            text: Some(text),
            ..empty(Type::Message)
        },
        SocketEvent::Message(SocketMessage::Binary(data)) => EventsResult {
            data: Some(data),
            ..empty(Type::Message)
        },
        SocketEvent::Error(error) => EventsResult {
            error: Some(match error.kind {
                SocketErrorKind::Timeout => Error::Timeout,
                SocketErrorKind::Refused(_) => Error::Refused,
                SocketErrorKind::Protocol => Error::Protocol,
                SocketErrorKind::TooLarge => Error::TooLarge,
                _ => Error::Network,
            }),
            status: match error.kind {
                SocketErrorKind::Refused(status) => Some(status.into()),
                _ => None,
            },
            ..empty(Type::Error)
        },
        SocketEvent::Closed { code, reason, next } => EventsResult {
            code: Some(code.into()),
            reason: Some(reason),
            will_reconnect: Some(next != AfterClose::End),
            retry_in_ms: match next {
                AfterClose::Retry { in_ms } => i64::try_from(in_ms).ok(),
                _ => None,
            },
            ..empty(Type::Closed)
        },
    }
}

fn fault(error: SocketError) -> ModuleFault {
    match error.kind {
        SocketErrorKind::Invalid => ModuleFault::invalid_argument(error.message),
        SocketErrorKind::Denied => ModuleFault::denied(error.message),
        SocketErrorKind::Limit => ModuleFault::limit(error.message),
        _ => ModuleFault::unavailable(error.message),
    }
}

fn number<T: TryFrom<i64>>(
    invalid: &'static str,
    value: Option<i64>,
) -> Result<Option<T>, ModuleFault> {
    let convert = |value| T::try_from(value).map_err(|_| ModuleFault::invalid_argument(invalid));
    value.map(convert).transpose()
}

struct Sockets {
    client: WebSocketClient,
    links: BTreeMap<HandleRef, Arc<Link>>,
    in_background: bool,
}

impl Sockets {
    fn link(&self, cx: &Call<'_>, handle: HandleRef) -> Result<&Arc<Link>, ModuleFault> {
        cx.verify_handle(handle, "socket")?;
        (self.links.get(&handle)).ok_or_else(|| ModuleFault::stale_handle("socket is gone"))
    }

    fn forget_ended(&mut self, cx: &mut Call<'_>) -> Result<(), ModuleFault> {
        let ended = |(_, link): &(&HandleRef, &Arc<Link>)| link.socket().is_none();
        let ended: Vec<_> = (self.links.iter().filter(ended))
            .map(|(handle, _)| *handle)
            .collect();
        if ended.len() > MAX_ENDED {
            for handle in ended {
                self.links.remove(&handle);
                cx.close_handle(handle)?;
            }
        }
        Ok(())
    }
}

impl WebsocketModule for Sockets {
    fn connect(
        &mut self,
        cx: &mut Call<'_>,
        args: websocket::ConnectArgs,
    ) -> Result<HandleRef, ModuleFault> {
        self.forget_ended(cx)?;
        let pauses = args.pause_in_background.unwrap_or(false);
        let reconnect = match args.reconnect {
            None => None,
            Some(wanted) => {
                let usual = SocketReconnect::default();
                let min = number("invalid `min_delay_ms`", wanted.min_delay_ms)?;
                let min_delay_ms = min.unwrap_or(usual.min_delay_ms);
                let max = number("invalid `max_delay_ms`", wanted.max_delay_ms)?;
                Some(SocketReconnect {
                    min_delay_ms,
                    max_delay_ms: max.unwrap_or(usual.max_delay_ms.max(min_delay_ms)),
                    max_attempts: number("invalid `max_attempts`", wanted.max_attempts)?,
                })
            }
        };
        let request = SocketRequest {
            url: args.url,
            protocols: args.protocols.unwrap_or_default(),
            headers: args.headers.unwrap_or_default().into_iter().collect(),
            connect_timeout_ms: number("invalid `connect_timeout_ms`", args.connect_timeout_ms)?,
            ping_interval_ms: number("invalid `ping_interval_ms`", args.ping_interval_ms)?,
            max_message_bytes: number("invalid `max_message_bytes`", args.max_message_bytes)?,
            reconnect,
            paused: pauses && self.in_background,
        };
        let link = Arc::new(Link {
            pauses,
            ..Link::default()
        });
        let events = link.clone();
        let deliver = Box::new(move |event| events.deliver(event));
        let socket = self.client.connect(request, deliver).map_err(fault)?;
        // From here on, a failure drops the socket.
        let handle = cx.register_handle("socket", &["websocket.connect"]);
        if handle.is_err() {
            link.end();
        }
        let handle = handle?;
        *lock(&link.socket) = Some(socket);
        self.links.insert(handle, link);
        Ok(handle)
    }

    fn events(
        &mut self,
        cx: &mut Call<'_>,
        args: websocket::EventsArgs,
    ) -> Result<Stream<websocket::EventsResult>, ModuleFault> {
        let link = self.link(cx, args.socket)?.clone();
        if !matches!(*lock(&link.listener), Listener::Awaited) {
            let message = "a socket has one listener, which closes it when it ends";
            return Err(ModuleFault::invalid_argument(message));
        }
        Ok(Stream::ordered(move |sender, _| {
            let mut listener = lock(&link.listener);
            if matches!(*listener, Listener::Awaited) {
                *listener = Listener::Here(sender);
                link.changed.notify_all();
            }
            drop(listener);
            Box::new(EndLink(link))
        }))
    }

    fn send(&mut self, cx: &mut Call<'_>, args: websocket::SendArgs) -> Result<bool, ModuleFault> {
        let link = self.link(cx, args.socket)?;
        let message = match (args.text, args.data) {
            (Some(text), None) => SocketMessage::Text(text),
            (None, Some(data)) => SocketMessage::Binary(data),
            _ => {
                let message = "send either `text` or `data`";
                return Err(ModuleFault::invalid_argument(message));
            }
        };
        match link.socket() {
            Some(socket) => socket.send(message).map_err(fault),
            None => Ok(false),
        }
    }

    fn close(
        &mut self,
        cx: &mut Call<'_>,
        args: websocket::CloseArgs,
    ) -> Result<bool, ModuleFault> {
        let link = self.link(cx, args.socket)?;
        let code = number("invalid `code`", args.code)?.unwrap_or(1000);
        let Some(socket) = link.socket() else {
            return Ok(false);
        };
        let reason = args.reason.unwrap_or_default();
        socket.close(code, &reason).map_err(fault)?;
        Ok(true)
    }
}

impl Drop for Sockets {
    fn drop(&mut self) {
        for link in self.links.values() {
            link.end();
        }
    }
}

/// Adds what the generated adapter doesn't pass on.
struct Instance(WebsocketAdapter<Sockets>);

impl Module for Instance {
    fn call(&mut self, cx: &mut Call<'_>, op: OpId, args: Value) -> Result<Reply, ModuleFault> {
        self.0.call(cx, op, args)
    }

    fn release_handle(&mut self, handle: HandleRef) {
        if let Some(link) = self.0.0.links.remove(&handle) {
            link.end();
        }
    }

    fn on_app_state_change(&mut self, state: AppState) {
        let sockets = &mut self.0.0;
        sockets.in_background = state == AppState::Background;
        for link in sockets.links.values().filter(|link| link.pauses) {
            if let Some(socket) = link.socket() {
                if sockets.in_background {
                    socket.pause();
                } else {
                    socket.resume();
                }
            }
        }
    }
}
