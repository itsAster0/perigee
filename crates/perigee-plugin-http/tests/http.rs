//! End-to-end tests for `perigee-plugin-http` (`@perigee/http`) against real `perigee-core`,
//! `perigee-luau`, and `perigee-pack`.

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
use perigee_plugin_http::{
    CookieStore, DefaultHttpPolicy, HttpFeatures, HttpMethod, HttpPlugin, HttpPolicy,
    HttpPolicyRequest, HttpSessionOptions, HttpStack, MemoryCookieStore, MockHttpTransport,
    ParsedUrl, TransportResponse, decode_base64, encode_base64, encode_form_urlencoded,
    format_cookie_header,
};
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
            "@perigee/http".to_owned(),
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

fn run_luau_until_text(
    http: HttpPlugin,
    source: &str,
    grants: &[&str],
    expected_prefix: &str,
) -> String {
    run_luau_until_text_with_limits(http, Limits::default(), source, grants, expected_prefix)
}

fn run_luau_until_text_with_limits(
    http: HttpPlugin,
    limits: Limits,
    source: &str,
    grants: &[&str],
    expected_prefix: &str,
) -> String {
    let pack_bytes = build_pack(source, grants);
    let sink = Arc::new(Sink::default());
    let policy = GrantPolicy::deny_all().allow("@test/app", grants.iter().copied());
    let admission = Admission::new(limits).expect("limits");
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
    .plugin(http)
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
                        match op {
                            perigee_types::wire::Op::Set { props, .. } => {
                                if let Some(PropValue::Str(s)) = props.get(&components::text::TEXT)
                                {
                                    latest = s.to_string();
                                }
                            }
                            perigee_types::wire::Op::SetText { prop, text, .. }
                                if prop == components::text::TEXT =>
                            {
                                latest = text.to_string();
                            }
                            _ => {}
                        }
                    }
                }
            }
        }
        if latest.starts_with(expected_prefix) {
            return latest;
        }
        std::thread::yield_now();
    }
    panic!("timed out waiting for `{expected_prefix}`, latest was `{latest}`");
}

#[test]
fn session_cookies_redirects_form_and_base64_round_trip() {
    let transport = Arc::new(MockHttpTransport::new(|req, _cancel| {
        if req.url.ends_with("/login") {
            assert_eq!(req.method, HttpMethod::Post);
            assert!(!req.follow_redirects);
            let body_str = String::from_utf8_lossy(&req.body);
            assert!(body_str.contains("user=alice"), "form body was {body_str}");
            Ok(TransportResponse {
                status: 302,
                final_url: req.url.clone(),
                headers: vec![
                    ("Location".to_owned(), "/dashboard".to_owned()),
                    (
                        "Set-Cookie".to_owned(),
                        "SID=abc123; Path=/; Secure; HttpOnly; Max-Age=3600".to_owned(),
                    ),
                ],
                body: Vec::new(),
            })
        } else if req.url.ends_with("/dashboard") {
            let cookie = req
                .headers
                .iter()
                .find(|(k, _)| k.eq_ignore_ascii_case("cookie"))
                .map(|(_, v)| v.clone())
                .unwrap_or_default();
            Ok(TransportResponse {
                status: 200,
                final_url: req.url.clone(),
                headers: vec![(
                    "Content-Type".to_owned(),
                    "application/octet-stream".to_owned(),
                )],
                body: format!("cookie={cookie}").into_bytes(),
            })
        } else {
            Ok(TransportResponse {
                status: 404,
                final_url: req.url.clone(),
                headers: vec![],
                body: b"not found".to_vec(),
            })
        }
    }));

    let plugin = HttpPlugin::builder(transport.clone())
        .allow_host("*.example.edu")
        .require_https(true)
        .build();

    let script = r#"
local ui = require("@perigee/std")
local http = require("@perigee/http")

return function()
    local result, set_result = ui.signal("pending")

    ui.spawn(function()
        local sess = http.create_session({
            default_headers = { ["User-Agent"] = "PerigeeTest/1.0" },
        })
        local r1 = ui.await(http.request({
            session = sess,
            method = "post",
            url = "https://portal.example.edu/login",
            form = { user = "alice", pass = "p@ss" },
            follow_redirects = false,
        }))
        local loc = r1.headers["location"] or ""
        local r2 = ui.await(http.request({
            session = sess,
            method = "get",
            url = "https://portal.example.edu/dashboard",
            response_encoding = "base64",
        }))
        local exported = http.export_cookies({ session = sess })
        local count_after_export = #exported
        http.clear_cookies({ session = sess })
        local after_clear = #http.export_cookies({ session = sess })
        local imported = http.import_cookies({ session = sess, cookies = exported })
        local again = http.export_cookies({ session = sess })[1]
        assert(again.host_only and again.expires_ms and again.expires_ms == exported[1].expires_ms)
        http.close_session({ session = sess })

        -- Using closed session handle must fail.
        local ok_closed, _ = pcall(function()
            return http.export_cookies({ session = sess })
        end)

        set_result(string.format(
            "DONE:%d:%s:%d:%s:%s:%d:%d:%d:%s",
            r1.status,
            loc,
            r2.status,
            tostring(r2.is_base64),
            r2.body,
            count_after_export,
            after_clear,
            imported,
            tostring(not ok_closed)
        ))
    end)

    return ui.View({
        ui.Text({ text = result }),
    })
end
"#;

    let out = run_luau_until_text(plugin, script, &["http.request", "http.cookies"], "DONE:");
    let parts: Vec<&str> = out.split(':').collect();
    assert_eq!(parts[0], "DONE");
    assert_eq!(parts[1], "302");
    assert_eq!(parts[2], "/dashboard");
    assert_eq!(parts[3], "200");
    assert_eq!(parts[4], "true");
    let decoded = String::from_utf8(decode_base64(parts[5]).unwrap()).unwrap();
    assert_eq!(decoded, "cookie=SID=abc123");
    assert_eq!(parts[6], "1");
    assert_eq!(parts[7], "0");
    assert_eq!(parts[8], "1");
    assert_eq!(parts[9], "true");
    assert_eq!(transport.recorded_requests().len(), 2);
}

