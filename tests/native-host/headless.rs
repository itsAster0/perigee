//! A renderer-free sample host using only public plugin and engine APIs.
use perigee_builtins::{BundledAssets, Components};
use perigee_core::*;
use perigee_luau::LuauFactory;
use perigee_pack::{PackSource, bundle};
use perigee_sdk::{Plugin, SDK_VERSION};
use perigee_test::{FakeMeasurer, ManualClock};
use perigee_types::{
    Clock, Env, Fault, Version, VersionRange,
    error::Diagnostic,
    pack::{PackKind, PackManifest},
    schema::Platform,
    wire::Target,
};
use std::{cell::RefCell, sync::Arc};

thread_local! {
    /// The message of the last run that failed on this thread, as a host would log it.
    pub static FAILURE: RefCell<String> = const { RefCell::new(String::new()) };
}

struct NoUi;
impl Observer for NoUi {
    fn notify(&self, _: MountId, _: MountEvent) {
        panic!("unexpected mount")
    }
    fn headless_failed(&self, _: HeadlessId, _: Fault, diagnostic: Diagnostic) {
        FAILURE.set(diagnostic.message().to_owned());
    }
}
impl BatchSink for NoUi {
    fn deliver(&self, _: Target, _: Vec<u8>) -> Result<(), SinkError> {
        panic!("unexpected frame")
    }
}
pub fn start(
    plugin: impl Plugin + 'static,
    source: &str,
    grants: &[&str],
    allowed: bool,
) -> (Manual, HeadlessId, Arc<ManualClock>) {
    let module = plugin.id().to_owned();
    start_with(plugin, &[&module], source, grants, allowed)
}

/// For a plugin with more modules than the one named like it.
pub fn start_with(
    plugin: impl Plugin + 'static,
    modules: &[&str],
    source: &str,
    grants: &[&str],
    allowed: bool,
) -> (Manual, HeadlessId, Arc<ManualClock>) {
    let clock = Arc::new(ManualClock::new());
    let limits = Limits::default();
    let (engine, id) = start_at(
        clock.clone(),
        limits,
        plugin,
        modules,
        source,
        grants,
        allowed,
    );
    (engine, id, clock)
}

/// For a plugin that needs the engine's clock or limits.
pub fn start_at(
    clock: Arc<dyn Clock>,
    limits: Limits,
    plugin: impl Plugin + 'static,
    modules: &[&str],
    source: &str,
    grants: &[&str],
    allowed: bool,
) -> (Manual, HeadlessId) {
    let pack = "@test/jobs";
    let manifest = PackManifest {
        id: pack.into(),
        version: Version::new(1, 0),
        kind: PackKind::Code,
        entry: Some("main.luau".into()),
        api: "0.1..1.0".parse().unwrap(),
        sdk: VersionRange::compatible(SDK_VERSION),
        std: "0.1..1.0".parse().unwrap(),
        components: Default::default(),
        platform_components: Default::default(),
        optional_components: Default::default(),
        modules: (modules.iter())
            .map(|&name| (name.into(), VersionRange::compatible(Version::new(1, 0))))
            .collect(),
        optional: Default::default(),
        grants: grants.iter().map(|s| s.to_string()).collect(),
        codegen: Default::default(),
        files: vec![],
    };
    let bytes = bundle(
        pack,
        vec![PackSource {
            manifest,
            files: vec![("main.luau".into(), source.as_bytes().to_vec())],
        }],
    )
    .encode();
    let engine = EngineBuilder::new(EngineConfig {
        admission: Admission::new(limits).unwrap(),
        platform: Platform::Android,
        renderer: None,
        debug: false,
    })
    .grant_policy(GrantPolicy::deny_all().allow(pack, grants.iter().copied()))
    .vm_factory(LuauFactory::new())
    .text_port(Arc::new(FakeMeasurer::default()))
    .batch_sink(Arc::new(NoUi))
    .observer(Arc::new(NoUi))
    .clock(clock)
    .plugin(Components)
    .plugin(BundledAssets::new(bytes))
    .plugin(plugin)
    .provider("@perigee/bundled")
    .build()
    .unwrap()
    .manual();
    let loaded = engine.handle.load_bundle(&Default::default()).unwrap();
    let mut req = HeadlessRequest::new(loaded, Env::default()).deadline_ms(5000);
    if allowed {
        req = req.grants(GrantSet::try_from_iter(grants.iter().copied()).unwrap());
    }
    let id = engine.handle.start_headless(req).unwrap();
    (engine, id)
}
