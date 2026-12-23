#![forbid(unsafe_code)]
#[path = "../../../tests/native-host/headless.rs"]
mod host;
use perigee_core::Manual;
use perigee_plugin_notifications::{
    EventSignal, MAX_EVENTS, Notifications, NotificationsPlugin, Signal,
    modules::notifications::{
        ChannelArgs, DrainEventsResult, PostArgs, PromotedStatusResult, WatchOpenedResult,
    },
    testing::{FakeNotifications, Tap},
};
use perigee_types::ModuleFault;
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

#[test]
fn a_tone_takes_the_range_that_string_find_returns() {
    let fake = Arc::new(FakeNotifications::new());
    run(
        &fake,
        r#"local title = "CS101 · Lab"
        local from, to = string.find(title, "Lab", 1, true)
        assert(from and to)
        assert(ui.await(n.post({
            id = "lab", channel = "news", title = title, body = "",
            title_tone = { from = from, to = to, tone = "danger" },
            progress = { value = 4, segments = { 4, 5 }, segment_tones = { "safe", "none" } },
        })))
        local ok, err = pcall(function()
            ui.await(n.post({
                id = "bad", channel = "news", title = title, body = "",
                title_tone = { from = 8, to = to, tone = "danger" },
            }))
        end)
        assert(not ok and err.code == "invalid_argument")"#,
    );
    let notice = fake.shown("lab").unwrap();
    let tone = notice.title_tone.unwrap();
    assert_eq!(
        &notice.title[tone.from as usize - 1..tone.to as usize],
        "Lab"
    );
}

/// Runs a script to its end. `frame` is a frame with a route, for tests that care about times only.
fn run(fake: &Arc<FakeNotifications>, script: &str) {
    let body = format!(
        r#"local function frame(id: string, from: number, to: number, title: string?)
        return {{ id = id, from_ms = from, to_ms = to, content = {{
            channel = "news", title = title or id, body = "", route = "day",
        }} }}
    end
    ui.spawn(function()
        assert(ui.await(n.channel({{ id = "news", name = "News" }})))
        {script}
        say("done", "yes")
    end)"#
    );
    fake.dismiss("done");
    settle(&mut start(fake, &body, true), || {
        fake.shown("done").is_some()
    });
    fake.dismiss("done");
}

/// Every draw of a group since the last call, as `time id title alerts`.
fn drawn(fake: &FakeNotifications) -> Vec<String> {
    (fake.take_draws().into_iter())
        .map(|draw| {
            let sound = if draw.alerts { "loud" } else { "silent" };
            format!("{} {} {} {sound}", draw.at_ms, draw.key, draw.notice.title)
        })
        .collect()
}

#[test]
fn frames_follow_the_clock_without_the_app() {
    let fake = Arc::new(FakeNotifications::new());
    fake.set_clock_ms(100.0);
    run(
        &fake,
        r#"local late = frame("late", 0, 90)
        late.expires_ms = 120
        assert(ui.await(n.schedule_frames({ group = "day", frames = {
            frame("over", 0, 100), late, frame("a", 50, 200), frame("b", 100, 150), frame("c", 300, 400),
        } })))"#,
    );
    // The app is closed by now. Overlapping frames show together, and those over never do.
    let first = [
        "100 day/a a loud",
        "100 day/b b loud",
        "100 day/late late loud",
    ];
    assert_eq!(drawn(&fake), first);
    assert_eq!(
        (fake.frames("day"), fake.next_wakeup_ms()),
        (4, Some(120.0))
    );

    fake.advance_to_ms(149.0);
    assert!(fake.shown("day/late").is_none() && fake.shown("day/b").is_some());
    fake.advance_to_ms(250.0);
    assert!(fake.shown("day/a").is_none() && fake.shown("day/b").is_none());
    assert_eq!(
        (fake.frames("day"), fake.next_wakeup_ms()),
        (1, Some(300.0))
    );
    fake.advance_to_ms(1000.0);
    assert_eq!(drawn(&fake), ["300 day/c c loud"]);
    assert!(fake.shown("day/c").is_none());
    assert_eq!((fake.frames("day"), fake.next_wakeup_ms()), (0, None));
    assert_eq!(fake.wakeups(), [120.0, 150.0, 200.0, 300.0, 400.0]);
}

