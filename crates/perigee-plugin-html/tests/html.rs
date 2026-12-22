#![forbid(unsafe_code)]

use std::collections::BTreeMap;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use perigee_builtins::{BundledAssets, Components, components};
use perigee_core::{
    Admission, BatchSink, EngineBuilder, EngineConfig, GrantPolicy, GrantSet, Limits, Manual,
    MountEvent, MountId, MountKind, MountRequest, Observer as MountObserver, Renderer, SinkError,
};
use perigee_luau::LuauFactory;
use perigee_pack::{PackSource, bundle};
use perigee_plugin_html::HtmlPlugin;
use perigee_sdk::SDK_VERSION;
use perigee_test::{FakeMeasurer, ManualClock};
use perigee_types::env::{ControlMetrics, Metrics};
use perigee_types::pack::{PackKind, PackManifest};
use perigee_types::schema::{ComponentSpec, Kind, Platform, ProviderSpec};
use perigee_types::wire::{Control, ControlKind, EnvUpdate, Target, ToEngine, ToRenderer};
use perigee_types::{AttachmentId, Env, EnvRev, PropValue, Rev, SurfaceId, Version, VersionRange};

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

#[derive(Default)]
struct Sink {
    messages: Mutex<Vec<(Target, Vec<u8>)>>,
}

impl BatchSink for Sink {
    fn deliver(&self, target: Target, message: Vec<u8>) -> Result<(), SinkError> {
        lock(&self.messages).push((target, message));
        Ok(())
    }
}

impl Sink {
    fn take(&self, target: Target) -> Vec<ToRenderer> {
        let mut messages = lock(&self.messages);
        let (mine, others): (Vec<_>, Vec<_>) =
            messages.drain(..).partition(|(to, _)| *to == target);
        *messages = others;
        mine.into_iter()
            .map(|(_, bytes)| ToRenderer::decode(&bytes).expect("valid wire message"))
            .collect()
    }
}

struct NoopObserver;

impl MountObserver for NoopObserver {
    fn notify(&self, _mount: MountId, _event: MountEvent) {}
}

fn default_renderer() -> Renderer {
    let specs = components::components();
    let control = |spec: &ComponentSpec| ProviderSpec {
        id: format!("{}.test", spec.name).into(),
        design: "@test/design".into(),
        component: spec.name.clone(),
        fingerprint: spec.fingerprint,
        behaviors: spec.behaviors.clone(),
        variants: match &spec.variants {
            Some(variants) => {
                let prop = spec.props.iter().find(|prop| prop.id == variants.prop);
                match prop.map(|prop| &prop.kind) {
                    Some(Kind::Choice(names)) => names.clone(),
                    _ => vec![],
                }
            }
            None => vec![],
        },
    };
    Renderer {
        controls: specs.iter().map(control).collect(),
        design: Some("@test/design".into()),
        overrides: BTreeMap::new(),
    }
}

fn env() -> Env {
    Env {
        viewport_px: (390, 844),
        metrics: Arc::new(Metrics {
            generation: 1,
            controls: BTreeMap::from([(
                "image".to_owned(),
                ControlMetrics {
                    min_width: 48.0,
                    min_height: 48.0,
                    ..ControlMetrics::default()
                },
            )]),
        }),
        ..Env::default()
    }
}

fn build_pack(source: &str, grants: &[&str]) -> Vec<u8> {
    let manifest = PackManifest {
        id: "@test/app".to_owned(),
        version: Version::new(1, 0),
        kind: PackKind::Code,
        entry: Some("main.luau".to_owned()),
        api: "0.1..1.0".parse().expect("range"),
        sdk: VersionRange::compatible(SDK_VERSION),
        std: "0.1..1.0".parse().expect("range"),
        components: BTreeMap::from([
            (
                "@perigee/view".to_owned(),
                VersionRange::compatible(Version::new(1, 0)),
            ),
            (
                "@perigee/text".to_owned(),
                VersionRange::compatible(Version::new(1, 0)),
            ),
        ]),
        platform_components: Default::default(),
        optional_components: Default::default(),
        modules: BTreeMap::from([(
            "@perigee/html".to_owned(),
            VersionRange::compatible(Version::new(1, 0)),
        )]),
        optional: BTreeMap::new(),
        grants: grants.iter().map(|g| (*g).to_owned()).collect(),
        codegen: Default::default(),
        files: vec![],
    };
    let files = vec![("main.luau".to_owned(), source.as_bytes().to_vec())];
    let mut entry = manifest.clone();
    entry.modules.clear();
    let mut library = manifest;
    library.id = "reader".into();
    library.grants.clear();
    // A dependency's module declaration cannot grant the entry direct access, even
    // after the dependency has imported and cached the plugin.
    let main = br#"--!strict
local setup = require("@reader/main")
assert(not pcall(function() require("@perigee/html") end))
return setup"#;
    bundle(
        "@test/app",
        vec![
            PackSource::new(entry, vec![("main.luau".into(), main.to_vec())]),
            PackSource::new(library, files),
        ],
    )
    .encode()
}

