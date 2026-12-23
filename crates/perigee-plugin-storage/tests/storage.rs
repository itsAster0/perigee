//! End-to-end tests for `perigee-plugin-storage` (`@perigee/storage`) against real
//! `perigee-core`, `perigee-luau`, and `perigee-pack`.

#![forbid(unsafe_code)]

use std::collections::BTreeMap;
use std::fs;
use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use perigee_builtins::{BundledAssets, Components, components};
use perigee_core::{
    Admission, BatchSink, EngineBuilder, EngineConfig, GrantPolicy, GrantSet, Limits, Manual,
    MountEvent, MountId, MountKind, MountRequest, Observer as MountObserver, Renderer, SinkError,
};
use perigee_luau::LuauFactory;
use perigee_pack::{PackSource, bundle};
use perigee_plugin_storage::{
    AtomicFileBackend, DeviceKeyCipher, DeviceKeyProvider, KvBackend, MemoryBackend, NoopCipher,
    SecretFile, StorageCipher, StorageError, StoragePlugin, StoreDefinition, StoreLimits,
};
use perigee_sdk::{SDK_VERSION, SecretError, SecretStore};
use perigee_test::{FakeMeasurer, ManualClock};
use perigee_types::env::{ControlMetrics, Metrics};
use perigee_types::pack::{PackKind, PackManifest};
use perigee_types::schema::{ComponentSpec, Kind, Platform, ProviderSpec};
use perigee_types::wire::{Control, ControlKind, EnvUpdate, Target, ToEngine, ToRenderer};
use perigee_types::{AttachmentId, Env, EnvRev, PropValue, Rev, SurfaceId, Version, VersionRange};

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

static TEMP_COUNTER: AtomicUsize = AtomicUsize::new(0);

struct TempDir(PathBuf);

impl TempDir {
    fn new(label: &str) -> Self {
        let id = TEMP_COUNTER.fetch_add(1, Ordering::Relaxed);
        let dir = std::env::temp_dir().join(format!(
            "perigee-storage-test-{label}-{}-{id}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).expect("create temp dir");
        Self(dir)
    }

    fn path(&self) -> PathBuf {
        self.0.clone()
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

/// Deterministic XOR-with-key-tag test cipher verifying encryption/decryption round-trips and
/// ensuring plaintext never appears on disk.
struct XorTestCipher(u8);

impl StorageCipher for XorTestCipher {
    fn encrypt(&self, key: &str, plaintext: &[u8]) -> Result<Vec<u8>, StorageError> {
        let salt = key.bytes().fold(self.0, u8::wrapping_add);
        let mut out = Vec::with_capacity(4 + plaintext.len());
        out.extend_from_slice(b"ENC1");
        out.extend(plaintext.iter().map(|b| b ^ salt));
        Ok(out)
    }

    fn decrypt(&self, key: &str, ciphertext: &[u8]) -> Result<Vec<u8>, StorageError> {
        let Some(body) = ciphertext.strip_prefix(b"ENC1") else {
            return Err(StorageError::Cipher("bad ciphertext magic".into()));
        };
        let salt = key.bytes().fold(self.0, u8::wrapping_add);
        Ok(body.iter().map(|b| b ^ salt).collect())
    }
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
            "@perigee/storage".to_owned(),
            VersionRange::compatible(Version::new(1, 0)),
        )]),
        optional: BTreeMap::new(),
        grants: grants.iter().map(|g| (*g).to_owned()).collect(),
        codegen: Default::default(),
        files: vec![],
    };
    let files = vec![("main.luau".to_owned(), source.as_bytes().to_vec())];
    bundle("@test/app", vec![PackSource { manifest, files }]).encode()
}

fn run_luau_with_storage(storage: StoragePlugin, source: &str, grants: &[&str]) -> Vec<String> {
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
    .plugin(storage)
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
    texts
}