#[test]
fn the_same_id_changes_in_place_and_silently() {
    let fake = Arc::new(FakeNotifications::new());
    run(
        &fake,
        r#"assert(ui.await(n.schedule_frames({ group = "day", frames = {
            frame("now", 0, 100, "one"), frame("now", 100, 200, "two"), frame("now", 150, 180, "three"),
        } })))"#,
    );
    fake.advance_to_ms(100.0);
    fake.advance_to_ms(190.0);
    let expected = [
        "0 day/now one loud",
        "100 day/now two silent",
        // The latest start wins an overlap, and the longer frame returns after it.
        "150 day/now three silent",
        "180 day/now two silent",
    ];
    assert_eq!(drawn(&fake), expected);
    run(
        &fake,
        r#"assert(ui.await(n.schedule_frames({ group = "day", frames = {
            frame("now", 100, 300, "moved"), frame("next", 300, 400),
        } })))"#,
    );
    assert_eq!(drawn(&fake), ["190 day/now moved silent"]);
    // A set without the frame on screen takes it down.
    run(
        &fake,
        r#"assert(ui.await(n.schedule_frames({ group = "day", frames = { frame("next", 300, 400) } })))"#,
    );
    assert!(fake.shown("day/now").is_none());
    assert_eq!(fake.next_wakeup_ms(), Some(300.0));
}

const TIMED: &str = r#"local function timed(id: string, from: number, to: number)
            local one = frame(id, from, to)
            return { id = one.id, from_ms = from, to_ms = to, content = {
                channel = "news", title = id, body = "", progress = { from_ms = from, to_ms = to },
            } }
        end
        assert(ui.await(n.schedule_frames({ group = "day", redraw_every_ms = 300000, frames = {
            timed("a", 0, 1000000), timed("b", 9000000, 9400000), frame("plain", 20000000, 30000000),
        } })))"#;

#[test]
fn redraws_move_the_bar_only_while_one_is_on_screen() {
    let fake = Arc::new(FakeNotifications::new());
    run(&fake, TIMED);
    fake.advance_to_ms(40_000_000.0);
    let bars: Vec<_> = (fake.take_draws().iter())
        .map(|draw| (draw.at_ms, draw.progress, draw.alerts))
        .collect();
    let expected = [
        (0.0, Some(0.0), true),
        (300_000.0, Some(30.0), false),
        (600_000.0, Some(60.0), false),
        (900_000.0, Some(90.0), false),
        (9_000_000.0, Some(0.0), true),
        (9_300_000.0, Some(75.0), false),
        (20_000_000.0, None, true),
    ];
    assert_eq!(bars, expected);
    let wakeups = [
        300_000.0,
        600_000.0,
        900_000.0,
        1_000_000.0,
        9_000_000.0,
        9_300_000.0,
        9_400_000.0,
        20_000_000.0,
        30_000_000.0,
    ];
    assert_eq!(fake.wakeups(), wakeups);
}

#[test]
fn a_dismissed_frame_stays_away_until_the_next_one() {
    let fake = Arc::new(FakeNotifications::new());
    run(&fake, TIMED);
    fake.advance_to_ms(300_000.0);
    fake.take_draws();
    fake.dismiss("day/a");
    fake.advance_to_ms(9_000_000.0);
    assert_eq!(drawn(&fake), ["9000000 day/b b loud"]);
    // Nothing was left to redraw.
    assert_eq!(fake.wakeups()[1..], [600_000.0, 1_000_000.0, 9_000_000.0]);
}