#[test]
fn policy_rejects_disallowed_hosts_plain_http_and_oversized_responses() {
    let transport = Arc::new(MockHttpTransport::new(|req, _cancel| {
        Ok(TransportResponse {
            status: 200,
            final_url: req.url.clone(),
            headers: vec![],
            body: vec![b'x'; 2048],
        })
    }));

    let plugin = HttpPlugin::builder(transport.clone())
        .allow_host("allowed.example.com")
        .require_https(true)
        .max_response_bytes(512)
        .max_sessions(1)
        .build();

    let script = r#"
local ui = require("@perigee/std")
local http = require("@perigee/http")

return function()
    local status, set_status = ui.signal("pending")

    ui.spawn(function()
        local s1 = http.create_session({})
        local ok_s2, _ = pcall(function() return http.create_session({}) end)
        local ok_host, _ = pcall(function()
            return ui.await(http.request({
                session = s1,
                method = "get",
                url = "https://evil.example.org/secret",
            }))
        end)
        local ok_http, _ = pcall(function()
            return ui.await(http.request({
                session = s1,
                method = "get",
                url = "http://allowed.example.com/plain",
            }))
        end)
        local ok_big, _ = pcall(function()
            return ui.await(http.request({
                session = s1,
                method = "get",
                url = "https://allowed.example.com/big",
            }))
        end)
        local ok_cookies, _ = pcall(function()
            return http.export_cookies({ session = s1 })
        end)
        set_status(string.format(
            "POLICY:%s:%s:%s:%s:%s",
            tostring(not ok_s2),
            tostring(not ok_host),
            tostring(not ok_http),
            tostring(not ok_big),
            tostring(not ok_cookies)
        ))
    end)

    return ui.View({ ui.Text({ text = status }) })
end
"#;

    // Only grant http.request (no http.cookies).
    let out = run_luau_until_text(plugin, script, &["http.request"], "POLICY:");
    assert_eq!(out, "POLICY:true:true:true:true:true");
    // Only the oversized response reached the transport; disallowed host & plain HTTP were blocked pre-flight.
    assert_eq!(transport.recorded_requests().len(), 1);
}

fn cookies_sent(store: &MemoryCookieStore, url: &str) -> String {
    let url = ParsedUrl::parse(url).unwrap();
    format_cookie_header(&store.cookies_for_url(&url)).unwrap_or_default()
}

fn store_cookies(store: &MemoryCookieStore, url: &str, headers: &[&str]) {
    let headers: Vec<String> = headers.iter().map(|&header| header.to_owned()).collect();
    store.store_set_cookies(&ParsedUrl::parse(url).unwrap(), &headers);
}

