//! The client that other Rust plugins use, against a server in memory.
#![forbid(unsafe_code)]

use perigee_plugin_websocket::testing::{FakeServer, Incoming, Network};
use perigee_plugin_websocket::{WebSocketClient, WebSocketPlugin, WebSocketPluginBuilder};
use perigee_sdk::{
    AfterClose, SocketErrorKind, SocketEvent, SocketMessage, SocketReconnect, SocketRequest,
    WebSocket, WebSockets,
};
use perigee_test::ManualClock;
use std::sync::{Arc, mpsc};
use std::time::Duration;

const URL: &str = "wss://example.org/live?v=1";

struct Test {
    server: FakeServer,
    clock: Arc<ManualClock>,
    client: WebSocketClient,
}

type Events = mpsc::Receiver<SocketEvent>;

impl Test {
    fn new() -> Self {
        Self::with(|builder| builder)
    }

    fn with(change: impl FnOnce(WebSocketPluginBuilder) -> WebSocketPluginBuilder) -> Self {
        let server = FakeServer::new();
        let clock = Arc::new(ManualClock::new());
        let builder = WebSocketPlugin::builder(Arc::new(server.clone()), clock.clone());
        let client = change(builder.allow_host("example.org")).build().client();
        Self {
            server,
            clock,
            client,
        }
    }

    fn connect(&self, request: SocketRequest) -> (Arc<dyn WebSocket>, Events) {
        let (send, events) = mpsc::channel();
        let deliver = Box::new(move |event| drop(send.send(event)));
        (self.client.connect(request, deliver).unwrap(), events)
    }

    fn pass(&self, ms: u64) {
        self.clock.advance(ms);
        self.client.time_changed();
    }

    /// Lets time pass until something has happened, however far the threads have come.
    fn pass_until<T>(&self, step_ms: u64, mut done: impl FnMut() -> Option<T>) -> T {
        for _ in 0..10_000 {
            if let Some(done) = done() {
                return done;
            }
            self.pass(step_ms);
            std::thread::yield_now();
        }
        panic!("nothing happened");
    }

    fn wait_until_idle(&self) {
        self.pass_until(1, || (self.client.running() == 0).then_some(()));
    }
}

fn next(events: &Events) -> SocketEvent {
    (events.recv_timeout(Duration::from_secs(10))).expect("an event")
}

fn open(protocol: Option<&str>) -> SocketEvent {
    SocketEvent::Open {
        protocol: protocol.map(str::to_owned),
    }
}

fn text(text: &str) -> SocketMessage {
    SocketMessage::Text(text.into())
}

fn closed(code: u16, reason: &str, next: AfterClose) -> SocketEvent {
    SocketEvent::Closed {
        code,
        reason: reason.into(),
        next,
    }
}

fn error(events: &Events) -> SocketErrorKind {
    match next(events) {
        SocketEvent::Error(error) => error.kind,
        other => panic!("{other:?} instead of an error"),
    }
}

fn retries(reconnect: SocketReconnect) -> SocketRequest {
    SocketRequest {
        reconnect: Some(reconnect),
        ..SocketRequest::new(URL)
    }
}

#[test]
fn a_whole_conversation() {
    let test = Test::new();
    let (socket, events) = test.connect(SocketRequest {
        protocols: vec!["v1".into(), "v2".into()],
        headers: vec![("Authorization".into(), "Bearer x".into())],
        ..SocketRequest::new(URL)
    });
    assert_eq!(socket.send(text("too early")), Ok(false));
    let request = test.server.next();
    assert_eq!(
        (&*request.target.host, request.target.port),
        ("example.org", 443)
    );
    assert!(request.target.tls);
    assert!(request.head.starts_with("GET /live?v=1 HTTP/1.1\r\n"));
    assert_eq!(request.header("host"), Some("example.org"));
    assert_eq!(request.header("authorization"), Some("Bearer x"));
    assert_eq!(request.header("sec-websocket-protocol"), Some("v1, v2"));
    let mut peer = request.accept(Some("v2"));
    assert_eq!(next(&events), open(Some("v2")));

    assert_eq!(socket.send(text("hé")), Ok(true));
    assert_eq!(socket.send(SocketMessage::Binary(vec![0, 255])), Ok(true));
    assert_eq!(peer.recv(), Some(Incoming::Message(text("hé"))));
    let binary = SocketMessage::Binary(vec![0, 255]);
    assert_eq!(peer.recv(), Some(Incoming::Message(binary)));

    let large = "x".repeat(3 * 1024 * 1024);
    peer.send_text(&large);
    peer.send_binary(b"");
    assert_eq!(next(&events), SocketEvent::Message(text(&large)));
    let empty = SocketMessage::Binary(vec![]);
    assert_eq!(next(&events), SocketEvent::Message(empty));

    peer.ping(b"are you there");
    assert_eq!(peer.recv(), Some(Incoming::Pong(b"are you there".to_vec())));

    // What was queued before the close still goes out, and nothing after it.
    assert_eq!(socket.send(text("last")), Ok(true));
    socket.close(4000, "done").unwrap();
    assert_eq!(socket.send(text("too late")), Ok(false));
    assert_eq!(peer.recv(), Some(Incoming::Message(text("last"))));
    let close = Incoming::Close(Some((4000, "done".into())));
    assert_eq!(peer.recv(), Some(close));
    peer.send_text("ignored");
    peer.close(4000, "done");
    assert_eq!(next(&events), closed(4000, "done", AfterClose::End));
    assert_eq!(peer.recv(), None);
    test.wait_until_idle();
    assert!(events.recv().is_err());
    assert!(test.server.is_quiet());
}

