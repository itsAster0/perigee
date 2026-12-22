use super::*;
use perigee_sdk::{FileStore, MemoryFileStore};
use std::collections::VecDeque;
use std::sync::Mutex;

#[derive(Default)]
struct Client {
    seen: Mutex<Vec<TransportRequest>>,
    heads: Mutex<VecDeque<PlatformHttpHead>>,
    chunks: Mutex<VecDeque<Vec<u8>>>,
    cancelled: Mutex<Vec<i64>>,
    closed: Mutex<Vec<i64>>,
    flag: Option<CancelFlag>,
}
impl PlatformHttpClient for Client {
    fn prepare(&self, _: i64, request: &TransportRequest, _: &[Vec<u8>]) -> Result<(), Error> {
        self.seen.lock().unwrap().push(request.clone());
        Ok(())
    }
    fn open(&self, _: i64) -> Result<PlatformHttpHead, Error> {
        if let Some(flag) = &self.flag {
            flag.cancel();
            return Err(Error::Network("disconnected".into()));
        }
        Ok(self.heads.lock().unwrap().pop_front().unwrap())
    }
    fn read(&self, _: i64) -> Result<Vec<u8>, Error> {
        Ok(self.chunks.lock().unwrap().pop_front().unwrap_or_default())
    }
    fn cancel(&self, id: i64) {
        self.cancelled.lock().unwrap().push(id)
    }
    fn close(&self, id: i64) {
        self.closed.lock().unwrap().push(id)
    }
}
fn request() -> TransportRequest {
    TransportRequest {
        method: HttpMethod::Post,
        url: "https://a.test/x/login".into(),
        headers: vec![("Content-Type".into(), "text/plain".into())],
        body: vec![1],
        timeout_ms: 500,
        max_response_bytes: 4,
        follow_redirects: true,
        max_redirects: 2,
        options: crate::HttpSessionOptions::default(),
    }
}
fn client(location: &str) -> Arc<Client> {
    Arc::new(Client {
        heads: Mutex::new(VecDeque::from([
            PlatformHttpHead {
                status: 302,
                headers: vec![
                    ("Location".into(), location.into()),
                    ("Set-Cookie".into(), "id=1; Path=/".into()),
                    ("Set-Cookie".into(), "local=2".into()),
                ],
            },
            PlatformHttpHead {
                status: 200,
                headers: vec![("Content-Length".into(), "4".into())],
            },
        ])),
        chunks: Mutex::new(VecDeque::from([vec![1, 2], vec![3, 4]])),
        ..Client::default()
    })
}
#[test]
fn redirects_use_originating_cookie_path_and_stream_only_final_body() {
    let client = client("../done?x=1");
    let jar = Arc::new(MemoryCookieStore::default());
    let policy = crate::DefaultHttpPolicy {
        allow_hosts: vec!["a.test".into()],
        ..Default::default()
    };
    let transport = PlatformHttpTransport::new(client.clone())
        .bind_session(Arc::new(policy), jar.clone())
        .unwrap();
    let store = MemoryFileStore::default();
    let mut sink = store.begin_write("downloads", "out", "text/plain").unwrap();
    let mut progress = vec![];
    let meta = transport
        .download(
            &request(),
            sink.as_mut(),
            &mut |n, total| progress.push((n, total)),
            &CancelFlag::new(),
        )
        .unwrap();
    let file = sink.commit().unwrap();
    assert_eq!(meta.final_url, "https://a.test/done?x=1");
    assert_eq!(progress, [(2, Some(4)), (4, Some(4))]);
    assert_eq!(store.read_bytes(&file.id, 4).unwrap(), [1, 2, 3, 4]);
    let seen = client.seen.lock().unwrap();
    assert_eq!(seen[1].headers, [("Cookie".into(), "id=1".into())]);
    assert_eq!(seen[1].method, HttpMethod::Get);
    assert!(seen[1].body.is_empty());
    assert_eq!(jar.export_all().len(), 2);
    assert_eq!(client.closed.lock().unwrap().len(), 2);
}
#[test]
fn redirects_and_size_are_bounded() {
    for location in ["//evil.test", "http://a.test/", "/next"] {
        let fake = client(location);
        let transport = PlatformHttpTransport::new(fake.clone());
        let mut req = request();
        if location == "/next" {
            req.max_redirects = 0;
        }
        assert!(transport.execute(&req, &CancelFlag::new()).is_err());
        assert_eq!(fake.seen.lock().unwrap().len(), 1);
    }
    let mut req = request();
    req.max_response_bytes = 3;
    assert_eq!(
        PlatformHttpTransport::new(client("/")).execute(&req, &CancelFlag::new()),
        Err(Error::ResponseTooLarge(3))
    );
    req.follow_redirects = false;
    let fake = client("/");
    fake.chunks.lock().unwrap().clear();
    assert_eq!(
        PlatformHttpTransport::new(fake)
            .execute(&req, &CancelFlag::new())
            .unwrap()
            .status,
        302
    );
}
#[test]
fn in_flight_cancel_targets_the_active_hop_and_closes_it() {
    let flag = CancelFlag::new();
    let fake = Arc::new(Client {
        flag: Some(flag.clone()),
        ..Default::default()
    });
    let transport = PlatformHttpTransport::new(fake.clone());
    for _ in 0..2 {
        assert_eq!(transport.execute(&request(), &flag), Err(Error::Cancelled));
    }
    assert_eq!(fake.seen.lock().unwrap().len(), 1);
    let ids = fake.cancelled.lock().unwrap();
    assert_eq!(ids.len(), 1);
    assert_eq!(*ids, *fake.closed.lock().unwrap());
}