#[test]
fn a_cookie_stays_with_the_hosts_it_was_set_for() {
    let store = MemoryCookieStore::default();
    store_cookies(
        &store,
        "https://example.org/",
        &[
            "host=1",
            "empty=2; Domain=",
            "wide=3; Domain=.Example.org",
            "other=4; Domain=example.com",
            "below=5; Domain=api.example.org",
            // The last one counts.
            "twice=6; Domain=example.com; Domain=example.org",
        ],
    );
    assert_eq!(
        cookies_sent(&store, "https://EXAMPLE.org/"),
        "empty=2; host=1; twice=6; wide=3"
    );
    assert_eq!(
        cookies_sent(&store, "https://api.example.org/"),
        "twice=6; wide=3"
    );
    assert_eq!(cookies_sent(&store, "https://badexample.org/"), "");

    // An address has no subdomains.
    let store = MemoryCookieStore::default();
    store_cookies(&store, "http://10.0.0.1/", &["a=1; Domain=0.0.1", "b=2"]);
    assert_eq!(cookies_sent(&store, "http://10.0.0.1/"), "b=2");
    assert_eq!(cookies_sent(&store, "http://20.0.0.1/"), "");
}

#[test]
fn an_expired_cookie_is_never_stored() {
    let store = MemoryCookieStore::default();
    store_cookies(
        &store,
        "https://example.org/",
        &[
            "a=1; Expires=Thu, 01 Jan 1970 00:00:00 GMT",
            "b=2; Expires=soon",
        ],
    );
    assert_eq!(cookies_sent(&store, "https://example.org/"), "b=2");
}

#[test]
fn a_cookie_ends_when_its_time_is_over() {
    let clock = Arc::new(ManualClock::new());
    let store = MemoryCookieStore::new(3).with_clock(clock.clone());
    let site = "https://example.org/";
    store_cookies(
        &store,
        site,
        &[
            "short=1; Max-Age=1",
            // `Max-Age` counts more than `Expires`.
            "both=2; Max-Age=60; Expires=Thu, 01 Jan 1970 00:00:00 GMT",
            "session=3",
        ],
    );
    clock.advance(999);
    assert_eq!(cookies_sent(&store, site), "both=2; session=3; short=1");
    clock.advance(1);
    assert_eq!(cookies_sent(&store, site), "both=2; session=3");
    assert_eq!(store.export_all().len(), 2);

    // What expired makes room, and an import keeps the end and the host.
    store_cookies(&store, site, &["late=4"]);
    let exported = store.export_all();
    let copy = MemoryCookieStore::default().with_clock(clock.clone());
    assert_eq!(copy.import_all(exported.clone()), 3);
    assert_eq!(copy.export_all(), exported);
    assert_eq!(cookies_sent(&copy, "https://api.example.org/"), "");
    clock.advance(60_000);
    assert_eq!(cookies_sent(&copy, site), "late=4; session=3");
    assert_eq!(copy.import_all(exported), 2);
}

#[test]
fn cookie_store_url_parser_form_encoding_and_policy_unit_checks() {
    let url = ParsedUrl::parse("https://Portal.Example.EDU:8443/app/login?x=1").unwrap();
    assert!(url.is_https());
    assert_eq!(url.host, "portal.example.edu");
    assert_eq!(url.port, Some(8443));
    assert_eq!(url.path, "/app/login");

    assert!(ParsedUrl::parse("ftp://example.com/a").is_err());
    assert!(ParsedUrl::parse("https://user:pass@example.com/").is_err());
    assert!(ParsedUrl::parse("https://example.com/bad url").is_err());
    let ipv6 = ParsedUrl::parse("http://[::1]:8080/health").unwrap();
    assert!(ipv6.is_localhost());
    assert_eq!(ipv6.port, Some(8080));

    let store = MemoryCookieStore::default();
    store.store_set_cookies(
        &url,
        &[
            "SID=tok1; Domain=example.edu; Path=/app; Secure; HttpOnly".to_owned(),
            "TEMP=gone; Path=/".to_owned(),
        ],
    );
    let sub_https = ParsedUrl::parse("https://api.example.edu/app/me").unwrap();
    let sub_http = ParsedUrl::parse("http://api.example.edu/app/me").unwrap();
    let other_path = ParsedUrl::parse("https://api.example.edu/other").unwrap();

    assert_eq!(
        format_cookie_header(&store.cookies_for_url(&sub_https)).as_deref(),
        Some("SID=tok1")
    );
    // Secure cookie must not leak over plain HTTP or unrelated paths.
    assert!(store.cookies_for_url(&sub_http).is_empty());
    assert!(store.cookies_for_url(&other_path).is_empty());

    // Max-Age=0 deletes an existing cookie.
    store.store_set_cookies(&url, &["TEMP=; Path=/; Max-Age=0".to_owned()]);
    assert_eq!(store.export_all().len(), 1);

    let form = encode_form_urlencoded(&BTreeMap::from([
        ("a b".to_owned(), "1+2=3".to_owned()),
        ("k".to_owned(), "v".to_owned()),
    ]));
    assert_eq!(String::from_utf8(form).unwrap(), "a+b=1%2B2%3D3&k=v");
    assert_eq!(
        decode_base64(&encode_base64(b"hello world")).unwrap(),
        b"hello world"
    );

    let policy = DefaultHttpPolicy {
        allow_hosts: vec!["*.example.edu".to_owned(), "localhost".to_owned()],
        allow_http_localhost: true,
        ..DefaultHttpPolicy::default()
    };
    let local_http = ParsedUrl::parse("http://localhost:3000/ping").unwrap();
    assert!(
        policy
            .validate_request(&HttpPolicyRequest {
                method: HttpMethod::Get,
                url: &local_http,
                headers: &[("Accept".to_owned(), "application/json".to_owned())],
                body_bytes: 0,
                timeout_ms: 5_000,
                follow_redirects: true,
            })
            .is_ok()
    );
    // Blocked hop-by-hop / framing headers must be rejected.
    assert!(
        policy
            .validate_request(&HttpPolicyRequest {
                method: HttpMethod::Get,
                url: &local_http,
                headers: &[("Host".to_owned(), "evil.com".to_owned())],
                body_bytes: 0,
                timeout_ms: 5_000,
                follow_redirects: true,
            })
            .is_err()
    );
}

