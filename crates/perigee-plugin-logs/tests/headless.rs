#![forbid(unsafe_code)]
#[path = "../../../tests/native-host/headless.rs"]
#[allow(dead_code)]
mod host;
use perigee_core::Manual;
use perigee_plugin_logs::{Level, LevelFilter, LogBook, LogsPlugin};
use perigee_sdk::{
    Call, ContextScope, Module, ModuleFactory, PendingWork, Plugin, PluginError, Registrar, Reply,
    with_call,
};
use perigee_test::ManualClock;
use perigee_types::{
    Clock, ModuleFault, ModuleOpSpec, ModuleSpec, OpId, OpMode, Value, Version, VersionRange,
};
use std::future::Future;
use std::pin::pin;
use std::sync::{Arc, Mutex};
use std::task::{Context, Waker};

/// The logs plugin and one that logs, as an app would combine them.
struct Both(LogBook, Reports);

/// What the pack reported.
type Reports = Arc<Mutex<Vec<String>>>;

impl Plugin for Both {
    fn id(&self) -> &'static str {
        "@perigee/logs"
    }
    fn api(&self) -> VersionRange {
        LogsPlugin::new(self.0.clone()).api()
    }
    fn register(&self, r: &mut Registrar) -> Result<(), PluginError> {
        LogsPlugin::new(self.0.clone()).register(r)?;
        let op = |id, name| ModuleOpSpec::new(id, name, OpMode::Async);
        let sync = |id, name| ModuleOpSpec::new(id, name, OpMode::Sync);
        r.module(Arc::new(Work(
            ModuleSpec {
                ops: vec![
                    op(1, "worker"),
                    op(2, "deferred"),
                    sync(3, "ready"),
                    sync(4, "report"),
                ],
                name: "@test/work".into(),
                version: Version::new(1, 0),
                doc: String::new(),
                platforms: vec![],
                grants: vec![],
                limits: Default::default(),
            },
            self.1.clone(),
        )));
        Ok(())
    }
}

#[derive(Clone)]
struct Work(ModuleSpec, Reports);

impl ModuleFactory for Work {
    fn spec(&self) -> &ModuleSpec {
        &self.0
    }
    fn open(&self, _: ContextScope) -> Result<Box<dyn Module>, ModuleFault> {
        Ok(Box::new(self.clone()))
    }
}

impl Module for Work {
    fn call(&mut self, _: &mut Call<'_>, op: OpId, args: Value) -> Result<Reply, ModuleFault> {
        let name = match args {
            Value::Str(name) => name,
            _ => String::new(),
        };
        Ok(match op.0 {
            1 => {
                tracing::info!(target: "app::work", "{name} accepted");
                Reply::Pending(PendingWork::worker(move |_| {
                    tracing::info!(target: "app::work", attempt = 2, token = "t0p", user = "me", "{name} step");
                    tracing::debug!(target: "app::work", "{name} password=hunter2");
                    tracing::trace!(target: "app::work", "too detailed");
                    tracing::error!(target: "app::work::noise", "left out");
                    tracing::error!(target: "application", "another target");
                    Ok(Value::Null)
                }))
            }
            2 => Reply::Pending(PendingWork::deferred(move |reply, guard, _| {
                tracing::info!(target: "app::work", "{name} submitted");
                let work = with_call(async move {
                    tracing::info!(target: "app::work", "{name} polled");
                });
                std::thread::spawn(move || {
                    let done = pin!(work).poll(&mut Context::from_waker(Waker::noop()));
                    assert!(done.is_ready());
                    drop(guard);
                    reply.deliver_ok(Value::Null)
                });
                Ok(())
            })),
            3 => {
                tracing::warn!(target: "app::work", "{name} ready");
                Reply::Ready(Value::Null)
            }
            _ => {
                self.1.lock().unwrap().push(name);
                Reply::Ready(Value::Null)
            }
        })
    }
}

fn clock() -> Arc<ManualClock> {
    let clock = ManualClock::new();
    clock.move_wall(77);
    Arc::new(clock)
}

fn book() -> LogBook {
    LogBook::builder(clock())
        .allow("app", LevelFilter::DEBUG)
        .allow("app::work::noise", LevelFilter::OFF)
        .field("attempt")
        .field("token")
        .build()
}

/// `setup` runs in the scope of the pack and `body` in a task.
fn run_with(
    book: &LogBook,
    setup: &str,
    body: &str,
    allowed: bool,
    mut between: impl FnMut(&[String]),
) -> Result<Vec<String>, String> {
    let source = format!(
        r#"--!nocheck
local ui = require("@perigee/std")
local logs = require("@perigee/logs")
local function start(op, name) return ui.call_async("@test/work", op, name) end
local function report(text) ui.call_sync("@test/work", 4, text) end
local function messages(lines)
    local found = {{}}
    for _, line in lines do table.insert(found, line.message) end
    return table.concat(found, "|")
end
return function()
    {setup}
    ui.spawn(function()
        {body}
        report("done")
    end)
    return ui.Show({{ when = function() return false end, render = function() error("unreachable") end }})
end"#
    );
    let _turn = with_subscriber(book);
    let reports = Reports::default();
    let both = Both(book.clone(), reports.clone());
    let mut engine: Manual = host::start_with(
        both,
        &["@perigee/logs", "@test/work"],
        &source,
        &["logs.read"],
        allowed,
    )
    .0;
    for _ in 0..200_000 {
        engine.settle();
        let now = reports.lock().unwrap().clone();
        between(&now);
        if now.last().is_some_and(|last| last == "done") {
            return Ok(now);
        }
        if engine.handle.usage().headless_contexts.used == 0 {
            break;
        }
        std::thread::yield_now();
    }
    Err(host::FAILURE.take())
}

