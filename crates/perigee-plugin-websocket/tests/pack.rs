//! `@perigee/websocket` from a real pack.
#![forbid(unsafe_code)]

use perigee_builtins::{BundledAssets, Components, components::components};
use perigee_core::*;
use perigee_luau::LuauFactory;
use perigee_pack::{PackSource, bundle};
use perigee_plugin_websocket::WebSocketPlugin;
use perigee_plugin_websocket::testing::{FakePeer, FakeServer, Incoming, Network};
use perigee_sdk::{SDK_VERSION, SocketMessage};
use perigee_test::{FakeMeasurer, ManualClock};
use perigee_types::env::AppState;
use perigee_types::pack::{PackKind, PackManifest};
use perigee_types::schema::{ComponentSpec, Kind, Platform, ProviderSpec};
use perigee_types::wire::{Control, ControlKind, EnvUpdate, Target, ToEngine};
use perigee_types::{AttachmentId, Env, EnvRev, Rev, SurfaceId, Version, VersionRange};
use std::sync::{Arc, Mutex};

const PACK: &str = "@test/chat";
const DESIGN: &str = "@test/design";

/// The builtins need a control each, though the test draws none.
fn control(spec: &ComponentSpec) -> ProviderSpec {
    let variants = spec.variants.as_ref().and_then(|variants| {
        let prop = spec.props.iter().find(|prop| prop.id == variants.prop)?;
        match &prop.kind {
            Kind::Choice(names) => Some(names.clone()),
            _ => None,
        }
    });
    ProviderSpec {
        id: format!("{}.test", spec.name).into(),
        design: DESIGN.into(),
        component: spec.name.clone(),
        fingerprint: spec.fingerprint,
        behaviors: spec.behaviors.clone(),
        variants: variants.unwrap_or_default(),
    }
}

#[derive(Default)]
struct Host(Mutex<Vec<MountEvent>>);

impl Observer for Host {
    fn notify(&self, _: MountId, event: MountEvent) {
        self.0.lock().unwrap().push(event);
    }
}

impl BatchSink for Host {
    fn deliver(&self, _: Target, _: Vec<u8>) -> Result<(), SinkError> {
        Ok(())
    }
}

/// A screen whose only way to speak is a socket. `tell` sends a line over a second one.
struct App {
    engine: Manual,
    host: Arc<Host>,
    server: FakeServer,
    plugin: WebSocketPlugin,
    clock: Arc<ManualClock>,
    mount: MountId,
    target: Target,
    env_rev: u64,
    log: FakePeer,
}

impl App {
    fn start(body: &str) -> Self {
        Self::with_grants(body, &["websocket.connect"])
    }