#[test]
fn large_utf8_and_configured_4mib_responses_succeed_with_default_engine_limits() {
    let body_400k = "a".repeat(400 * 1024);
    let body_2m = "b".repeat(2 * 1024 * 1024);
    let b400 = body_400k.into_bytes();
    let b2m = body_2m.into_bytes();
    let transport = Arc::new(MockHttpTransport::new(move |req, _cancel| {
        if req.url.ends_with("/400k") {
            Ok(TransportResponse {
                status: 200,
                final_url: req.url.clone(),
                headers: vec![(
                    "Content-Type".to_owned(),
                    "text/html; charset=utf-8".to_owned(),
                )],
                body: b400.clone(),
            })
        } else {
            Ok(TransportResponse {
                status: 200,
                final_url: req.url.clone(),
                headers: vec![("Content-Type".to_owned(), "application/json".to_owned())],
                body: b2m.clone(),
            })
        }
    }));

    let plugin = HttpPlugin::builder(transport)
        .allow_host("example.org")
        .max_response_bytes(4 * 1024 * 1024)
        .build();

    let script = r#"
local ui = require("@perigee/std")
local http = require("@perigee/http")

return function()
    local status, set_status = ui.signal("pending")
    ui.spawn(function()
        local h = http.create_session({})
        local r1 = ui.await(http.request({ session = h, method = "get", url = "https://example.org/400k" }))
        local r2 = ui.await(http.request({ session = h, method = "get", url = "https://example.org/2m" }))
        http.close_session({ session = h })
        set_status(string.format("LARGE:%d:%d:%d:%d", r1.status, #r1.body, r2.status, #r2.body))
    end)
    return ui.View({ ui.Text({ text = status }) })
end
"#;

    let out = run_luau_until_text(plugin, script, &["http.request"], "LARGE:");
    assert_eq!(
        out,
        format!("LARGE:200:{}:200:{}", 400 * 1024, 2 * 1024 * 1024)
    );

    // Explicit `.max_result_bytes(...)` override caps results tighter than `max_response_bytes`.
    let tight_transport = Arc::new(MockHttpTransport::new(|req, _cancel| {
        Ok(TransportResponse {
            status: 200,
            final_url: req.url.clone(),
            headers: vec![],
            body: vec![b'x'; 20 * 1024],
        })
    }));
    let tight_plugin = HttpPlugin::builder(tight_transport)
        .allow_host("example.org")
        .max_response_bytes(4 * 1024 * 1024)
        .max_result_bytes(8 * 1024)
        .build();
    let tight_script = r#"
local ui = require("@perigee/std")
local http = require("@perigee/http")

return function()
    local status, set_status = ui.signal("pending")
    ui.spawn(function()
        local h = http.create_session({})
        local ok = pcall(function()
            return ui.await(http.request({ session = h, method = "get", url = "https://example.org/too-big" }))
        end)
        http.close_session({ session = h })
        set_status("TIGHT:" .. tostring(not ok))
    end)
    return ui.View({ ui.Text({ text = status }) })
end
"#;
    let tight_out = run_luau_until_text(tight_plugin, tight_script, &["http.request"], "TIGHT:");
    assert_eq!(tight_out, "TIGHT:true");
}

#[test]
fn sequential_await_loop_with_concurrent_startup_request_never_exhausts_slots() {
    use std::sync::Condvar;
    use std::sync::atomic::{AtomicBool, Ordering};

    struct ConcurrentStartupTransport {
        release_slow: Arc<(Mutex<bool>, Condvar)>,
        slow_started: Arc<AtomicBool>,
    }
    impl perigee_plugin_http::HttpTransport for ConcurrentStartupTransport {
        fn execute(
            &self,
            request: &perigee_plugin_http::TransportRequest,
            _cancel: &perigee_sdk::CancelFlag,
        ) -> Result<TransportResponse, perigee_plugin_http::HttpTransportError> {
            if request.url.ends_with("/slow") {
                self.slow_started.store(true, Ordering::Release);
                let (lock, cv) = &*self.release_slow;
                let mut ready = lock.lock().unwrap_or_else(PoisonError::into_inner);
                while !*ready {
                    ready = cv.wait(ready).unwrap_or_else(PoisonError::into_inner);
                }
            }
            if request.url.ends_with("/20") {
                let (lock, cv) = &*self.release_slow;
                *lock.lock().unwrap_or_else(PoisonError::into_inner) = true;
                cv.notify_all();
            }
            Ok(TransportResponse {
                status: 200,
                final_url: request.url.clone(),
                headers: vec![],
                body: b"ok".to_vec(),
            })
        }
    }

    let transport = Arc::new(ConcurrentStartupTransport {
        release_slow: Arc::new((Mutex::new(false), Condvar::new())),
        slow_started: Arc::new(AtomicBool::new(false)),
    });
    let plugin = HttpPlugin::builder(transport)
        .allow_host("example.org")
        .build();

    // Default Limits has workers_per_plugin = 2 and worker_queue_per_plugin = 0 (strict fail-fast).
    // Task 1 holds 1 slow startup request while Task 2 runs 20 sequential awaited requests.
    // Because worker exit_guard drops BEFORE delivering completions, all 20 iterations must pass!
    let script = r#"
local ui = require("@perigee/std")
local http = require("@perigee/http")

return function()
    local status, set_status = ui.signal("pending")
    local slow_done = false
    local loop_done = 0

    local function maybe_finish()
        if slow_done and loop_done == 20 then
            set_status("LOOP:20:true")
        end
    end

    local h = http.create_session({})
    ui.spawn(function()
        ui.await(http.request({ session = h, method = "get", url = "https://example.org/slow" }))
        slow_done = true
        maybe_finish()
    end)
    ui.spawn(function()
        for i = 1, 20 do
            local r = ui.await(http.request({
                session = h,
                method = "get",
                url = "https://example.org/item/" .. tostring(i),
            }))
            if r.status ~= 200 then
                set_status("LOOP:bad_status")
                return
            end
            loop_done = i
        end
        maybe_finish()
    end)

    return ui.View({ ui.Text({ text = status }) })
end
"#;

    let out = run_luau_until_text(plugin, script, &["http.request"], "LOOP:");
    assert_eq!(out, "LOOP:20:true");
}

#[test]
fn configurable_bounded_worker_queue_admits_burst_and_fails_fast_past_cap() {
    use std::sync::Condvar;

    struct GatedTransport {
        gate: Arc<(Mutex<bool>, Condvar)>,
    }
    impl perigee_plugin_http::HttpTransport for GatedTransport {
        fn execute(
            &self,
            request: &perigee_plugin_http::TransportRequest,
            _cancel: &perigee_sdk::CancelFlag,
        ) -> Result<TransportResponse, perigee_plugin_http::HttpTransportError> {
            let (lock, cv) = &*self.gate;
            let mut open = lock.lock().unwrap_or_else(PoisonError::into_inner);
            while !*open {
                open = cv.wait(open).unwrap_or_else(PoisonError::into_inner);
            }
            Ok(TransportResponse {
                status: 200,
                final_url: request.url.clone(),
                headers: vec![],
                body: b"ok".to_vec(),
            })
        }
    }

    let gate = Arc::new((Mutex::new(false), Condvar::new()));
    let transport = Arc::new(GatedTransport {
        gate: Arc::clone(&gate),
    });
    // Use compact response cap so 6 concurrent reservations fit comfortably in pending_bytes.
    let plugin = HttpPlugin::builder(transport)
        .allow_host("example.org")
        .max_response_bytes(64 * 1024)
        .build();
    let limits = Limits {
        workers_per_plugin: 2,
        worker_queue_per_plugin: 4,
        ..Limits::default()
    };

    // Fire 7 concurrent requests in one turn while the transport gate is closed:
    // 2 active + 4 queued are admitted; the 7th rejects pre-dispatch with `limit`.
    let script = r#"
local ui = require("@perigee/std")
local http = require("@perigee/http")

return function()
    local status, set_status = ui.signal("pending")
    local h = http.create_session({})
    local done = 0
    local rejected = 0

    local function check()
        if done + rejected == 7 then
            set_status(string.format("BURST:%d:%d", done, rejected))
        end
    end

    for i = 1, 7 do
        ui.spawn(function()
            local ok = pcall(function()
                local r = ui.await(http.request({
                    session = h,
                    method = "get",
                    url = "https://example.org/b/" .. tostring(i),
                }))
                assert(r.status == 200)
            end)
            if ok then
                done += 1
            else
                rejected += 1
            end
            check()
        end)
    end

    return ui.View({ ui.Text({ text = status }) })
end
"#;

    let pack_bytes = build_pack(script, &["http.request"]);
    let sink = Arc::new(Sink::default());
    let policy = GrantPolicy::deny_all().allow("@test/app", ["http.request"]);
    let admission = Admission::new(limits).expect("limits");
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
    let mut manual = engine.manual();
    let loaded = manual
        .handle
        .load_bundle(&BTreeMap::new())
        .expect("load bundle");
    let grant_set = GrantSet::try_from_iter(["http.request"]).expect("grants");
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
    // Initial turn submits all 7 requests while gate is closed: 2 running, 4 queued, 1 rejected.
    manual.settle();
    assert_eq!(manual.handle.worker_stats().active_jobs, 2);

    // Open the gate so the 2 active + 4 FIFO-queued requests all drain to completion.
    {
        let (lock, cv) = &*gate;
        *lock.lock().unwrap_or_else(PoisonError::into_inner) = true;
        cv.notify_all();
    }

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
                        match op {
                            perigee_types::wire::Op::Set { props, .. } => {
                                if let Some(PropValue::Str(s)) = props.get(&components::text::TEXT)
                                {
                                    latest = s.to_string();
                                }
                            }
                            perigee_types::wire::Op::SetText { prop, text, .. }
                                if prop == components::text::TEXT =>
                            {
                                latest = text.to_string();
                            }
                            _ => {}
                        }
                    }
                }
            }
        }
        if latest.starts_with("BURST:") {
            break;
        }
        std::thread::yield_now();
    }
    assert_eq!(latest, "BURST:6:1");
}

