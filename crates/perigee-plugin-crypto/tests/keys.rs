//! `@perigee/crypto` from a background job.
#![forbid(unsafe_code)]
#[path = "../../../tests/native-host/headless.rs"]
mod host;

use perigee_plugin_crypto::CryptoPlugin;
use perigee_plugin_storage::{NoopCipher, SecretFile, StorageCipher, StorageError};
use perigee_sdk::{MemorySecrets, SecretError, SecretStore};
use std::path::PathBuf;
use std::sync::Arc;

/// Runs a job to its end. Its last act is a key that only a job without a failure makes.
fn run_with(secrets: Arc<dyn SecretStore>, body: &str, allowed: bool) -> Result<(), String> {
    let source = format!(
        r#"--!strict
local ui = require("@perigee/std")
local crypto = require("@perigee/crypto")
local function code<T>(call: () -> T): string
    local ok, fault = pcall(call)
    return if ok then "ok" else (fault :: any).code
end
local function same(got: any, want: any)
    if got ~= want then error(`{{got}}, not {{want}}`) end
end
return function()
    ui.spawn(function()
        {body}
        ui.await(crypto.delete_key({{ name = "done" }}))
        ui.await(crypto.create_key({{ name = "done" }}))
    end)
    return ui.Show({{ when = function() return false end, render = function() error("unreachable") end }})
end"#
    );
    let plugin = CryptoPlugin::new(secrets.clone());
    host::FAILURE.take();
    let (mut engine, ..) = host::start(plugin, &source, &["crypto.sign"], allowed);
    for _ in 0..1_000_000 {
        engine.settle();
        if secrets.load("done").is_ok_and(|key| key.is_some()) {
            return Ok(());
        }
        if engine.handle.usage().headless_contexts.used == 0 {
            break;
        }
        std::thread::yield_now();
    }
    Err(host::FAILURE.take())
}

fn run(secrets: Arc<dyn SecretStore>, body: &str) {
    run_with(secrets, body, true).unwrap();
}

fn unhex(text: &str) -> Vec<u8> {
    let digit = |at| u8::from_str_radix(&text[at..at + 2], 16).unwrap();
    (0..text.len()).step_by(2).map(digit).collect()
}

/// What the bytes look like for a script, made without the plugin's own code.
fn base64url(bytes: &[u8]) -> String {
    let bits: String = bytes.iter().map(|byte| format!("{byte:08b}")).collect();
    let digit = |six: &[u8]| {
        let six = format!("{:0<6}", str::from_utf8(six).unwrap());
        let value = u8::from_str_radix(&six, 2).unwrap();
        char::from(match value {
            0..26 => b'A' + value,
            26..52 => b'a' + value - 26,
            52..62 => b'0' + value - 52,
            62 => b'-',
            _ => b'_',
        })
    };
    bits.as_bytes().chunks(6).map(digit).collect()
}

#[test]
fn signs_like_the_rfc() {
    let mut count = 0;
    for line in include_str!("rfc8032.txt").lines().skip(1) {
        let [secret, public, message, signature] =
            line.split(' ').collect::<Vec<_>>().try_into().unwrap();
        let message = unhex(message.trim_matches('-'));
        let secrets = Arc::new(MemorySecrets::new());
        let stored = [&[1], &unhex(secret)[..]].concat();
        assert_eq!(secrets.add("rfc", &stored), Ok(true));
        let body = format!(
            r#"same(ui.await(crypto.public_key({{ name = "rfc" }})), "{}")
            same(ui.await(crypto.sign({{ name = "rfc", base64 = "{}" }})), "{}")"#,
            base64url(&unhex(public)),
            base64url(&message),
            base64url(&unhex(signature)),
        );
        run(secrets, &body);
        count += 1;
    }
    assert_eq!(count, 5);
}

