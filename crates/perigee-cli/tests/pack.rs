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