#[test]
fn groups_and_posts_never_touch_each_other() {
    let fake = Arc::new(FakeNotifications::new());
    run(
        &fake,
        r#"assert(ui.await(n.post({ id = "x", channel = "news", title = "Post", body = "" })))
        for _, group in { "a", "b" } do
            assert(ui.await(n.schedule_frames({ group = group, frames = {
                frame("x", 0, 100, group), frame("x", 200, 300, group),
            } })))
        end
        assert(ui.await(n.schedule_frames({ group = "a", frames = { frame("y", 0, 500) } })))"#,
    );
    assert!(fake.shown("a/x").is_none() && fake.shown("a/y").is_some());
    assert_eq!(fake.shown("b/x").unwrap().title, "b");
    run(
        &fake,
        r#"assert(ui.await(n.clear_frames({ group = "a" })))"#,
    );
    assert!(fake.shown("a/y").is_none() && fake.shown("b/x").is_some());
    assert_eq!((fake.frames("a"), fake.frames("b")), (0, 2));
    assert_eq!(fake.next_wakeup_ms(), Some(100.0));
    // Cancelling an ID retires the post. An empty set clears a group too.
    run(
        &fake,
        r#"assert(ui.await(n.cancel({ id = "x" })))
        assert(ui.await(n.clear_frames({ group = "never" })))"#,
    );
    assert!(fake.shown("x").is_none() && fake.shown("b/x").is_some());
    run(
        &fake,
        r#"assert(ui.await(n.schedule_frames({ group = "b", frames = {} })))"#,
    );
    assert!(fake.shown("b/x").is_none());
    assert_eq!(fake.next_wakeup_ms(), None);
}

#[test]
fn without_permission_frames_wait_quietly() {
    let fake = Arc::new(FakeNotifications::new());
    fake.set_permission("denied");
    let mut engine = start(
        &fake,
        r#"ui.spawn(function()
        assert(ui.await(n.channel({ id = "news", name = "News" })))
        local content = { channel = "news", title = "Later", body = "" }
        assert(not ui.await(n.schedule_frames({ group = "day", frames = {
            { id = "a", from_ms = 0, to_ms = 100, content = content },
            { id = "b", from_ms = 100, to_ms = 200, content = content },
        } })))
        local missing = { channel = "gone", title = "Never", body = "" }
        assert(not ui.await(n.schedule_frames({ group = "lost", frames = {
            { id = "a", from_ms = 0, to_ms = 100, content = missing },
        } })))
        ui.await(n.channel({ id = "end", name = "End" }))
    end)"#,
        true,
    );
    settle(&mut engine, || fake.channel_named("end").is_some());
    assert_eq!((fake.frames("day"), fake.frames("lost")), (2, 0));
    assert!(fake.shown("day/a").is_none());
    fake.set_permission("granted");
    fake.advance_to_ms(100.0);
    assert_eq!(drawn(&fake), ["100 day/b Later loud"]);
}

#[test]
fn two_hundred_rich_frames_reach_the_host_whole() {
    let fake = Arc::new(FakeNotifications::new());
    run(
        &fake,
        r#"local frames = {}
        for at = 1, 200 do
            local from, to = at * 1000, at * 1000 + 1000
            frames[at] = {
                id = "class", from_ms = from, to_ms = to, expires_ms = to,
                content = {
                    channel = "news", title = `Class {at}`, body = string.rep("b", 120),
                    big_text = string.rep("t", 300), lines = { "Room 204", "Bring the report" },
                    route = "class", params = { id = `{at}`, day = "monday" },
                    sub_text = "Timetable", short_text = `{at}m`, countdown_to_ms = to,
                    ongoing = true, only_alert_once = true, auto_cancel = false, timeout_ms = 5000,
                    progress = { from_ms = from, to_ms = to, segments = { 40, 60 }, points = { 40 }, promoted = true },
                    actions = {
                        { id = "open", title = "Open", kind = "route" :: "route", route = "class", params = { id = `{at}` } },
                        { id = "mute", title = "Mute", kind = "event" :: "event", params = { id = `{at}` } },
                    },
                },
            }
        end
        assert(ui.await(n.schedule_frames({ group = "day", frames = frames, redraw_every_ms = 60000 })))"#,
    );
    assert_eq!(fake.frames("day"), 200);
    fake.advance_to_ms(200_500.0);
    assert_eq!(fake.take_draws().len(), 200);
    let notice = fake.shown("day/class").unwrap();
    assert_eq!(notice.title, "Class 200");
    assert_eq!(notice.big_text.unwrap().len(), 300);
    assert_eq!(notice.progress.unwrap().segments, Some(vec![40.0, 60.0]));
    // Buttons and taps work as they do on a post. The stored press names the frame.
    assert_eq!(fake.tap("day/class").unwrap().params["day"], "monday");
    assert_eq!(
        fake.tap_action("day/class", "open").unwrap().params["id"],
        "200"
    );
    assert!(fake.press("day/class", "mute"));
    run(
        &fake,
        r#"local event = ui.await(n.drain_events())[1]
        assert(event.id == "class" and event.action == "mute" and event.params.id == "200")"#,
    );
}

