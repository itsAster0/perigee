//! Debug-only `perigee dev` WebSocket hot-reload and inspector tests.
//!
//! All network tests bind to `127.0.0.1:0` and synchronize deterministically over sockets
//! with zero `thread::sleep`.

#![forbid(unsafe_code)]

mod common;

use std::collections::BTreeMap;
use std::io::{Read, Write};
use std::net::{SocketAddr, TcpStream};
use std::path::PathBuf;

use common::{folder, generate, perigee, repository, write};
use perigee_cli::dev::{
    DevServer, DevSession, RejectedPhase, ReloadOutcome, WsClient, WsMessage, base64_decode,
};
use perigee_luau::STD_VERSION;
use perigee_sdk::SDK_VERSION;
use perigee_types::Version;
use perigee_types::pack::{Candidate, ENGINE_API, Installed};
use perigee_types::schema::Platform;
use serde_json::{Value, json};

const VALID_MAIN: &str = r#"--!strict
local ui = require("@perigee/std")
local words = require("./words")
return function()
    return ui.Text({ text = words.hello })
end
"#;

const VALID_WORDS: &str = "--!strict\nreturn { hello = \"Hello\" }\n";

fn setup_app(name: &str) -> (PathBuf, PathBuf) {
    let app = folder(name);
    let builtins = repository()
        .join("crates/perigee-builtins")
        .canonicalize()
        .expect("builtins exist");
    let config = json!({
        "id": "dev-sample",
        "targets": { "android": { "renderer": "@perigee/compose" } },
        "packs": ["pack"],
        "plugins": [builtins],
    });
    write(&app.join("perigee.json"), &config.to_string());
    let pack = app.join("pack");
    write(
        &pack.join("pack.json"),
        r#"{ "id": "hello", "version": "1.0", "entry": "main.luau" }"#,
    );
    write(&pack.join("main.luau"), VALID_MAIN);
    write(&pack.join("words.luau"), VALID_WORDS);
    generate("--app", &app).expect("generate app");
    (app, pack)
}

fn loopback() -> SocketAddr {
    SocketAddr::from(([127, 0, 0, 1], 0))
}

#[test]
fn rfc6455_handshake_text_binary_ping_pong_and_close() {
    let (_app, pack) = setup_app("dev-ws-protocol");
    let server = DevServer::bind(DevSession::new(&pack), loopback()).expect("bind dev server");
    let addr = server.local_addr();

    // Non-WebSocket HTTP request receives 400 Bad Request cleanly.
    {
        let mut raw = TcpStream::connect(addr).expect("raw connect");
        raw.write_all(b"GET / HTTP/1.1\r\nHost: localhost\r\n\r\n")
            .expect("write bad request");
        raw.flush().expect("flush");
        let mut response = String::new();
        raw.read_to_string(&mut response).expect("read 400");
        assert!(response.starts_with("HTTP/1.1 400"), "{response}");
    }

    // Valid RFC 6455 WebSocket handshake.
    let mut client = WsClient::connect(addr).expect("ws connect");

    // Ping -> Pong with exact payload preserved.
    let ping_payload = b"perigee-heartbeat".to_vec();
    client
        .send(&WsMessage::Ping(ping_payload.clone()))
        .expect("send ping");
    assert_eq!(
        client.recv().expect("recv pong"),
        WsMessage::Pong(ping_payload)
    );

    // Masked client -> server Binary frame round-trip (larger than 125 bytes to exercise 16-bit length).
    let binary_in: Vec<u8> = (0..300).map(|i| (i % 251) as u8).collect();
    let expected_hash = blake3::hash(&binary_in).to_hex().to_string();
    client
        .send(&WsMessage::Binary(binary_in))
        .expect("send binary");
    let ack = client.recv_json().expect("binary ack");
    assert_eq!(ack["kind"], "binary_ack");
    assert_eq!(ack["len"], 300);
    assert_eq!(ack["hash"], expected_hash);

    // Server -> client unmasked Binary frame containing verified Candidate bytes.
    let outcome = server.reload();
    let ReloadOutcome::Reload(build) = outcome else {
        panic!("expected valid reload, got {outcome:?}");
    };
    let reload_event = client.recv_json().expect("reload text frame");
    assert_eq!(reload_event["kind"], "reload");

    client
        .send_json(&json!({ "kind": "get_bundle" }))
        .expect("request binary bundle");
    let WsMessage::Binary(bundle_bytes) = client.recv().expect("recv binary bundle") else {
        panic!("expected binary bundle frame");
    };
    assert_eq!(bundle_bytes, build.bundle);
    let candidate = Candidate::decode(&bundle_bytes).expect("valid Candidate bytes");
    assert_eq!(candidate.packs.len(), 1);

    // Clean RFC 6455 Close handshake.
    let close = client.close().expect("close handshake");
    assert_eq!(close, WsMessage::Close(Some(1000), String::new()));

    server.shutdown();
}

