//! What a method on a handle costs next to the same call through its module. Both go through the
//! whole engine: the VM, grants, limits, the handle table and the module.
//!
//! `cargo bench --manifest-path tests/external-plugin/Cargo.toml --bench handle_methods`

#![forbid(unsafe_code)]

use std::collections::BTreeMap;
use std::hint::black_box;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use perigee_builtins::Components;
use perigee_core::{
    Admission, BatchSink, EngineBuilder, EngineConfig, HeadlessRequest, Limits, MountEvent,
    MountId, Observer, SinkError,
};
use perigee_luau::LuauFactory;
use perigee_pack::{PackSource, bundle};
use perigee_sdk::{
    BundleProvider, BundleRequest, Call, ContextScope, Module, ModuleFactory, Plugin, PluginError,
    ProviderError, Registrar, Reply, SDK_VERSION,
};
use perigee_test::{FakeMeasurer, ManualClock};
use perigee_types::pack::{Candidate, PackKind, PackManifest};
use perigee_types::schema::Platform;
use perigee_types::wire::Target;
use perigee_types::{
    Env, ModuleFault, ModuleLimits, ModuleOpSpec, ModuleSpec, OpId, OpMode, Value, Version,
    VersionRange,
};

const NAME: &str = "@example/bench";
const CALLS: usize = 20_000;
const ROUNDS: usize = 15;

const CLIENT: &str = r#"--!strict
local std = require("@perigee/std")
return table.freeze({
    open = function(): any return std.call_sync("@example/bench", 1, nil) end,
    touch = function(args: any): any return std.call_sync("@example/bench", 2, args) end,
    unpublished = function(args: any): any return std.call_sync("@example/bench", 3, args) end,
    mark = function(name: string) std.call_sync("@example/bench", 4, name) end,
})
"#;

const SCRIPT: &str = r#"--!strict
local ui = require("@perigee/std")
local bench = require("@example/bench")

return function()
    local h = bench.open()
    local calls = CALLS
    local function measure(name: string, fn: () -> ())
        bench.mark("")
        fn()
        bench.mark(name)
    end
    measure("(empty loop)", function()
        for i = 1, calls do end
    end)
    measure("module, no receiver declared", function()
        for i = 1, calls do bench.unpublished({ table = h, by = i }) end
    end)
    measure("module, receiver declared", function()
        for i = 1, calls do bench.touch({ table = h, by = i }) end
    end)
    measure("method", function()
        for i = 1, calls do h:touch({ by = i }) end
    end)
    measure("method kept in a local", function()
        local touch = h.touch
        for i = 1, calls do touch(h, { by = i }) end
    end)
    measure("module, handle only", function()
        for i = 1, calls do bench.touch({ table = h }) end
    end)
    measure("method, handle only", function()
        for i = 1, calls do h:touch() end
    end)
    measure("method lookup only", function()
        for i = 1, calls do local _ = h.touch end
    end)
    return ui.View({})
end
"#;

#[derive(Default)]
struct Times {
    since: Option<Instant>,
    best: Vec<(String, Duration)>,
}

#[derive(Clone)]
struct Bench {
    spec: ModuleSpec,
    times: Arc<Mutex<Times>>,
    candidate: Candidate,
}

#[expect(
    clippy::disallowed_methods,
    reason = "a benchmark measures real time, not the engine's clock"
)]
impl Module for Bench {
    fn call(&mut self, cx: &mut Call<'_>, op: OpId, args: Value) -> Result<Reply, ModuleFault> {
        let now = Instant::now;
        match op.0 {
            1 => {
                let handle = cx.register_handle("table", &[])?;
                Ok(Reply::Ready(Value::Handle(handle)))
            }
            2 | 3 => {
                let Value::Record(fields) = &args else {
                    return Err(ModuleFault::invalid_argument("expected a record"));
                };
                let Some(Value::Handle(handle)) = fields.get("table") else {
                    return Err(ModuleFault::invalid_argument("expected a handle"));
                };
                cx.verify_handle(*handle, "table")?;
                black_box(fields.get("by"));
                Ok(Reply::Ready(Value::Bool(true)))
            }
            _ => {
                let stop = now();
                let mut times = self.times.lock().expect("times");
                let since = times.since.take();
                if let (Value::Str(name), Some(since)) = (args, since)
                    && !name.is_empty()
                {
                    let took = stop - since;
                    match times.best.iter_mut().find(|(known, _)| *known == name) {
                        Some((_, best)) => *best = (*best).min(took),
                        None => times.best.push((name, took)),
                    }
                }
                times.since = Some(now());
                Ok(Reply::Ready(Value::Null))
            }
        }
    }
}