fn run(book: &LogBook, body: &str) -> Vec<String> {
    run_with(book, "", body, true, |_| {}).expect("the pack stopped early")
}

/// Every test shares the process, so there is one subscriber. It hands each event to the book of
/// the test that is running.
fn with_subscriber(book: &LogBook) -> std::sync::MutexGuard<'static, ()> {
    use std::sync::{Once, OnceLock, RwLock};
    static TURN: Mutex<()> = Mutex::new(());
    static ACTIVE: OnceLock<RwLock<LogBook>> = OnceLock::new();
    static INSTALLED: Once = Once::new();
    struct Route;
    impl tracing::Subscriber for Route {
        fn enabled(&self, meta: &tracing::Metadata<'_>) -> bool {
            meta.is_event()
        }
        fn event(&self, event: &tracing::Event<'_>) {
            // Out of the lock, like a layer that owns its book.
            let book = ACTIVE.get().unwrap().read().unwrap().clone();
            book.event(event);
        }
        fn new_span(&self, _: &tracing::span::Attributes<'_>) -> tracing::span::Id {
            tracing::span::Id::from_u64(1)
        }
        fn record(&self, _: &tracing::span::Id, _: &tracing::span::Record<'_>) {}
        fn record_follows_from(&self, _: &tracing::span::Id, _: &tracing::span::Id) {}
        fn enter(&self, _: &tracing::span::Id) {}
        fn exit(&self, _: &tracing::span::Id) {}
    }
    let turn = TURN.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    *ACTIVE
        .get_or_init(|| RwLock::new(book.clone()))
        .write()
        .unwrap() = book.clone();
    INSTALLED.call_once(|| tracing::subscriber::set_global_default(Route).unwrap());
    turn
}

#[test]
fn a_pack_reads_what_its_call_caused_natively() {
    let book = book();
    let reports = run(
        &book,
        r#"
        local a, b = start(1, "a"), start(1, "b")
        local id = ui.call_id(a)
        assert(id ~= ui.call_id(b))
        ui.await(a) ui.await(b)
        assert(ui.call_id(a) == id, "the id outlives the wait")
        local mine = logs.read({ call = id }).lines
        report(messages(mine))
        for _, line in mine do
            assert(line.call == id and line.target == "app::work")
        end
        local step = mine[2]
        report(`{step.level} {step.fields.attempt} {step.fields.token} {step.fields.user}`)
        assert(mine[3].level == "debug")
        assert(#logs.read().lines == 6)
        "#,
    );
    let expected = clock().wall_ms() as f64;
    assert!((book.read(0, None, 9).lines.iter()).all(|line| line.at_ms == expected));
    assert_eq!(
        reports[..2],
        [
            "a accepted|a step|a password=[hidden]",
            "info 2 [hidden] [hidden]"
        ]
    );
}

#[test]
fn deferred_and_sync_calls_name_their_cause() {
    let book = book();
    let reports = run(
        &book,
        r#"
        local call = start(2, "far")
        ui.await(call)
        report(messages(logs.read({ call = ui.call_id(call) }).lines))
        ui.call_sync("@test/work", 3, "sync")
        local lines = logs.read().lines
        assert(lines[3].call and lines[3].call ~= ui.call_id(call))
        assert(ui.call_id(ui.sleep(20)) == nil)
        "#,
    );
    assert_eq!(reports[0], "far submitted|far polled");
}

#[test]
fn a_reader_continues_and_learns_what_it_missed() {
    let book = LogBook::builder(clock())
        .allow("host", LevelFilter::INFO)
        .max_lines(3)
        .build();
    for n in 1..=5 {
        book.write(Level::INFO, "host", &format!("line {n}"));
    }
    run(
        &book,
        r#"
        local first = logs.read({ limit = 2 })
        assert(messages(first.lines) == "line 3|line 4")
        assert(first.missed == 2 and first.more and first.next == 4)
        local rest = logs.read({ after = first.next })
        assert(messages(rest.lines) == "line 5")
        assert(rest.missed == 0 and not rest.more and rest.next == 5)
        assert(#logs.read({ after = rest.next }).lines == 0)
        -- Kept from before a restart.
        assert(#logs.read({ after = 900 }).lines == 3)
        assert(rest.lines[1].call == nil)
        for _, args in { { after = -1 }, { limit = 0 }, { call = -1 } } do
            local ok, err = pcall(logs.read, args)
            assert(not ok and err.code == "invalid_argument")
        end
        "#,
    );
}

#[test]
fn a_watcher_hears_of_new_lines_once_until_it_reads() {
    let book = LogBook::builder(clock())
        .allow("host", LevelFilter::INFO)
        .build();
    let write = book.clone();
    let mut wrote = 0;
    let reports = run_with(
        &book,
        r#"
        local after = 0
        logs.watch(function(item)
            report(`latest {item.latest}`)
            -- Reading later lets lines pile up.
            ui.spawn(function()
                ui.await(ui.call_async("@test/work", 2, ""))
                local got = logs.read({ after = after })
                after = got.next
                report(messages(got.lines))
            end)
        end)
        report("open")
        "#,
        r#"while after < 3 do ui.await(start(2, "")) end
        "#,
        true,
        |reports| {
            if wrote == 0 && reports.iter().any(|report| report == "open") {
                for n in 1..=3 {
                    write.write(Level::INFO, "host", &format!("n{n}"));
                }
                wrote = 3;
            }
        },
    )
    .unwrap();
    assert_eq!(reports, ["open", "latest 1", "n1|n2|n3", "done"]);
}

#[test]
fn a_pack_without_the_grant_reads_nothing() {
    let message = run_with(&book(), "", "logs.read()", false, |_| {}).unwrap_err();
    assert!(message.contains("missing grant `logs.read`"), "{message}");
}
