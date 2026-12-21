//! End-to-end Luau and unit tests for `perigee-plugin-util` (`@perigee/util`).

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
use perigee_plugin_util::{
    DeterministicEntropySource, EntropySource, FixedWallClock, OsEntropySource, SystemWallClock,
    UtilPlugin, WallClock, base64_decode, base64_encode, blake3_hex, form_decode, form_encode,
    format_iso8601, hex_decode, hex_encode, hmac_sha256_hex, json_decode_bounded,
    json_encode_bounded, parse_http_date, parse_iso8601, sha256_hex, timestamp_parts, url_decode,
    url_encode,
};
use perigee_sdk::SDK_VERSION;
use perigee_test::{FakeMeasurer, ManualClock};
use perigee_types::env::{ControlMetrics, Metrics};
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
        modules: BTreeMap::from([(
            "@perigee/util".to_owned(),
            VersionRange::compatible(Version::new(1, 0)),
        )]),
        optional: BTreeMap::new(),
        grants: grants.iter().map(|g| (*g).to_owned()).collect(),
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