impl ModuleFactory for Bench {
    fn spec(&self) -> &ModuleSpec {
        &self.spec
    }

    fn open(&self, _scope: ContextScope) -> Result<Box<dyn Module>, ModuleFault> {
        Ok(Box::new(self.clone()))
    }
}

impl BundleProvider for Bench {
    fn id(&self) -> &str {
        NAME
    }

    fn resolve(&self, _request: &BundleRequest<'_>) -> Result<Candidate, ProviderError> {
        Ok(self.candidate.clone())
    }
}

impl Plugin for Bench {
    fn id(&self) -> &str {
        NAME
    }

    fn api(&self) -> VersionRange {
        VersionRange::compatible(SDK_VERSION)
    }

    fn register(&self, registrar: &mut Registrar<'_>) -> Result<(), PluginError> {
        registrar.module(Arc::new(self.clone()));
        registrar.script(CLIENT);
        registrar.bundle_provider(Arc::new(self.clone()));
        Ok(())
    }
}

struct Nowhere;

impl BatchSink for Nowhere {
    fn deliver(&self, _target: Target, _message: Vec<u8>) -> Result<(), SinkError> {
        Ok(())
    }
}

impl Observer for Nowhere {
    fn notify(&self, _mount: MountId, _event: MountEvent) {}
}

fn pack() -> Candidate {
    let range = |text: &str| text.parse().expect("a range");
    let manifest = PackManifest {
        id: "bench".to_owned(),
        version: Version::new(1, 0),
        kind: PackKind::Code,
        entry: Some("main.luau".to_owned()),
        api: range("0.1..1.0"),
        sdk: range("0.1..1.0"),
        std: range("0.1..1.0"),
        components: BTreeMap::new(),
        platform_components: Default::default(),
        optional_components: Default::default(),
        modules: [(NAME.to_owned(), range("1.0..2.0"))].into(),
        optional: BTreeMap::new(),
        grants: vec![],
        codegen: Default::default(),
        files: vec![],
    };
    let source = SCRIPT.replace("CALLS", &CALLS.to_string());
    let files = vec![("main.luau".to_owned(), source.into_bytes())];
    bundle("bench", vec![PackSource { manifest, files }])
}

fn main() {
    let times = Arc::new(Mutex::new(Times::default()));
    let bench = Bench {
        spec: ModuleSpec {
            name: NAME.into(),
            version: Version::new(1, 0),
            doc: String::new(),
            platforms: vec![],
            grants: vec![],
            ops: vec![
                ModuleOpSpec::new(1, "open", OpMode::Sync),
                ModuleOpSpec::new(2, "touch", OpMode::Sync).receiver("table", "table"),
                ModuleOpSpec::new(3, "unpublished", OpMode::Sync),
                ModuleOpSpec::new(4, "mark", OpMode::Sync),
            ],
            limits: ModuleLimits::default(),
        },
        times: times.clone(),
        candidate: pack(),
    };
    // The clock stands still, so no time limit ends a long measurement.
    let mut engine = EngineBuilder::new(EngineConfig {
        admission: Admission::new(Limits::default()).expect("limits"),
        platform: Platform::Android,
        renderer: None,
        debug: false,
    })
    .vm_factory(LuauFactory::new())
    .plugin(Components)
    .plugin(bench)
    .provider(NAME)
    .text_port(Arc::new(FakeMeasurer::default()))
    .batch_sink(Arc::new(Nowhere))
    .observer(Arc::new(Nowhere))
    .clock(Arc::new(ManualClock::new()))
    .build()
    .expect("engine")
    .manual();
    let bundle = (engine.handle.load_bundle(&BTreeMap::new())).expect("bundle");
    for _ in 0..ROUNDS {
        let request = HeadlessRequest::new(bundle.clone(), Env::default());
        let run = engine.handle.start_headless(request).expect("start");
        engine.settle();
        // It may have ended by itself.
        let _ = engine.handle.dispose_headless(run);
        engine.settle();
    }
    let times = times.lock().expect("times");
    assert_eq!(times.best.len(), 8, "the script stopped early");
    println!("ns per call, best of {ROUNDS} rounds of {CALLS}");
    for (name, best) in &times.best {
        println!("{:>8.0}  {name}", best.as_nanos() as f64 / CALLS as f64);
    }
}