#[test]
fn the_server_may_close() {
    let test = Test::new();
    let (_socket, events) = test.connect(SocketRequest::new(URL));
    let mut peer = test.server.accept();
    peer.close(1012, "restart");
    assert_eq!(next(&events), open(None));
    assert_eq!(next(&events), closed(1012, "restart", AfterClose::End));
    // It gets its answer before the connection ends.
    let answer = Incoming::Close(Some((1012, String::new())));
    assert_eq!(peer.recv(), Some(answer));
    assert_eq!(peer.recv(), None);
}

#[test]
fn an_unanswered_close_ends_anyway() {
    let test = Test::new();
    let (socket, events) = test.connect(SocketRequest::new(URL));
    let mut peer = test.server.accept();
    assert_eq!(next(&events), open(None));
    socket.close(1000, "").unwrap();
    assert!(matches!(peer.recv(), Some(Incoming::Close(_))));
    let last = test.pass_until(100, || events.try_recv().ok());
    assert_eq!(last, closed(1006, "", AfterClose::End));
}

#[test]
fn refuses_what_the_host_or_the_protocol_forbids() {
    let test = Test::new();
    let kind = |request| match test.client.connect(request, Box::new(|_| ())) {
        Ok(_) => panic!("connected"),
        Err(error) => error.kind,
    };
    let header = |name: &str, value: &str| SocketRequest {
        headers: vec![(name.into(), value.into())],
        ..SocketRequest::new(URL)
    };
    for url in ["wss://other.org", "ws://example.org", "ws://localhost:1"] {
        assert_eq!(kind(SocketRequest::new(url)), SocketErrorKind::Denied);
    }
    for request in [
        SocketRequest::new("https://example.org"),
        header("Sec-WebSocket-Key", "x"),
        header("Host", "other.org"),
        header("X", "a\r\nHost: other.org"),
        header("X Y", "a"),
        SocketRequest {
            protocols: vec!["a, b".into()],
            ..SocketRequest::new(URL)
        },
        SocketRequest {
            protocols: vec!["a".into(), "a".into()],
            ..SocketRequest::new(URL)
        },
        SocketRequest {
            connect_timeout_ms: Some(0),
            ..SocketRequest::new(URL)
        },
        retries(SocketReconnect {
            min_delay_ms: 5,
            max_delay_ms: 4,
            max_attempts: None,
        }),
    ] {
        assert_eq!(kind(request), SocketErrorKind::Invalid);
    }
    assert!(test.server.is_quiet());
    assert_eq!(test.client.running(), 0);

    let (socket, _events) = test.connect(SocketRequest::new(URL));
    assert!(socket.close(1001, "").is_err());
    assert!(socket.close(1000, &"x".repeat(124)).is_err());
}

#[test]
fn failures_to_connect_say_why() {
    let test = Test::new();
    let end = closed(1006, "", AfterClose::End);

    let (_socket, events) = test.connect(SocketRequest::new(URL));
    test.server.next().refuse(401);
    assert_eq!(error(&events), SocketErrorKind::Refused(401));
    assert_eq!(next(&events), end);

    // The answer never comes.
    let (_socket, events) = test.connect(SocketRequest::new(URL));
    let _request = test.server.next();
    let event = test.pass_until(1_000, || events.try_recv().ok());
    assert!(matches!(event, SocketEvent::Error(error) if error.kind == SocketErrorKind::Timeout));
    assert_eq!(next(&events), end);

    test.server.set_network(Network::Down);
    let (_socket, events) = test.connect(SocketRequest::new(URL));
    assert_eq!(error(&events), SocketErrorKind::Network);
    assert_eq!(next(&events), end);

    // Not even the connection comes about.
    test.server.set_network(Network::Silent);
    let request = SocketRequest {
        connect_timeout_ms: Some(50),
        ..SocketRequest::new(URL)
    };
    let (_socket, events) = test.connect(request);
    let event = test.pass_until(10, || events.try_recv().ok());
    assert!(matches!(event, SocketEvent::Error(error) if error.kind == SocketErrorKind::Timeout));

    // Giving up is no error.
    let (socket, events) = test.connect(SocketRequest::new(URL));
    socket.close(4001, "never mind").unwrap();
    assert_eq!(next(&events), closed(4001, "never mind", AfterClose::End));
    test.wait_until_idle();
}

