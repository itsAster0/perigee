//! End-to-end Luau and unit tests for `perigee-plugin-system` (`@perigee/system`).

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
use perigee_plugin_system::{MockSystemActions, RecordedSystemCall, SystemPlugin};
use perigee_sdk::{FileStore, MemoryFileStore, SDK_VERSION};
use perigee_test::{FakeMeasurer, ManualClock};
use perigee_types::env::{ControlMetrics, Metrics};
use perigee_types::pack::{PackKind, PackManifest};
use perigee_types::schema::{ComponentSpec, Kind, Platform, ProviderSpec};
use perigee_types::wire::{Control, ControlKind, EnvUpdate, Op, Target, ToEngine, ToRenderer};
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

fn run_system_luau(
    plugin: SystemPlugin,
    source: &str,
    grants: &[&str],
    wait_prefix: &str,
) -> String {
    let manifest = PackManifest {
        id: "@test/sys".to_owned(),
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
            "@perigee/system".to_owned(),
            VersionRange::compatible(Version::new(1, 0)),
        )]),
        optional: BTreeMap::new(),
        grants: grants.iter().map(|g| (*g).to_owned()).collect(),
        codegen: Default::default(),
        files: vec![],
    };
    let pack_bytes = bundle(
        "@test/sys",
        vec![PackSource {
            manifest,
            files: vec![("main.luau".to_owned(), source.as_bytes().to_vec())],
        }],
    )
    .encode();

    let sink = Arc::new(Sink::default());
    let policy = GrantPolicy::deny_all().allow("@test/sys", grants.iter().copied());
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
    .plugin(plugin)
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

    let mut latest = String::new();
    for _ in 0..50_000 {
        manual.settle();
        for msg in sink.take(target) {
            match msg {
                ToRenderer::Snapshot(snap) => {
                    for node in snap.nodes {
                        if let Some(PropValue::Str(s)) = node.props.get(&components::text::TEXT) {
                            latest = s.to_string();
                        }
                    }
                }
                ToRenderer::Batch(batch) => {
                    for op in batch.ops {
                        if let Op::SetText { prop, text, .. } = op
                            && prop == components::text::TEXT
                        {
                            latest = text;
                        }
                    }
                }
            }
        }
        if latest.starts_with(wait_prefix) {
            break;
        }
        std::thread::yield_now();
    }
    latest
}

#[test]
fn system_open_file_share_and_open_url_with_policy_and_grants() {
    let store = Arc::new(MemoryFileStore::default());
    let f1 = store
        .write_bytes("docs", "Report.pdf", "application/pdf", b"%PDF")
        .expect("f1");
    let f2 = store
        .write_bytes("docs", "Summary.txt", "text/plain", b"summary")
        .expect("f2");

    let mock = Arc::new(MockSystemActions::new());
    let plugin = SystemPlugin::builder(mock.clone())
        .file_store(store)
        .build();

    let script = format!(
        r#"
local ui = require("@perigee/std")
local system = require("@perigee/system")

return function()
    local status, set_status = ui.signal("pending")
    ui.spawn(function()
        local opened = ui.await(system.open_file({{ id = "{id1}" }}))
        local shared = ui.await(system.share({{
            files = {{ "{id1}", "{id2}" }},
            text = "See attached",
            title = "Reports",
        }}))
        local url_ext = ui.await(system.open_url({{ url = "https://example.org/docs" }}))
        local url_in_app = ui.await(system.open_url({{ url = "https://example.org/help", in_app = true }}))
        local ok_js, _ = pcall(function()
            return ui.await(system.open_url({{ url = "javascript:alert(1)" }}))
        end)
        local ok_file, _ = pcall(function()
            return ui.await(system.open_url({{ url = "file:///etc/passwd" }}))
        end)
        local ok_missing, _ = pcall(function()
            return ui.await(system.open_file({{ id = "missing_id" }}))
        end)
        set_status(
            "SYS:"
                .. tostring(opened)
                .. ":" .. tostring(shared)
                .. ":" .. tostring(url_ext)
                .. ":" .. tostring(url_in_app)
                .. ":" .. tostring(ok_js)
                .. ":" .. tostring(ok_file)
                .. ":" .. tostring(ok_missing)
        )
    end)
    return ui.View({{ ui.Text({{ text = status }}) }})
end
"#,
        id1 = f1.id,
        id2 = f2.id
    );

    let result = run_system_luau(
        plugin,
        &script,
        &["system.open", "system.share", "files.read"],
        "SYS:",
    );
    assert_eq!(result, "SYS:true:true:true:true:false:false:false");
    assert_eq!(
        mock.recorded_calls(),
        vec![
            RecordedSystemCall::OpenFile {
                id: f1.id.clone(),
                name: "Report.pdf".to_owned(),
                mime_type: "application/pdf".to_owned(),
            },
            RecordedSystemCall::Share {
                file_ids: vec![f1.id, f2.id],
                text: Some("See attached".to_owned()),
                title: Some("Reports".to_owned()),
            },
            RecordedSystemCall::OpenUrl {
                url: "https://example.org/docs".to_owned(),
                in_app: false,
            },
            RecordedSystemCall::OpenUrl {
                url: "https://example.org/help".to_owned(),
                in_app: true,
            },
        ]
    );
}

