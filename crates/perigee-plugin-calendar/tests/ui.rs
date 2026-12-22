//! What needs a UI context, and hosts without app-owned calendars.
#![forbid(unsafe_code)]
use perigee_builtins::{BundledAssets, Components, components::components};
use perigee_core::*;
use perigee_luau::LuauFactory;
use perigee_pack::{PackSource, bundle};
use perigee_plugin_calendar::{
    CalendarActions, CalendarPlugin,
    modules::calendar::{RequestResult, StatusResult, SyncArgs, SyncResult},
    testing::FakeCalendarActions,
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

const PACK: &str = "@test/calendar";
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
fn run(actions: Arc<dyn CalendarActions>, body: &str, done: impl Fn() -> bool) {
    let source = format!(
        r#"--!strict
local ui = require("@perigee/std")
local calendar = require("@perigee/calendar")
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
        modules: [("@perigee/calendar".into(), one)].into(),
        optional: Default::default(),
        grants: vec!["calendar.use".into()],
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
    .grant_policy(GrantPolicy::deny_all().allow(PACK, ["calendar.use"]))
    .vm_factory(LuauFactory::new())
    .text_port(Arc::new(FakeMeasurer::default()))
    .batch_sink(host.clone())
    .observer(host.clone())
    .clock(Arc::new(ManualClock::new()))
    .plugin(Components)
    .plugin(BundledAssets::new(bytes))
    .plugin(CalendarPlugin::new(actions))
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
    let grants = GrantSet::try_from_iter(["calendar.use"]).unwrap();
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
fn a_screen_asks_for_access_until_it_has_it() {
    let fake = Arc::new(FakeCalendarActions::new());
    fake.set_status(StatusResult::Undetermined);
    fake.set_answer(RequestResult::Denied);
    let body = r#"assert(ui.await(calendar.status()) == "undetermined")
        assert(ui.await(calendar.request()) == "denied")
        assert(ui.await(calendar.status()) == "denied")
        ui.await(calendar.request())"#;
    run(fake.clone(), body, || fake.prompts() == 2);

    fake.set_answer(RequestResult::Granted);
    let body = r#"assert(ui.await(calendar.request()) == "granted")
        assert(ui.await(calendar.request()) == "granted")
        ui.await(calendar.sync({ name = "Classes", time_zone = "UTC", from_ms = 0, events = {} }))"#;
    run(fake.clone(), body, || fake.calendar().is_some());
    assert_eq!(fake.prompts(), 3);
}

/// Counts `status` calls and refuses to be asked for anything else.
struct Unsupported(FakeCalendarActions, AtomicUsize);
impl CalendarActions for Unsupported {
    fn status(&self) -> Result<StatusResult, ModuleFault> {
        self.1.fetch_add(1, Ordering::Relaxed);
        self.0.status()
    }
    fn request(&self) -> Result<RequestResult, ModuleFault> {
        unreachable!()
    }
    fn sync(&self, _: SyncArgs) -> Result<SyncResult, ModuleFault> {
        unreachable!()
    }
    fn remove(&self) -> Result<bool, ModuleFault> {
        unreachable!()
    }
}

#[test]
fn an_unsupported_host_only_answers_status() {
    let host = Arc::new(Unsupported(
        FakeCalendarActions::unsupported(),
        Default::default(),
    ));
    let body = r#"assert(ui.await(calendar.status()) == "unsupported")
        local calls = {
            function() ui.await(calendar.request()) end,
            function() ui.await(calendar.sync({ name = "Classes", time_zone = "UTC", from_ms = 0, events = {} })) end,
            function() ui.await(calendar.remove()) end,
        }
        for _, call in calls do
            local ok, err = pcall(call)
            assert(not ok and err.code == "unsupported")
        end
        ui.await(calendar.status())"#;
    // Two from the script and one before each other call.
    run(host.clone(), body, || host.1.load(Ordering::Relaxed) == 5);
}