#[test]
fn a_server_that_breaks_the_rules_is_left_alone() {
    let test = Test::new();
    let request = SocketRequest {
        max_message_bytes: Some(10),
        ..retries(SocketReconnect::default())
    };
    for (bytes, kind, code) in [
        (&[0x82, 11][..], SocketErrorKind::TooLarge, 1009),
        (&[0x83, 0], SocketErrorKind::Protocol, 1002),
        (&[0x81, 1, 0xFF], SocketErrorKind::Protocol, 1007),
    ] {
        let (_socket, events) = test.connect(request.clone());
        let mut peer = test.server.accept();
        peer.send_text("1234567890");
        peer.send_raw(bytes);
        assert_eq!(next(&events), open(None));
        assert_eq!(next(&events), SocketEvent::Message(text("1234567890")));
        assert_eq!(error(&events), kind);
        // The same would happen again, so there is no reconnect.
        assert_eq!(next(&events), closed(code, "", AfterClose::End));
        let answer = Incoming::Close(Some((code, String::new())));
        assert_eq!(peer.recv(), Some(answer));
        assert_eq!(peer.recv(), None);
    }
}

#[test]
fn a_quiet_connection_is_checked_and_a_dead_one_ends() {
    let test = Test::new();
    // The pause between pings is shorter than the wait for an answer.
    let (_socket, events) = test.connect(SocketRequest {
        ping_interval_ms: Some(1_000),
        ..SocketRequest::new(URL)
    });
    let mut peer = test.server.accept();
    assert_eq!(next(&events), open(None));
    for _ in 0..3 {
        let ping = std::thread::scope(|scope| {
            let (send, ping) = mpsc::channel();
            let peer = &mut peer;
            scope.spawn(move || send.send(peer.recv()));
            // The first seconds may pass before the socket waits for the network, and don't count.
            (0..9).find_map(|_| {
                test.pass(1_000);
                ping.recv_timeout(Duration::from_millis(200)).ok()
            })
        });
        assert_eq!(ping, Some(Some(Incoming::Ping(vec![]))));
        peer.pong(b"");
        peer.send_text("here");
        assert_eq!(next(&events), SocketEvent::Message(text("here")));
    }
    let event = test.pass_until(500, || events.try_recv().ok());
    assert!(matches!(event, SocketEvent::Error(error) if error.kind == SocketErrorKind::Timeout));
    assert_eq!(next(&events), closed(1006, "", AfterClose::End));
}

#[test]
fn reconnects_wait_longer_each_time_and_can_give_up() {
    let test = Test::new();
    test.server.set_network(Network::Down);
    let (_socket, events) = test.connect(retries(SocketReconnect {
        min_delay_ms: 1_000,
        max_delay_ms: 3_000,
        max_attempts: Some(3),
    }));
    for longest in [1_000, 2_000, 3_000] {
        assert_eq!(error(&events), SocketErrorKind::Network);
        let SocketEvent::Closed { next, .. } = next(&events) else {
            panic!("not closed");
        };
        let AfterClose::Retry { in_ms } = next else {
            panic!("no retry");
        };
        assert!((longest / 2..=longest).contains(&in_ms), "{in_ms}");
        test.pass(in_ms - 1);
        std::thread::yield_now();
        assert!(events.try_recv().is_err());
        test.pass(1);
    }
    assert_eq!(error(&events), SocketErrorKind::Network);
    assert_eq!(next(&events), closed(1006, "", AfterClose::End));
}

