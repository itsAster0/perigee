//! End-to-end Luau and unit tests for `perigee-plugin-util` (`@perigee/util`).

#![forbid(unsafe_code)]

use std::cmp::Ordering;
use std::collections::BTreeMap;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use perigee_builtins::{BundledAssets, Components, components};
use perigee_core::{
    Admission, BatchSink, EngineBuilder, EngineConfig, GrantPolicy, GrantSet, Limits, Manual,
    MountEvent, MountId, MountKind, MountRequest, Observer as MountObserver, Renderer, SinkError,
};
use perigee_luau::LuauFactory;
use perigee_pack::{PackSource, bundle};
use perigee_plugin_util::{
    DeterministicEntropySource, EntropySource, FilterMode, FixedWallClock, KeyDiffKind,
    OsEntropySource, SortKeyColumn, SystemWallClock, TextDiffKind, UtilPlugin, WallClock,
    base64_decode, base64_encode, blake3_hex, case_fold, csv_encode, csv_parse, diff_keys,
    diff_text, filter_rank, form_decode, form_encode, format_iso8601, hex_decode, hex_encode,
    hmac_sha256_hex, html_escape, html_unescape, json_decode_bounded, json_decode_cancellable,
    json_encode_bounded, json_encode_cancellable, json_pick_bounded, natural_compare,
    normalize_text, parse_http_date, parse_iso8601, query_build, query_parse, sha256_hex,
    sort_indices, timestamp_parts, url_decode, url_encode,
};
use perigee_sdk::{CancelFlag, SDK_VERSION};
use perigee_test::{FakeMeasurer, ManualClock};
use perigee_types::env::{ControlMetrics, Metrics};
use perigee_types::error::FaultCode;
use perigee_types::pack::{PackKind, PackManifest};
use perigee_types::schema::{ComponentSpec, Kind, Platform, ProviderSpec};
use perigee_types::wire::{Control, ControlKind, EnvUpdate, Target, ToEngine, ToRenderer};
use perigee_types::{
    AttachmentId, Env, EnvRev, PropValue, Rev, SurfaceId, Value, Version, VersionRange,
};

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
            "@perigee/util".to_owned(),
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

