//! Runs a script headless with the real engine. It reports through a small module of its own.

use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};

use perigee_builtins::Components;
use perigee_core::{
    Admission, BatchSink, EngineBuilder, EngineConfig, HeadlessRequest, Limits, Manual, MountEvent,
    MountId, Observer, SinkError,
};
use perigee_luau::LuauFactory;
use perigee_pack::{PackSource, bundle};
use perigee_plugin_table::TablePlugin;
use perigee_sdk::{
    BundleProvider, BundleRequest, Call, ContextScope, LifecycleEvent, Module, ModuleFactory,
    Observer as SdkObserver, Plugin, PluginError, ProviderError, Registrar, Reply, SDK_VERSION,
};
use perigee_test::{FakeMeasurer, ManualClock};
use perigee_types::pack::{Candidate, PackKind, PackManifest};
use perigee_types::schema::Platform;
use perigee_types::wire::Target;
use perigee_types::{
    Env, ModuleFault, ModuleLimits, ModuleOpSpec, ModuleSpec, OpId, OpMode, Value, Version,
    VersionRange,
};

const NAME: &str = "@test/note";
const CLIENT: &str = r#"local std = require("@perigee/std")
return table.freeze({ note = function(value) std.call_sync("@test/note", 1, value) end })"#;

type Listen = Arc<dyn Fn(Value) + Send + Sync>;

#[derive(Clone)]
struct Note {
    spec: ModuleSpec,
    listen: Listen,
    candidate: Candidate,
    faults: Arc<Mutex<Vec<String>>>,
}

impl Module for Note {
    fn call(&mut self, _: &mut Call<'_>, _: OpId, args: Value) -> Result<Reply, ModuleFault> {
        (self.listen)(args);
        Ok(Reply::Ready(Value::Null))
    }
}

impl ModuleFactory for Note {
    fn spec(&self) -> &ModuleSpec {
        &self.spec
    }

    fn open(&self, _: ContextScope) -> Result<Box<dyn Module>, ModuleFault> {
        Ok(Box::new(self.clone()))
    }
}

impl BundleProvider for Note {
    fn id(&self) -> &str {
        NAME
    }

    fn resolve(&self, _: &BundleRequest<'_>) -> Result<Candidate, ProviderError> {
        Ok(self.candidate.clone())
    }
}

impl SdkObserver for Note {
    fn id(&self) -> &str {
        NAME
    }

    fn on_lifecycle(&self, event: LifecycleEvent) {
        if let LifecycleEvent::HeadlessFailed { fault, .. } = event {
            self.faults.lock().expect("faults").push(fault.to_string());
        }
    }
}

impl Plugin for Note {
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
        registrar.observer(Arc::new(self.clone()));
        Ok(())
    }
}

struct Nowhere;

impl BatchSink for Nowhere {
    fn deliver(&self, _: Target, _: Vec<u8>) -> Result<(), SinkError> {
        Ok(())
    }
}

impl Observer for Nowhere {
    fn notify(&self, _: MountId, _: MountEvent) {}
}

fn pack(source: &str) -> Candidate {
    let range = |text: &str| text.parse().expect("a range");
    let manifest = PackManifest {
        id: "app".to_owned(),
        version: Version::new(1, 0),
        kind: PackKind::Code,
        entry: Some("main.luau".to_owned()),
        api: range("0.1..1.0"),
        sdk: range("0.1..1.0"),
        std: range("0.1..1.0"),
        components: BTreeMap::new(),
        platform_components: Default::default(),
        optional_components: Default::default(),
        modules: [NAME, "@perigee/table"]
            .map(|name| (name.to_owned(), range("1.0..2.0")))
            .into(),
        optional: BTreeMap::new(),
        grants: vec![],
        codegen: Default::default(),
        files: vec![],
    };
    let files = vec![("main.luau".to_owned(), source.as_bytes().to_vec())];
    bundle("app", vec![PackSource { manifest, files }])
}

/// Runs `source` until `done` says so. Fails with what went wrong in the script.
pub fn run(
    source: &str,
    tables: TablePlugin,
    limits: Limits,
    listen: impl Fn(Value) + Send + Sync + 'static,
    done: impl Fn() -> bool,
) -> Manual {
    let faults = Arc::<Mutex<Vec<String>>>::default();
    let note = Note {
        spec: ModuleSpec {
            name: NAME.into(),
            version: Version::new(1, 0),
            doc: String::new(),
            platforms: vec![],
            grants: vec![],
            ops: vec![ModuleOpSpec::new(1, "note", OpMode::Sync)],
            limits: ModuleLimits::default(),
        },
        listen: Arc::new(listen),
        candidate: pack(source),
        faults: faults.clone(),
    };
    let mut engine = EngineBuilder::new(EngineConfig {
        admission: Admission::new(limits).expect("limits"),
        platform: Platform::Android,
        renderer: None,
        debug: true,
    })
    .vm_factory(LuauFactory::new())
    .plugin(Components)
    .plugin(note)
    .plugin(tables)
    .provider(NAME)
    .text_port(Arc::new(FakeMeasurer::default()))
    .batch_sink(Arc::new(Nowhere))
    .observer(Arc::new(Nowhere))
    .clock(Arc::new(ManualClock::new()))
    .build()
    .expect("engine")
    .manual();
    let bundle = (engine.handle.load_bundle(&BTreeMap::new())).expect("bundle");
    let request = HeadlessRequest::new(bundle, Env::default());
    engine.handle.start_headless(request).expect("start");
    // Workers finish on their own threads, so this waits for them by yielding.
    for _ in 0..5_000_000 {
        engine.settle();
        let faults = faults.lock().expect("faults");
        assert!(faults.is_empty(), "{faults:?}");
        if done() {
            return engine;
        }
        std::thread::yield_now();
    }
    panic!("the script never finished");
}