#[test]
fn multi_store_plain_and_encrypted_files_persist_and_enforce_class_separation() {
    let dir = TempDir::new("multi-store");
    let prefs_path = dir.path().join("prefs/default.json");
    let cache_path = dir.path().join("cache/http-cache.json");
    let vault_path = dir.path().join("vault/secrets.json");

    let plugin = StoragePlugin::builder()
        .plain_file_store("default", &prefs_path)
        .expect("default store")
        .plain_file_store("cache", &cache_path)
        .expect("cache store")
        .secure_file_store("secure", &vault_path, Arc::new(XorTestCipher(0x5A)))
        .expect("secure store")
        .build();

    let script = r#"
local ui = require("@perigee/std")
local storage = require("@perigee/storage")

return function()
    storage.set({ key = "theme", value = "dark" })
    storage.set({ store = "cache", key = "course:cs101", value = "ok" })
    storage.set({ store = "cache", key = "course:ma102", value = "ok" })
    storage.secure_set({ key = "token", value = "super-secret-jwt" })

    -- Plain ops MUST NOT access a secure store even when named explicitly.
    local ok_cross, _ = pcall(function()
        return storage.get({ store = "secure", key = "token" })
    end)

    local stores = table.concat(storage.stores(), ",")
    local cache_keys = table.concat(storage.keys({ store = "cache", prefix = "course:" }), ",")
    local theme = storage.get({ key = "theme" }) or "nil"
    local token = storage.secure_get({ key = "token" }) or "nil"

    return ui.View({
        ui.Text({ text = "stores=" .. stores }),
        ui.Text({ text = "theme=" .. theme }),
        ui.Text({ text = "cache=" .. cache_keys }),
        ui.Text({ text = "token=" .. token }),
        ui.Text({ text = "cross_blocked=" .. tostring(not ok_cross) }),
    })
end
"#;

    let texts = run_luau_with_storage(
        plugin,
        script,
        &[
            "storage.read",
            "storage.write",
            "storage.secure_read",
            "storage.secure_write",
        ],
    );
    assert!(
        texts.contains(&"stores=cache,default,secure".to_owned()),
        "{texts:?}"
    );
    assert!(texts.contains(&"theme=dark".to_owned()), "{texts:?}");
    assert!(
        texts.contains(&"cache=course:cs101,course:ma102".to_owned()),
        "{texts:?}"
    );
    assert!(
        texts.contains(&"token=super-secret-jwt".to_owned()),
        "{texts:?}"
    );
    assert!(
        texts.contains(&"cross_blocked=true".to_owned()),
        "{texts:?}"
    );

    // Verify encrypted vault file on disk does NOT contain plaintext secret.
    let vault_disk = fs::read_to_string(&vault_path).expect("vault file exists");
    assert!(!vault_disk.contains("super-secret-jwt"));

    // Reopen fresh AtomicFileBackends from disk and verify durability across restarts.
    let reopened = StoragePlugin::builder()
        .plain_file_store("default", &prefs_path)
        .expect("reopen default")
        .secure_file_store("secure", &vault_path, Arc::new(XorTestCipher(0x5A)))
        .expect("reopen secure")
        .build();
    assert_eq!(
        reopened
            .store("default")
            .unwrap()
            .get_string("theme")
            .unwrap(),
        Some("dark".to_owned())
    );
    assert_eq!(
        reopened
            .store("secure")
            .unwrap()
            .get_string("token")
            .unwrap(),
        Some("super-secret-jwt".to_owned())
    );
}

#[test]
fn grants_and_bounds_are_strictly_enforced() {
    let limited_store =
        StoreDefinition::plain(Arc::new(MemoryBackend::new())).with_limits(StoreLimits {
            max_key_bytes: 16,
            max_value_bytes: 8,
            max_entries: 1,
        });
    let custom_gated = StoreDefinition::plain(Arc::new(MemoryBackend::new()))
        .with_extra_grants(Some("custom.read"), Some("custom.write"));

    let plugin = StoragePlugin::builder()
        .with_store("default", limited_store)
        .with_store("gated", custom_gated)
        .secure_memory_store("secure", Arc::new(NoopCipher))
        .build();

    // Only grant plain read + write (NO storage.secure_read, NO custom.read).
    let script = r#"
local ui = require("@perigee/std")
local storage = require("@perigee/storage")

return function()
    local ok_sec, _ = pcall(function() return storage.secure_get({ key = "k" }) end)
    local ok_extra, _ = pcall(function() return storage.get({ store = "gated", key = "k" }) end)
    local ok_big, _ = pcall(function() return storage.set({ key = "a", value = "123456789" }) end)
    storage.set({ key = "a", value = "1234" })
    -- Updating existing key succeeds even at max_entries = 1.
    local ok_update, _ = pcall(function() return storage.set({ key = "a", value = "5678" }) end)
    -- Inserting a second distinct key hits max_entries = 1.
    local ok_second, _ = pcall(function() return storage.set({ key = "b", value = "1" }) end)
    local val = storage.get({ key = "a" }) or "nil"

    return ui.View({
        ui.Text({ text = "sec=" .. tostring(ok_sec) }),
        ui.Text({ text = "extra=" .. tostring(ok_extra) }),
        ui.Text({ text = "big=" .. tostring(ok_big) }),
        ui.Text({ text = "upd=" .. tostring(ok_update) }),
        ui.Text({ text = "second=" .. tostring(ok_second) }),
        ui.Text({ text = "val=" .. val }),
    })
end
"#;

    let texts = run_luau_with_storage(plugin, script, &["storage.read", "storage.write"]);
    assert!(texts.contains(&"sec=false".to_owned()), "{texts:?}");
    assert!(texts.contains(&"extra=false".to_owned()), "{texts:?}");
    assert!(texts.contains(&"big=false".to_owned()), "{texts:?}");
    assert!(texts.contains(&"upd=true".to_owned()), "{texts:?}");
    assert!(texts.contains(&"second=false".to_owned()), "{texts:?}");
    assert!(texts.contains(&"val=5678".to_owned()), "{texts:?}");

    // Direct AtomicFileBackend delete + clear sanity.
    let dir = TempDir::new("delete-clear");
    let backend = AtomicFileBackend::open(dir.path().join("kv.json")).unwrap();
    backend.set("k1", b"v1").unwrap();
    backend.set("k2", b"v2").unwrap();
    assert!(backend.delete("k1").unwrap());
    assert!(!backend.delete("k1").unwrap());
    assert_eq!(backend.keys(None).unwrap(), vec!["k2".to_owned()]);
    backend.clear().unwrap();
    assert_eq!(backend.len().unwrap(), 0);
}

