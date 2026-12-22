//! What measuring costs: the same pack without the plugin, with spans, and with details.
//!
//! Looking at the clock takes tens of nanoseconds on most devices, but more than a microsecond on
//! some computers. So the runs use a clock that costs nothing, and the real one is timed alone. A
//! span looks at it twice, and each call from Luau into the engine looks once, measured or not.
//!
//! `cargo run --release -p perigee-plugin-insights --example overhead`
#![forbid(unsafe_code)]

#[path = "../../../tests/native-host/headless.rs"]
#[allow(dead_code)]
mod host;

use perigee_core::{Limits, SystemClock};
use perigee_plugin_insights::{Insights, InsightsPlugin};
use perigee_sdk::{
    Call, ContextScope, Module, ModuleFactory, Plugin, PluginError, Registrar, Reply, SDK_VERSION,
};
use perigee_types::{
    Clock, ModuleFault, ModuleOpSpec, ModuleSpec, OpId, OpMode, Value, Version, VersionRange,
};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

const ROUNDS: usize = 60;

/// Name, how often its last line runs in a turn, and the turn.
const WORK: [(&str, u32, &str); 3] = [
    (
        "plain Luau, a loop step",
        200_000,
        "local sum = 0
        for i = 1, 200000 do sum = (sum * 31 + i) % 1000003 end",
    ),
    (
        "ui.span around nothing",
        2_000,
        "local function nothing() return nil end
        for i = 1, 2000 do ui.span('nothing', nothing) end",
    ),
    (
        "a module call",
        2_000,
        "for i = 1, 2000 do ui.call_sync('@test/work', 2, i) end",
    ),
];

/// Another thread keeps the time up to date.
struct CheapClock {
    real: SystemClock,
    now_us: AtomicU64,
}

impl CheapClock {
    fn start() -> Arc<Self> {
        let clock = Arc::new(Self {
            real: SystemClock::new(),
            now_us: AtomicU64::new(0),
        });
        let running = Arc::downgrade(&clock);
        std::thread::spawn(move || {
            while let Some(clock) = running.upgrade() {
                let now = clock.real.monotonic_us();
                clock.now_us.store(now, Ordering::Relaxed);
                std::thread::park_timeout(Duration::from_micros(20));
            }
        });
        clock
    }
}

impl Clock for CheapClock {
    fn monotonic_ms(&self) -> u64 {
        self.monotonic_us() / 1_000
    }
    fn monotonic_us(&self) -> u64 {
        self.now_us.load(Ordering::Relaxed)
    }
    fn thread_cpu_ms(&self) -> u64 {
        self.real.thread_cpu_ms()
    }
    fn thread_cpu_us(&self) -> u64 {
        self.real.thread_cpu_us()
    }
    fn wall_ms(&self) -> i64 {
        self.real.wall_ms()
    }
}

#[derive(Clone)]
struct Work {
    spec: ModuleSpec,
    insights: Option<Insights>,
    clock: Arc<CheapClock>,
    began: Arc<AtomicU64>,
    took: Arc<AtomicU64>,
}

impl Plugin for Work {
    fn id(&self) -> &'static str {
        "@perigee/insights"
    }
    fn api(&self) -> VersionRange {
        VersionRange::compatible(SDK_VERSION)
    }
    fn register(&self, r: &mut Registrar) -> Result<(), PluginError> {
        r.module(Arc::new(self.clone()));
        match &self.insights {
            Some(insights) => InsightsPlugin::new(insights.clone()).register(r),
            None => Ok(()),
        }
    }
}

impl ModuleFactory for Work {
    fn spec(&self) -> &ModuleSpec {
        &self.spec
    }
    fn open(&self, _: ContextScope) -> Result<Box<dyn Module>, ModuleFault> {
        Ok(Box::new(self.clone()))
    }
}

impl Module for Work {
    fn call(&mut self, _: &mut Call<'_>, op: OpId, _: Value) -> Result<Reply, ModuleFault> {
        let now = self.clock.monotonic_us();
        match op.0 {
            1 => self.began.store(now, Ordering::Relaxed),
            3 => {
                let took = now - self.began.load(Ordering::Relaxed);
                self.took.store(took.max(1), Ordering::Relaxed);
            }
            _ => {}
        }
        Ok(Reply::Ready(Value::Null))
    }
}

/// Microseconds that one turn took.
fn turn(clock: &Arc<CheapClock>, body: &str, detailed: Option<bool>) -> u64 {
    let folder = std::env::temp_dir().join(format!("perigee-overhead-{}", std::process::id()));
    let insights = detailed.map(|detailed| {
        Insights::builder(clock.clone(), &folder, false)
            .detailed(detailed)
            .open()
    });
    let op = |id, name| ModuleOpSpec::new(id, name, OpMode::Sync);
    let work = Work {
        spec: ModuleSpec {
            name: "@test/work".into(),
            version: Version::new(1, 0),
            doc: String::new(),
            platforms: vec![],
            grants: vec![],
            limits: Default::default(),
            ops: vec![op(1, "begin"), op(2, "nothing"), op(3, "end")],
        },
        insights,
        clock: clock.clone(),
        began: Arc::default(),
        took: Arc::default(),
    };
    let source = format!(
        r#"--!nocheck
local ui = require("@perigee/std")
return function()
    ui.spawn(function()
        ui.call_sync("@test/work", 1, nil)
        {body}
        ui.call_sync("@test/work", 3, nil)
    end)
    return ui.Show({{ when = function() return false end, render = function() error("no") end }})
end"#
    );
    let took = work.took.clone();
    let (mut engine, _) = host::start_at(
        clock.clone(),
        Limits::default(),
        work,
        &["@test/work"],
        &source,
        &[],
        true,
    );
    while took.load(Ordering::Relaxed) == 0 {
        engine.settle();
        assert!(
            took.load(Ordering::Relaxed) > 0 || engine.handle.usage().headless_contexts.used > 0,
            "{}",
            host::FAILURE.take()
        );
    }
    drop(engine);
    let _ = std::fs::remove_dir_all(folder);
    took.load(Ordering::Relaxed)
}

fn main() {
    let clock = CheapClock::start();
    let began = clock.real.monotonic_us();
    for _ in 0..10_000 {
        std::hint::black_box(clock.real.monotonic_us());
    }
    let look = (clock.real.monotonic_us() - began) / 10;
    println!("a look at the clock: {look} ns");
    println!("median of {ROUNDS} turns, added time each\n");
    println!(
        "{:<26}{:>10}{:>14}{:>14}",
        "", "plain", "spans", "and samples"
    );
    for (name, times, body) in WORK {
        let modes = [None, Some(false), Some(true)];
        let mut took = modes.map(|_| Vec::with_capacity(ROUNDS));
        // In turns, so that a busy machine is unfair to all of them.
        for _ in 0..ROUNDS {
            for (mode, took) in modes.iter().zip(&mut took) {
                took.push(turn(&clock, body, *mode));
            }
        }
        let [plain, spans, details] = took.map(|mut all| {
            all.sort_unstable();
            all[ROUNDS / 2] as f64 * 1_000.0 / f64::from(times)
        });
        let added = |with: f64| {
            let share = (with / plain - 1.0) * 100.0;
            format!("{:+.0} ns {share:+.1}%", with - plain)
        };
        println!(
            "{name:<26}{:>10}{:>14}{:>14}",
            format!("{plain:.0} ns"),
            added(spans),
            added(details)
        );
    }
}
