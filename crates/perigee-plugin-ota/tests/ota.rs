//! End-to-end tests for `perigee-plugin-ota` (`@perigee/ota`) against real `perigee-core`,
//! `perigee-luau`, `perigee-pack`, and `BundledAssets`.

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
use perigee_plugin_ota::{
    BootSource, FetchedUpdate, OtaContext, OtaError, OtaManifest, OtaManifestCandidate, OtaPlugin,
    OtaPolicy, OtaSource, OtaTransport, ReadOnlyBundleSource, ReadOnlyOtaProvider,
    ReadOnlyResolution, StageOutcome, TransportError, UpdateCheck, VerifyError, blake3_hex,
    sha256_hex,
};
use perigee_sdk::{BundleProvider, BundleRequest, ProviderError, SDK_VERSION};
use perigee_test::{FakeMeasurer, ManualClock};
use perigee_types::env::{ControlMetrics, Metrics};
use perigee_types::pack::{Candidate, Hash, Installed, PackKind, PackManifest};
use perigee_types::schema::{ComponentSpec, Kind, Platform, ProviderSpec};
use perigee_types::wire::{Ack, Control, ControlKind, EnvUpdate, Target, ToEngine, ToRenderer};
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
            "perigee-ota-test-{label}-{}-{id}",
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

#[derive(Default)]
struct MountEvents(Mutex<Vec<(MountId, MountEvent)>>);

impl MountObserver for MountEvents {
    fn notify(&self, mount: MountId, event: MountEvent) {
        lock(&self.0).push((mount, event));
    }
}

impl MountEvents {
    fn take(&self, mount: MountId) -> Vec<MountEvent> {
        let mut all = lock(&self.0);
        let (mine, others): (Vec<_>, Vec<_>) = all.drain(..).partition(|(id, _)| *id == mount);
        *all = others;
        mine.into_iter().map(|(_, ev)| ev).collect()
    }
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

fn make_bundle(label: &str, extra_luau: &str, grants: &[&str], needs_ota: bool) -> Vec<u8> {
    let modules = if needs_ota {
        BTreeMap::from([(
            "@perigee/ota".to_owned(),
            VersionRange::compatible(Version::new(1, 0)),
        )])
    } else {
        BTreeMap::new()
    };
    let source = format!(
        r#"--!strict
local ui = require("@perigee/std")
{extra_luau}
return function()
    return ui.View({{
        ui.Text({{ text = "{label}" }}),
    }})
end
"#
    );
    make_bundle_from_source(&source, grants, modules)
}

fn make_bundle_from_source(
    source: &str,
    grants: &[&str],
    modules: BTreeMap<String, VersionRange>,
) -> Vec<u8> {
    let range = |text: &str| text.parse().expect("valid range");
    let manifest = PackManifest {
        id: "@test/app".to_owned(),
        version: Version::new(0, 1),
        kind: PackKind::Code,
        entry: Some("main.luau".to_owned()),
        api: range("0.1..1.0"),
        sdk: VersionRange::compatible(SDK_VERSION),
        std: range("0.1..1.0"),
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
        platform_components: BTreeMap::new(),
        optional_components: BTreeMap::new(),
        modules,
        optional: BTreeMap::new(),
        grants: grants.iter().map(|g| (*g).to_owned()).collect(),
        codegen: Default::default(),
        files: vec![],
    };
    let files = vec![("main.luau".to_owned(), source.as_bytes().to_vec())];
    bundle("@test/app", vec![PackSource { manifest, files }]).encode()
}

fn build_manual_engine(
    ota: OtaPlugin,
    policy: GrantPolicy,
) -> (Manual, Arc<Sink>, Arc<MountEvents>) {
    let sink = Arc::new(Sink::default());
    let events = Arc::new(MountEvents::default());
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
    .observer(events.clone())
    .clock(Arc::new(ManualClock::new()))
    .plugin(Components)
    .plugin(ota)
    .provider(OtaPlugin::PROVIDER)
    .build()
    .expect("build engine");
    (engine.manual(), sink, events)
}

fn mount_and_extract_texts(
    manual: &mut Manual,
    sink: &Sink,
    grants: &[&str],
    confirm_healthy: bool,
) -> (MountId, Vec<String>) {
    let bundle = manual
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
                bundle,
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

    let messages = sink.take(target);
    let mut texts = Vec::new();
    let mut rev = Rev(0);
    for msg in messages {
        if let ToRenderer::Snapshot(snap) = msg {
            rev = snap.rev;
            for node in snap.nodes {
                if let Some(PropValue::Str(s)) = node.props.get(&components::text::TEXT) {
                    texts.push(s.to_string());
                }
            }
        }
    }

    if confirm_healthy && rev.0 > 0 {
        manual
            .handle
            .send(ToEngine::Ack(Ack { target, rev }))
            .expect("ack");
        manual
            .handle
            .send(ToEngine::Control(Control {
                target,
                kind: ControlKind::ConfirmHealthy,
                seen: rev,
            }))
            .expect("confirm healthy");
        manual.settle();
    }

    (mount, texts)
}

#[derive(Clone)]
struct FakeTransport {
    manifest: Arc<Mutex<Vec<u8>>>,
    bundle: Arc<Mutex<Vec<u8>>>,
    manifest_fetches: Arc<AtomicUsize>,
    bundle_fetches: Arc<AtomicUsize>,
}

impl FakeTransport {
    fn new(manifest: &OtaManifest, bundle: Vec<u8>) -> Self {
        Self {
            manifest: Arc::new(Mutex::new(
                serde_json::to_vec(manifest).expect("serialize manifest"),
            )),
            bundle: Arc::new(Mutex::new(bundle)),
            manifest_fetches: Arc::new(AtomicUsize::new(0)),
            bundle_fetches: Arc::new(AtomicUsize::new(0)),
        }
    }

    fn bundle_fetches(&self) -> usize {
        self.bundle_fetches.load(Ordering::Relaxed)
    }
}

impl OtaTransport for FakeTransport {
    fn fetch_manifest(
        &self,
        _context: &OtaContext,
        max_bytes: usize,
    ) -> Result<Vec<u8>, TransportError> {
        self.manifest_fetches.fetch_add(1, Ordering::Relaxed);
        let bytes = lock(&self.manifest).clone();
        if bytes.len() > max_bytes {
            return Err(TransportError::TooLarge);
        }
        Ok(bytes)
    }