    fn with_grants(body: &str, grants: &[&str]) -> Self {
        let source = format!(
            r#"--!strict
local ui = require("@perigee/std")
local websocket = require("@perigee/websocket")
type Event = websocket.EventsResult
return function()
    local log = websocket.connect({{ url = "wss://log.example.org" }})
    local lines: {{ string }} = {{}}
    local ready = false
    websocket.events({{ socket = log }}, function(event)
        if event.type == "open" then
            ready = true
            for _, line in lines do websocket.send({{ socket = log, text = line }}) end
        end
    end)
    local function tell(line: string)
        if ready then websocket.send({{ socket = log, text = line }}) else table.insert(lines, line) end
    end
    local function code(run: () -> ()): string
        local ok, fault = pcall(run)
        return if ok then "ok" else (fault :: any).code
    end
    local function show(event: Event): string
        local size = if event.data then buffer.len(event.data) else nil
        local parts: {{ any }} = {{ event.type, event.text or size, event.error, event.status, event.code, event.reason }}
        local out = {{}}
        for n = 1, 6 do if parts[n] ~= nil then table.insert(out, tostring(parts[n])) end end
        return table.concat(out, " ")
    end
    local shown, set_shown = ui.signal(true)
    {body}
end"#
        );
        let one = VersionRange::compatible(Version::new(1, 0));
        let manifest = PackManifest {
            id: PACK.into(),
            version: Version::new(1, 0),
            kind: PackKind::Code,
            entry: Some("main.luau".into()),
            api: "0.1..1.0".parse().unwrap(),
            sdk: VersionRange::compatible(SDK_VERSION),
            std: "0.1..1.0".parse().unwrap(),
            components: Default::default(),
            platform_components: Default::default(),
            optional_components: Default::default(),
            modules: [("@perigee/websocket".into(), one)].into(),
            optional: Default::default(),
            grants: vec!["websocket.connect".into()],
            codegen: Default::default(),
            files: vec![],
        };
        let files = vec![("main.luau".into(), source.into_bytes())];
        let bytes = bundle(PACK, vec![PackSource { manifest, files }]).encode();
        let host = Arc::new(Host::default());
        let server = FakeServer::new();
        let clock = Arc::new(ManualClock::new());
        let plugin = WebSocketPlugin::builder(Arc::new(server.clone()), clock.clone())
            .allow_host("*.example.org")
            .build();
        let mut engine = EngineBuilder::new(EngineConfig {
            admission: Admission::new(Limits::default()).unwrap(),
            platform: Platform::Android,
            renderer: Some(Renderer {
                controls: components().iter().map(control).collect(),
                design: Some(DESIGN.into()),
                overrides: Default::default(),
            }),
            debug: false,
        })
        .grant_policy(GrantPolicy::deny_all().allow(PACK, ["websocket.connect"]))
        .vm_factory(LuauFactory::new())
        .text_port(Arc::new(FakeMeasurer::default()))
        .batch_sink(host.clone())
        .observer(host.clone())
        .clock(clock.clone())
        .plugin(Components)
        .plugin(BundledAssets::new(bytes))
        .plugin(plugin.clone())
        .provider("@perigee/bundled")
        .build()
        .unwrap()
        .manual();
        let bundle = engine.handle.load_bundle(&Default::default()).unwrap();
        let request = MountRequest {
            surface: SurfaceId(1),
            kind: MountKind::Ui,
            bundle,
            env: Env::default(),
            input: None,
        };
        let grants = GrantSet::try_from_iter(grants.iter().copied()).unwrap();
        let mount = engine.handle.mount_with_grants(request, grants).unwrap();
        engine.settle();
        let failed: Vec<_> = (host.0.lock().unwrap().iter())
            .filter(|event| !matches!(event, MountEvent::Started))
            .cloned()
            .collect();
        assert!(failed.is_empty(), "{failed:?}");
        let request = server.next_to("log.example.org");
        let mut app = Self {
            engine,
            host,
            server,
            plugin,
            clock,
            mount,
            target: Target {
                surface: mount.surface,
                mount_gen: mount.mount_gen,
                attachment: AttachmentId(1),
            },
            env_rev: 0,
            log: request.accept(None),
        };
        app.control(ControlKind::Attach);
        app
    }

    fn control(&mut self, kind: ControlKind) {
        let control = Control {
            target: self.target,
            kind,
            seen: Rev(0),
        };
        self.engine.handle.send(ToEngine::Control(control)).unwrap();
        self.engine.settle();
    }

    fn unmount(&mut self) {
        self.engine.handle.dispose(self.mount).unwrap();
        self.engine.settle();
    }

    fn set_app_state(&mut self, app_state: AppState) {
        self.env_rev += 1;
        let env = Env {
            app_state,
            ..Env::default()
        };
        let update = EnvUpdate {
            target: self.target,
            env_rev: EnvRev(self.env_rev),
            env,
        };
        self.engine.handle.send(ToEngine::Env(update)).unwrap();
        self.engine.settle();
    }

    /// Keeps the engine running while the server's side waits for something.
    fn during<T: Send>(&mut self, wait: impl FnOnce(&FakeServer, &mut FakePeer) -> T + Send) -> T {
        let (server, log) = (&self.server, &mut self.log);
        let engine = &mut self.engine;
        std::thread::scope(|scope| {
            let waiting = scope.spawn(|| wait(server, log));
            while !waiting.is_finished() {
                engine.settle();
                std::thread::yield_now();
            }
            waiting.join().unwrap()
        })
    }

    #[track_caller]
    fn hears(&mut self, expected: &[&str]) {
        for expected in expected {
            let line = self.during(|_, log| log.recv());
            let expected = Incoming::Message(SocketMessage::Text((*expected).into()));
            assert_eq!(line, Some(expected), "{:?}", self.host.0.lock().unwrap());
        }
    }

