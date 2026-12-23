//! Push messages and taps, from an app with a screen and from a job.
#![forbid(unsafe_code)]
#[path = "../../../tests/native-host/headless.rs"]
mod host;

use perigee_builtins::{BundledAssets, Components, components::components};
use perigee_core::*;
use perigee_luau::LuauFactory;
use perigee_pack::{PackSource, bundle};
use perigee_plugin_notifications::modules::notifications::{
    DrainMessagesResultItem, WatchOpenedResult, WatchOpenedResultSource,
};
use perigee_plugin_notifications::testing::{Arrival, FakeNotifications, FakePush};
use perigee_plugin_notifications::{MAX_MESSAGES, NotificationsPlugin, PushService, PushToken};
use perigee_sdk::SDK_VERSION;
use perigee_test::{FakeMeasurer, ManualClock};
use perigee_types::pack::{PackKind, PackManifest};
use perigee_types::schema::{ComponentSpec, Kind, Platform, ProviderSpec};
use perigee_types::wire::Target;
use perigee_types::{Env, SurfaceId, Version, VersionRange};
use std::sync::{Arc, Mutex};

const PACK: &str = "@test/app";
const DESIGN: &str = "@test/design";
const GRANT: &str = "notifications.use";

fn source(body: &str) -> String {
    format!(
        r#"--!strict
local ui = require("@perigee/std")
local n = require("@perigee/notifications")
local function say(id: string, body: string)
    assert(ui.await(n.post({{ id = id, channel = "news", title = "Said", body = body }})))
end
return function()
    ui.spawn(function() ui.await(n.channel({{ id = "news", name = "News" }})) end)
    {body}
    return ui.Show({{ when = function() return false end, render = function() error("unreachable") end }})
end"#
    )
}

fn plugin(notes: &Arc<FakeNotifications>, push: &Arc<FakePush>) -> NotificationsPlugin {
    NotificationsPlugin::new(notes.clone()).with_push(push.clone())
}

fn job(notes: &Arc<FakeNotifications>, push: &Arc<FakePush>, body: &str) -> Manual {
    host::start(plugin(notes, push), &source(body), &[GRANT], true).0
}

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
struct Screen(Mutex<Vec<MountEvent>>);

impl Observer for Screen {
    fn notify(&self, _: MountId, event: MountEvent) {
        self.0.lock().unwrap().push(event);
    }
}

impl BatchSink for Screen {
    fn deliver(&self, _: Target, _: Vec<u8>) -> Result<(), SinkError> {
        Ok(())
    }
}

fn app(notes: &Arc<FakeNotifications>, push: &Arc<FakePush>, body: &str) -> Manual {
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
        modules: [("@perigee/notifications".into(), one)].into(),
        optional: Default::default(),
        grants: vec![GRANT.into()],
        codegen: Default::default(),
        files: vec![],
    };
    let files = vec![("main.luau".into(), source(body).into_bytes())];
    let screen = Arc::new(Screen::default());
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
    .grant_policy(GrantPolicy::deny_all().allow(PACK, [GRANT]))
    .vm_factory(LuauFactory::new())
    .text_port(Arc::new(FakeMeasurer::default()))
    .batch_sink(screen.clone())
    .observer(screen.clone())
    .clock(Arc::new(ManualClock::new()))
    .plugin(Components)
    .plugin(BundledAssets::new(
        bundle(PACK, vec![PackSource { manifest, files }]).encode(),
    ))
    .plugin(plugin(notes, push))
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
    let grants = GrantSet::try_from_iter([GRANT]).unwrap();
    engine.handle.mount_with_grants(request, grants).unwrap();
    engine.settle();
    let events = screen.0.lock().unwrap();
    assert!(
        events.iter().all(|e| matches!(e, MountEvent::Started)),
        "{events:?}"
    );
    drop(events);
    engine
}