    fn fetch_bundle(
        &self,
        _manifest: &OtaManifest,
        _context: &OtaContext,
        max_bytes: usize,
    ) -> Result<Vec<u8>, TransportError> {
        self.bundle_fetches.fetch_add(1, Ordering::Relaxed);
        let bytes = lock(&self.bundle).clone();
        if bytes.len() > max_bytes {
            return Err(TransportError::TooLarge);
        }
        Ok(bytes)
    }
}

#[test]
fn full_ota_lifecycle_stage_trial_promote_and_short_circuit() {
    let dir = TempDir::new("lifecycle");
    let v1_bundle = make_bundle("v1-bundled", "", &[], false);
    let v2_bundle = make_bundle("v2-ota", "", &[], false);

    let v2_manifest = OtaManifest {
        version: "2.0.0".to_owned(),
        url: "https://updates.example.com/v2.bundle".to_owned(),
        blake3: Some(blake3_hex(&v2_bundle)),
        sha256: Some(sha256_hex(&v2_bundle)),
        size: v2_bundle.len() as u64,
        ..OtaManifest::default()
    };
    let transport = FakeTransport::new(&v2_manifest, v2_bundle.clone());

    // Boot 1: Fresh install boots BundledAssets fallback, then stages v2 via OtaTransport.
    let ota1 = OtaPlugin::builder(dir.path(), BundledAssets::new(v1_bundle.clone()))
        .default_manifest_url("https://updates.example.com/manifest.json")
        .transport(transport.clone())
        .build()
        .expect("build ota1");
    let ctrl1 = ota1.controller();
    let (mut manual1, sink1, _) = build_manual_engine(ota1, GrantPolicy::deny_all());
    let (_, texts1) = mount_and_extract_texts(&mut manual1, &sink1, &[], true);
    assert_eq!(texts1, vec!["v1-bundled"]);
    assert_eq!(ctrl1.status().source, BootSource::Bundled);
    assert!(ctrl1.status().healthy);

    let staged = ctrl1.check_and_stage(None).expect("stage v2");
    let StageOutcome::Staged {
        hash: v2_hash,
        version,
    } = staged
    else {
        panic!("expected Staged, got {staged:?}");
    };
    assert_eq!(version, "2.0.0");
    assert_eq!(transport.bundle_fetches(), 1);
    assert_eq!(
        ctrl1.status().staged_hash.as_deref(),
        Some(v2_hash.as_str())
    );
    assert_eq!(ctrl1.status().staged_attempts, 0);

    // Second check short-circuits BEFORE downloading the bundle again.
    assert_eq!(
        ctrl1.check_and_stage(None).expect("up to date"),
        StageOutcome::UpToDate
    );
    assert_eq!(transport.bundle_fetches(), 1);

    // Boot 2: Loads staged v2 in Trial mode, increments attempts on disk before mount, then promotes on MountHealthy.
    let ota2 = OtaPlugin::builder(dir.path(), BundledAssets::new(v1_bundle.clone()))
        .default_manifest_url("https://updates.example.com/manifest.json")
        .transport(transport.clone())
        .build()
        .expect("build ota2");
    let ctrl2 = ota2.controller();
    let (mut manual2, sink2, _) = build_manual_engine(ota2, GrantPolicy::deny_all());
    let (mount2, texts2) = mount_and_extract_texts(&mut manual2, &sink2, &[], false);
    assert_eq!(texts2, vec!["v2-ota"]);
    assert_eq!(ctrl2.status().source, BootSource::Trial);
    assert!(!ctrl2.status().healthy);
    assert_eq!(ctrl2.status().staged_attempts, 1);

    // Confirm healthy -> promotes Trial -> Active and clears Trial.
    let target2 = Target {
        surface: mount2.surface,
        mount_gen: mount2.mount_gen,
        attachment: AttachmentId(1),
    };
    manual2
        .handle
        .send(ToEngine::Ack(Ack {
            target: target2,
            rev: Rev(1),
        }))
        .expect("ack");
    manual2
        .handle
        .send(ToEngine::Control(Control {
            target: target2,
            kind: ControlKind::ConfirmHealthy,
            seen: Rev(1),
        }))
        .expect("confirm healthy");
    manual2.settle();

    let s2 = ctrl2.status();
    assert_eq!(s2.source, BootSource::Active);
    assert!(s2.healthy);
    assert_eq!(s2.active_hash.as_deref(), Some(v2_hash.as_str()));
    assert_eq!(s2.active_version.as_deref(), Some("2.0.0"));
    assert_eq!(s2.staged_hash, None);

    // Boot 3: Boots directly from promoted Active slot.
    let ota3 = OtaPlugin::builder(dir.path(), BundledAssets::new(v1_bundle))
        .default_manifest_url("https://updates.example.com/manifest.json")
        .transport(transport.clone())
        .build()
        .expect("build ota3");
    let ctrl3 = ota3.controller();
    let (mut manual3, sink3, _) = build_manual_engine(ota3, GrantPolicy::deny_all());
    let (_, texts3) = mount_and_extract_texts(&mut manual3, &sink3, &[], true);
    assert_eq!(texts3, vec!["v2-ota"]);
    assert_eq!(ctrl3.status().source, BootSource::Active);
    assert_eq!(
        ctrl3.check_and_stage(None).expect("already active"),
        StageOutcome::UpToDate
    );
    assert_eq!(transport.bundle_fetches(), 1);
}

#[test]
fn crash_before_healthy_auto_rolls_back_and_quarantines_bad_trial() {
    let dir = TempDir::new("crash-rollback");
    let v1_bundle = make_bundle("v1-bundled", "", &[], false);
    let v2_good = make_bundle("v2-good", "", &[], false);
    let v3_crash = make_bundle("v3-crash", "", &[], false);

    // Boot 1: Stage & promote v2-good to Active.
    let ota1 = OtaPlugin::from_bundled(dir.path(), v1_bundle.clone())
        .build()
        .expect("ota1");
    let ctrl1 = ota1.controller();
    let (mut m1, s1, _) = build_manual_engine(ota1, GrantPolicy::deny_all());
    let _ = mount_and_extract_texts(&mut m1, &s1, &[], true);
    ctrl1
        .stage_bytes("2.0.0", v2_good.clone(), None)
        .expect("stage v2");

    let ota2 = OtaPlugin::from_bundled(dir.path(), v1_bundle.clone())
        .build()
        .expect("ota2");
    let ctrl2 = ota2.controller();
    let (mut m2, s2, _) = build_manual_engine(ota2, GrantPolicy::deny_all());
    let (_, texts2) = mount_and_extract_texts(&mut m2, &s2, &[], true);
    assert_eq!(texts2, vec!["v2-good"]);
    assert_eq!(ctrl2.status().source, BootSource::Active);

    // Stage v3-crash.
    let StageOutcome::Staged { hash: v3_hash, .. } = ctrl2
        .stage_bytes("3.0.0", v3_crash.clone(), None)
        .expect("stage v3")
    else {
        panic!("expected v3 staged");
    };

    // Boot 3: Starts loading v3-crash in Trial mode, then process crashes BEFORE MountHealthy!
    let ota3 = OtaPlugin::from_bundled(dir.path(), v1_bundle.clone())
        .build()
        .expect("ota3");
    let ctrl3 = ota3.controller();
    let (mut m3, s3, _) = build_manual_engine(ota3, GrantPolicy::deny_all());
    let (_, texts3) = mount_and_extract_texts(&mut m3, &s3, &[], false);
    assert_eq!(texts3, vec!["v3-crash"]);
    assert_eq!(ctrl3.status().staged_attempts, 1);
    drop(m3); // Simulated abrupt crash without ConfirmHealthy!

    // Boot 4: Automatically detects attempts >= 1, quarantines v3, and rolls back to Active v2-good!
    let ota4 = OtaPlugin::from_bundled(dir.path(), v1_bundle)
        .build()
        .expect("ota4");
    let ctrl4 = ota4.controller();
    let (mut m4, s4, _) = build_manual_engine(ota4, GrantPolicy::deny_all());
    let (_, texts4) = mount_and_extract_texts(&mut m4, &s4, &[], true);
    assert_eq!(texts4, vec!["v2-good"]);
    assert_eq!(ctrl4.status().source, BootSource::Active);
    assert!(ctrl4.is_quarantined(&v3_hash));
    assert_eq!(ctrl4.status().quarantined_count, 1);

    // Attempting to re-stage the quarantined v3 bundle is refused.
    assert_eq!(
        ctrl4.stage_bytes("3.0.0", v3_crash, None),
        Err(OtaError::Quarantined(v3_hash))
    );
}

#[test]
fn mount_failed_immediately_quarantines_broken_trial_bundle() {
    let dir = TempDir::new("mount-failed");
    let v1_bundle = make_bundle("v1-safe", "", &[], false);
    // Bundle that throws during initial mount so the engine emits LifecycleEvent::MountFailed!
    let broken_bundle = make_bundle("v2-broken", r#"error("boom during setup")"#, &[], false);

    let ota1 = OtaPlugin::from_bundled(dir.path(), v1_bundle.clone())
        .build()
        .expect("ota1");
    let ctrl1 = ota1.controller();
    let (mut m1, s1, _) = build_manual_engine(ota1, GrantPolicy::deny_all());
    let _ = mount_and_extract_texts(&mut m1, &s1, &[], true);
    let StageOutcome::Staged { hash: bad_hash, .. } = ctrl1
        .stage_bytes("2.0.0-bad", broken_bundle, None)
        .expect("stage broken")
    else {
        panic!("expected staged");
    };

    // Boot 2: Broken trial fails to mount -> Observer receives MountFailed -> immediately quarantined.
    let ota2 = OtaPlugin::from_bundled(dir.path(), v1_bundle.clone())
        .build()
        .expect("ota2");
    let ctrl2 = ota2.controller();
    let (mut m2, s2, events2) = build_manual_engine(ota2, GrantPolicy::deny_all());
    let (mount2, _) = mount_and_extract_texts(&mut m2, &s2, &[], false);
    let heard = events2.take(mount2);
    assert!(
        heard
            .iter()
            .any(|ev| matches!(ev, MountEvent::Failed { .. })),
        "expected MountEvent::Failed, got {heard:?}"
    );
    assert!(ctrl2.is_quarantined(&bad_hash));
    assert_eq!(ctrl2.status().staged_hash, None);

    // Boot 3: Cleanly falls back to BundledAssets.
    let ota3 = OtaPlugin::from_bundled(dir.path(), v1_bundle)
        .build()
        .expect("ota3");
    let ctrl3 = ota3.controller();
    let (mut m3, s3, _) = build_manual_engine(ota3, GrantPolicy::deny_all());
    let (_, texts3) = mount_and_extract_texts(&mut m3, &s3, &[], true);
    assert_eq!(texts3, vec!["v1-safe"]);
    assert_eq!(ctrl3.status().source, BootSource::Bundled);
}

#[test]
fn rejects_digest_mismatch_incompatible_pack_and_custom_policy_signature() {
    let dir = TempDir::new("verify-policy");
    let v1_bundle = make_bundle("v1", "", &[], false);
    let v2_bundle = make_bundle("v2", "", &[], false);
    let incompatible_bundle = make_bundle_from_source(
        r#"--!strict
local ui = require("@perigee/std")
return function()
    return ui.View({ ui.Text({ text = "incompat" }) })
end
"#,
        &[],
        BTreeMap::from([(
            "@missing/module".to_owned(),
            VersionRange::compatible(Version::new(1, 0)),
        )]),
    );

    struct SignedPolicy;
    impl OtaPolicy for SignedPolicy {
        fn verify_bundle(
            &self,
            update: &FetchedUpdate,
            bundle_hash: Hash,
            _context: &OtaContext,
        ) -> Result<(), String> {
            let expected = format!("sig:{bundle_hash}");
            if update.signature.as_deref() == Some(expected.as_str()) {
                Ok(())
            } else {
                Err("invalid signature".to_owned())
            }
        }
    }

    let ota = OtaPlugin::from_bundled(dir.path(), v1_bundle)
        .policy(SignedPolicy)
        .build()
        .expect("build ota");
    let ctrl = ota.controller();
    let (mut m, s, _) = build_manual_engine(ota, GrantPolicy::deny_all());
    let _ = mount_and_extract_texts(&mut m, &s, &[], true);

    // 1. Bad BLAKE3 digest rejected.
    let err = ctrl
        .stage_update(
            FetchedUpdate {
                version: "2.0".to_owned(),
                bytes: v2_bundle.clone(),
                blake3: Some("0".repeat(64)),
                sha256: None,
                signature: None,
                metadata: serde_json::Value::Null,
            },
            None,
        )
        .unwrap_err();
    assert_eq!(
        err,
        OtaError::Verify(VerifyError::DigestMismatch {
            algorithm: "blake3"
        })
    );

    // 2. Bad SHA-256 digest rejected.
    let err = ctrl
        .stage_update(
            FetchedUpdate {
                version: "2.0".to_owned(),
                bytes: v2_bundle.clone(),
                blake3: None,
                sha256: Some("f".repeat(64)),
                signature: None,
                metadata: serde_json::Value::Null,
            },
            None,
        )
        .unwrap_err();
    assert_eq!(
        err,
        OtaError::Verify(VerifyError::DigestMismatch {
            algorithm: "sha256"
        })
    );

    // 3. Incompatible required module rejected before staging.
    let err = ctrl
        .stage_update(
            FetchedUpdate {
                version: "3.0".to_owned(),
                bytes: incompatible_bundle,
                blake3: None,
                sha256: None,
                signature: None,
                metadata: serde_json::Value::Null,
            },
            None,
        )
        .unwrap_err();
    assert!(matches!(
        err,
        OtaError::Verify(VerifyError::Incompatible(_))
    ));

    // 4. Valid digests + compatible pack but wrong signature rejected by custom OtaPolicy.
    let err = ctrl
        .stage_update(
            FetchedUpdate {
                version: "2.0".to_owned(),
                bytes: v2_bundle.clone(),
                blake3: Some(blake3_hex(&v2_bundle)),
                sha256: Some(sha256_hex(&v2_bundle)),
                signature: Some("sig:wrong".to_owned()),
                metadata: serde_json::Value::Null,
            },
            None,
        )
        .unwrap_err();
    assert!(matches!(err, OtaError::PolicyRejected(_)));

    // 5. Valid signature + SHA-256 passes and stages cleanly.
    let candidate = perigee_types::pack::Candidate::decode(&v2_bundle).expect("decode");
    let bundle_hash = perigee_plugin_ota::content_hash(&candidate.manifest);
    let outcome = ctrl
        .stage_update(
            FetchedUpdate {
                version: "2.0".to_owned(),
                bytes: v2_bundle.clone(),
                blake3: None,
                sha256: Some(sha256_hex(&v2_bundle)),
                signature: Some(format!("sig:{bundle_hash}")),
                metadata: serde_json::Value::Null,
            },
            None,
        )
        .expect("signed update accepted");
    assert_eq!(
        outcome,
        StageOutcome::Staged {
            hash: bundle_hash.to_string(),
            version: "2.0".to_owned(),
        }
    );
}

#[test]
fn custom_ota_source_and_luau_module_enforce_grants_and_stage_async() {
    let dir = TempDir::new("luau-module");

    struct CustomSource(Vec<u8>);
    impl OtaSource for CustomSource {
        fn check_and_fetch(
            &self,
            context: &OtaContext,
            _policy: &dyn OtaPolicy,
            _max_manifest_bytes: usize,
            _max_bundle_bytes: usize,
        ) -> Result<UpdateCheck, TransportError> {
            assert_eq!(context.manifest_url, "https://custom.example.com/feed");
            Ok(UpdateCheck::Available(FetchedUpdate {
                version: "9.9.9".to_owned(),
                bytes: self.0.clone(),
                blake3: Some(blake3_hex(&self.0)),
                sha256: None,
                signature: None,
                metadata: serde_json::json!({ "channel": "canary" }),
            }))
        }
    }

    let v2_bundle = make_bundle("v2-from-luau", "", &[], false);

    let luau_source = r#"--!strict
local ui = require("@perigee/std")
local ota = require("@perigee/ota")

return function()
    local label, set_label = ui.signal("booting")
    ui.spawn(function()
        local initial = ota.status()
        assert(initial.source == "bundled", "expected bundled source")
        ota.set_manifest_url({ url = "https://custom.example.com/feed" })
        local res = ui.await(ota.check_and_stage())
        if res.outcome == "staged" and res.version ~= nil then
            set_label("staged:" .. res.version)
        else
            set_label("outcome:" .. res.outcome)
        end
    end)
    return ui.View({
        ui.Text({ text = label }),
    })
end
"#;
    let v1_luau_bundle = make_bundle_from_source(
        luau_source,
        &["ota.read", "ota.update"],
        BTreeMap::from([(
            "@perigee/ota".to_owned(),
            VersionRange::compatible(Version::new(1, 0)),
        )]),
    );

    // 1. Grant policy denying ota.update prevents mutation (only ota.read granted).
    let ota_denied = OtaPlugin::from_bundled(dir.path(), v1_luau_bundle.clone())
        .source(CustomSource(v2_bundle.clone()))
        .build()
        .expect("ota denied");
    let ctrl_denied = ota_denied.controller();
    let (mut m_denied, s_denied, events_denied) = build_manual_engine(
        ota_denied,
        GrantPolicy::deny_all().allow("@test/app", ["ota.read"]),
    );
    let (mount_denied, _) = mount_and_extract_texts(&mut m_denied, &s_denied, &["ota.read"], false);
    assert_eq!(ctrl_denied.status().staged_hash, None);
    let _ = events_denied.take(mount_denied);

    // 2. Granting both ota.read and ota.update lets Luau set URL and stage asynchronously.
    let ota_ok = OtaPlugin::from_bundled(dir.path(), v1_luau_bundle)
        .source(CustomSource(v2_bundle))
        .build()
        .expect("ota ok");
    let ctrl_ok = ota_ok.controller();
    let (mut m_ok, s_ok, _) = build_manual_engine(
        ota_ok,
        GrantPolicy::deny_all().allow("@test/app", ["ota.read", "ota.update"]),
    );
    let _ = mount_and_extract_texts(&mut m_ok, &s_ok, &["ota.read", "ota.update"], true);
    for _ in 0..50_000 {
        m_ok.settle();
        if ctrl_ok.status().staged_version.as_deref() == Some("9.9.9") {
            break;
        }
        std::thread::yield_now();
    }
    assert_eq!(ctrl_ok.status().staged_version.as_deref(), Some("9.9.9"));
    assert_eq!(
        ctrl_ok.status().manifest_url.as_deref(),
        Some("https://custom.example.com/feed")
    );

    // Manual rollback clears staged OTA cleanly.
    assert!(ctrl_ok.rollback().expect("rollback"));
    assert_eq!(ctrl_ok.status().staged_hash, None);
    assert!(!ctrl_ok.rollback().expect("idempotent rollback"));
}

#[test]
fn ephemeral_host_without_ota_dir_falls_back_cleanly() {
    let v1_bundle = make_bundle("v1-ephemeral", "", &[], false);
    let ota = OtaPlugin::from_bundled(None, v1_bundle)
        .build()
        .expect("ephemeral ota");
    let ctrl = ota.controller();
    let (mut manual, sink, _) = build_manual_engine(ota, GrantPolicy::deny_all());
    let (_, texts) = mount_and_extract_texts(&mut manual, &sink, &[], true);
    assert_eq!(texts, vec!["v1-ephemeral"]);
    assert_eq!(ctrl.status().source, BootSource::Bundled);
    assert_eq!(
        ctrl.set_manifest_url("https://example.com/m.json"),
        Err(OtaError::StorageUnavailable)
    );
    assert_eq!(ctrl.rollback(), Err(OtaError::StorageUnavailable));
}

#[test]
fn corrupt_staged_bundle_on_disk_quarantines_and_falls_back_cleanly() {
    let dir = TempDir::new("corrupt-disk");
    let v1_bundle = make_bundle("v1-fallback", "", &[], false);
    let v2_bundle = make_bundle("v2-staged", "", &[], false);

    let ota1 = OtaPlugin::from_bundled(dir.path(), v1_bundle.clone())
        .build()
        .expect("ota1");
    let ctrl1 = ota1.controller();
    let (mut m1, s1, _) = build_manual_engine(ota1, GrantPolicy::deny_all());
    let _ = mount_and_extract_texts(&mut m1, &s1, &[], true);
    let StageOutcome::Staged { hash: v2_hash, .. } = ctrl1
        .stage_bytes("2.0.0", v2_bundle, None)
        .expect("stage v2")
    else {
        panic!("expected staged");
    };

    // Corrupt the staged bundle file on disk.
    let bundle_file = dir.path().join("bundles").join(format!("{v2_hash}.bundle"));
    fs::write(&bundle_file, b"corrupted bytes").expect("corrupt file");

    // Next boot detects corruption, quarantines the hash, deletes the bad file, and boots fallback!
    let ota2 = OtaPlugin::from_bundled(dir.path(), v1_bundle)
        .build()
        .expect("ota2");
    let ctrl2 = ota2.controller();
    let (mut m2, s2, _) = build_manual_engine(ota2, GrantPolicy::deny_all());
    let (_, texts2) = mount_and_extract_texts(&mut m2, &s2, &[], true);
    assert_eq!(texts2, vec!["v1-fallback"]);
    assert_eq!(ctrl2.status().source, BootSource::Bundled);
    assert!(ctrl2.is_quarantined(&v2_hash));
    assert!(!bundle_file.exists());
}

#[test]
fn tiered_manifest_selects_highest_compatible_candidate_using_auto_targeting() {
    let dir = TempDir::new("tiered-candidates");
    let v1_bundle = make_bundle("v1-base", "", &[], false);
    let v2_android = make_bundle("v2-android-track", "", &[], false);
    let v2_ios = make_bundle("v2-ios-track", "", &[], false);
    let v3_future = make_bundle("v3-future-engine", "", &[], false);

    let tiered_manifest = OtaManifest {
        version: "2.0.0".to_owned(),
        candidates: vec![
            // Future engine tier (min 9.0) must be skipped by this 0.1 engine.
            OtaManifestCandidate {
                version: "3.0.0".to_owned(),
                url: "https://updates.example.com/v3.bundle".to_owned(),
                blake3: Some(blake3_hex(&v3_future)),
                size: v3_future.len() as u64,
                min_engine_api: Some("9.0".to_owned()),
                ..OtaManifestCandidate::default()
            },
            // Generic compatible track (no platform filter).
            OtaManifestCandidate {
                version: "2.0.0-generic".to_owned(),
                url: "https://updates.example.com/v2-ios.bundle".to_owned(),
                blake3: Some(blake3_hex(&v2_ios)),
                size: v2_ios.len() as u64,
                min_engine_api: Some("0.1".to_owned()),
                max_engine_api: Some("1.0".to_owned()),
                ..OtaManifestCandidate::default()
            },
            // Android-specific track at same engine tier beats generic track!
            OtaManifestCandidate {
                version: "2.0.0-android".to_owned(),
                url: "https://updates.example.com/v2-android.bundle".to_owned(),
                blake3: Some(blake3_hex(&v2_android)),
                size: v2_android.len() as u64,
                min_engine_api: Some("0.1".to_owned()),
                max_engine_api: Some("1.0".to_owned()),
                platform: Some("android".to_owned()),
                ..OtaManifestCandidate::default()
            },
            // iOS-specific track must be skipped on Android.
            OtaManifestCandidate {
                version: "2.0.0-ios".to_owned(),
                url: "https://updates.example.com/v2-ios.bundle".to_owned(),
                blake3: Some(blake3_hex(&v2_ios)),
                size: v2_ios.len() as u64,
                min_engine_api: Some("0.1".to_owned()),
                platform: Some("ios".to_owned()),
                ..OtaManifestCandidate::default()
            },
        ],
        ..OtaManifest::default()
    };

    struct TieredTransport {
        manifest_json: Vec<u8>,
        bundles: BTreeMap<String, Vec<u8>>,
        seen_targeting: Mutex<Option<BTreeMap<String, String>>>,
    }
    impl OtaTransport for TieredTransport {
        fn fetch_manifest(
            &self,
            context: &OtaContext,
            _max_bytes: usize,
        ) -> Result<Vec<u8>, TransportError> {
            *lock(&self.seen_targeting) = Some(context.targeting.clone());
            Ok(self.manifest_json.clone())
        }
        fn fetch_bundle(
            &self,
            manifest: &OtaManifest,
            _context: &OtaContext,
            _max_bytes: usize,
        ) -> Result<Vec<u8>, TransportError> {
            self.bundles
                .get(&manifest.url)
                .cloned()
                .ok_or_else(|| TransportError::Rejected(format!("unknown url {}", manifest.url)))
        }
    }

    let transport = Arc::new(TieredTransport {
        manifest_json: serde_json::to_vec(&tiered_manifest).expect("serialize tiered"),
        bundles: BTreeMap::from([
            (
                "https://updates.example.com/v2-android.bundle".to_owned(),
                v2_android.clone(),
            ),
            (
                "https://updates.example.com/v2-ios.bundle".to_owned(),
                v2_ios.clone(),
            ),
            (
                "https://updates.example.com/v3.bundle".to_owned(),
                v3_future.clone(),
            ),
        ]),
        seen_targeting: Mutex::new(None),
    });

    struct ArcTransport(Arc<TieredTransport>);
    impl OtaTransport for ArcTransport {
        fn fetch_manifest(
            &self,
            context: &OtaContext,
            max_bytes: usize,
        ) -> Result<Vec<u8>, TransportError> {
            self.0.fetch_manifest(context, max_bytes)
        }
        fn fetch_bundle(
            &self,
            manifest: &OtaManifest,
            context: &OtaContext,
            max_bytes: usize,
        ) -> Result<Vec<u8>, TransportError> {
            self.0.fetch_bundle(manifest, context, max_bytes)
        }
    }

    let ota1 = OtaPlugin::builder(dir.path(), BundledAssets::new(v1_bundle.clone()))
        .default_manifest_url("https://updates.example.com/tiered.json")
        .transport(ArcTransport(transport.clone()))
        .build()
        .expect("ota1");
    let ctrl1 = ota1.controller();
    let (mut m1, s1, _) = build_manual_engine(ota1, GrantPolicy::deny_all());
    let _ = mount_and_extract_texts(&mut m1, &s1, &[], true);

    let outcome = ctrl1.check_and_stage(None).expect("stage tiered");
    match outcome {
        StageOutcome::Staged { version, .. } => assert_eq!(version, "2.0.0-android"),
        other => panic!("expected android track staged, got {other:?}"),
    }

    let seen = lock(&transport.seen_targeting)
        .clone()
        .expect("targeting populated");
    assert_eq!(seen.get("engine_api").map(String::as_str), Some("0.1"));
    assert_eq!(seen.get("sdk").map(String::as_str), Some("0.1"));
    assert_eq!(seen.get("std").map(String::as_str), Some("0.1"));
    assert_eq!(seen.get("platform").map(String::as_str), Some("android"));

    // Boot 2 runs the selected Android track!
    let ota2 = OtaPlugin::builder(dir.path(), BundledAssets::new(v1_bundle))
        .build()
        .expect("ota2");
    let (mut m2, s2, _) = build_manual_engine(ota2, GrantPolicy::deny_all());
    let (_, texts2) = mount_and_extract_texts(&mut m2, &s2, &[], true);
    assert_eq!(texts2, vec!["v2-android-track"]);
}

fn make_multi_pack_bundle(app_text_expr: &str, lib_value: &str) -> Vec<u8> {
    let app_script = format!(
        r#"
local ui = require("@perigee/std")
local lib = require("@acme/lib")
return function()
    return ui.View({{
        ui.Text({{ text = {app_text_expr} }})
    }})
end
"#
    );
    let lib_script = format!("return {{ label = {lib_value:?} }}\n");
    let app_manifest = PackManifest {
        id: "app".to_owned(),
        version: Version::new(1, 0),
        kind: PackKind::Code,
        entry: Some("main.luau".to_owned()),
        api: VersionRange::compatible(Version::new(0, 1)),
        sdk: VersionRange::compatible(SDK_VERSION),
        std: VersionRange::compatible(Version::new(0, 1)),
        components: BTreeMap::from([
            (
                components::view::NAME.to_owned(),
                VersionRange::compatible(Version::new(1, 0)),
            ),
            (
                components::text::NAME.to_owned(),
                VersionRange::compatible(Version::new(1, 0)),
            ),
        ]),
        platform_components: BTreeMap::new(),
        optional_components: BTreeMap::new(),
        modules: BTreeMap::new(),
        optional: BTreeMap::new(),
        grants: vec![],
        codegen: Default::default(),
        files: vec![],
    };
    let lib_manifest = PackManifest {
        id: "@acme/lib".to_owned(),
        version: Version::new(1, 0),
        kind: PackKind::Code,
        entry: Some("init.luau".to_owned()),
        api: VersionRange::compatible(Version::new(0, 1)),
        sdk: VersionRange::compatible(SDK_VERSION),
        std: VersionRange::compatible(Version::new(0, 1)),
        components: BTreeMap::new(),
        platform_components: BTreeMap::new(),
        optional_components: BTreeMap::new(),
        modules: BTreeMap::new(),
        optional: BTreeMap::new(),
        grants: vec![],
        codegen: Default::default(),
        files: vec![],
    };
    bundle(
        "app",
        vec![
            PackSource {
                manifest: app_manifest,
                files: vec![("main.luau".to_owned(), app_script.into_bytes())],
            },
            PackSource {
                manifest: lib_manifest,
                files: vec![("init.luau".to_owned(), lib_script.into_bytes())],
            },
        ],
    )
    .encode()
}

#[test]
fn per_pack_slots_promote_independently_and_rollback_composite_generation_on_crash() {
    let dir = TempDir::new("per-pack-slots");
    let base_bundle = make_multi_pack_bundle(r#""app:" .. lib.label"#, "lib-v1");
    let lib_v2_bundle = make_multi_pack_bundle(r#""unused""#, "lib-v2");
    let lib_v3_bad_bundle = make_multi_pack_bundle(r#""unused""#, "lib-v3-crash");

    // Boot 1: base bundle runs app + lib-v1. Stage independent @acme/lib v2 overlay.
    let ota1 = OtaPlugin::from_bundled(dir.path(), base_bundle.clone())
        .build()
        .expect("ota1");
    let ctrl1 = ota1.controller();
    let (mut m1, s1, _) = build_manual_engine(ota1, GrantPolicy::deny_all());
    let (_, texts1) = mount_and_extract_texts(&mut m1, &s1, &[], true);
    assert_eq!(texts1, vec!["app:lib-v1"]);

    let StageOutcome::Staged { hash: v2_hash, .. } = ctrl1
        .stage_pack_bytes("@acme/lib", "2.0.0", lib_v2_bundle, None)
        .expect("stage lib v2")
    else {
        panic!("expected lib v2 staged");
    };
    assert_eq!(
        ctrl1
            .pack_slots()
            .get("@acme/lib")
            .and_then(|s| s.staged_version.as_deref()),
        Some("2.0.0")
    );

    // Boot 2: trials @acme/lib v2 spliced into base app -> MountHealthy promotes @acme/lib v2!
    let ota2 = OtaPlugin::from_bundled(dir.path(), base_bundle.clone())
        .build()
        .expect("ota2");
    let ctrl2 = ota2.controller();
    let (mut m2, s2, _) = build_manual_engine(ota2, GrantPolicy::deny_all());
    let (_, texts2) = mount_and_extract_texts(&mut m2, &s2, &[], true);
    assert_eq!(texts2, vec!["app:lib-v2"]);
    assert_eq!(ctrl2.status().boot_generation, 1);
    assert_eq!(
        ctrl2
            .pack_slots()
            .get("@acme/lib")
            .and_then(|s| s.active_hash.as_deref()),
        Some(v2_hash.as_str())
    );

    // Stage @acme/lib v3, simulate a crash before MountHealthy (no Ack sent).
    let StageOutcome::Staged { hash: v3_hash, .. } = ctrl2
        .stage_pack_bytes("@acme/lib", "3.0.0", lib_v3_bad_bundle, None)
        .expect("stage lib v3")
    else {
        panic!("expected lib v3 staged");
    };

    // Boot 3: loads v3 trial (increments attempts to 1), crashes before Ack!
    let ota3 = OtaPlugin::from_bundled(dir.path(), base_bundle.clone())
        .build()
        .expect("ota3");
    let (mut m3, s3, _) = build_manual_engine(ota3, GrantPolicy::deny_all());
    let (_, texts3) = mount_and_extract_texts(&mut m3, &s3, &[], false);
    assert_eq!(texts3, vec!["app:lib-v3-crash"]);
    drop(m3);

    // Boot 4: detects crash-before-healthy on composite generation, quarantines v3, restores active lib-v2!
    let ota4 = OtaPlugin::from_bundled(dir.path(), base_bundle)
        .build()
        .expect("ota4");
    let ctrl4 = ota4.controller();
    let (mut m4, s4, _) = build_manual_engine(ota4, GrantPolicy::deny_all());
    let (_, texts4) = mount_and_extract_texts(&mut m4, &s4, &[], true);
    assert_eq!(texts4, vec!["app:lib-v2"]);
    assert!(ctrl4.is_quarantined(&v3_hash));
}

#[test]
fn live_reload_preserves_pack_state_via_on_export_state_and_restored_state() {
    let make_stateful_bundle = |tag: &str| {
        let script = format!(
            r#"
local ui = require("@perigee/std")
return function()
    local saved = ui.restored_state()
    local step = if type(saved) == "table" and type(saved.step) == "number" then saved.step else 1
    local count, _ = ui.signal(step + 10)
    ui.on_export_state(function()
        return {{ step = count() }}
    end)
    return ui.View({{
        ui.Text({{ text = "{tag}:" .. tostring(count()) }})
    }})
end
"#
        );
        let manifest = PackManifest {
            id: "stateful".to_owned(),
            version: Version::new(1, 0),
            kind: PackKind::Code,
            entry: Some("main.luau".to_owned()),
            api: VersionRange::compatible(Version::new(0, 1)),
            sdk: VersionRange::compatible(SDK_VERSION),
            std: VersionRange::compatible(Version::new(0, 1)),
            components: BTreeMap::from([
                (
                    components::view::NAME.to_owned(),
                    VersionRange::compatible(Version::new(1, 0)),
                ),
                (
                    components::text::NAME.to_owned(),
                    VersionRange::compatible(Version::new(1, 0)),
                ),
            ]),
            platform_components: BTreeMap::new(),
            optional_components: BTreeMap::new(),
            modules: BTreeMap::new(),
            optional: BTreeMap::new(),
            grants: vec![],
            codegen: Default::default(),
            files: vec![],
        };
        bundle(
            "stateful",
            vec![PackSource {
                manifest,
                files: vec![("main.luau".to_owned(), script.into_bytes())],
            }],
        )
    };

    let v1 = make_stateful_bundle("v1");
    let v2 = make_stateful_bundle("v2");
    let ota = OtaPlugin::from_bundled(None, v1.encode())
        .build()
        .expect("ota");

    let clock = Arc::new(ManualClock::new());
    let sink = Arc::new(Sink::default());
    let admission = Admission::new(Limits::default()).expect("limits");
    let events = Arc::new(MountEvents::default());
    let mut manual = EngineBuilder::new(EngineConfig {
        admission,
        platform: Platform::Android,
        renderer: Some(default_renderer()),
        debug: true,
    })
    .vm_factory(LuauFactory::new())
    .plugin(Components)
    .plugin(ota)
    .provider(OtaPlugin::PROVIDER)
    .grant_policy(GrantPolicy::deny_all())
    .text_port(Arc::new(FakeMeasurer::default()))
    .batch_sink(sink.clone())
    .observer(events.clone())
    .clock(clock)
    .build()
    .expect("engine")
    .manual();

    let (mount, texts1) = mount_and_extract_texts(&mut manual, &sink, &[], true);
    assert_eq!(texts1, vec!["v1:11"], "events={:?}", events.take(mount));
    let target = Target {
        surface: mount.surface,
        mount_gen: mount.mount_gen,
        attachment: AttachmentId(1),
    };

    // Live reload swaps to v2: v1 exports `{ step = 11 }`, v2 restores it -> renders `v2:21`!
    manual
        .handle
        .reload_candidate(v2)
        .expect("reload v2 accepted");
    for _ in 0..8 {
        manual.turn();
    }
    let msgs = sink.take(target);
    let mut texts2 = Vec::new();
    for msg in msgs {
        if let ToRenderer::Snapshot(snap) = msg {
            for node in snap.nodes {
                if let Some(PropValue::Str(s)) = node.props.get(&components::text::TEXT) {
                    texts2.push(s.to_string());
                }
            }
        }
    }
    assert_eq!(texts2, vec!["v2:21"]);
}

#[test]
fn local_bytecode_cache_precompiles_hydrates_invalidates_corrupt_and_prunes() {
    use perigee_plugin_ota::BytecodeCompiler;

    struct LuauLocalCompiler {
        fingerprint: String,
    }
    impl BytecodeCompiler for LuauLocalCompiler {
        fn fingerprint(&self) -> &str {
            &self.fingerprint
        }
        fn compile(&self, source: &str) -> Result<Vec<u8>, String> {
            perigee_luau::compile_source(source)
        }
    }

    let dir = TempDir::new("bytecode-cache");
    let v1_bundle = make_bundle("v1-fallback", "", &[], false);
    let v2_bundle = make_multi_pack_bundle(r#""cached:" .. lib.label"#, "luauc-v2");

    let ota = OtaPlugin::from_bundled(dir.path(), v1_bundle.clone())
        .bytecode_compiler(LuauLocalCompiler {
            fingerprint: perigee_luau::BYTECODE_COMPILER_FINGERPRINT.to_owned(),
        })
        .build()
        .expect("ota with compiler");
    let ctrl = ota.controller();

    let StageOutcome::Staged { hash: v2_hash, .. } = ctrl
        .stage_bytes("2.0.0", v2_bundle.clone(), None)
        .expect("stage v2")
    else {
        panic!("expected staged");
    };

    // Staging precompiled both `app/main.luau` and `@acme/lib/init.luau` locally.
    let stats = ctrl.bytecode_cache_stats();
    assert_eq!(stats.packs, 1);
    assert_eq!(stats.entries, 2);
    assert!(stats.total_bytes > 0);

    // Hydrate a verified Program from the local `.luauc` cache and mount it on a real LuauVm.
    let installed = perigee_types::pack::Installed {
        api: Version::new(0, 1),
        sdk: SDK_VERSION,
        std: Version::new(0, 1),
        platform: Platform::Android,
        components: BTreeMap::from([
            (components::view::NAME.to_owned(), Version::new(1, 0)),
            (components::text::NAME.to_owned(), Version::new(1, 0)),
        ]),
        modules: BTreeMap::new(),
    };
    let candidate = perigee_types::pack::Candidate::decode(&v2_bundle).expect("decode");
    let snapshot = perigee_pack::verify(candidate, &installed).expect("verify");
    let mut program = snapshot.program(&installed);
    let hits = ctrl.hydrate_program_bytecode(&v2_hash, &mut program);
    assert_eq!(hits, 2);
    assert!(program.compiled_bytecode.contains_key("main.luau"));
    assert!(
        program
            .compiled_bytecode
            .contains_key(&perigee_types::pack::dependency_bytecode_key(
                "@acme/lib",
                "init.luau"
            ))
    );

    // Executing the hydrated Program via LuauVm runs the cached local bytecode cleanly!
    let components_table = Arc::new(
        perigee_types::schema::ComponentTable::new(components::components()).expect("table"),
    );
    let mut vm = LuauFactory::new()
        .create_luau(perigee_vm::VmConfig {
            heap: perigee_sdk::limits::Pool::new(4 << 20)
                .reserve(4 << 20)
                .expect("room"),
            turn_ms: 1_000,
            turn_elapsed_ms: 1_000,
            first_turn_ms: None,
            first_turn_elapsed_ms: None,
            clock: Arc::new(ManualClock::new()),
            components: components_table,
            scripts: Arc::new(BTreeMap::from([(
                "@perigee/builtins".to_owned(),
                components::SCRIPT.into(),
            )])),
            methods: Arc::default(),
            debug: false,
        })
        .expect("vm");
    let mut host = perigee_test::RecordingHost::default();
    perigee_vm::ScriptVm::mount(&mut vm, &program, &mut host).expect("mount cached bytecode");
    assert!(
        host.changes
            .iter()
            .any(|c| format!("{c:?}").contains("cached:luauc-v2"))
    );

    // Corrupting a cached `.luauc` file causes verification to reject & delete it cleanly.
    let pack_cache_dir = dir.path().join("bytecode_cache").join(&v2_hash);
    for entry in fs::read_dir(&pack_cache_dir).expect("read cache dir") {
        let path = entry.expect("entry").path();
        fs::write(&path, b"PGBC\x01\x00\x00\x00corrupted").expect("corrupt entry");
    }
    let clean_program = snapshot.program(&installed);
    let corrupt_hits = ctrl.load_cached_bytecode(&v2_hash, &clean_program);
    assert!(corrupt_hits.is_empty());

    // Changing compiler fingerprint invalidates stale entries too.
    let ota_new_fp = OtaPlugin::from_bundled(dir.path(), v1_bundle)
        .bytecode_compiler(LuauLocalCompiler {
            fingerprint: "luau-o2-different".to_owned(),
        })
        .build()
        .expect("ota new fp");
    assert!(
        ota_new_fp
            .controller()
            .load_cached_bytecode(&v2_hash, &clean_program)
            .is_empty()
    );

    // Rollback prunes the unreferenced bytecode cache directory cleanly.
    assert!(ctrl.rollback().expect("rollback"));
    assert_eq!(ctrl.bytecode_cache_stats().entries, 0);
}

fn installed() -> Installed {
    Installed {
        api: Version::new(0, 1),
        sdk: SDK_VERSION,
        std: Version::new(0, 1),
        platform: Platform::Android,
        components: BTreeMap::from([
            (components::view::NAME.to_owned(), Version::new(1, 0)),
            (components::text::NAME.to_owned(), Version::new(1, 0)),
        ]),
        modules: BTreeMap::new(),
    }
}

fn bundle_hash(bytes: &[u8]) -> String {
    blake3_hex(&Candidate::decode(bytes).expect("decode").manifest)
}

/// Resolves once and checks that the report names the returned bundle.
fn resolve(provider: &ReadOnlyOtaProvider) -> (String, ReadOnlyResolution) {
    let candidate = provider
        .resolve(&BundleRequest {
            installed: &installed(),
            targeting: &BTreeMap::new(),
            current: None,
        })
        .expect("resolve");
    let hash = blake3_hex(&candidate.manifest);
    let report = provider.last_resolution().expect("report");
    assert_eq!(report.resolved_hash.as_deref(), Some(hash.as_str()));
    (hash, report)
}

/// Every file under `dir`, to prove that a read changed nothing.
fn disk(dir: &TempDir) -> BTreeMap<PathBuf, Vec<u8>> {
    let mut files = BTreeMap::new();
    let mut dirs = vec![dir.path()];
    while let Some(next) = dirs.pop() {
        for entry in fs::read_dir(next).expect("read dir") {
            let path = entry.expect("entry").path();
            if path.is_dir() {
                dirs.push(path);
            } else {
                let bytes = fs::read(&path).expect("read file");
                files.insert(path, bytes);
            }
        }
    }
    files
}

fn plugin(dir: &TempDir, bundled: &[u8]) -> OtaPlugin {
    OtaPlugin::from_bundled(dir.path(), bundled)
        .build()
        .expect("ota")
}

fn stage(ota: &OtaPlugin, bytes: &[u8]) -> String {
    match ota.controller().stage_bytes("test", bytes.to_vec(), None) {
        Ok(StageOutcome::Staged { hash, .. }) => hash,
        other => panic!("expected staged, got {other:?}"),
    }
}

/// Boots the UI from what is on disk and confirms its first frame.
fn boot_healthy(ota: OtaPlugin) -> Vec<String> {
    let (mut manual, sink, _) = build_manual_engine(ota, GrantPolicy::deny_all());
    mount_and_extract_texts(&mut manual, &sink, &[], true).1
}

#[test]
fn read_only_pin_runs_a_staged_trial_without_spending_its_attempt() {
    let dir = TempDir::new("ro-trial");
    let v1 = make_bundle("v1", "", &[], false);
    let v2 = make_bundle("v2", "", &[], false);
    let ota = plugin(&dir, &v1);
    let v2_hash = stage(&ota, &v2);
    let before = disk(&dir);

    let provider = ota.read_only_provider(Some(v2_hash.clone()));
    assert_eq!(provider.last_resolution(), None);
    // More reads than the single trial attempt allows.
    for _ in 0..3 {
        let (hash, report) = resolve(&provider);
        assert_eq!(hash, v2_hash);
        assert_eq!(
            report,
            ReadOnlyResolution {
                source: ReadOnlyBundleSource::Ota,
                requested_hash: Some(v2_hash.clone()),
                resolved_hash: Some(v2_hash.clone()),
                fell_back_to_bundled: false,
                fallback_reason: None,
            }
        );
    }
    assert_eq!(disk(&dir), before);

    // The next UI launch still has the whole trial and promotes it.
    let ui = plugin(&dir, &v1);
    let ctrl = ui.controller();
    assert_eq!(ctrl.status().staged_attempts, 0);
    assert_eq!(boot_healthy(ui), vec!["v2"]);
    assert_eq!(ctrl.status().source, BootSource::Active);
    assert_eq!(ctrl.status().active_hash, Some(v2_hash));
    assert_eq!(ctrl.status().staged_hash, None);
}

#[test]
fn read_only_provider_loads_the_active_bundle_and_skips_a_staged_trial() {
    let dir = TempDir::new("ro-active");
    let v1 = make_bundle("v1", "", &[], false);
    let v2 = make_bundle("v2", "", &[], false);
    let v3 = make_bundle("v3", "", &[], false);

    // Nothing promoted yet: the bundled pack is the right answer, not a fallback.
    let first = plugin(&dir, &v1);
    let v2_hash = stage(&first, &v2);
    let before = disk(&dir);
    let (hash, report) = resolve(&first.read_only_provider(None));
    assert_eq!(hash, bundle_hash(&v1));
    assert_eq!(report.source, ReadOnlyBundleSource::Bundled);
    assert!(!report.fell_back_to_bundled);
    assert_eq!(disk(&dir), before);

    let ui = plugin(&dir, &v1);
    assert_eq!(boot_healthy(ui.clone()), vec!["v2"]);
    stage(&ui, &v3);
    let before = disk(&dir);
    for pin in [None, Some(v2_hash.clone())] {
        let (hash, report) = resolve(&ui.read_only_provider(pin.clone()));
        assert_eq!(hash, v2_hash);
        assert_eq!(report.source, ReadOnlyBundleSource::Ota);
        assert_eq!(report.requested_hash, pin);
        assert!(!report.fell_back_to_bundled);
        assert_eq!(report.fallback_reason, None);
    }
    assert_eq!(disk(&dir), before);
    assert_eq!(plugin(&dir, &v1).controller().status().staged_attempts, 0);
}

#[test]
fn read_only_provider_falls_back_and_says_why() {
    let dir = TempDir::new("ro-fallback");
    let v1 = make_bundle("v1", "", &[], false);
    let v1_hash = bundle_hash(&v1);
    let v2 = make_bundle("v2", "", &[], false);
    let ota = plugin(&dir, &v1);
    let v2_hash = stage(&ota, &v2);
    let file = dir.path().join("bundles").join(format!("{v2_hash}.bundle"));
    // Needs a module that `installed()` lacks.
    let newer = make_bundle("newer", "", &[], true);
    let newer_hash = bundle_hash(&newer);
    fs::write(
        dir.path()
            .join("bundles")
            .join(format!("{newer_hash}.bundle")),
        &newer,
    )
    .expect("write incompatible");

    let falls_back = |pin: &str, why: &str| {
        let before = disk(&dir);
        let (hash, report) = resolve(&ota.read_only_provider(Some(pin.to_owned())));
        assert_eq!(hash, v1_hash);
        assert_eq!(report.source, ReadOnlyBundleSource::Bundled);
        assert_eq!(report.requested_hash.as_deref(), Some(pin));
        assert!(report.fell_back_to_bundled);
        let reason = report.fallback_reason.expect("reason");
        assert!(reason.contains(why), "{reason}");
        assert_eq!(disk(&dir), before);
    };
    falls_back(&"0".repeat(64), "not in OTA storage");
    falls_back("../state", "invalid bundle hash");
    falls_back(&newer_hash, "incompatible");
    // Valid bytes under the wrong name.
    fs::write(&file, &v1).expect("swap");
    falls_back(&v2_hash, "hash mismatch");
    fs::write(&file, b"corrupted").expect("corrupt");
    falls_back(&v2_hash, "malformed");
    fs::remove_file(&file).expect("remove");
    falls_back(&v2_hash, "not in OTA storage");

    // Pinning the bundled pack itself is an exact match.
    let (hash, report) = resolve(&ota.read_only_provider(Some(v1_hash.clone())));
    assert_eq!(hash, v1_hash);
    assert_eq!(report.source, ReadOnlyBundleSource::Bundled);
    assert!(!report.fell_back_to_bundled);
    assert_eq!(report.fallback_reason, None);
}

#[test]
fn read_only_provider_refuses_a_quarantined_pin_and_a_broken_active_bundle() {
    let dir = TempDir::new("ro-broken");
    let v1 = make_bundle("v1", "", &[], false);
    let v2 = make_bundle("v2", "", &[], false);
    let ui = plugin(&dir, &v1);
    let v2_hash = stage(&ui, &v2);
    assert_eq!(boot_healthy(plugin(&dir, &v1)), vec!["v2"]);
    let file = dir.path().join("bundles").join(format!("{v2_hash}.bundle"));
    let state = dir.path().join("state.json");

    fs::write(&file, b"corrupted").expect("corrupt");
    let before = disk(&dir);
    let (hash, report) = resolve(&ui.read_only_provider(None));
    assert_eq!(hash, bundle_hash(&v1));
    assert_eq!(report.source, ReadOnlyBundleSource::Bundled);
    assert!(report.fell_back_to_bundled);
    assert_eq!(disk(&dir), before);

    // The file can outlive its quarantine entry if the process dies between the two writes.
    fs::write(&file, &v2).expect("restore");
    fs::write(
        &state,
        format!(r#"{{"schema_version":1,"quarantined":["{v2_hash}"]}}"#),
    )
    .expect("quarantine");
    let (_, report) = resolve(&ui.read_only_provider(Some(v2_hash)));
    assert!(report.fell_back_to_bundled);
    assert!(
        report
            .fallback_reason
            .is_some_and(|why| why.contains("quarantined"))
    );
}

#[test]
fn read_only_provider_matches_the_ui_when_packs_were_promoted_separately() {
    let dir = TempDir::new("ro-packs");
    let base = make_multi_pack_bundle(r#""app:" .. lib.label"#, "lib-v1");
    let lib_v2 = make_multi_pack_bundle(r#""unused""#, "lib-v2");
    let lib_v3 = make_multi_pack_bundle(r#""unused""#, "lib-v3");
    let stage_lib = |ota: &OtaPlugin, bytes: &[u8]| {
        ota.controller()
            .stage_pack_bytes("@acme/lib", "test", bytes.to_vec(), None)
            .expect("stage lib")
    };
    stage_lib(&plugin(&dir, &base), &lib_v2);
    assert_eq!(boot_healthy(plugin(&dir, &base)), vec!["app:lib-v2"]);

    // What the UI runs now has no bundle file of its own.
    let ui = plugin(&dir, &base);
    let ctrl = ui.controller();
    assert_eq!(boot_healthy(ui.clone()), vec!["app:lib-v2"]);
    let running = ctrl.status().running_hash.expect("running");
    stage_lib(&ui, &lib_v3);

    let before = disk(&dir);
    for pin in [None, Some(running.clone())] {
        let (hash, report) = resolve(&ui.read_only_provider(pin));
        assert_eq!(hash, running);
        assert_eq!(report.source, ReadOnlyBundleSource::Ota);
        assert_eq!(report.fallback_reason, None);
    }
    assert_eq!(disk(&dir), before);
    assert_eq!(
        plugin(&dir, &base).controller().pack_slots()["@acme/lib"].staged_attempts,
        0
    );
}

#[test]
fn standalone_read_only_provider_serves_a_renderer_free_engine() {
    let dir = TempDir::new("ro-standalone");
    let v1 = make_bundle("v1", "", &[], false);
    let v2 = make_bundle("v2", "", &[], false);
    let v2_hash = stage(&plugin(&dir, &v1), &v2);
    let before = disk(&dir);

    let provider = ReadOnlyOtaProvider::with_bundled_bytes(
        Some(dir.path()),
        v1.clone(),
        Some(v2_hash.clone()),
    );
    let engine = EngineBuilder::new(EngineConfig {
        admission: Admission::new(Limits::default()).expect("limits"),
        platform: Platform::Android,
        renderer: None,
        debug: false,
    })
    .vm_factory(LuauFactory::new())
    .text_port(Arc::new(FakeMeasurer::default()))
    .batch_sink(Arc::new(Sink::default()))
    .observer(Arc::new(MountEvents::default()))
    .clock(Arc::new(ManualClock::new()))
    .plugin(Components)
    .plugin(provider.clone())
    .provider(ReadOnlyOtaProvider::PROVIDER)
    .build()
    .expect("build engine");
    let loaded = engine
        .handle()
        .load_bundle(&BTreeMap::new())
        .expect("load bundle");
    assert_eq!(loaded.hash().to_string(), v2_hash);
    // The clone given to the engine reports through the one the host kept.
    let report = provider.last_resolution().expect("report");
    assert_eq!(report.source, ReadOnlyBundleSource::Ota);
    assert_eq!(disk(&dir), before);

    // Any fallback provider works, and a missing directory is neither required nor created.
    let absent = dir.path().join("absent");
    for storage in [None, Some(absent.clone())] {
        let provider = ReadOnlyOtaProvider::new(
            storage,
            BundledAssets::new(v1.clone()),
            Some(v2_hash.clone()),
        );
        let (hash, report) = resolve(&provider);
        assert_eq!(hash, bundle_hash(&v1));
        assert!(report.fell_back_to_bundled);
    }
    assert!(!absent.exists());
}

#[test]
fn read_only_provider_reports_nothing_after_a_failed_resolution() {
    struct Once(AtomicUsize, Vec<u8>);
    impl BundleProvider for Once {
        fn id(&self) -> &str {
            "@test/once"
        }
        fn resolve(&self, _: &BundleRequest<'_>) -> Result<Candidate, ProviderError> {
            if self.0.fetch_add(1, Ordering::Relaxed) > 0 {
                return Err(ProviderError::Unavailable("gone".to_owned()));
            }
            Candidate::decode(&self.1).map_err(|err| ProviderError::Failed(err.to_string()))
        }
    }
    let v1 = make_bundle("v1", "", &[], false);
    let provider = ReadOnlyOtaProvider::new(None, Once(AtomicUsize::new(0), v1), None);
    resolve(&provider);
    let again = provider.resolve(&BundleRequest {
        installed: &installed(),
        targeting: &BTreeMap::new(),
        current: None,
    });
    assert_eq!(
        again.err(),
        Some(ProviderError::Unavailable("gone".to_owned()))
    );
    assert_eq!(provider.last_resolution(), None);
}