#[test]
fn invalid_sets_change_nothing() {
    let fake = Arc::new(FakeNotifications::new());
    run(
        &fake,
        r#"local function refused(args: n.ScheduleFramesArgs)
            local ok, err = pcall(function() ui.await(n.schedule_frames(args)) end)
            assert(not ok and err.code == "invalid_argument")
        end
        assert(ui.await(n.schedule_frames({ group = "day", frames = { frame("a", 0, 100) } })))
        refused({ group = "", frames = {} })
        refused({ group = "a/b", frames = {} })
        refused({ group = "day", frames = {}, redraw_every_ms = 59999 })
        refused({ group = "day", frames = { frame("a", 100, 100) } })
        refused({ group = "day", frames = { frame("a", 0.5, 100) } })
        refused({ group = "day", frames = { frame("a/b", 0, 100) } })
        refused({ group = "day", frames = { frame("a", 0, 100), frame("b", 0, 100, "") } })
        refused({ group = "day", frames = { { id = "a", from_ms = 10, to_ms = 20, expires_ms = 9, content = frame("a", 0, 1).content } } })
        local many = {}
        for at = 1, 257 do
            many[at] = frame(`f{at}`, 0, 100)
        end
        refused({ group = "day", frames = many })
        many[257] = nil
        assert(ui.await(n.schedule_frames({ group = "full", frames = many })))
        local ok = pcall(function() ui.await(n.clear_frames({ group = "" })) end)
        assert(not ok)"#,
    );
    assert_eq!((fake.frames("day"), fake.frames("full")), (1, 256));
}

/// What a host that has no frames, such as the one for iOS, inherits.
struct Plain(FakeNotifications);
#[rustfmt::skip]
impl Notifications for Plain {
    fn permission(&self, prompt: bool) -> Result<String, ModuleFault> { self.0.permission(prompt) }
    fn channel(&self, args: ChannelArgs) -> Result<bool, ModuleFault> { self.0.channel(args) }
    fn post(&self, args: PostArgs) -> Result<bool, ModuleFault> { self.0.post(args) }
    fn cancel(&self, id: String) -> Result<bool, ModuleFault> { self.0.cancel(id) }
    fn drain_events(&self) -> Result<DrainEventsResult, ModuleFault> { self.0.drain_events() }
    fn promoted_status(&self) -> Result<PromotedStatusResult, ModuleFault> { self.0.promoted_status() }
    fn opened(&self) -> Arc<Signal<WatchOpenedResult>> {
        Arc::default()
    }
    fn watch_opened(&self) -> Result<(), ModuleFault> {
        Ok(())
    }
    fn signal(&self) -> Arc<EventSignal> { self.0.signal() }
    fn watch_events(&self) -> Result<(), ModuleFault> { self.0.watch_events() }
}

#[test]
fn a_host_without_frames_says_unsupported() {
    let host = Arc::new(Plain(FakeNotifications::new()));
    let source = r#"--!strict
local ui = require("@perigee/std")
local n = require("@perigee/notifications")
return function()
    ui.spawn(function()
        local _, set = pcall(function() ui.await(n.schedule_frames({ group = "day", frames = {} })) end)
        local _, clear = pcall(function() ui.await(n.clear_frames({ group = "day" })) end)
        assert(set.code == "unsupported" and clear.code == "unsupported")
        ui.await(n.channel({ id = "end", name = "End" }))
    end)
    return ui.Show({ when = function() return false end, render = function() error("unreachable") end })
end"#;
    let plugin = NotificationsPlugin::new(host.clone());
    let mut engine = host::start(plugin, source, &["notifications.use"], true).0;
    settle(&mut engine, || host.0.channel_named("end").is_some());
}