/// Waits until the script said `expected` under this ID.
#[track_caller]
fn hears(engine: &mut Manual, notes: &FakeNotifications, id: &str, expected: &str) {
    let said = || notes.shown(id).map(|notice| notice.body);
    for _ in 0..200_000 {
        engine.settle();
        if said().as_deref() == Some(expected) {
            return;
        }
        std::thread::yield_now();
    }
    panic!("heard {:?}, not {expected}. {}", said(), host_failure());
}

fn host_failure() -> String {
    host::FAILURE.with_borrow(Clone::clone)
}

fn fcm(token: &str) -> PushToken {
    PushToken {
        token: token.into(),
        service: PushService::Fcm,
    }
}

fn message(id: &str, topic: &str) -> DrainMessagesResultItem {
    DrainMessagesResultItem {
        id: id.into(),
        title: None,
        body: None,
        data: [("topic".into(), topic.into())].into(),
        at_ms: 7.0,
    }
}

const TOKENS: &str = r#"n.watch_token(function(now)
        ui.spawn(function() say("watched", `{now.service} {now.token}`) end)
    end)
    ui.spawn(function()
        local ok, result: any = pcall(function() return ui.await(n.token()) end)
        say("token", if not ok then result.code elseif result then `{result.service} {result.token}` else "off")
    end)"#;

#[test]
fn a_token_arrives_and_changes() {
    let (notes, push) = (
        Arc::new(FakeNotifications::new()),
        Arc::new(FakePush::new()),
    );
    push.set_token(fcm("one"));
    let mut engine = app(&notes, &push, TOKENS);
    hears(&mut engine, &notes, "token", "fcm one");
    hears(&mut engine, &notes, "watched", "fcm one");
    push.set_token(PushToken {
        token: "two".into(),
        service: PushService::Apns,
    });
    hears(&mut engine, &notes, "watched", "apns two");
}

#[test]
fn a_failed_registration_is_no_missing_one() {
    let (notes, push) = (
        Arc::new(FakeNotifications::new()),
        Arc::new(FakePush::new()),
    );
    push.set_offline(true);
    hears(
        &mut app(&notes, &push, TOKENS),
        &notes,
        "token",
        "unavailable",
    );
}