#[test]
fn valid_reload_broadcasts_blake3_hash_and_decodable_candidate() {
    let (_app, pack) = setup_app("dev-valid-reload");
    let server = DevServer::bind(DevSession::new(&pack), loopback()).expect("bind");
    let addr = server.local_addr();

    let mut client_a = WsClient::connect(addr).expect("connect A");
    let mut client_b = WsClient::connect(addr).expect("connect B");

    let ReloadOutcome::Reload(build) = server.reload() else {
        panic!("expected valid reload");
    };
    assert!(!server.is_stale());
    assert_eq!(build.hash.len(), 64);

    for client in [&mut client_a, &mut client_b] {
        let msg = client.recv_json().expect("reload broadcast");
        assert_eq!(msg["kind"], "reload");
        assert_eq!(msg["stale"], false);
        assert_eq!(msg["revision"], 1);
        assert_eq!(msg["hash"], build.hash);
        let raw_b64 = msg["bundle_base64"].as_str().expect("bundle_base64");
        let decoded = base64_decode(raw_b64).expect("valid base64");
        assert_eq!(decoded, build.bundle);
        let candidate = Candidate::decode(&decoded).expect("valid Candidate");
        assert_eq!(candidate.packs.len(), 1);
        let files: Vec<&str> = candidate.packs[0]
            .files
            .iter()
            .map(|(p, _)| p.as_str())
            .collect();
        assert_eq!(files, ["main.luau", "words.luau"]);
    }

    // A client joining after a build immediately receives the latest reload event.
    let mut late = WsClient::connect(addr).expect("late connect");
    let synced = late.recv_json().expect("initial sync");
    assert_eq!(synced["kind"], "reload");
    assert_eq!(synced["hash"], build.hash);

    let _ = client_a.close();
    let _ = client_b.close();
    let _ = late.close();
    server.shutdown();
}

#[test]
fn broken_syntax_rejects_marks_stale_and_recovers_when_fixed() {
    let (_app, pack) = setup_app("dev-syntax-recovery");
    let server = DevServer::bind(DevSession::new(&pack), loopback()).expect("bind");
    let mut client = WsClient::connect(server.local_addr()).expect("connect");

    let ReloadOutcome::Reload(first) = server.reload() else {
        panic!("initial valid build");
    };
    let first_msg = client.recv_json().expect("first reload");
    assert_eq!(first_msg["kind"], "reload");
    assert_eq!(first_msg["hash"], first.hash);

    // Introduce a syntax error.
    write(&pack.join("words.luau"), "--!strict\nreturn { hello = (\n");
    let outcome = server.reload();
    let ReloadOutcome::Rejected(rej) = outcome else {
        panic!("expected syntax rejection, got {outcome:?}");
    };
    assert_eq!(rej.phase, RejectedPhase::Syntax);
    assert!(rej.stale);
    assert_eq!(rej.last_valid_hash.as_deref(), Some(first.hash.as_str()));
    assert!(server.is_stale());
    assert_eq!(
        server.last_valid().expect("last valid preserved").hash,
        first.hash
    );

    let rejected_msg = client.recv_json().expect("rejected broadcast");
    assert_eq!(rejected_msg["kind"], "rejected");
    assert_eq!(rejected_msg["stale"], true);
    assert_eq!(rejected_msg["phase"], "syntax");
    assert_eq!(rejected_msg["last_valid_hash"], first.hash);
    assert!(!rejected_msg["message"].as_str().unwrap_or("").is_empty());

    // Fix the file with updated content -> broadcasts new hash and clears stale state.
    write(
        &pack.join("words.luau"),
        "--!strict\nreturn { hello = \"Fixed\" }\n",
    );
    let ReloadOutcome::Reload(second) = server.reload() else {
        panic!("expected recovery reload");
    };
    assert!(!server.is_stale());
    assert_ne!(second.hash, first.hash);
    assert_eq!(second.revision, 2);

    let recovered_msg = client.recv_json().expect("recovery reload");
    assert_eq!(recovered_msg["kind"], "reload");
    assert_eq!(recovered_msg["stale"], false);
    assert_eq!(recovered_msg["hash"], second.hash);
    let decoded = base64_decode(recovered_msg["bundle_base64"].as_str().expect("b64"))
        .expect("decode base64");
    let candidate = Candidate::decode(&decoded).expect("decode candidate");
    let words_bytes = candidate.packs[0]
        .files
        .iter()
        .find_map(|(path, bytes)| (path == "words.luau").then_some(bytes.as_slice()))
        .expect("words.luau present");
    assert!(
        std::str::from_utf8(words_bytes)
            .expect("UTF-8")
            .contains("Fixed")
    );

    let _ = client.close();
    server.shutdown();
}