#[test]
fn a_lost_connection_comes_back_without_old_messages() {
    let test = Test::new();
    let (socket, events) = test.connect(retries(SocketReconnect::default()));
    let peer = test.server.accept();
    assert_eq!(next(&events), open(None));
    peer.disconnect();
    assert_eq!(error(&events), SocketErrorKind::Network);
    assert!(matches!(
        next(&events),
        SocketEvent::Closed {
            next: AfterClose::Retry { .. },
            ..
        }
    ));
    assert_eq!(socket.send(text("nobody hears this")), Ok(false));
    test.pass(1_000);
    let mut peer = test.server.accept();
    assert_eq!(next(&events), open(None));
    assert_eq!(socket.send(text("hello again")), Ok(true));
    assert_eq!(peer.recv(), Some(Incoming::Message(text("hello again"))));

    // A close while it waits for the next attempt ends it.
    peer.disconnect();
    assert_eq!(error(&events), SocketErrorKind::Network);
    assert!(matches!(next(&events), SocketEvent::Closed { .. }));
    socket.close(1000, "enough").unwrap();
    assert_eq!(next(&events), closed(1000, "enough", AfterClose::End));
    test.wait_until_idle();
}

#[test]
fn a_paused_socket_has_no_connection() {
    let test = Test::new();
    let (socket, events) = test.connect(SocketRequest {
        paused: true,
        ..SocketRequest::new(URL)
    });
    test.pass(100_000);
    std::thread::yield_now();
    assert!(test.server.is_quiet());
    // Even without `reconnect`: the pause was the app's own wish.
    for _ in 0..2 {
        socket.resume();
        let mut peer = test.server.accept();
        assert_eq!(next(&events), open(None));
        socket.pause();
        let goodbye = Incoming::Close(Some((1001, String::new())));
        assert_eq!(peer.recv(), Some(goodbye));
        peer.close(1001, "");
        assert_eq!(
            next(&events),
            closed(1001, "paused", AfterClose::WhenResumed)
        );
        assert_eq!(socket.send(text("paused")), Ok(false));
        assert!(test.server.is_quiet());
    }
}

#[test]
fn dropping_a_socket_closes_it_in_every_state() {
    let test = Test::with(|builder| builder.max_sockets(2));
    let (socket, events) = test.connect(SocketRequest::new(URL));
    let mut peer = test.server.accept();
    assert_eq!(next(&events), open(None));
    drop(socket);
    assert!(matches!(peer.recv(), Some(Incoming::Close(_))));
    peer.close(1001, "");
    assert_eq!(peer.recv(), None);
    test.wait_until_idle();
    assert!(events.recv().is_err(), "no event after the drop");

    let (paused, _events) = test.connect(SocketRequest {
        paused: true,
        ..SocketRequest::new(URL)
    });
    let (connecting, _events) = test.connect(SocketRequest::new(URL));
    let refused = test
        .client
        .connect(SocketRequest::new(URL), Box::new(|_| ()));
    assert_eq!(refused.err().unwrap().kind, SocketErrorKind::Limit);
    drop((paused, connecting));
    test.wait_until_idle();

    test.server.set_network(Network::Down);
    let (waiting, events) = test.connect(retries(SocketReconnect::default()));
    assert_eq!(error(&events), SocketErrorKind::Network);
    drop(waiting);
    test.wait_until_idle();
}

#[test]
fn a_slow_listener_slows_the_server_and_too_much_to_send_is_refused() {
    let test = Test::with(|builder| builder.max_send_bytes(1_000));
    let (go, wait) = mpsc::channel::<()>();
    let (busy, started) = mpsc::channel();
    let (send, events) = mpsc::channel();
    let deliver = Box::new(move |event| {
        busy.send(()).ok();
        wait.recv().ok();
        send.send(event).ok();
    });
    let socket = test
        .client
        .connect(SocketRequest::new(URL), deliver)
        .unwrap();
    let peer = test.server.accept();
    peer.send_text("one");
    started.recv().unwrap();
    // The listener is busy, which is no reason to think that the server is gone.
    for _ in 0..100 {
        test.pass(10_000);
        std::thread::yield_now();
    }
    assert!(events.try_recv().is_err());
    drop(go);
    assert_eq!(next(&events), open(None));
    assert_eq!(next(&events), SocketEvent::Message(text("one")));

    let large = text(&"x".repeat(1_001));
    let refused = socket.send(large).unwrap_err();
    assert_eq!(refused.kind, SocketErrorKind::Limit);
}

#[test]
fn a_panicking_listener_leaves_nothing_behind() {
    let test = Test::new();
    let deliver = Box::new(|_| panic!("on purpose"));
    let socket = test
        .client
        .connect(SocketRequest::new(URL), deliver)
        .unwrap();
    let mut peer = test.server.accept();
    assert_eq!(peer.recv(), None);
    test.wait_until_idle();
    assert_eq!(socket.send(text("x")), Ok(false));
}