#[test]
fn push_is_off_without_a_host_or_its_setup() {
    let body = format!(
        r#"{TOKENS}
    n.watch_messages(function() error("no message can come") end)
    ui.spawn(function() say("messages", tostring(#ui.await(n.drain_messages()))) end)"#
    );
    // No `with_push` at all.
    let notes = Arc::new(FakeNotifications::new());
    let bare = NotificationsPlugin::new(notes.clone());
    let mut engine = host::start(bare, &source(&body), &[GRANT], true).0;
    hears(&mut engine, &notes, "token", "off");
    hears(&mut engine, &notes, "messages", "0");
    assert!(notes.shown("watched").is_none());

    // The host has the module but no project.
    let notes = Arc::new(FakeNotifications::new());
    let mut engine = app(&notes, &Arc::new(FakePush::new()), &body);
    hears(&mut engine, &notes, "token", "off");
    hears(&mut engine, &notes, "messages", "0");
    assert!(notes.shown("watched").is_none());
}

const READ: &str = r#"local seen = {}
    local function read()
        for _, message in ui.await(n.drain_messages()) do
            table.insert(seen, `{message.id}:{message.data.topic}:{message.at_ms}`)
        end
        say("seen", table.concat(seen, " "))
    end"#;

#[test]
fn a_visible_app_gets_messages_and_a_job_gets_the_others() {
    let (notes, push) = (
        Arc::new(FakeNotifications::new()),
        Arc::new(FakePush::new()),
    );
    // The app is closed.
    assert_eq!(push.receive(message("a", "x")), Arrival::Job);
    let read = format!("{READ}\n    ui.spawn(read)");
    hears(&mut job(&notes, &push, &read), &notes, "seen", "a:x:7");
    assert_eq!(push.pending_messages(), 0);

    // This one waits for the app to open.
    assert_eq!(push.receive(message("b", "x")), Arrival::Job);
    let watch = format!("{READ}\n    n.watch_messages(function() ui.spawn(read) end)");
    let mut engine = app(&notes, &push, &watch);
    hears(&mut engine, &notes, "seen", "b:x:7");
    assert_eq!(push.receive(message("c", "y")), Arrival::App);
    hears(&mut engine, &notes, "seen", "b:x:7 c:y:7");

    // The app is still running, but the system may stop it at any time.
    push.set_visible(false);
    assert_eq!(push.receive(message("d", "y")), Arrival::Job);
    hears(&mut job(&notes, &push, &read), &notes, "seen", "d:y:7");
    push.set_visible(true);
    drop(engine);
    assert_eq!(push.receive(message("e", "y")), Arrival::Job);
}

#[test]
fn a_full_store_fits_one_drain() {
    let (notes, push) = (
        Arc::new(FakeNotifications::new()),
        Arc::new(FakePush::new()),
    );
    // Both services allow 4 KiB for a message.
    for at in 0..MAX_MESSAGES + 5 {
        push.receive(message(&at.to_string(), &"x".repeat(4096)));
    }
    let body = r#"ui.spawn(function()
        local messages = ui.await(n.drain_messages())
        say("count", `{#messages} from {messages[1].id}`)
    end)"#;
    let expected = format!("{MAX_MESSAGES} from 5");
    hears(&mut job(&notes, &push, body), &notes, "count", &expected);
}

const OPENED: &str = r#"n.watch_opened(function(it)
        ui.spawn(function()
            say("opened", `{it.source} {it.id} {it.action} {it.route} {it.params.id}`)
        end)
    end)"#;

#[test]
fn the_app_knows_which_notification_opened_it() {
    let (notes, push) = (
        Arc::new(FakeNotifications::new()),
        Arc::new(FakePush::new()),
    );
    let post = r#"ui.spawn(function()
        assert(ui.await(n.post({ id = "mail", channel = "news", title = "Mail", body = "", auto_cancel = false,
            route = "inbox", params = { id = "4" },
            actions = { { id = "reply", title = "Reply", kind = "route", route = "reply", params = { id = "5" } } } })))
        say("posted", "yes")
    end)"#;
    hears(&mut job(&notes, &push, post), &notes, "posted", "yes");
    // Nobody listens yet. The latest tap counts.
    notes.tap_action("mail", "reply").unwrap();
    notes.tap("mail").unwrap();
    let mut engine = app(&notes, &push, OPENED);
    hears(&mut engine, &notes, "opened", "local mail nil inbox 4");
    notes.tap_action("mail", "reply").unwrap();
    hears(&mut engine, &notes, "opened", "local mail reply reply 5");
    notes.set_opened(WatchOpenedResult {
        id: "0:1".into(),
        source: WatchOpenedResultSource::Push,
        action: None,
        route: None,
        params: Default::default(),
        at_ms: 0.0,
    });
    hears(&mut engine, &notes, "opened", "push 0:1 nil nil nil");
    drop(engine);

    // A tap opens the app once, not again at the next start.
    notes.dismiss("opened");
    let body = format!(r#"{OPENED} ui.spawn(function() say("ready", "yes") end)"#);
    let mut engine = app(&notes, &push, &body);
    hears(&mut engine, &notes, "ready", "yes");
    assert!(notes.shown("opened").is_none());
}

#[test]
fn a_job_cannot_take_a_tap() {
    let (notes, push) = (
        Arc::new(FakeNotifications::new()),
        Arc::new(FakePush::new()),
    );
    let body = r#"local ok, fault = pcall(function() n.watch_opened(function() end) end)
    ui.spawn(function() say("refused", tostring(not ok and (fault :: any).code)) end)"#;
    hears(
        &mut job(&notes, &push, body),
        &notes,
        "refused",
        "unavailable",
    );
}