#[test]
fn broken_and_undeclared_imports_are_rejected_and_keep_last_valid() {
    let (_app, pack) = setup_app("dev-import-rejection");
    let server = DevServer::bind(DevSession::new(&pack), loopback()).expect("bind");
    let mut client = WsClient::connect(server.local_addr()).expect("connect");

    let ReloadOutcome::Reload(first) = server.reload() else {
        panic!("initial build");
    };
    let _ = client.recv_json().expect("initial reload");

    let bad_imports = [
        (
            "computed require",
            "--!strict\nlocal name = \"./words\"\nlocal _ = require(name)\nreturn function() return nil end\n",
        ),
        (
            "missing relative file",
            "--!strict\nlocal _ = require(\"./missing\")\nreturn function() return nil end\n",
        ),
        (
            "undeclared plugin import",
            "--!strict\nlocal _ = require(\"@unknown/module\")\nreturn function() return nil end\n",
        ),
        (
            "private runtime import",
            "--!strict\nlocal _ = require(\"@perigee/ui\")\nreturn function() return nil end\n",
        ),
    ];

    for (label, source) in bad_imports {
        write(&pack.join("main.luau"), source);
        let outcome = server.reload();
        let ReloadOutcome::Rejected(rej) = outcome else {
            panic!("{label}: expected rejection, got {outcome:?}");
        };
        assert_eq!(rej.phase, RejectedPhase::Imports, "{label}: {rej:?}");
        assert!(rej.stale, "{label}");
        assert_eq!(
            rej.last_valid_hash.as_deref(),
            Some(first.hash.as_str()),
            "{label}"
        );
        assert!(server.is_stale(), "{label}");
        assert_eq!(server.last_valid().expect("preserved").hash, first.hash);

        let msg = client.recv_json().expect("rejected msg");
        assert_eq!(msg["kind"], "rejected", "{label}");
        assert_eq!(msg["stale"], true, "{label}");
        assert_eq!(msg["phase"], "imports", "{label}");
        assert_eq!(msg["last_valid_hash"], first.hash, "{label}");
    }

    // Restoring valid imports recovers cleanly.
    write(&pack.join("main.luau"), VALID_MAIN);
    let ReloadOutcome::Reload(recovered) = server.reload() else {
        panic!("expected clean recovery");
    };
    assert!(!server.is_stale());
    let msg = client.recv_json().expect("recovery msg");
    assert_eq!(msg["kind"], "reload");
    assert_eq!(msg["stale"], false);
    assert_eq!(msg["hash"], recovered.hash);

    let _ = client.close();
    server.shutdown();
}