#[test]
fn atomic_file_backend_rejects_corrupt_files_and_rolls_back_oversized_writes() {
    let dir = TempDir::new("atomic-edge");
    let corrupt_path = dir.path().join("corrupt.json");
    fs::write(&corrupt_path, b"not valid json").expect("write corrupt");
    assert!(matches!(
        AtomicFileBackend::open(&corrupt_path),
        Err(StorageError::Corrupt(_))
    ));

    let capped_path = dir.path().join("capped.json");
    let backend = AtomicFileBackend::open_with_max_bytes(&capped_path, 128).expect("open capped");
    backend.set("k", b"small").expect("small write");
    assert!(matches!(
        backend.set("big", &[b'x'; 256]),
        Err(StorageError::LimitExceeded(_))
    ));
    // In-memory state rolled back cleanly after flush failure.
    assert_eq!(backend.get("big").unwrap(), None);
    assert_eq!(backend.get("k").unwrap(), Some(b"small".to_vec()));
}

#[test]
fn a_secret_file_keeps_secrets_and_never_replaces_one() {
    struct Device(u8);
    impl DeviceKeyProvider for Device {
        fn load_or_create(&self) -> Result<[u8; 32], StorageError> {
            Ok([self.0; 32])
        }
    }
    let dir = TempDir::new("secrets");
    let path = dir.path().join("keys/keys.json");
    let open = |device| {
        let cipher = DeviceKeyCipher::new(&Device(device)).unwrap();
        SecretFile::new(&path, Arc::new(cipher))
    };
    assert_eq!(open(1).load("a"), Ok(None));
    assert_eq!(open(1).add("a", b"first secret"), Ok(true));
    assert_eq!(open(1).add("a", b"second secret"), Ok(false));
    assert_eq!(open(1).load("a"), Ok(Some(b"first secret".to_vec())));
    let stored = fs::read_to_string(&path).unwrap();
    assert!(!stored.contains("secret"));

    // Another device can neither read nor replace it. It can only delete it.
    assert_eq!(open(2).load("a"), Err(SecretError::Unavailable));
    assert_eq!(open(2).add("a", b"third secret"), Ok(false));
    assert_eq!(fs::read_to_string(&path).unwrap(), stored);
    assert_eq!(open(2).delete("a"), Ok(true));
    assert_eq!(open(1).load("a"), Ok(None));
    assert_eq!(open(1).delete("a"), Ok(false));

    let file = open(1);
    for n in 0..256 {
        assert_eq!(file.add(&n.to_string(), b"x"), Ok(true));
    }
    assert_eq!(file.add("one more", b"x"), Err(SecretError::Full));
    assert_eq!(file.load("255"), Ok(Some(b"x".to_vec())));

    // A broken file is no empty one.
    fs::write(&path, "not json").unwrap();
    assert_eq!(file.load("0"), Err(SecretError::Unavailable));
    assert_eq!(file.add("0", b"y"), Err(SecretError::Unavailable));
    assert_eq!(fs::read_to_string(&path).unwrap(), "not json");
}