fn run_luau_with_html(html_plugin: HtmlPlugin, source: &str, grants: &[&str]) -> Vec<String> {
    let pack_bytes = build_pack(source, grants);
    let sink = Arc::new(Sink::default());
    let policy = GrantPolicy::deny_all().allow("@test/app", grants.iter().copied());
    let admission = Admission::new(Limits::default()).expect("limits");
    let engine = EngineBuilder::new(EngineConfig {
        admission,
        platform: Platform::Android,
        renderer: Some(default_renderer()),
        debug: false,
    })
    .grant_policy(policy)
    .vm_factory(LuauFactory::new())
    .text_port(Arc::new(FakeMeasurer::default()))
    .batch_sink(sink.clone())
    .observer(Arc::new(NoopObserver))
    .clock(Arc::new(ManualClock::new()))
    .plugin(Components)
    .plugin(BundledAssets::new(pack_bytes))
    .plugin(html_plugin)
    .provider("@perigee/bundled")
    .build()
    .expect("build engine");
    let mut manual: Manual = engine.manual();
    let loaded = manual
        .handle
        .load_bundle(&BTreeMap::new())
        .expect("load bundle");
    let grant_set = GrantSet::try_from_iter(grants.iter().copied()).expect("grants");
    let mount = manual
        .handle
        .mount_with_grants(
            MountRequest {
                surface: SurfaceId(1),
                kind: MountKind::Ui,
                bundle: loaded,
                env: env(),
                input: None,
            },
            grant_set,
        )
        .expect("mount");
    let target = Target {
        surface: mount.surface,
        mount_gen: mount.mount_gen,
        attachment: AttachmentId(1),
    };
    manual
        .handle
        .send(ToEngine::Control(Control {
            target,
            kind: ControlKind::Attach,
            seen: Rev(0),
        }))
        .expect("attach");
    manual
        .handle
        .send(ToEngine::Env(EnvUpdate {
            target,
            env_rev: EnvRev(1),
            env: env(),
        }))
        .expect("env");
    manual.settle();

    let mut texts = Vec::new();
    for msg in sink.take(target) {
        if let ToRenderer::Snapshot(snap) = msg {
            for node in snap.nodes {
                if let Some(PropValue::Str(s)) = node.props.get(&components::text::TEXT) {
                    texts.push(s.to_string());
                }
            }
        }
    }
    manual.handle.dispose(mount).expect("dispose");
    manual.settle();
    assert_eq!(manual.handle.usage().handles.live, 0);
    texts
}

#[test]
fn queries_a_document_and_retires_handles() {
    let source = r##"--!strict
local ui = require("@perigee/std")
local html = require("@perigee/html")
return function()
    local doc = html.parse({html = [[
        <form id="f"><input name="token" type="hidden" value="x">
        <select><option selected value="2">A &amp; B</option></select></form>
        <table><thead><tr><th>Title</th></tr></thead>
        <tbody><tr><td><a href="/x">link</a></td></tr></tbody></table>
        <script>ignored()</script><style>hidden</style>
    ]]})
    local first = html.select_first({doc=doc, selector="#f > input"})
    assert(first and first.attrs.name == "token")
    assert(html.select_first({doc=doc, selector=".missing"}) == nil)
    assert(#html.select({doc=doc,selector="input, option",max_results=10}) == 1)
    assert(html.inputs({doc=doc,form_selector="#f"})[1].value == "x")
    local option = html.options({doc=doc,selector="select"})[1]
    assert(option.text == "A & B" and option.selected)
    local rows = html.tables({doc=doc})[1].rows
    assert(rows[1].is_header_only and rows[2].cells[1].links[1].href == "/x")
    assert(html.scripts({doc=doc})[1] == "ignored()")
    local text = html.text({doc=doc})
    assert(not pcall(function() html.parse({html="too many open docs"}) end))
    assert(html.close({doc=doc}))
    assert(not pcall(function() html.text({doc=doc}) end))
    html.parse({html="owned by the mount"})
    return ui.Text({text=text})
end"##;
    let plugin = HtmlPlugin::builder()
        .max_results(1)
        .max_documents(1)
        .build();
    assert_eq!(
        run_luau_with_html(plugin, source, &["html.parse"]),
        ["A & B Title link"]
    );
}

#[test]
fn grant_is_required_and_limits_fail_without_a_partial_document() {
    let denied = r#"--!strict
local ui = require("@perigee/std")
return function()
    local ok = pcall(function() require("@perigee/html") end)
    return ui.Text({text=tostring(ok)})
end"#;
    assert_eq!(
        run_luau_with_html(HtmlPlugin::default(), denied, &[]),
        ["false"]
    );
    let bounded = r#"--!strict
local ui = require("@perigee/std")
local html = require("@perigee/html")
return function()
    for _, body in {"123456789", "<a><b>", "<a>x"} do
        assert(not pcall(function() html.parse({html=body}) end))
    end
    return ui.Text({text=html.text({doc=html.parse({html="12345678"})})})
end"#;
    let plugin = HtmlPlugin::builder()
        .max_html_bytes(8)
        .max_nodes(1)
        .max_depth(1)
        .build();
    assert_eq!(
        run_luau_with_html(plugin, bounded, &["html.parse"]),
        ["12345678"]
    );
}