#[test]
fn compatibility_mismatch_is_rejected_without_replacing_build() {
    let (_app, pack) = setup_app("dev-compat-rejection");
    let incompatible = Installed {
        api: ENGINE_API,
        sdk: SDK_VERSION,
        std: STD_VERSION,
        platform: Platform::Android,
        components: BTreeMap::from([("@perigee/text".to_owned(), Version::new(9, 0))]),
        modules: BTreeMap::new(),
    };
    let server =
        DevServer::bind(DevSession::with_installed(&pack, incompatible), loopback()).expect("bind");
    let mut client = WsClient::connect(server.local_addr()).expect("connect");

    let outcome = server.reload();
    let ReloadOutcome::Rejected(rej) = outcome else {
        panic!("expected compatibility rejection, got {outcome:?}");
    };
    assert_eq!(rej.phase, RejectedPhase::Compatibility);
    assert!(rej.stale);
    assert!(rej.message.contains("@perigee/"), "{}", rej.message);

    let msg = client.recv_json().expect("compat rejection msg");
    assert_eq!(msg["kind"], "rejected");
    assert_eq!(msg["stale"], true);
    assert_eq!(msg["phase"], "compatibility");
    assert_eq!(msg["last_valid_hash"], Value::Null);

    let _ = client.close();
    server.shutdown();
}

#[test]
fn inspector_query_and_response_round_trip_over_websocket() {
    let (_app, pack) = setup_app("dev-inspector");
    let server = DevServer::bind(DevSession::new(&pack), loopback()).expect("bind");
    let addr = server.local_addr();

    let mut host = WsClient::connect(addr).expect("host connect");
    host.send_json(&json!({ "kind": "host_hello" }))
        .expect("send host_hello");
    assert_eq!(host.recv_json().expect("host_ack")["kind"], "host_ack");

    let mut inspector = WsClient::connect(addr).expect("inspector connect");
    let sections = json!([
        "tree",
        "props",
        "rects",
        "constraints",
        "semantics",
        "dependencies",
        "styles",
        "tasks"
    ]);
    inspector
        .send_json(&json!({
            "kind": "inspect",
            "id": "req-42",
            "sections": sections,
        }))
        .expect("send inspect");

    // Server forwards the query to the live debug host.
    let forwarded = host.recv_json().expect("host receives inspect_request");
    assert_eq!(forwarded["kind"], "inspect_request");
    assert_eq!(forwarded["id"], "req-42");
    assert_eq!(forwarded["sections"], sections);

    let inspection_payload = json!({
        "tree": [{ "id": 1, "kind": "@perigee/view", "children": [2] }],
        "props": { "2": { "text": "Hello" } },
        "rects": { "1": { "x": 0, "y": 0, "w": 360, "h": 640 } },
        "constraints": { "1": { "max_w": 360, "max_h": 640 } },
        "semantics": { "2": { "role": "text", "label": "Hello" } },
        "dependencies": { "2.text": ["signal#1:title"] },
        "styles": { "1.padding": { "layer": "instance", "value": "md" } },
        "tasks": [{ "id": 7, "module": "@app/store", "op": "load", "state": "pending" }],
    });
    host.send_json(&json!({
        "kind": "inspect_response",
        "id": "req-42",
        "payload": inspection_payload,
    }))
    .expect("host sends inspect_response");

    // Inspector receives the relayed payload.
    let result = inspector.recv_json().expect("inspector receives result");
    assert_eq!(result["kind"], "inspect_result");
    assert_eq!(result["id"], "req-42");
    assert_eq!(result["payload"], inspection_payload);

    // Server also cached the latest snapshot for offline/cached inspector queries.
    assert_eq!(
        server.inspection_snapshot(),
        Some(inspection_payload.clone())
    );
    inspector
        .send_json(&json!({ "kind": "inspect", "id": "req-43", "cached": true }))
        .expect("cached inspect");
    let cached_result = inspector.recv_json().expect("cached result");
    assert_eq!(cached_result["kind"], "inspect_result");
    assert_eq!(cached_result["id"], "req-43");
    assert_eq!(cached_result["payload"], inspection_payload);

    // Host can also proactively push snapshots.
    let pushed = json!({ "tree": [{ "id": 1, "kind": "@perigee/text" }], "tasks": [] });
    host.send_json(&json!({ "kind": "inspect_snapshot", "payload": pushed }))
        .expect("push snapshot");
    assert_eq!(
        host.recv_json().expect("inspect_ack")["kind"],
        "inspect_ack"
    );
    let _ = host.close();

    // After the live host disconnects, inspector queries still receive the latest snapshot.
    inspector
        .send_json(&json!({ "kind": "inspect", "id": "req-44", "cached": true }))
        .expect("inspect after host disconnect");
    let after = inspector.recv_json().expect("snapshot after disconnect");
    assert_eq!(after["kind"], "inspect_result");
    assert_eq!(after["id"], "req-44");
    assert_eq!(after["payload"], pushed);

    let _ = inspector.close();
    server.shutdown();
}