    fn accept(&mut self) -> FakePeer {
        self.during(|server, _| server.next_to("chat.example.org").accept(None))
    }

    fn wait_until_running(&mut self, sockets: usize) {
        for _ in 0..100_000 {
            self.engine.settle();
            if self.plugin.client().running() == sockets {
                return;
            }
            std::thread::yield_now();
        }
        panic!("{} sockets", self.plugin.client().running());
    }
}

fn message(incoming: Option<Incoming>) -> SocketMessage {
    match incoming {
        Some(Incoming::Message(message)) => message,
        other => panic!("{other:?} instead of a message"),
    }
}

const EMPTY: &str =
    r#"return ui.Show({ when = function() return false end, render = function() error("") end })"#;

#[test]
fn a_pack_talks_to_a_server() {
    let mut app = App::start(&format!(
        r#"
    local socket = websocket.connect({{
        url = "wss://chat.example.org/room",
        protocols = {{ "chat" }},
        headers = {{ Authorization = "Bearer x" }},
    }})
    socket:events(function(event)
        tell(show(event))
        if event.type == "open" then
            tell(event.protocol or "none")
            tell(tostring(socket:send({{ text = "hello" }})))
            socket:send({{ data = buffer.fromstring("\0\1") }})
        elseif event.text == "bye" then
            tell(tostring(socket:close({{ code = 4000, reason = "bye" }})))
        elseif event.type == "closed" then
            tell(tostring(event.will_reconnect))
            tell(tostring(socket:send({{ text = "late" }})))
        end
    end)
    {EMPTY}"#
    ));
    let request = app.during(|server, _| server.next_to("chat.example.org"));
    assert_eq!(request.header("authorization"), Some("Bearer x"));
    let mut peer = request.accept(Some("chat"));
    app.hears(&["open", "chat", "true"]);
    assert_eq!(message(peer.recv()), SocketMessage::Text("hello".into()));
    assert_eq!(message(peer.recv()), SocketMessage::Binary(vec![0, 1]));

    // Convex sends pages of this size. They must arrive whole, in order and one after the other.
    let large = vec![7; 3 * 1024 * 1024];
    for _ in 0..5 {
        peer.send_binary(&large);
        peer.send_text("next");
    }
    for _ in 0..5 {
        app.hears(&["message 3145728", "message next"]);
    }
    peer.send_text("bye");
    app.hears(&["message bye", "true"]);
    let close = Incoming::Close(Some((4000, "bye".into())));
    assert_eq!(peer.recv(), Some(close));
    peer.close(4000, "bye");
    app.hears(&["closed 4000 bye", "false", "false"]);
    app.wait_until_running(1);
}

#[test]
fn many_small_messages_never_overflow_the_queue() {
    let mut app = App::start(&format!(
        r#"
    local socket = websocket.connect({{ url = "wss://chat.example.org" }})
    local expected = 0
    websocket.events({{ socket = socket }}, function(event)
        if event.type ~= "message" then return end
        if event.text ~= tostring(expected) then error("out of order") end
        expected += 1
        if expected == 5000 then tell("all") end
    end)
    {EMPTY}"#
    ));
    let peer = app.accept();
    for n in 0..5_000 {
        peer.send_text(&n.to_string());
    }
    app.hears(&["all"]);
}

#[test]
fn errors_come_before_closed() {
    let mut app = App::start(&format!(
        r#"
    for _, path in {{ "a", "b" }} do
        local socket = websocket.connect({{ url = "wss://chat.example.org/" .. path, max_message_bytes = 10 }})
        websocket.events({{ socket = socket }}, function(event) tell(show(event)) end)
    end
    {EMPTY}"#
    ));
    app.during(|server, _| server.next_to("chat.example.org"))
        .refuse(403);
    app.hears(&["error refused 403", "closed 1006 "]);
    let peer = app.accept();
    peer.send_text("12345678901");
    app.hears(&["open", "error too_large", "closed 1009 "]);
}

