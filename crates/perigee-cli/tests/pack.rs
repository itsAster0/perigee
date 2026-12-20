//! `perigee pack build` on a small app.

#![forbid(unsafe_code)]

mod common;

use std::fs;

use common::{folder, generate, perigee, repository, write};
use perigee_types::pack::{Candidate, PackManifest};

const ENTRY: &str = r#"local ui = require("@perigee/std")
local words = require("./words")
return function() return ui.Text({ text = words.hello }) end
"#;

#[test]
fn bundle_holds_what_the_entry_reaches() {
    let app = folder("pack");
    let builtins = repository().join("crates/perigee-builtins");
    let builtins = builtins.canonicalize().expect("it exists");
    let config = serde_json::json!({
        "id": "app",
        "targets": { "android": { "renderer": "@perigee/compose" } },
        "packs": ["pack"],
        "plugins": [builtins],
    });
    write(&app.join("perigee.json"), &config.to_string());
    let pack = app.join("pack");
    write(
        &pack.join("pack.json"),
        r#"{ "id": "hello", "entry": "main.luau" }"#,
    );
    write(&pack.join("main.luau"), ENTRY);
    write(&pack.join("words.luau"), "return { hello = \"Hello\" }\n");
    write(&pack.join("unused.luau"), "return {}\n");
    generate("--app", &app).expect("generate");

    let out = app.join("assets/hello.bundle");
    let path = |path: &std::path::Path| path.to_str().expect("UTF-8").to_owned();
    let build = || perigee(&["pack", "build", &path(&pack), "--out", &path(&out)]);
    let error = build().expect_err("no version");
    assert!(error.contains("needs a `version`"), "{error}");

    let json = r#"{ "id": "hello", "version": "1.2", "entry": "main.luau" }"#;
    write(&pack.join("pack.json"), json);
    build().expect("a bundle");
    let first = fs::read(&out).expect("the bundle");
    build().expect("the same bundle");
    assert_eq!(fs::read(&out).expect("the bundle"), first);

    let candidate = Candidate::decode(&first).expect("a bundle");
    let [pack_found] = &candidate.packs[..] else {
        panic!("one pack")
    };
    let names: Vec<_> = pack_found
        .files
        .iter()
        .map(|(path, _)| path.as_str())
        .collect();
    assert_eq!(names, ["main.luau", "words.luau"]);
    let manifest = PackManifest::decode(&pack_found.manifest).expect("a manifest");
    assert_eq!(manifest.version.to_string(), "1.2");
    assert!(manifest.components.contains_key("@perigee/text"));

    // What doesn't pass the checks doesn't ship.
    write(&pack.join("words.luau"), "return { hello = 5 }\n");
    build().expect_err("a type error");
    assert_eq!(fs::read(&out).expect("the old bundle"), first);
}