#[test]
fn cli_perigee_dev_once_validates_and_reports_rejection() {
    let (_app, pack) = setup_app("dev-cli-once");
    let pack_str = pack.to_str().expect("UTF-8");

    perigee(&["dev", pack_str, "--once"]).expect("dev --once succeeds on valid pack");

    write(
        &pack.join("words.luau"),
        "--!strict\nreturn { hello = 123 }\n",
    );
    let error = perigee(&["dev", pack_str, "--once"]).expect_err("dev --once rejects type error");
    assert!(error.contains("rejected [syntax]"), "{error}");
}

#[test]
fn websocket_handshake_rejects_unwanted_origin_headers() {
    let (_app, pack) = setup_app("dev-origin-check");
    let server = DevServer::bind(DevSession::new(&pack), loopback()).expect("bind dev server");
    let addr = server.local_addr();

    let rejected_headers = [
        ("remote https", "Origin: https://evil.example\r\n"),
        ("remote http", "Origin: http://evil.example:8089\r\n"),
        ("null origin", "Origin: null\r\n"),
        ("file origin", "Origin: file://\r\n"),
        (
            "lookalike localhost",
            "Origin: http://localhost.evil.example\r\n",
        ),
        (
            "lookalike loopback",
            "Origin: http://127.0.0.1.evil.example\r\n",
        ),
        ("local web origin", "Origin: http://localhost:3000\r\n"),
        ("mixed case header", "oRiGiN: https://evil.example\r\n"),
        (
            "duplicate origin",
            "Origin: https://evil.example\r\nOrigin: \r\n",
        ),
    ];

    for (label, origin_header) in rejected_headers {
        let mut raw = TcpStream::connect(addr).expect("raw connect");
        raw.set_read_timeout(Some(std::time::Duration::from_secs(2)))
            .expect("set timeout");
        let request = format!(
            "GET / HTTP/1.1\r\n\
             Host: {addr}\r\n\
             Upgrade: websocket\r\n\
             Connection: Upgrade\r\n\
             Sec-WebSocket-Key: dGhlIHNhbXBsZSBub25jZQ==\r\n\
             Sec-WebSocket-Version: 13\r\n\
             {origin_header}\r\n"
        );
        raw.write_all(request.as_bytes()).expect("write request");
        raw.flush().expect("flush");
        let mut buf = [0u8; 256];
        let n = raw.read(&mut buf).expect("read response");
        let response = String::from_utf8_lossy(&buf[..n]);
        assert!(
            response.starts_with("HTTP/1.1 403 Forbidden"),
            "{label}: expected 403 Forbidden, got `{response}`"
        );
    }

    // Native clients without an Origin header still connect and receive reloads normally.
    let mut client = WsClient::connect(addr).expect("native ws connect");
    let ReloadOutcome::Reload(build) = server.reload() else {
        panic!("expected valid reload");
    };
    let msg = client.recv_json().expect("reload broadcast");
    assert_eq!(msg["kind"], "reload");
    assert_eq!(msg["hash"], build.hash);

    // Client refusal (`reload_error`) is accepted without closing the WebSocket session.
    client
        .send_json(&serde_json::json!({
            "kind": "reload_error",
            "revision": msg["revision"],
            "code": "unavailable",
            "message": "built without dev-tools",
        }))
        .expect("send reload_error");
    client
        .send_json(&serde_json::json!({ "kind": "host_hello" }))
        .expect("connection stays open after reload_error");
    let ack = client.recv_json().expect("host_ack after reload_error");
    assert_eq!(ack["kind"], "host_ack");

    let _ = client.close();
    server.shutdown();
}
