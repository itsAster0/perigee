#![forbid(unsafe_code)]
#[path = "../../../tests/native-host/headless.rs"]
mod host;
use perigee_core::Manual;
use perigee_plugin_notifications::{
    MAX_EVENTS, NotificationsPlugin,
    testing::{FakeNotifications, Tap},
};
use std::sync::Arc;

fn start(fake: &Arc<FakeNotifications>, body: &str, allowed: bool) -> Manual {
    let source = format!(
        r#"--!strict
local ui = require("@perigee/std")
local n = require("@perigee/notifications")
local function say(id: string, body: string)
    assert(ui.await(n.post({{ id = id, channel = "news", title = "Said", body = body }})))
end
return function()
    {body}
    return ui.Show({{ when = function() return false end, render = function() error("unreachable") end }})
end"#
    );
    let plugin = NotificationsPlugin::new(fake.clone());
    host::start(plugin, &source, &["notifications.use"], allowed).0
}

fn settle(engine: &mut Manual, done: impl Fn() -> bool) {
    for _ in 0..200_000 {
        engine.settle();
        if done() || engine.handle.usage().headless_contexts.used == 0 {
            break;
        }
        std::thread::yield_now();
    }
    assert!(done(), "the pack stopped early");
}

fn said(fake: &FakeNotifications, id: &str) -> Option<String> {
    fake.shown(id).map(|notice| notice.body)
}

#[test]
fn renderer_free_post_requires_grant_and_prompt_requires_ui() {
    let body = r#"ui.spawn(function()
        local ok, err = pcall(function() ui.await(n.request()) end)
        assert(not ok and err.code == "unavailable")
        assert(ui.await(n.status()) == "granted")
        assert(ui.await(n.channel({id="news",name="News"})))
        assert(ui.await(n.post({id="one",channel="news",title="Title",body="",route="inbox",params={id="1"}})))
    end)"#;
    let fake = Arc::new(FakeNotifications::new());
    settle(&mut start(&fake, body, true), || {
        fake.shown("one").is_some()
    });
    let tap = Tap {
        route: "inbox".into(),
        params: [("id".into(), "1".into())].into(),
    };
    assert_eq!(fake.tap("one"), Some(tap));
    // An omitted auto_cancel still retires the notification.
    assert_eq!(fake.tap("one"), None);

    let refused = Arc::new(FakeNotifications::new());
    let mut engine = start(&refused, body, false);
    settle(&mut engine, || true);
    assert!(refused.posted().is_empty());
}

const RICH: &str = r#"ui.spawn(function()
        assert(ui.await(n.channel({ id = "news", name = "News" })))
        assert(ui.await(n.channel({ id = "quiet", name = "Quiet", description = "Progress", silent = true })))
        local status = ui.await(n.promoted_status())
        assert(status.supported and not status.allowed)
        assert(ui.await(n.post({
            id = "sync", channel = "quiet", title = "Syncing", body = "3 of 9",
            big_text = "Three of nine files", sub_text = "Work", short_text = "3/9",
            lines = { "a.txt", "b.txt" }, countdown_to_ms = 1800000000000,
            ongoing = true, only_alert_once = true, auto_cancel = false, timeout_ms = 60000,
            progress = { value = 3, segments = { 4, 5 }, points = { 4 }, promoted = true },
            route = "sync", params = { job = "7" },
            actions = {
                { id = "pause", title = "Pause", kind = "event", params = { job = "7" } },
                { id = "open", title = "Open", kind = "route", route = "job", params = { id = "7" } },
                { id = "stop", title = "Stop", kind = "event" },
            },
        })))
        local many = {}
        for at = 1, 4 do
            many[at] = { id = `a{at}`, title = "Go", kind = "event" :: "event" }
        end
        local ok, err = pcall(function()
            ui.await(n.post({ id = "many", channel = "news", title = "Many", body = "", actions = many }))
        end)
        assert(not ok and err.code == "invalid_argument")
        say("done", "yes")
    end)"#;

