//! What needs a UI context, and hosts without Do Not Disturb rules.
#![forbid(unsafe_code)]
use perigee_builtins::{BundledAssets, Components, components::components};
use perigee_core::*;
use perigee_luau::LuauFactory;
use perigee_pack::{PackSource, bundle};
use perigee_plugin_dnd::{
    DndActions, DndPlugin,
    modules::dnd::{SetRuleArgs, StatusResult},
    testing::FakeDndActions,
};
use perigee_sdk::SDK_VERSION;
use perigee_test::{FakeMeasurer, ManualClock};
use perigee_types::{
    Env, ModuleFault, SurfaceId, Version, VersionRange,
    pack::{PackKind, PackManifest},
    schema::{ComponentSpec, Kind, Platform, ProviderSpec},
    wire::Target,
};
use std::sync::{
    Arc, Mutex,
    atomic::{AtomicUsize, Ordering},
};

const PACK: &str = "@test/dnd";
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

/// Mounts a screen that runs the body, until `done`.
fn run(actions: Arc<dyn DndActions>, body: &str, done: impl Fn() -> bool) {
    let source = format!(
        r#"--!strict
local ui = require("@perigee/std")
local dnd = require("@perigee/dnd")
return function()
    ui.spawn(function()
        {body}
    end)
    return ui.Show({{ when = function() return false end, render = function() error("unreachable") end }})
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
        modules: [("@perigee/dnd".into(), one)].into(),
        optional: Default::default(),
        grants: vec!["dnd.use".into()],
        codegen: Default::default(),
        files: vec![],
    };
    let files = vec![("main.luau".into(), source.into_bytes())];
    let bytes = bundle(PACK, vec![PackSource { manifest, files }]).encode();
    let host = Arc::new(Host::default());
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
    .grant_policy(GrantPolicy::deny_all().allow(PACK, ["dnd.use"]))
    .vm_factory(LuauFactory::new())
    .text_port(Arc::new(FakeMeasurer::default()))
    .batch_sink(host.clone())
    .observer(host.clone())
    .clock(Arc::new(ManualClock::new()))
    .plugin(Components)
    .plugin(BundledAssets::new(bytes))
    .plugin(DndPlugin::new(actions))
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
    let grants = GrantSet::try_from_iter(["dnd.use"]).unwrap();
    engine.handle.mount_with_grants(request, grants).unwrap();
    for _ in 0..200_000 {
        engine.settle();
        if done() {
            return;
        }
        std::thread::yield_now();
    }
    panic!("the screen stopped early: {:?}", host.0.lock().unwrap());
}

#[test]
fn a_screen_opens_the_access_settings() {
    let fake = Arc::new(FakeDndActions::new());
    fake.set_granted(false);
    let body = "assert(ui.await(dnd.open_access_settings()))";
    run(fake.clone(), body, || fake.settings_opened() == 1);

    fake.set_settings_exist(false);
    fake.set_granted(true);
    let body = r#"assert(not ui.await(dnd.open_access_settings()))
        ui.await(dnd.set_rule({ name = "done", trigger_description = "", windows = {} }))"#;
    run(fake.clone(), body, || fake.rule().is_some());
    assert_eq!(fake.settings_opened(), 1);
}

/// Counts `status` calls and refuses to be asked for anything else.
struct Unsupported(FakeDndActions, AtomicUsize);
impl DndActions for Unsupported {
    fn status(&self) -> Result<StatusResult, ModuleFault> {
        self.1.fetch_add(1, Ordering::Relaxed);
        self.0.status()
    }
    fn open_access_settings(&self) -> Result<bool, ModuleFault> {
        unreachable!()
    }
    fn set_rule(&self, _: SetRuleArgs) -> Result<bool, ModuleFault> {
        unreachable!()
    }
    fn remove_rule(&self) -> Result<bool, ModuleFault> {
        unreachable!()
    }
}

#[test]
fn an_unsupported_host_only_answers_status() {
    let host = Arc::new(Unsupported(
        FakeDndActions::unsupported(),
        Default::default(),
    ));
    let body = r#"local status = ui.await(dnd.status())
        assert(not status.supported and not status.granted)
        local calls = {
            function() ui.await(dnd.open_access_settings()) end,
            function() ui.await(dnd.set_rule({ name = "Classes", trigger_description = "", windows = {} })) end,
            function() ui.await(dnd.remove_rule()) end,
        }
        for _, call in calls do
            local ok, err = pcall(call)
            assert(not ok and err.code == "unsupported")
        end
        ui.await(dnd.status())"#;
    // Two from the script and one before each other call.
    run(host.clone(), body, || host.1.load(Ordering::Relaxed) == 5);
}