#[test]
fn streaming_http_download_writes_to_file_store_with_cookies_disposition_and_progress() {
    use perigee_plugin_http::{
        TransportDownloadResponse, parse_content_disposition_filename, url_fallback_filename,
    };
    use perigee_sdk::{FileStore, MemoryFileStore};

    // Unit checks for Content-Disposition (RFC 5987 + quoted + unquoted) & URL fallback.
    assert_eq!(
        parse_content_disposition_filename(
            r#"attachment; filename="fallback.pdf"; filename*=UTF-8''Final%20Report.pdf"#
        ),
        Some("Final Report.pdf".to_owned())
    );
    assert_eq!(
        parse_content_disposition_filename(r#"attachment; filename="Syllabus (2026).pdf""#),
        Some("Syllabus (2026).pdf".to_owned())
    );
    assert_eq!(
        url_fallback_filename("https://example.com/files/lecture%201.pdf?token=abc#p=2"),
        Some("lecture 1.pdf".to_owned())
    );

    let store = Arc::new(MemoryFileStore::default());
    // Stream a 5 MiB PDF directly into FileStore (far larger than http.request max_response_bytes!).
    let total_bytes: usize = 5 * 1024 * 1024;
    let transport = Arc::new(
        MockHttpTransport::new(|_, _| {
            Ok(TransportResponse {
                status: 200,
                final_url: "https://files.example.com/login".to_owned(),
                headers: vec![("Set-Cookie".to_owned(), "sid=dl_cookie; Path=/".to_owned())],
                body: b"ok".to_vec(),
            })
        })
        .with_download_handler(move |req, sink, on_progress, cancel| {
            let has_cookie = req
                .headers
                .iter()
                .any(|(k, v)| k.eq_ignore_ascii_case("cookie") && v.contains("sid=dl_cookie"));
            assert!(
                has_cookie,
                "download must carry session cookies: {:?}",
                req.headers
            );

            let chunk = vec![b'P'; 512 * 1024];
            let mut sent = 0usize;
            while sent < total_bytes {
                if cancel.is_cancelled() {
                    return Err(perigee_plugin_http::HttpTransportError::Cancelled);
                }
                let take = chunk.len().min(total_bytes - sent);
                sink.write_chunk(&chunk[..take])
                    .map_err(|e| perigee_plugin_http::HttpTransportError::Network(e.to_string()))?;
                sent += take;
                on_progress(sent as u64, Some(total_bytes as u64));
            }
            Ok(TransportDownloadResponse {
                status: 200,
                final_url: req.url.clone(),
                headers: vec![
                    (
                        "Content-Disposition".to_owned(),
                        r#"attachment; filename*=UTF-8''Course%20Pack.pdf"#.to_owned(),
                    ),
                    ("Content-Type".to_owned(), "application/pdf".to_owned()),
                ],
                total_bytes: Some(total_bytes as u64),
            })
        }),
    );

    let http_plugin = HttpPlugin::builder(transport)
        .allow_host("files.example.com")
        .max_response_bytes(64 * 1024) // Deliberately tiny for http.request!
        .max_download_bytes(16 * 1024 * 1024)
        .file_store(store.clone())
        .build();

    let script = r#"
local ui = require("@perigee/std")
local http = require("@perigee/http")

return function()
    local status, set_status = ui.signal("pending")
    local file = nil
    local progress = nil

    -- The worker reply and progress stream can be delivered in either order.
    local function publish()
        if file == nil or progress == nil then return end
        set_status(
            "DL:"
                .. file.name
                .. ":" .. file.mime_type
                .. ":" .. tostring(file.size_bytes)
                .. ":" .. tostring(file.status)
                .. ":" .. tostring(progress.download_id == "dl-pdf"
                    and progress.bytes_received > 0
                    and progress.bytes_received <= file.size_bytes
                    and progress.total_bytes == file.size_bytes)
        )
    end

    local _sub = http.download_progress({ download_id = "dl-pdf" }, function(ev)
        progress = ev
        publish()
    end)

    ui.spawn(function()
        local s = http.create_session()
        ui.await(http.request({
            session = s,
            method = "get",
            url = "https://files.example.com/login",
        }))
        file = ui.await(http.download({
            session = s,
            url = "https://files.example.com/archive/123",
            folder = "downloads",
            download_id = "dl-pdf",
        }))
        http.close_session({ session = s })
        publish()
    end)

    return ui.View({ ui.Text({ text = status }) })
end
"#;

    let result = run_luau_until_text_with_limits(
        http_plugin,
        Limits::default(),
        script,
        &["http.request", "files.write"],
        "DL:",
    );
    assert_eq!(
        result,
        format!("DL:Course Pack.pdf:application/pdf:{total_bytes}:200:true")
    );
    let stored = store.list(Some("downloads")).expect("list downloads");
    assert_eq!(stored.len(), 1);
    assert_eq!(stored[0].name, "Course Pack.pdf");
    assert_eq!(stored[0].size_bytes, total_bytes as u64);
}

#[test]
fn download_accept_filter_aborts_error_or_html_pages_and_returns_headers() {
    use perigee_sdk::{FileStore, MemoryFileStore};

    let store = Arc::new(MemoryFileStore::default());
    let transport = Arc::new(MockHttpTransport::new(|req, _cancel| {
        if req.url.ends_with("/login") {
            Ok(TransportResponse {
                status: 200,
                final_url: req.url.clone(),
                headers: vec![(
                    "Content-Type".to_owned(),
                    "text/html; charset=utf-8".to_owned(),
                )],
                body: b"<html>Login</html>".to_vec(),
            })
        } else if req.url.ends_with("/500") {
            Ok(TransportResponse {
                status: 500,
                final_url: req.url.clone(),
                headers: vec![("Content-Type".to_owned(), "application/pdf".to_owned())],
                body: b"error".to_vec(),
            })
        } else {
            Ok(TransportResponse {
                status: 200,
                final_url: req.url.clone(),
                headers: vec![
                    ("Content-Type".to_owned(), "application/pdf".to_owned()),
                    ("X-Request-Id".to_owned(), "req-42".to_owned()),
                ],
                body: b"%PDF-1.7".to_vec(),
            })
        }
    }));

    let plugin = HttpPlugin::builder(transport)
        .allow_host("files.example.com")
        .file_store(store.clone())
        .build();

    let script = r#"
local ui = require("@perigee/std")
local http = require("@perigee/http")

return function()
    local status, set_status = ui.signal("pending")
    ui.spawn(function()
        local s = http.create_session({})
        local rej_html = ui.await(http.download({
            session = s,
            url = "https://files.example.com/login",
            folder = "docs",
            accept = { status = "2xx", reject_mime = { "text/html" } },
        }))
        local rej_500 = ui.await(http.download({
            session = s,
            url = "https://files.example.com/500",
            folder = "docs",
            accept = { status = "2xx" },
        }))
        local good = ui.await(http.download({
            session = s,
            url = "https://files.example.com/report.pdf",
            folder = "docs",
            accept = { status = "2xx", reject_mime = { "text/html" } },
        }))
        http.close_session({ session = s })
        set_status(
            "ACC:"
                .. tostring(rej_html.rejected) .. "/" .. tostring(rej_html.reject_reason) .. "/" .. rej_html.mime_type .. "/" .. rej_html.final_url
                .. "|" .. tostring(rej_500.rejected) .. "/" .. tostring(rej_500.reject_reason) .. "/" .. tostring(rej_500.status)
                .. "|" .. tostring(good.rejected) .. "/" .. (good.headers["x-request-id"] or "missing")
                .. "/" .. good.name
        )
    end)
    return ui.View({ ui.Text({ text = status }) })
end
"#;

    let result = run_luau_until_text_with_limits(
        plugin,
        Limits::default(),
        script,
        &["http.request", "files.write"],
        "ACC:",
    );
    assert_eq!(
        result,
        "ACC:true/reject_mime/text/html/https://files.example.com/login|true/status/500|nil/req-42/report.pdf"
    );
    // Only the accepted PDF was committed; rejected HTML/500 responses were aborted before commit.
    let saved = store.list(Some("docs")).expect("list");
    assert_eq!(saved.len(), 1);
    assert_eq!(saved[0].name, "report.pdf");
}

/// What a script gets for each way to open a session, on this device and host.
fn session_options(features: HttpFeatures, allow: bool) -> (String, Vec<HttpSessionOptions>) {
    let transport = Arc::new(
        MockHttpTransport::new(|req, _| {
            Ok(TransportResponse {
                status: 200,
                final_url: req.url.clone(),
                headers: vec![],
                body: vec![],
            })
        })
        .with_features(features),
    );
    let plugin = HttpPlugin::builder(transport.clone())
        .allow_host("a.test")
        .allow_inspection(allow)
        .build();
    let script = r#"
local ui = require("@perigee/std")
local http = require("@perigee/http")

return function()
    local result, set_result = ui.signal("pending")
    ui.spawn(function()
        local found = http.features()
        local said = { `OPT:{found.inspect},{found.http_engine}` }
        for _, options in {
            {},
            { engine = "platform" },
            { inspect = true },
            { engine = "http_engine" },
            { inspect = true, engine = "http_engine" },
        } :: { any } do
            local ok, session = pcall(http.create_session, options)
            if ok then
                ui.await(http.request({ session = session, method = "get", url = "https://a.test/" }))
            end
            table.insert(said, if ok then "ok" else (session :: any).code)
        end
        set_result(table.concat(said, " "))
    end)
    return ui.View({ ui.Text({ text = result }) })
end
"#;
    let said = run_luau_until_text_with_limits(
        plugin,
        Limits::default(),
        script,
        &["http.request"],
        "OPT:",
    );
    let seen = transport.recorded_requests();
    (said, seen.into_iter().map(|req| req.options).collect())
}

#[test]
fn a_session_gets_the_engine_and_inspection_it_asked_for_or_fails() {
    let plain = HttpSessionOptions::default();
    let inspect = HttpSessionOptions {
        inspect: true,
        ..plain
    };
    let engine = HttpSessionOptions {
        stack: HttpStack::HttpEngine,
        ..plain
    };
    let all = HttpFeatures {
        inspect: true,
        http_engine: true,
    };

    let (said, seen) = session_options(all, true);
    assert_eq!(said, "OPT:true,true ok ok ok ok invalid_argument");
    assert_eq!(seen, [plain, plain, inspect, engine]);

    // The device could, but the host never said that it may.
    let (said, seen) = session_options(all, false);
    assert_eq!(said, "OPT:false,true ok ok denied ok denied");
    assert_eq!(seen, [plain, plain, engine]);

    let (said, seen) = session_options(HttpFeatures::default(), true);
    assert_eq!(
        said,
        "OPT:false,false ok ok unsupported unsupported invalid_argument"
    );
    assert_eq!(seen, [plain, plain]);
}