#[test]
fn rich_posts_reach_the_host() {
    let fake = Arc::new(FakeNotifications::new());
    fake.set_promoted_status(true, false);
    settle(&mut start(&fake, RICH, true), || {
        fake.shown("done").is_some()
    });
    let quiet = fake.channel_named("quiet").unwrap();
    assert_eq!(quiet.description.as_deref(), Some("Progress"));
    assert_eq!(quiet.silent, Some(true));
    assert_eq!(fake.channel_named("news").unwrap().silent, None);

    let notice = fake.shown("sync").unwrap();
    assert_eq!(notice.big_text.as_deref(), Some("Three of nine files"));
    assert_eq!(notice.lines.as_ref().unwrap().len(), 2);
    assert_eq!(notice.short_text.as_deref(), Some("3/9"));
    assert_eq!(notice.countdown_to_ms, Some(1_800_000_000_000.0));
    assert_eq!(
        (notice.ongoing, notice.auto_cancel),
        (Some(true), Some(false))
    );
    let progress = notice.progress.as_ref().unwrap();
    assert_eq!((progress.bar_max(), progress.promoted), (9.0, Some(true)));
    assert!(fake.shown("many").is_none());

    // It stays on screen, so both the body and its button can be tapped again.
    for _ in 0..2 {
        assert_eq!(fake.tap("sync").unwrap().route, "sync");
        assert_eq!(fake.tap_action("sync", "open").unwrap().route, "job");
    }
    // Each kind of button does only its own job.
    assert_eq!(fake.tap_action("sync", "pause"), None);
    assert!(!fake.press("sync", "open"));
    assert_eq!(fake.pending_events(), 0);
}

#[test]
fn presses_outlive_the_app_and_drain_once() {
    let fake = Arc::new(FakeNotifications::new());
    fake.set_promoted_status(true, false);
    let mut first = start(&fake, RICH, true);
    settle(&mut first, || fake.shown("done").is_some());
    drop(first);

    fake.set_clock_ms(42.0);
    assert!(fake.press("sync", "pause") && fake.press("sync", "stop"));
    let mut second = start(
        &fake,
        r#"ui.spawn(function()
        local events = ui.await(n.drain_events())
        assert(#events == 2 and events[1].id == "sync" and events[2].action == "stop")
        assert(events[1].params.job == "7" and next(events[2].params) == nil)
        assert(events[1].at_ms == 42)
        assert(#ui.await(n.drain_events()) == 0)
        say("drained", events[1].action)
    end)"#,
        true,
    );
    settle(&mut second, || fake.shown("drained").is_some());
    assert_eq!(said(&fake, "drained").as_deref(), Some("pause"));
    assert_eq!(fake.pending_events(), 0);
}

const WATCH: &str = r#"local total = 0
    n.watch_events(function(signal)
        assert(signal.pending > 0)
        ui.spawn(function()
            for _, event in ui.await(n.drain_events()) do
                total += 1
                say("seen", `{event.action} {total}`)
            end
        end)
    end)
    ui.spawn(function() say("ready", "") end)"#;

#[test]
fn an_open_app_wakes_for_waiting_and_new_presses() {
    let fake = Arc::new(FakeNotifications::new());
    fake.set_promoted_status(true, false);
    settle(&mut start(&fake, RICH, true), || {
        fake.shown("done").is_some()
    });
    // This one waits for the stream to open.
    assert!(fake.press("sync", "pause"));
    let mut engine = start(&fake, WATCH, true);
    settle(&mut engine, || {
        said(&fake, "seen").as_deref() == Some("pause 1")
    });
    assert!(fake.press("sync", "stop"));
    settle(&mut engine, || {
        said(&fake, "seen").as_deref() == Some("stop 2")
    });
    assert!(fake.press("sync", "pause") && fake.press("sync", "stop"));
    settle(&mut engine, || {
        said(&fake, "seen").as_deref() == Some("stop 4")
    });
    assert_eq!(fake.pending_events(), 0);

    // A closed app leaves nothing behind that could swallow a press.
    drop(engine);
    assert!(fake.press("sync", "pause"));
    assert_eq!(fake.pending_events(), 1);
}

#[test]
fn a_full_store_keeps_the_newest_presses_and_fits_one_drain() {
    let fake = Arc::new(FakeNotifications::new());
    let mut first = start(
        &fake,
        r#"ui.spawn(function()
        assert(ui.await(n.channel({ id = "news", name = "News" })))
        local params: { [string]: string } = {}
        for at = 1, 4 do
            params[`p{at}`] = string.rep("x", 250)
        end
        assert(ui.await(n.post({
            id = string.rep("i", 64), channel = "news", title = "Full", body = "",
            actions = { { id = string.rep("a", 64), title = "Go", kind = "event", params = params } },
        })))
    end)"#,
        true,
    );
    let id = "i".repeat(64);
    settle(&mut first, || fake.shown(&id).is_some());
    for at in 0..MAX_EVENTS + 5 {
        fake.set_clock_ms(at as f64);
        assert!(fake.press(&id, &"a".repeat(64)));
    }
    let mut second = start(
        &fake,
        r#"ui.spawn(function()
        local events = ui.await(n.drain_events())
        say("count", `{#events} from {events[1].at_ms}`)
    end)"#,
        true,
    );
    settle(&mut second, || fake.shown("count").is_some());
    assert_eq!(said(&fake, "count"), Some(format!("{MAX_EVENTS} from 5")));
}