#[test]
fn bundle_manifest_records_required_and_optional_modules() {
    let app = folder("pack-modules");
    let builtins = repository()
        .join("crates/perigee-builtins")
        .canonicalize()
        .expect("builtins");
    write(
        &app.join("plugins/echo/plugin.json"),
        &serde_json::json!({
            "id": "@acme/echo",
            "version": "1.0",
            "platforms": ["android", "ios"],
            "rust": "acme_echo::Plugin",
        })
        .to_string(),
    );
    write(
        &app.join("plugins/echo/schema/modules/echo.json"),
        &serde_json::json!({
            "module": "@acme/echo",
            "version": "1.2",
            "ops": [{ "id": 1, "name": "ping", "mode": "sync", "result": "string" }]
        })
        .to_string(),
    );
    write(
        &app.join("plugins/sensors/plugin.json"),
        &serde_json::json!({
            "id": "@acme/sensors",
            "version": "1.0",
            "platforms": ["android"],
            "rust": "acme_sensors::Plugin",
        })
        .to_string(),
    );
    write(
        &app.join("plugins/sensors/schema/modules/sensors.json"),
        &serde_json::json!({
            "module": "@acme/sensors",
            "version": "2.0",
            "platforms": ["android"],
            "ops": [{ "id": 1, "name": "steps", "mode": "sync", "result": "int" }]
        })
        .to_string(),
    );
    generate("--plugin", &app.join("plugins/echo")).expect("echo plugin");
    generate("--plugin", &app.join("plugins/sensors")).expect("sensors plugin");

    let config = serde_json::json!({
        "id": "app",
        "targets": {
            "android": { "renderer": "@perigee/compose" },
            "ios": { "renderer": "@perigee/swiftui" }
        },
        "packs": ["pack"],
        "plugins": [builtins, "plugins/echo", "plugins/sensors"],
    });
    write(&app.join("perigee.json"), &config.to_string());
    let pack = app.join("pack");
    write(
        &pack.join("pack.json"),
        &serde_json::json!({
            "id": "hello",
            "version": "1.0",
            "entry": "main.luau",
            "modules": ["@acme/echo"],
            "optional": { "@acme/sensors": "manual entry" }
        })
        .to_string(),
    );
    write(
        &pack.join("main.luau"),
        "--!strict\nlocal ui = require(\"@perigee/std\")\nlocal echo = require(\"@acme/echo\")\nreturn function() return ui.Text({ text = echo.ping() }) end\n",
    );
    generate("--app", &app).expect("generate app");

    let out = app.join("assets/hello.bundle");
    perigee(&[
        "pack",
        "build",
        pack.to_str().expect("UTF-8"),
        "--out",
        out.to_str().expect("UTF-8"),
    ])
    .expect("build pack");

    let candidate = Candidate::decode(&fs::read(&out).expect("bundle")).expect("decode");
    let manifest = PackManifest::decode(&candidate.packs[0].manifest).expect("manifest");
    assert!(manifest.modules.contains_key("@acme/echo"));
    assert!(manifest.optional.contains_key("@acme/sensors"));
    assert!(!manifest.modules.contains_key("@acme/sensors"));
}

#[test]
fn pack_manifest_grants_validate_and_round_trip() {
    let app = folder("pack-grants");
    let builtins = repository()
        .join("crates/perigee-builtins")
        .canonicalize()
        .expect("builtins");
    let config = serde_json::json!({
        "id": "app",
        "targets": { "android": { "renderer": "@perigee/compose" } },
        "packs": ["pack"],
        "plugins": [builtins],
    });
    write(&app.join("perigee.json"), &config.to_string());
    let pack = app.join("pack");
    write(&pack.join("main.luau"), ENTRY);
    write(&pack.join("words.luau"), "return { hello = \"Hello\" }\n");

    let out = app.join("assets/hello.bundle");
    let path = |path: &std::path::Path| path.to_str().expect("UTF-8").to_owned();
    let build = || perigee(&["pack", "build", &path(&pack), "--out", &path(&out)]);

    // Valid grants round-trip through PackManifest.
    write(
        &pack.join("pack.json"),
        &serde_json::json!({
            "id": "hello",
            "version": "1.0",
            "entry": "main.luau",
            "grants": ["media.play", "net.fetch"]
        })
        .to_string(),
    );
    generate("--app", &app).expect("generate app");
    build().expect("build with valid grants");

    let candidate = Candidate::decode(&fs::read(&out).expect("bundle")).expect("decode");
    let manifest = PackManifest::decode(&candidate.packs[0].manifest).expect("manifest");
    assert_eq!(manifest.grants, vec!["media.play", "net.fetch"]);

    // Duplicate grants are rejected.
    write(
        &pack.join("pack.json"),
        &serde_json::json!({
            "id": "hello",
            "version": "1.0",
            "entry": "main.luau",
            "grants": ["media.play", "media.play"]
        })
        .to_string(),
    );
    let err = build().expect_err("duplicate grants rejected");
    assert!(err.contains("duplicate grant"), "{err}");

    // Empty grant name is rejected.
    write(
        &pack.join("pack.json"),
        &serde_json::json!({
            "id": "hello",
            "version": "1.0",
            "entry": "main.luau",
            "grants": [""]
        })
        .to_string(),
    );
    let err = build().expect_err("empty grant rejected");
    assert!(err.contains("grant name cannot be empty"), "{err}");

    // Grant name with whitespace is rejected.
    write(
        &pack.join("pack.json"),
        &serde_json::json!({
            "id": "hello",
            "version": "1.0",
            "entry": "main.luau",
            "grants": ["media play"]
        })
        .to_string(),
    );
    let err = build().expect_err("whitespace grant rejected");
    assert!(err.contains("invalid grant name"), "{err}");
}