#[test]
fn temporary_redirect_keeps_body_and_session_cookie_scope() {
    let fake = client("?step=2");
    fake.heads.lock().unwrap().front_mut().unwrap().status = 307;
    let transport = PlatformHttpTransport::new(fake.clone());
    let response = transport.execute(&request(), &CancelFlag::new()).unwrap();
    assert_eq!(response.final_url, "https://a.test/x/login?step=2");
    assert_eq!(response.body, [1, 2, 3, 4]);
    assert_eq!(
        response
            .headers
            .iter()
            .filter(|(name, _)| name == "set-cookie")
            .count(),
        2
    );
    let seen = fake.seen.lock().unwrap();
    assert_eq!(seen[1].method, HttpMethod::Post);
    assert_eq!(seen[1].body, [1]);
    assert!(
        seen[1]
            .headers
            .iter()
            .any(|(k, v)| k == "Cookie" && v.contains("local=2"))
    );
    assert!(
        seen.iter()
            .all(|req| !req.follow_redirects && req.max_redirects == 0)
    );
}

#[test]
fn incomplete_body_and_excess_metadata_fail_closed() {
    let fake = client("/");
    fake.chunks.lock().unwrap().pop_back();
    assert!(
        PlatformHttpTransport::new(fake)
            .execute(&request(), &CancelFlag::new())
            .is_err()
    );
    let fake = client("/");
    fake.heads
        .lock()
        .unwrap()
        .front_mut()
        .unwrap()
        .headers
        .push((
            "Set-Cookie".into(),
            "x".repeat(crate::HTTP_METADATA_HEADROOM_BYTES),
        ));
    assert!(
        PlatformHttpTransport::new(fake.clone())
            .execute(&request(), &CancelFlag::new())
            .is_err()
    );
    assert_eq!(fake.seen.lock().unwrap().len(), 1);
}