#[test]
fn wrong_calls_raise() {
    let mut app = App::start(&format!(
        r#"
    local function connect(url: string) return function() websocket.connect({{ url = url }}) end end
    tell(code(connect("wss://example.com")))
    tell(code(connect("ws://localhost:3210")))
    tell(code(connect("nonsense")))
    tell(code(function() websocket.connect({{ url = "wss://chat.example.org", max_message_bytes = -1 }}) end))
    local socket = websocket.connect({{ url = "wss://chat.example.org" }})
    local events = websocket.events({{ socket = socket }}, function() end)
    tell(code(function() websocket.events({{ socket = socket }}, function() end) end))
    tell(code(function() websocket.send({{ socket = socket }}) end))
    tell(code(function() websocket.close({{ socket = socket, code = 1006 }}) end))
    tell(tostring(websocket.send({{ socket = socket, text = "not open" }})))
    {EMPTY}"#
    ));
    app.hears(&[
        "denied",
        "denied",
        "invalid_argument",
        "invalid_argument",
        "invalid_argument",
        "invalid_argument",
        "invalid_argument",
        "false",
    ]);
}

#[test]
fn a_socket_ends_with_its_scope() {
    let mut app = App::start(
        r#"
    ui.spawn(function()
        ui.await(ui.sleep(1000))
        set_shown(false)
    end)
    return ui.Show({
        when = shown,
        render = function()
            local socket = websocket.connect({ url = "wss://chat.example.org", reconnect = {} })
            websocket.events({ socket = socket }, function(event) tell(show(event)) end)
            return ui.Show({ when = function() return false end, render = function() error("") end })
        end,
    })"#,
    );
    let mut peer = app.accept();
    app.hears(&["open"]);
    app.clock.advance(1_000);
    let goodbye = app.during(|_, _| peer.recv());
    assert_eq!(goodbye, Some(Incoming::Close(Some((1001, String::new())))));
    peer.close(1001, "");
    app.wait_until_running(1);

    // And all of them with the screen.
    app.unmount();
    assert!(matches!(app.log.recv(), Some(Incoming::Close(_))));
    app.log.close(1001, "");
    app.wait_until_running(0);
    assert!(app.server.is_quiet());
}

#[test]
fn a_socket_nobody_listens_to_ends_too() {
    let mut app = App::start(&format!(
        r#"
    websocket.connect({{ url = "wss://chat.example.org" }})
    {EMPTY}"#
    ));
    let mut peer = app.accept();
    peer.send_text("unheard");
    app.unmount();
    // Whether it has read the server's answer by now or not.
    peer.close(1001, "");
    while peer.recv().is_some() {}
    app.log.close(1000, "");
    app.wait_until_running(0);
}

#[test]
fn a_socket_can_rest_in_the_background() {
    let mut app = App::start(&format!(
        r#"
    local socket = websocket.connect({{ url = "wss://chat.example.org", pause_in_background = true }})
    websocket.events({{ socket = socket }}, function(event)
        tell(show(event))
        if event.type == "closed" then tell(`{{event.will_reconnect}} {{event.retry_in_ms}}`) end
    end)
    {EMPTY}"#
    ));
    for _ in 0..2 {
        let mut peer = app.accept();
        app.hears(&["open"]);
        app.set_app_state(AppState::Background);
        assert!(matches!(peer.recv(), Some(Incoming::Close(_))));
        peer.close(1001, "");
        // The other socket stays open, or this wouldn't arrive.
        app.hears(&["closed 1001 paused", "true nil"]);
        assert!(app.server.is_quiet());
        app.set_app_state(AppState::Active);
    }
    app.accept();
    app.hears(&["open"]);
}

#[test]
fn reconnects_tell_when_they_come() {
    let mut app = App::start(&format!(
        r#"
    local socket = websocket.connect({{
        url = "wss://chat.example.org",
        reconnect = {{ min_delay_ms = 100, max_delay_ms = 100, max_attempts = 1 }},
    }})
    websocket.events({{ socket = socket }}, function(event)
        tell(show(event))
        if event.type == "closed" then
            local delay = event.retry_in_ms
            tell(if delay then tostring(delay >= 50 and delay <= 100) else "over")
        end
    end)
    {EMPTY}"#
    ));
    app.accept().disconnect();
    app.hears(&["open", "error network", "closed 1006 ", "true"]);
    app.server.set_network(Network::Down);
    app.clock.advance(100);
    app.plugin.client().time_changed();
    app.hears(&["error network", "closed 1006 ", "over"]);
}