#[test]
fn a_key_lives_under_its_name() {
    let secrets = Arc::new(MemorySecrets::new());
    run(
        secrets.clone(),
        r#"same(ui.await(crypto.public_key({ name = "device" })), nil)
        same(ui.await(crypto.delete_key({ name = "device" })), false)
        same(code(function() ui.await(crypto.sign({ name = "device", text = "x" })) end), "invalid_argument")

        local made = ui.await(crypto.create_key({ name = "device" }))
        assert(made.created and #made.public_key == 43)
        same(ui.await(crypto.public_key({ name = "device" })), made.public_key)
        local again = ui.await(crypto.create_key({ name = "device", algorithm = "ed25519" }))
        assert(not again.created and again.public_key == made.public_key)
        assert(ui.await(crypto.create_key({ name = "other" })).public_key ~= made.public_key)

        local signature = ui.await(crypto.sign({ name = "device", text = "hé" }))
        same(#signature, 86)
        same(ui.await(crypto.sign({ name = "device", base64 = "aMOp" })), signature)
        assert(ui.await(crypto.sign({ name = "other", text = "hé" })) ~= signature)

        same(ui.await(crypto.delete_key({ name = "device" })), true)
        same(ui.await(crypto.public_key({ name = "device" })), nil)
        assert(ui.await(crypto.create_key({ name = "device" })).public_key ~= made.public_key)"#,
    );
}

#[test]
fn wrong_calls_raise() {
    run(
        Arc::new(MemorySecrets::new()),
        r#"for _, name in { "", "a b", "a/b", "é", string.rep("a", 65) } do
            same(code(function() ui.await(crypto.create_key({ name = name })) end), "invalid_argument")
        end
        ui.await(crypto.create_key({ name = "a" }))
        same(code(function() ui.await(crypto.sign({ name = "a" })) end), "invalid_argument")
        same(code(function() ui.await(crypto.sign({ name = "a", text = "a", base64 = "aa" })) end), "invalid_argument")
        same(code(function() ui.await(crypto.sign({ name = "a", base64 = "?" })) end), "invalid_argument")
        same(code(function() ui.await(crypto.create_key({ name = "a", algorithm = "rsa" :: any })) end), "invalid_argument")"#,
    );
}

#[test]
fn needs_the_grant() {
    let secrets = Arc::new(MemorySecrets::new());
    let result = run_with(
        secrets.clone(),
        r#"ui.await(crypto.create_key({ name = "a" }))"#,
        false,
    );
    assert!(result.is_err());
    assert_eq!(secrets.load("a"), Ok(None));
}

struct TempFile(PathBuf);

impl TempFile {
    fn new(name: &str) -> Self {
        let name = format!("perigee-crypto-{}-{name}.json", std::process::id());
        Self(std::env::temp_dir().join(name))
    }
}

impl Drop for TempFile {
    fn drop(&mut self) {
        std::fs::remove_file(&self.0).ok();
    }
}

/// As after a restore on another device, where the old key is unknown.
struct OtherDevice;

impl StorageCipher for OtherDevice {
    fn encrypt(&self, _: &str, plain: &[u8]) -> Result<Vec<u8>, StorageError> {
        Ok([b"other", plain].concat())
    }
    fn decrypt(&self, _: &str, stored: &[u8]) -> Result<Vec<u8>, StorageError> {
        let plain = stored.strip_prefix(b"other");
        plain
            .map(<[u8]>::to_vec)
            .ok_or_else(|| StorageError::Cipher("wrong key".into()))
    }
}

#[test]
fn an_unreadable_key_is_neither_missing_nor_replaced() {
    let file = TempFile::new("unreadable");
    let mine = Arc::new(SecretFile::new(&file.0, Arc::new(NoopCipher)));
    run(mine, r#"ui.await(crypto.create_key({ name = "device" }))"#);
    let before = std::fs::read(&file.0).unwrap();

    let other = SecretFile::new(&file.0, Arc::new(OtherDevice));
    assert_eq!(other.load("device"), Err(SecretError::Unavailable));
    assert_eq!(other.add("device", b"new"), Ok(false));
    assert_eq!(std::fs::read(&file.0).unwrap(), before);
    // The way out is to delete it and make a new one.
    run(
        Arc::new(other),
        r#"same(code(function() ui.await(crypto.create_key({ name = "device" })) end), "unavailable")
        same(code(function() ui.await(crypto.public_key({ name = "device" })) end), "unavailable")
        same(code(function() ui.await(crypto.sign({ name = "device", text = "x" })) end), "unavailable")
        same(ui.await(crypto.delete_key({ name = "device" })), true)
        same(ui.await(crypto.create_key({ name = "device" })).created, true)"#,
    );
}

#[test]
fn the_app_and_a_job_share_one_file() {
    let file = TempFile::new("shared");
    let open = || SecretFile::new(&file.0, Arc::new(NoopCipher));
    let (app, job) = (open(), open());
    assert_eq!(app.load("a"), Ok(None));
    assert_eq!(job.add("a", b"1"), Ok(true));
    assert_eq!(app.add("b", b"2"), Ok(true));
    assert_eq!(app.add("a", b"3"), Ok(false));
    assert_eq!(job.load("b"), Ok(Some(b"2".to_vec())));
    assert_eq!(app.load("a"), Ok(Some(b"1".to_vec())));
    assert_eq!(app.delete("a"), Ok(true));
    assert_eq!(job.load("a"), Ok(None));

    // Whoever comes first makes the key, and everyone gets that one.
    let made = std::thread::scope(|scope| {
        let add = |n: u8| (open().add("raced", &[n]).unwrap(), n);
        let threads: Vec<_> = (0..8).map(|n| scope.spawn(move || add(n))).collect();
        let results = threads.into_iter().map(|thread| thread.join().unwrap());
        results.filter(|(added, _)| *added).collect::<Vec<_>>()
    });
    let [(true, winner)] = made[..] else {
        panic!("{made:?}");
    };
    assert_eq!(app.load("raced"), Ok(Some(vec![winner])));
}