#[test]
fn cross_origin_redirects_opt_in_strips_credentials_isolates_cookies_and_enforces_policy() {
    let fake = Arc::new(Client {
        heads: Mutex::new(VecDeque::from([
            PlatformHttpHead {
                status: 302,
                headers: vec![
                    (
                        "Location".into(),
                        "https://cdn.test:8443/v1/../releases/pack.bin?sig=ok".into(),
                    ),
                    ("Set-Cookie".into(), "sid=origin; Path=/".into()),
                ],
            },
            PlatformHttpHead {
                status: 200,
                headers: vec![
                    ("Content-Length".into(), "4".into()),
                    ("Set-Cookie".into(), "tracker=foreign; Path=/".into()),
                ],
            },
        ])),
        chunks: Mutex::new(VecDeque::from([vec![1, 2], vec![3, 4]])),
        ..Client::default()
    });
    let jar = Arc::new(MemoryCookieStore::default());
    jar.store_set_cookies(
        &ParsedUrl::parse("https://cdn.test:8443/").unwrap(),
        &["existing=foreign; Path=/".into()],
    );
    let policy = crate::DefaultHttpPolicy {
        allow_hosts: vec!["a.test".into(), "cdn.test".into()],
        ..Default::default()
    };
    let transport = PlatformHttpTransport::new(fake.clone())
        .allow_cross_origin_redirects(true)
        .bind_session(Arc::new(policy), jar.clone())
        .unwrap();

    let mut req = request();
    req.method = HttpMethod::Get;
    req.body.clear();
    req.headers = vec![
        ("Authorization".into(), "Bearer top-secret".into()),
        ("Proxy-Authorization".into(), "Basic c2VjcmV0".into()),
        ("Cookie".into(), "manual=1".into()),
        ("Accept".into(), "application/octet-stream".into()),
    ];

    let response = transport.execute(&req, &CancelFlag::new()).unwrap();
    assert_eq!(
        response.final_url,
        "https://cdn.test:8443/releases/pack.bin?sig=ok"
    );
    assert_eq!(response.body, [1, 2, 3, 4]);

    let seen = fake.seen.lock().unwrap();
    assert_eq!(seen.len(), 2);
    assert_eq!(seen[0].url, "https://a.test/x/login");
    assert_eq!(
        seen[1].url,
        "https://cdn.test:8443/releases/pack.bin?sig=ok"
    );
    // Sensitive headers stripped and jar cookies NOT injected on foreign origin.
    assert_eq!(
        seen[1].headers,
        [("Accept".into(), "application/octet-stream".into())]
    );
    // Jar keeps origin cookie and pre-existing entry, but rejects foreign hop's Set-Cookie.
    let jar_names: Vec<String> = jar.export_all().into_iter().map(|c| c.name).collect();
    assert!(jar_names.contains(&"sid".to_owned()));
    assert!(!jar_names.contains(&"tracker".to_owned()));
    // Response does not expose foreign Set-Cookie as session cookie.
    assert!(
        response
            .headers
            .iter()
            .filter(|(k, _)| k.eq_ignore_ascii_case("set-cookie"))
            .all(|(_, v)| !v.contains("tracker=foreign"))
    );
}

#[test]
fn cross_origin_redirects_still_reject_downgrades_backslashes_and_disallowed_hosts() {
    // Protocol downgrade and backslash/ambiguous URLs remain rejected even when opted in.
    for location in [
        "http://cdn.test/pack.bin",
        "http://a.test/downgrade",
        "https://cdn.test\\@a.test/evil",
        "/\\evil.test/pack.bin",
        "file:///etc/passwd",
    ] {
        let fake = client(location);
        let transport = PlatformHttpTransport::new(fake.clone()).allow_cross_origin_redirects(true);
        assert!(
            transport.execute(&request(), &CancelFlag::new()).is_err(),
            "expected redirect `{location}` to be rejected"
        );
        assert_eq!(fake.seen.lock().unwrap().len(), 1);
    }

    // Policy allow_hosts still blocks disallowed cross-origin redirect targets.
    let fake = client("https://disallowed.test/pack.bin");
    let jar = Arc::new(MemoryCookieStore::default());
    let policy = crate::DefaultHttpPolicy {
        allow_hosts: vec!["a.test".into()],
        ..Default::default()
    };
    let transport = PlatformHttpTransport::new(fake.clone())
        .allow_cross_origin_redirects(true)
        .bind_session(Arc::new(policy), jar)
        .unwrap();
    assert!(transport.execute(&request(), &CancelFlag::new()).is_err());
    assert_eq!(fake.seen.lock().unwrap().len(), 1);
}