fn run_luau_with_util(util_plugin: UtilPlugin, source: &str, grants: &[&str]) -> Vec<String> {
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
    .plugin(util_plugin)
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
fn end_to_end_luau_clock_json_encodings_crypto_and_entropy() {
    // 2026-12-20T18:30:45.123Z -> 2026-12-21T00:00:45.123+05:30 (Monday = 1)
    let fixed_ms = parse_iso8601("2026-12-20T18:30:45.123Z").expect("valid iso");
    let plugin = UtilPlugin::builder()
        .wall_clock(Arc::new(FixedWallClock::new(fixed_ms, 330)))
        .entropy_source(Arc::new(DeterministicEntropySource::from_seed(
            b"perigee-util-test-seed",
        )))
        .build();

    let script = r#"
local ui = require("@perigee/std")
local util = require("@perigee/util")

return function()
    local unix_ms = util.now_unix_ms()
    local loc = util.now_local_parts()
    local utc = util.timestamp_parts({ unix_ms = unix_ms, utc_offset_minutes = 0 })
    local iso_utc = util.format_iso8601({ unix_ms = unix_ms })
    local iso_ist = util.format_iso8601({ unix_ms = unix_ms, utc_offset_minutes = 330 })
    local parsed_iso = util.parse_iso8601({ text = iso_ist })
    local http_secs = util.parse_http_date({ text = "Sun, 06 Nov 1994 08:49:37 GMT" })

    local encoded_json = util.json_encode({
        value = { ok = true, day = loc.day, items = { "a", "b" } },
    })
    local decoded_json = util.json_decode({ text = encoded_json })

    local u_enc = util.url_encode({ text = "hello world/a+b" })
    local u_dec = util.url_decode({ text = u_enc })
    local f_enc = util.form_encode({
        pairs = {
            { name = "q", value = "hello world" },
            { name = "tag", value = "a&b" },
        },
    })
    local f_dec = util.form_decode({ text = f_enc })

    local b64_std = util.base64_encode({ text = "hello?", url_safe = false })
    local b64_dec = util.base64_decode({ text = b64_std, url_safe = false })
    local b64_url = util.base64_encode({ text = "subjects?_d", url_safe = true })
    local b64_url_dec = util.base64_decode({ text = b64_url, url_safe = true })

    local hx = util.hex_encode({ text = "Hi!" })
    local hx_dec = util.hex_decode({ text = hx })

    local s256 = util.sha256_hex({ text = "hello" })
    local hmac = util.hmac_sha256_hex({ key = "key", text = "The quick brown fox jumps over the lazy dog" })
    local b3 = util.blake3_hex({ text = "hello" })
    local id1 = util.uuid_v4()
    local id2 = util.uuid_v4()
    local rnd = util.random_hex({ byte_len = 8 })

    return ui.View({
        ui.Text({ text = string.format("local=%04d-%02d-%02dT%02d:%02d:%02d w=%d off=%d", loc.year, loc.month, loc.day, loc.hour, loc.minute, loc.second, loc.weekday, loc.utc_offset_minutes) }),
        ui.Text({ text = string.format("utc=%04d-%02d-%02dT%02d:%02d:%02d w=%d", utc.year, utc.month, utc.day, utc.hour, utc.minute, utc.second, utc.weekday) }),
        ui.Text({ text = "iso_utc=" .. iso_utc }),
        ui.Text({ text = "iso_ist=" .. iso_ist }),
        ui.Text({ text = "iso_roundtrip=" .. tostring(parsed_iso == unix_ms) }),
        ui.Text({ text = "http_secs=" .. tostring(http_secs) }),
        ui.Text({ text = "json_ok=" .. tostring(decoded_json.ok == true and decoded_json.day == 21 and decoded_json.items[2] == "b") }),
        ui.Text({ text = "url=" .. u_enc .. "|" .. u_dec }),
        ui.Text({ text = "form=" .. f_enc .. "|" .. f_dec[1].value .. "|" .. f_dec[2].value }),
        ui.Text({ text = "b64=" .. b64_std .. "|" .. b64_dec .. "|" .. b64_url_dec }),
        ui.Text({ text = "hex=" .. hx .. "|" .. hx_dec }),
        ui.Text({ text = "sha256=" .. s256 }),
        ui.Text({ text = "hmac=" .. hmac }),
        ui.Text({ text = "blake3_len=" .. tostring(#b3) }),
        ui.Text({ text = "uuid_valid=" .. tostring(#id1 == 36 and id1 ~= id2 and string.sub(id1, 15, 15) == "4") }),
        ui.Text({ text = "rnd_len=" .. tostring(#rnd) }),
    })
end
"#;

    let texts = run_luau_with_util(plugin, script, &["util.core"]);
    assert!(
        texts.contains(&"local=2026-12-21T00:00:45 w=1 off=330".to_owned()),
        "{texts:?}"
    );
    assert!(
        texts.contains(&"utc=2026-12-20T18:30:45 w=7".to_owned()),
        "{texts:?}"
    );
    assert!(
        texts.contains(&"iso_utc=2026-12-20T18:30:45.123Z".to_owned()),
        "{texts:?}"
    );
    assert!(
        texts.contains(&"iso_ist=2026-12-21T00:00:45.123+05:30".to_owned()),
        "{texts:?}"
    );
    assert!(
        texts.contains(&"iso_roundtrip=true".to_owned()),
        "{texts:?}"
    );
    assert!(
        texts.contains(&"http_secs=784111777".to_owned()),
        "{texts:?}"
    );
    assert!(texts.contains(&"json_ok=true".to_owned()), "{texts:?}");
    assert!(
        texts.contains(&"url=hello%20world%2Fa%2Bb|hello world/a+b".to_owned()),
        "{texts:?}"
    );
    assert!(
        texts.contains(&"form=q=hello+world&tag=a%26b|hello world|a&b".to_owned()),
        "{texts:?}"
    );
    assert!(
        texts.contains(&"b64=aGVsbG8/|hello?|subjects?_d".to_owned()),
        "{texts:?}"
    );
    assert!(texts.contains(&"hex=486921|Hi!".to_owned()), "{texts:?}");
    assert!(
        texts.contains(
            &"sha256=2cf24dba5fb0a30e26e83b2ac5b9e29e1b161e5c1fa7425e73043362938b9824".to_owned()
        ),
        "{texts:?}"
    );
    assert!(
        texts.contains(
            &"hmac=f7bc83f430538424b13298e6aa6fb143ef4d59a14946175997479dbc2d1a3cd8".to_owned()
        ),
        "{texts:?}"
    );
    assert!(texts.contains(&"blake3_len=64".to_owned()), "{texts:?}");
    assert!(texts.contains(&"uuid_valid=true".to_owned()), "{texts:?}");
    assert!(texts.contains(&"rnd_len=16".to_owned()), "{texts:?}");
}

#[test]
fn bounds_and_grant_denial_are_enforced() {
    let plugin = UtilPlugin::builder()
        .max_json_bytes(32)
        .max_json_depth(2)
        .max_input_bytes(16)
        .max_random_bytes(4)
        .build();

    let script = r#"
local ui = require("@perigee/std")
local util = require("@perigee/util")

return function()
    local ok_deep, _ = pcall(function() return util.json_decode({ text = "[[[1]]]" }) end)
    local ok_big_json, _ = pcall(function() return util.json_decode({ text = "\"" .. string.rep("a", 40) .. "\"" }) end)
    local ok_big_in, _ = pcall(function() return util.sha256_hex({ text = string.rep("x", 32) }) end)
    local ok_big_rnd, _ = pcall(function() return util.random_hex({ byte_len = 8 }) end)
    local ok_zero_rnd, _ = pcall(function() return util.random_hex({ byte_len = 0 }) end)
    local ok_bad_hex, _ = pcall(function() return util.hex_decode({ text = "zz" }) end)
    local ok_bad_b64, _ = pcall(function() return util.base64_decode({ text = "!!!" }) end)
    local bad_iso = util.parse_iso8601({ text = "2026-02-29" }) -- 2026 is not leap year
    local ok_rnd, rnd = pcall(function() return util.random_hex({ byte_len = 4 }) end)

    return ui.View({
        ui.Text({ text = "deep=" .. tostring(ok_deep) }),
        ui.Text({ text = "big_json=" .. tostring(ok_big_json) }),
        ui.Text({ text = "big_in=" .. tostring(ok_big_in) }),
        ui.Text({ text = "big_rnd=" .. tostring(ok_big_rnd) }),
        ui.Text({ text = "zero_rnd=" .. tostring(ok_zero_rnd) }),
        ui.Text({ text = "bad_hex=" .. tostring(ok_bad_hex) }),
        ui.Text({ text = "bad_b64=" .. tostring(ok_bad_b64) }),
        ui.Text({ text = "bad_iso=" .. tostring(bad_iso) }),
        ui.Text({ text = "ok_rnd=" .. tostring(ok_rnd and #rnd == 8) }),
    })
end
"#;

    let texts = run_luau_with_util(plugin, script, &["util.core"]);
    assert!(texts.contains(&"deep=false".to_owned()), "{texts:?}");
    assert!(texts.contains(&"big_json=false".to_owned()), "{texts:?}");
    assert!(texts.contains(&"big_in=false".to_owned()), "{texts:?}");
    assert!(texts.contains(&"big_rnd=false".to_owned()), "{texts:?}");
    assert!(texts.contains(&"zero_rnd=false".to_owned()), "{texts:?}");
    assert!(texts.contains(&"bad_hex=false".to_owned()), "{texts:?}");
    assert!(texts.contains(&"bad_b64=false".to_owned()), "{texts:?}");
    assert!(texts.contains(&"bad_iso=nil".to_owned()), "{texts:?}");
    assert!(texts.contains(&"ok_rnd=true".to_owned()), "{texts:?}");

    // Without util.core grant, mounting fails cleanly (no texts rendered).
    let denied = run_luau_with_util(UtilPlugin::default(), script, &[]);
    assert!(denied.is_empty(), "{denied:?}");
}

#[test]
fn unit_vectors_for_dates_encodings_json_crypto_and_system_providers() {
    // Leap years, epoch, negative timestamps, and all 3 HTTP date formats.
    let epoch = timestamp_parts(0, 0).unwrap();
    assert_eq!(
        (
            epoch.year,
            epoch.month,
            epoch.day,
            epoch.weekday,
            epoch.hour
        ),
        (1970, 1, 1, 4, 0)
    );
    assert_eq!(format_iso8601(0, 0).unwrap(), "1970-01-01T00:00:00Z");
    assert_eq!(
        parse_iso8601("2024-02-29T12:34:56.789-05:00"),
        Some(1_709_228_096_789)
    );
    assert_eq!(parse_iso8601("2024-02-29"), Some(1_709_164_800_000));
    assert_eq!(parse_iso8601("2023-02-29"), None);
    assert_eq!(
        parse_http_date("Sun, 06 Nov 1994 08:49:37 GMT"),
        Some(784_111_777)
    );
    assert_eq!(
        parse_http_date("Sunday, 06-Nov-94 08:49:37 GMT"),
        Some(784_111_777)
    );
    assert_eq!(
        parse_http_date("Sun Nov  6 08:49:37 1994"),
        Some(784_111_777)
    );
    assert_eq!(parse_http_date("not a date"), None);

    // Encodings & round-trips.
    assert_eq!(url_encode("a b~-_."), "a%20b~-_.");
    assert_eq!(url_decode("a%20b%2Fc").unwrap(), "a b/c");
    assert!(url_decode("%ZZ").is_err());

    let pairs = vec![
        ("a".to_owned(), "1 2".to_owned()),
        ("a".to_owned(), "3+4".to_owned()),
    ];
    let encoded_form = form_encode(&pairs);
    assert_eq!(encoded_form, "a=1+2&a=3%2B4");
    assert_eq!(form_decode(&encoded_form).unwrap(), pairs);

    assert_eq!(base64_encode(b"\xfb\xff\xfe", false), "+//+");
    assert_eq!(base64_encode(b"\xfb\xff\xfe", true), "-__-");
    assert_eq!(base64_decode("-__-", true).unwrap(), b"\xfb\xff\xfe");
    assert_eq!(base64_decode("aGVsbG8", false).unwrap(), b"hello");
    assert_eq!(hex_encode(b"\x00\xab\xff"), "00abff");
    assert_eq!(hex_decode("00ABff").unwrap(), b"\x00\xab\xff");

    // Crypto vectors (NIST SHA-256, RFC 4231 HMAC-SHA256, BLAKE3).
    assert_eq!(
        sha256_hex(b""),
        "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855"
    );
    assert_eq!(
        hmac_sha256_hex(&[0x0b; 20], b"Hi There"),
        "b0344c61d8db38535ca8afceaf0bf12b881dc200c9833da726e9376c2e32cff7"
    );
    assert_eq!(blake3_hex(b"").len(), 64);

    // Bounded JSON pretty + handle rejection.
    let val = json_decode_bounded(r#"{"a":[1,2]}"#, 1024, 8).unwrap();
    let pretty = json_encode_bounded(&val, true, 1024, 8).unwrap();
    assert!(pretty.contains('\n'));
    assert!(
        json_encode_bounded(
            &Value::Handle(perigee_types::HandleRef {
                slot: 0,
                generation: 1,
                kind_hash: 42
            }),
            false,
            1024,
            8
        )
        .is_err()
    );

    // Default SystemWallClock + OsEntropySource + host UTC offset registry sanity.
    let sys_clock = SystemWallClock::with_offset_provider(|_| -240);
    assert!(sys_clock.now_unix_ms() > 1_600_000_000_000);
    assert_eq!(sys_clock.local_utc_offset_minutes(0), -240);

    perigee_plugin_util::set_host_utc_offset_minutes(330);
    assert_eq!(perigee_plugin_util::host_utc_offset_minutes(), Some(330));
    assert_eq!(SystemWallClock::new().local_utc_offset_minutes(0), 330);
    perigee_plugin_util::clear_host_utc_offset_minutes();

    let host_entries = BTreeMap::from([(
        perigee_plugin_util::HOST_UTC_OFFSET_MINUTES_KEY.to_owned(),
        "330".to_owned(),
    )]);
    let host_plugin = UtilPlugin::builder()
        .from_host_entries(&host_entries)
        .build();
    let host_texts = run_luau_with_util(
        host_plugin,
        r#"
local ui = require("@perigee/std")
local util = require("@perigee/util")
return function()
    local p = util.now_local_parts()
    return ui.View({ ui.Text({ text = "off=" .. tostring(p.utc_offset_minutes) }) })
end
"#,
        &["util.core"],
    );
    assert_eq!(host_texts, vec!["off=330".to_owned()]);

    let mut rand_buf = [0u8; 32];
    OsEntropySource.fill_bytes(&mut rand_buf).unwrap();
    assert_ne!(rand_buf, [0u8; 32]);
}

fn run_luau_until_text(
    util_plugin: UtilPlugin,
    source: &str,
    grants: &[&str],
    wait_prefix: &str,
) -> Vec<String> {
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
    .plugin(util_plugin)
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

    let mut latest = BTreeMap::new();
    for _ in 0..50_000 {
        manual.settle();
        for msg in sink.take(target) {
            match msg {
                ToRenderer::Snapshot(snap) => {
                    latest.clear();
                    for node in snap.nodes {
                        if let Some(PropValue::Str(s)) = node.props.get(&components::text::TEXT) {
                            latest.insert(node.id, s.to_string());
                        }
                    }
                }
                ToRenderer::Batch(batch) => {
                    for op in batch.ops {
                        match op {
                            perigee_types::wire::Op::Set { id, props } => {
                                if let Some(PropValue::Str(s)) = props.get(&components::text::TEXT)
                                {
                                    latest.insert(id, s.to_string());
                                }
                            }
                            perigee_types::wire::Op::SetText { id, prop, text }
                                if prop == components::text::TEXT =>
                            {
                                latest.insert(id, text);
                            }
                            perigee_types::wire::Op::Remove { id } => {
                                latest.remove(&id);
                            }
                            _ => {}
                        }
                    }
                }
            }
        }
        if latest.values().any(|t| t.starts_with(wait_prefix)) {
            break;
        }
        std::thread::yield_now();
    }
    latest.into_values().collect()
}

#[test]
fn end_to_end_luau_async_json_projection_search_sort_diff_formats_bytes_and_text() {
    let script = r#"
local ui = require("@perigee/std")
local util = require("@perigee/util")

return function()
    -- 1. Sync json_pick projection
    local payload = '{"meta":{"total":2,"debug":"huge"},"items":[{"id":1,"name":"Alpha","blob":"drop1"},{"id":2,"name":"Beta","blob":"drop2"}]}'
    local picked = util.json_pick({
        text = payload,
        paths = { "meta.total", "items.*.id", "items.*.name" },
    })
    local pick_ok = picked.meta.total == 2
        and picked.meta.debug == nil
        and #picked.items == 2
        and picked.items[1].name == "Alpha"
        and picked.items[1].blob == nil
        and picked.items[2].id == 2

    -- 2. filter_rank (fuzzy, substring, prefix, Unicode case folding)
    local candidates = { "Straße 10", "Main Street", "STRASSE 2", "Item 10", "Item 2" }
    local ranked = util.filter_rank({
        items = candidates,
        query = "strasse",
        mode = "substring",
    })
    local rank_ok = #ranked == 2 and (ranked[1].index == 1 or ranked[1].index == 3)
    local fuzzy = util.filter_rank({
        items = { "AlphaBeta", "ab", "a_b_c" },
        query = "ab",
        mode = "fuzzy",
    })
    local fuzzy_ok = #fuzzy == 3 and fuzzy[1].index == 2

    -- 3. Multi-key natural & numeric sort_indices
    local perm = util.sort_indices({
        keys = {
            { values = { 2, 1, 1, 1 }, descending = true },
            { values = { "Item 1", "Item 10", "Item 2", "item 1" }, natural = true },
        },
    })
    local sort_ok = #perm == 4 and perm[1] == 1 and perm[2] == 4 and perm[3] == 3 and perm[4] == 2

    -- 4. Keyed diff_keys (minimal moves) and line diff_text
    local kdiff = util.diff_keys({
        old_keys = { "a", "b", "c", "d" },
        new_keys = { "d", "a", "b", "e", "c" },
    })
    local kdiff_ok = kdiff.kept == 3 and kdiff.moved == 1 and kdiff.inserted == 1 and kdiff.deleted == 0

    local tdiff = util.diff_text({
        old_text = "line1\n  line2  \nline3",
        new_text = "line1\nline2\nline4",
        ignore_whitespace = true,
    })
    local tdiff_ok = #tdiff == 4
        and tdiff[1].kind == "equal"
        and tdiff[2].kind == "equal"
        and tdiff[3].kind == "delete" and tdiff[3].old_line == 3
        and tdiff[4].kind == "insert" and tdiff[4].new_line == 3

    -- 5. CSV/TSV, query_parse/query_build, HTML escape/unescape
    local csv_text = util.csv_encode({
        rows = {
            { "name", "note" },
            { "Ada, \"L\"", "line1\nline2" },
        },
    })
    local csv_rows = util.csv_parse({ text = csv_text })
    local csv_ok = #csv_rows == 2 and csv_rows[2][1] == 'Ada, "L"' and csv_rows[2][2] == "line1\nline2"

    local tsv_rows = util.csv_parse({ text = "a\tb\n1\t2\n", delimiter = "\t" })
    local tsv_ok = #tsv_rows == 2 and tsv_rows[2][2] == "2"

    local built_url = util.query_build({
        base_url = "https://example.com/search?page=1#top",
        pairs = { { name = "q", value = "a b" }, { name = "tag", value = "x&y" } },
    })
    local parsed_q = util.query_parse({ text = built_url })
    local query_ok = built_url == "https://example.com/search?page=1&q=a%20b&tag=x%26y#top"
        and #parsed_q == 3
        and parsed_q[2].name == "q" and parsed_q[2].value == "a b"
        and parsed_q[3].value == "x&y"

    local esc = util.html_escape({ text = '<a href="x">O\'Brien & Co</a>' })
    local unesc = util.html_unescape({ text = esc .. " &mdash; &#x20AC; &#128; &unknown;" })
    local html_ok = esc == "&lt;a href=&quot;x&quot;&gt;O&#39;Brien &amp; Co&lt;/a&gt;"
        and unesc == '<a href="x">O\'Brien & Co</a> — € € &unknown;'

    -- 6. Binary (buffer / Value::Bytes) encoding and hashing with non-UTF-8 bytes
    local raw = buffer.create(4)
    buffer.writeu8(raw, 0, 0x00)
    buffer.writeu8(raw, 1, 0xff)
    buffer.writeu8(raw, 2, 0xfe)
    buffer.writeu8(raw, 3, 0x80)
    local b64_b = util.base64_encode_bytes({ data = raw, url_safe = true })
    local b64_rt = util.base64_decode_bytes({ text = b64_b, url_safe = true })
    local hex_b = util.hex_encode_bytes({ data = raw })
    local hex_rt = util.hex_decode_bytes({ text = hex_b })
    local sha_b = util.sha256_hex_bytes({ data = raw })
    local key_buf = buffer.fromstring("secret")
    local hmac_b = util.hmac_sha256_hex_bytes({ key = key_buf, data = raw })
    local b3_b = util.blake3_hex_bytes({ data = raw })
    local bytes_ok = hex_b == "00fffe80"
        and buffer.len(b64_rt) == 4
        and buffer.readu8(b64_rt, 0) == 0x00
        and buffer.readu8(b64_rt, 1) == 0xff
        and buffer.readu8(b64_rt, 2) == 0xfe
        and buffer.readu8(b64_rt, 3) == 0x80
        and buffer.len(hex_rt) == 4
        and buffer.readu8(hex_rt, 1) == 0xff
        and #sha_b == 64
        and #hmac_b == 64
        and #b3_b == 64

    -- 7. Natural comparison, Unicode case folding & text normalization
    local nat_ok = util.natural_compare({ a = "Item 2", b = "Item 10" }) == -1
        and util.natural_compare({ a = "v1.10.0", b = "v1.2.0" }) == 1
        and util.natural_compare({ a = "item 2", b = "ITEM 2" }) == 0
    local fold_ok = util.case_fold({ text = "Straße" }) == "strasse"
        and util.case_fold({ text = "ÜBER" }) == "über"
    local norm = util.normalize_text({
        text = "  Café\u{00A0}\tCRÈME  ",
        case_fold = true,
        strip_diacritics = true,
    })
    local norm_ok = norm == "cafe creme"

    -- 8. Off-thread async JSON decode (with projection) & async JSON encode
    local async_status, set_async_status = ui.signal("pending")
    ui.spawn(function()
        local projected = ui.await(util.json_decode_async({
            text = payload,
            paths = { "meta.total", "items.*.name" },
        }))
        local encoded = ui.await(util.json_encode_async({
            value = projected,
            pretty = false,
        }))
        local full = ui.await(util.json_decode_async({ text = encoded }))
        local ok = full.meta.total == 2 and full.items[2].name == "Beta" and full.items[1].blob == nil
        set_async_status("async_ok=" .. tostring(ok))
    end)

    return ui.View({
        ui.Text({ text = "pick_ok=" .. tostring(pick_ok) }),
        ui.Text({ text = "rank_ok=" .. tostring(rank_ok) }),
        ui.Text({ text = "fuzzy_ok=" .. tostring(fuzzy_ok) }),
        ui.Text({ text = "sort_ok=" .. tostring(sort_ok) }),
        ui.Text({ text = "kdiff_ok=" .. tostring(kdiff_ok) }),
        ui.Text({ text = "tdiff_ok=" .. tostring(tdiff_ok) }),
        ui.Text({ text = "csv_ok=" .. tostring(csv_ok) }),
        ui.Text({ text = "tsv_ok=" .. tostring(tsv_ok) }),
        ui.Text({ text = "query_ok=" .. tostring(query_ok) }),
        ui.Text({ text = "html_ok=" .. tostring(html_ok) }),
        ui.Text({ text = "bytes_ok=" .. tostring(bytes_ok) }),
        ui.Text({ text = "nat_ok=" .. tostring(nat_ok) }),
        ui.Text({ text = "fold_ok=" .. tostring(fold_ok) }),
        ui.Text({ text = "norm_ok=" .. tostring(norm_ok) }),
        ui.Text({ text = async_status }),
    })
end
"#;

    let texts = run_luau_until_text(UtilPlugin::default(), script, &["util.core"], "async_ok=");
    for expected in [
        "pick_ok=true",
        "rank_ok=true",
        "fuzzy_ok=true",
        "sort_ok=true",
        "kdiff_ok=true",
        "tdiff_ok=true",
        "csv_ok=true",
        "tsv_ok=true",
        "query_ok=true",
        "html_ok=true",
        "bytes_ok=true",
        "nat_ok=true",
        "fold_ok=true",
        "norm_ok=true",
        "async_ok=true",
    ] {
        assert!(
            texts.iter().any(|t| t == expected),
            "missing `{expected}` in {texts:?}"
        );
    }
}

#[test]
fn unit_edge_cases_for_projection_cancellation_search_sort_diff_csv_html_and_text() {
    // Cooperative cancellation on worker JSON decode & encode.
    let cancel = CancelFlag::new();
    cancel.cancel();
    let err = json_decode_cancellable(r#"{"a":1}"#, None, 1024, 8, Some(&cancel))
        .expect_err("cancelled decode");
    assert_eq!(err.code, FaultCode::Cancelled);
    let err = json_encode_cancellable(&Value::Bool(true), false, 1024, 8, Some(&cancel))
        .expect_err("cancelled encode");
    assert_eq!(err.code, FaultCode::Cancelled);

    // JSON projection numeric array index & error bounds.
    let picked = json_pick_bounded(
        r#"{"items":[{"id":10,"x":1},{"id":20,"x":2}]}"#,
        &["items.1.id".to_owned()],
        1024,
        8,
    )
    .unwrap();
    assert_eq!(
        picked,
        Value::record([(
            "items",
            Value::List(vec![Value::record([("id", Value::Number(20.0))])])
        )])
    );
    assert!(json_pick_bounded(r#"{"a":1}"#, &["".to_owned()], 1024, 8).is_err());

    // Natural comparison handles >64-bit numbers without overflow and leading-zero tie-break.
    assert_eq!(
        natural_compare(
            "id-9999999999999999999999999999999999999999",
            "id-10000000000000000000000000000000000000000",
            false
        ),
        Ordering::Less
    );
    assert_eq!(natural_compare("Item 1", "Item 01", false), Ordering::Less);
    assert_eq!(case_fold("ΣΊΓΜΑς"), "σίγμασ");
    assert_eq!(
        normalize_text("  Łódź\u{3000}Æon  ", true, true, true, true),
        "lodz aeon"
    );

    // filter_rank prefix vs substring vs fuzzy and limit.
    let items: Vec<String> = vec!["foobar".into(), "barfoo".into(), "f_b".into()];
    let prefix = filter_rank(&items, "foo", FilterMode::Prefix, false, None);
    assert_eq!(prefix.len(), 1);
    assert_eq!(prefix[0].index, 1);
    let sub = filter_rank(&items, "foo", FilterMode::Substring, false, Some(1));
    assert_eq!(sub.len(), 1);
    assert_eq!(sub[0].index, 1);

    // sort_indices null placement & mismatched lengths.
    let cols = vec![SortKeyColumn {
        values: vec![Value::Null, Value::Number(2.0), Value::Number(1.0)],
        descending: false,
        natural: false,
        case_sensitive: false,
        nulls_last: false,
    }];
    assert_eq!(sort_indices(&cols, 16).unwrap(), vec![1, 3, 2]);
    let mismatched = vec![
        SortKeyColumn {
            values: vec![Value::Number(1.0)],
            descending: false,
            natural: false,
            case_sensitive: false,
            nulls_last: true,
        },
        SortKeyColumn {
            values: vec![Value::Number(1.0), Value::Number(2.0)],
            descending: false,
            natural: false,
            case_sensitive: false,
            nulls_last: true,
        },
    ];
    assert!(sort_indices(&mismatched, 16).is_err());

    // diff_keys rejects duplicate keys and detects deletions cleanly.
    assert!(diff_keys(&["a".into(), "a".into()], &["a".into()], 16).is_err());
    let d = diff_keys(&["a".into(), "b".into()], &["b".into(), "c".into()], 16).unwrap();
    assert_eq!((d.kept, d.moved, d.inserted, d.deleted), (1, 0, 1, 1));
    assert_eq!(d.ops[0].kind, KeyDiffKind::Delete);

    // diff_text edge cases (empty inputs + equal).
    assert!(diff_text("", "", false, 16).unwrap().is_empty());
    let td = diff_text("a\nb", "a\nc", false, 16).unwrap();
    assert_eq!(td[0].kind, TextDiffKind::Equal);
    assert_eq!(td[1].kind, TextDiffKind::Delete);
    assert_eq!(td[2].kind, TextDiffKind::Insert);

    // CSV malformed quotes, CRLF, cell cap.
    assert!(csv_parse("\"unterminated", b',', true, 16, 64).is_err());
    assert!(csv_parse("\"a\"x,b", b',', true, 16, 64).is_err());
    assert!(csv_parse("a,b,c\n1,2,3", b',', true, 16, 4).is_err());
    let encoded_crlf = csv_encode(&[vec!["a,b".into(), "c".into()]], b',', true, 1024).unwrap();
    assert_eq!(encoded_crlf, "\"a,b\",c");

    // Query & HTML edge cases.
    assert_eq!(
        query_parse("https://example.com/no-query#frag").unwrap(),
        vec![]
    );
    assert_eq!(
        query_build(&[("k".into(), "v".into())], Some("https://e.co/p")),
        "https://e.co/p?k=v"
    );
    assert_eq!(html_escape("a&b"), "a&amp;b");
    assert_eq!(html_unescape("&#0; &copy; &#x1F680;"), "\u{FFFD} © 🚀");

    // Large configured max_json_bytes scales descriptor limits automatically on worker decode.
    let big_plugin = UtilPlugin::builder().max_json_bytes(1024 * 1024).build();
    let big_script = r#"
local ui = require("@perigee/std")
local util = require("@perigee/util")
return function()
    local status, set_status = ui.signal("pending")
    ui.spawn(function()
        local big = '{"blob":"' .. string.rep("x", 350000) .. '","keep":42}'
        local res = ui.await(util.json_decode_async({ text = big, paths = { "keep" } }))
        set_status("big_keep=" .. tostring(res.keep))
    end)
    return ui.View({ ui.Text({ text = status }) })
end
"#;
    let big_texts = run_luau_until_text(big_plugin, big_script, &["util.core"], "big_keep=");
    assert!(
        big_texts.contains(&"big_keep=42".to_owned()),
        "{big_texts:?}"
    );
}