#[test]
fn system_open_file_returns_false_when_unhandled_and_share_files_checks_read_grant() {
    let store = Arc::new(MemoryFileStore::default());
    let f1 = store
        .write_bytes("docs", "Weird.xyz", "application/x-unknown", b"data")
        .expect("f1");

    let mock = Arc::new(MockSystemActions::new());
    mock.set_open_file_result(false);
    let plugin = SystemPlugin::builder(mock.clone())
        .file_store(store)
        .build();

    let script = format!(
        r#"
local ui = require("@perigee/std")
local system = require("@perigee/system")

return function()
    local status, set_status = ui.signal("pending")
    ui.spawn(function()
        local text_ok = ui.await(system.share({{ text = "just text" }}))
        local ok_files, _ = pcall(function()
            return ui.await(system.share({{ files = {{ "{id1}" }} }}))
        end)
        set_status("GRANT:" .. tostring(text_ok) .. ":" .. tostring(ok_files))
    end)
    return ui.View({{ ui.Text({{ text = status }}) }})
end
"#,
        id1 = f1.id
    );

    // Without files.read grant, text share succeeds while file share is denied.
    let res = run_system_luau(
        plugin.clone(),
        &script,
        &["system.open", "system.share"],
        "GRANT:",
    );
    assert_eq!(res, "GRANT:true:false");

    // With files.read, open_file returns false cleanly when no OS handler exists.
    let unhandled_script = format!(
        r#"
local ui = require("@perigee/std")
local system = require("@perigee/system")
return function()
    local status, set_status = ui.signal("pending")
    ui.spawn(function()
        local handled = ui.await(system.open_file({{ id = "{id1}" }}))
        set_status("OPEN:" .. tostring(handled))
    end)
    return ui.View({{ ui.Text({{ text = status }}) }})
end
"#,
        id1 = f1.id
    );
    let res2 = run_system_luau(
        plugin,
        &unhandled_script,
        &["system.open", "files.read"],
        "OPEN:",
    );
    assert_eq!(res2, "OPEN:false");
}

#[test]
fn system_haptic_and_confirm_device_owner_respect_grants_and_record_calls() {
    let mock = Arc::new(MockSystemActions::new());
    let plugin = SystemPlugin::builder(mock.clone()).build();

    let script = r#"
local ui = require("@perigee/std")
local system = require("@perigee/system")

return function()
    local status, set_status = ui.signal("pending")
    local h1 = system.haptic({ kind = "confirm" })
    local h2 = system.haptic({ kind = "tick" })
    ui.spawn(function()
        local authed = ui.await(system.confirm_device_owner({ reason = "Unlock vault" }))
        set_status("DONE:" .. tostring(h1) .. ":" .. tostring(h2) .. ":" .. tostring(authed))
    end)
    return ui.View({ ui.Text({ text = status }) })
end
"#;

    let res = run_system_luau(plugin.clone(), script, &["system.auth"], "DONE:");
    assert_eq!(res, "DONE:true:true:true");

    let calls = mock.recorded_calls();
    assert!(calls.contains(&RecordedSystemCall::Haptic {
        kind: perigee_plugin_system::HapticKind::Confirm,
    }));
    assert!(calls.contains(&RecordedSystemCall::Haptic {
        kind: perigee_plugin_system::HapticKind::Tick,
    }));
    assert!(calls.contains(&RecordedSystemCall::ConfirmDeviceOwner {
        reason: "Unlock vault".to_owned(),
    }));

    // Without system.auth grant, haptic still succeeds (zero grants) while confirm_device_owner is denied.
    let denied_script = r#"
local ui = require("@perigee/std")
local system = require("@perigee/system")

return function()
    local status, set_status = ui.signal("pending")
    local h = system.haptic({ kind = "toggle_on" })
    ui.spawn(function()
        local ok = pcall(function()
            return ui.await(system.confirm_device_owner({ reason = "Unlock" }))
        end)
        set_status("DENY:" .. tostring(h) .. ":" .. tostring(ok))
    end)
    return ui.View({ ui.Text({ text = status }) })
end
"#;
    let denied = run_system_luau(plugin, denied_script, &[], "DENY:");
    assert_eq!(denied, "DENY:true:false");
}

#[test]
fn confirm_device_owner_distinguishes_no_lock_from_cancelled_and_honors_pass_without_lock() {
    use perigee_plugin_system::DeviceOwnerAuthStatus;

    let mock = Arc::new(MockSystemActions::new());
    mock.set_auth_status(DeviceOwnerAuthStatus::NoLock);
    let plugin = SystemPlugin::builder(mock.clone()).build();

    let script = r#"
local ui = require("@perigee/std")
local system = require("@perigee/system")

return function()
    local out, set_out = ui.signal("pending")
    ui.spawn(function()
        local strict = ui.await(system.confirm_device_owner({ reason = "Unlock" }))
        local lenient = ui.await(system.confirm_device_owner({ reason = "Unlock", pass_without_lock = true }))
        local status = ui.await(system.confirm_device_owner_status({ reason = "Unlock" }))
        set_out("AUTH:" .. tostring(strict) .. ":" .. tostring(lenient) .. ":" .. status)
    end)
    return ui.View({ ui.Text({ text = out }) })
end
"#;
    let res = run_system_luau(plugin.clone(), script, &["system.auth"], "AUTH:");
    assert_eq!(res, "AUTH:false:true:no_lock");

    // User cancellation must still resolve false even when pass_without_lock is true.
    mock.set_auth_status(DeviceOwnerAuthStatus::Cancelled);
    let cancel_res = run_system_luau(plugin.clone(), script, &["system.auth"], "AUTH:");
    assert_eq!(cancel_res, "AUTH:false:false:cancelled");

    // Unavailable reports "unavailable" and false.
    mock.set_auth_status(DeviceOwnerAuthStatus::Unavailable);
    let unavail_res = run_system_luau(plugin, script, &["system.auth"], "AUTH:");
    assert_eq!(unavail_res, "AUTH:false:false:unavailable");
}

#[test]
fn save_and_pick_credentials_roundtrip_and_redact_password_in_debug() {
    use perigee_plugin_system::SavedCredential;

    let cred = SavedCredential {
        username: "student@example.edu".to_owned(),
        password: "super-secret-value".to_owned(),
    };
    let debug_str = format!("{cred:?}");
    assert!(debug_str.contains("student@example.edu"));
    assert!(!debug_str.contains("super-secret-value"));

    let mock = Arc::new(MockSystemActions::new());
    mock.set_saved_credential(Some(cred));
    let plugin = SystemPlugin::builder(mock.clone()).build();

    let script = r#"
local ui = require("@perigee/std")
local system = require("@perigee/system")

return function()
    local out, set_out = ui.signal("pending")
    ui.spawn(function()
        local saved = ui.await(system.save_credentials({
            username = "student@example.edu",
            password = "super-secret-value",
        }))
        local picked = ui.await(system.pick_credentials({ domain = "portal.example.edu" }))
        set_out("CRED:" .. tostring(saved) .. ":" .. (picked and picked.username or "nil") .. ":" .. (picked and picked.password or "nil"))
    end)
    return ui.View({ ui.Text({ text = out }) })
end
"#;
    let res = run_system_luau(plugin, script, &["system.auth"], "CRED:");
    assert_eq!(res, "CRED:true:student@example.edu:super-secret-value");

    let calls = mock.recorded_calls();
    assert!(calls.contains(&RecordedSystemCall::SaveCredentials {
        username: "student@example.edu".to_owned(),
    }));
    assert!(calls.contains(&RecordedSystemCall::PickCredentials {
        domain: Some("portal.example.edu".to_owned()),
    }));
}

#[test]
fn copy_text_enforces_write_only_grant_and_forwards_to_host_adapter() {
    let mock = Arc::new(MockSystemActions::new());
    let plugin = SystemPlugin::builder(mock.clone()).build();

    let script = r#"
local ui = require("@perigee/std")
local system = require("@perigee/system")

return function()
    local out, set_out = ui.signal("pending")
    ui.spawn(function()
        local ok = ui.await(system.copy_text({ text = "hello", label = "Invite", sensitive = true }))
        set_out("COPY:" .. tostring(ok))
    end)
    return ui.View({ ui.Text({ text = out }) })
end
"#;

    let res = run_system_luau(plugin.clone(), script, &["system.clipboard.write"], "COPY:");
    assert_eq!(res, "COPY:true");
    assert_eq!(mock.last_copied_text().as_deref(), Some("hello"));
    assert!(
        mock.recorded_calls()
            .contains(&RecordedSystemCall::CopyText {
                label: Some("Invite".to_owned()),
                byte_len: 5,
                sensitive: true,
            })
    );

    // Denied without `system.clipboard.write` grant.
    let denied_script = r#"
local ui = require("@perigee/std")
local system = require("@perigee/system")

return function()
    local out, set_out = ui.signal("pending")
    ui.spawn(function()
        local ok = pcall(function()
            return ui.await(system.copy_text({ text = "secret" }))
        end)
        set_out("DENY:" .. tostring(ok))
    end)
    return ui.View({ ui.Text({ text = out }) })
end
"#;
    let denied = run_system_luau(plugin, denied_script, &[], "DENY:");
    assert_eq!(denied, "DENY:false");
}

#[test]
fn print_file_enforces_grants_resolves_stored_file_and_returns_false_when_unavailable() {
    let store = Arc::new(MemoryFileStore::default());
    let file = store
        .write_bytes("docs", "report.pdf", "application/pdf", b"%PDF-1.7")
        .expect("report.pdf");
    let id = file.id;
    let mock = Arc::new(MockSystemActions::new());
    let plugin = SystemPlugin::builder(mock.clone())
        .file_store(store.clone())
        .build();

    let script = format!(
        r#"
local ui = require("@perigee/std")
local system = require("@perigee/system")

return function()
    local out, set_out = ui.signal("pending")
    ui.spawn(function()
        local ok = ui.await(system.print_file({{ id = "{id}" }}))
        local missing_ok = pcall(function()
            return ui.await(system.print_file({{ id = "missing_id" }}))
        end)
        set_out("PRINT:" .. tostring(ok) .. ":" .. tostring(missing_ok))
    end)
    return ui.View({{ ui.Text({{ text = out }}) }})
end
"#
    );

    let res = run_system_luau(
        plugin.clone(),
        &script,
        &["system.print", "files.read"],
        "PRINT:",
    );
    assert_eq!(res, "PRINT:true:false");
    assert_eq!(
        mock.recorded_calls(),
        vec![RecordedSystemCall::PrintFile {
            id: id.clone(),
            name: "report.pdf".to_owned(),
            mime_type: "application/pdf".to_owned(),
        }]
    );

    // Returns false cleanly when printing is unavailable on the host.
    mock.set_print_file_result(false);
    let unavailable_script = format!(
        r#"
local ui = require("@perigee/std")
local system = require("@perigee/system")

return function()
    local out, set_out = ui.signal("pending")
    ui.spawn(function()
        local ok = ui.await(system.print_file({{ id = "{id}" }}))
        set_out("UNAVAIL:" .. tostring(ok))
    end)
    return ui.View({{ ui.Text({{ text = out }}) }})
end
"#
    );
    let unavail = run_system_luau(
        plugin.clone(),
        &unavailable_script,
        &["system.print", "files.read"],
        "UNAVAIL:",
    );
    assert_eq!(unavail, "UNAVAIL:false");

    // Default SystemActions / UnavailableSystemActions also resolves to false when printing is unavailable.
    let unconfigured =
        SystemPlugin::builder(Arc::new(perigee_plugin_system::UnavailableSystemActions))
            .file_store(store)
            .build();
    let default_unavail = run_system_luau(
        unconfigured,
        &unavailable_script,
        &["system.print", "files.read"],
        "UNAVAIL:",
    );
    assert_eq!(default_unavail, "UNAVAIL:false");

    // Denied if either `system.print` or `files.read` is missing.
    let denied_script = format!(
        r#"
local ui = require("@perigee/std")
local system = require("@perigee/system")

return function()
    local out, set_out = ui.signal("pending")
    ui.spawn(function()
        local ok = pcall(function()
            return ui.await(system.print_file({{ id = "{id}" }}))
        end)
        set_out("DENY:" .. tostring(ok))
    end)
    return ui.View({{ ui.Text({{ text = out }}) }})
end
"#
    );
    assert_eq!(
        run_system_luau(plugin.clone(), &denied_script, &["files.read"], "DENY:"),
        "DENY:false"
    );
    assert_eq!(
        run_system_luau(plugin, &denied_script, &["system.print"], "DENY:"),
        "DENY:false"
    );
}
