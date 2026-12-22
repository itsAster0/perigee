//! `perigee pack build` on a small app.

#![forbid(unsafe_code)]

mod common;

use std::fs;

use common::{folder, generate, perigee, repository, write};
use perigee_cli::dev::{DevSession, ReloadOutcome};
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

/// An app for Android and iOS with the built-ins and `@acme/kit`: `Pin` and `Chip` anywhere,
/// `Radar` on Android only.
fn kit_app(test: &str) -> std::path::PathBuf {
    let app = folder(test);
    let builtins = repository()
        .join("crates/perigee-builtins")
        .canonicalize()
        .expect("builtins");
    write(
        &app.join("plugins/kit/plugin.json"),
        &serde_json::json!({
            "id": "@acme/kit",
            "version": "1.0",
            "platforms": ["android", "ios"],
            "rust": "acme_kit::Plugin",
            "android": { "package": "acme.kit", "providers": { "@perigee/compose": "acme.kit.Plugin" } },
        })
        .to_string(),
    );
    for (name, luau, platforms) in [
        ("pin", "Pin", serde_json::json!(["android", "ios"])),
        ("chip", "Chip", serde_json::json!(["android", "ios"])),
        ("radar", "Radar", serde_json::json!(["android"])),
    ] {
        write(
            &app.join(format!("plugins/kit/schema/components/{name}.json")),
            &serde_json::json!({
                "component": format!("@acme/{name}"),
                "luau": luau,
                "version": "1.0",
                "children": "none",
                "measure": "container",
                "a11y": { "role": "none" },
                "platforms": platforms,
            })
            .to_string(),
        );
    }
    generate("--plugin", &app.join("plugins/kit")).expect("kit plugin");
    write(
        &app.join("perigee.json"),
        &serde_json::json!({
            "id": "app",
            "targets": {
                "android": { "renderer": "@perigee/compose" },
                "ios": { "renderer": "@perigee/uikit" }
            },
            "packs": ["pack"],
            "plugins": [builtins, "plugins/kit"],
        })
        .to_string(),
    );
    write(
        &app.join("pack/pack.json"),
        r#"{ "id": "hello", "version": "1.0", "entry": "main.luau" }"#,
    );
    app
}

fn evaluate(app: &std::path::Path, main: &str) -> ReloadOutcome {
    write(&app.join("pack/main.luau"), main);
    generate("--app", app).expect("generate app");
    DevSession::new(app.join("pack")).evaluate()
}

fn manifest(app: &std::path::Path, main: &str) -> PackManifest {
    let build = match evaluate(app, main) {
        ReloadOutcome::Reload(build) => build,
        ReloadOutcome::Rejected(why) => panic!("{}", why.message),
    };
    let candidate = Candidate::decode(&build.bundle).expect("a bundle");
    PackManifest::decode(&candidate.packs[0].manifest).expect("a manifest")
}

/// The components that a pack with this entry asks for.
fn components(app: &std::path::Path, main: &str) -> Vec<String> {
    manifest(app, main).components.into_keys().collect()
}

#[test]
fn a_pack_asks_only_for_the_components_it_uses() {
    let app = kit_app("pack-components");
    let direct = r#"--!strict
local ui = require("@perigee/std")
local kit = require("@acme/kit")
local function screen(): ui.Node
	return ui.View({ kit.Pin({}) })
end
return screen
"#;
    assert_eq!(components(&app, direct), ["@acme/pin", "@perigee/view"]);

    // The standard library builds a virtual list from these.
    let list = r#"--!strict
local ui = require("@perigee/std")
local rows = ui.virtual_list.create({
	key = function(item: string)
		return item
	end,
})
return function()
	return rows.render({
		render = function(item)
			return ui.Text({ text = item })
		end,
	})
end
"#;
    assert_eq!(
        components(&app, list),
        ["@perigee/list", "@perigee/text", "@perigee/view"]
    );
}

/// iOS has no folding header, but the standard library keeps the header in place there.
#[test]
fn a_pack_for_every_target_can_use_a_folding_header() {
    let app = kit_app("pack-folding-header");
    let main = r#"--!strict
local ui = require("@perigee/std")
return function(): ui.Node
	return ui.FoldingHeader({ header = ui.Text({ text = "Inbox" }), body = ui.Scroll({}) })
end
"#;
    let manifest = manifest(&app, main);
    let asked: Vec<_> = manifest.components.keys().collect();
    assert_eq!(asked, ["@perigee/scroll", "@perigee/text", "@perigee/view"]);
    let optional: Vec<_> = manifest.optional_components.keys().collect();
    assert_eq!(optional, ["@perigee/folding-header"]);
    assert!(manifest.platform_components.is_empty());
}

#[test]
fn a_module_that_escapes_asks_for_every_component() {
    let app = kit_app("pack-escapes");
    // It must also run on Android only, because `Radar` does.
    let config = fs::read_to_string(app.join("perigee.json")).expect("config");
    let mut config: serde_json::Value = serde_json::from_str(&config).expect("JSON");
    config["targets"]
        .as_object_mut()
        .expect("targets")
        .remove("ios");
    write(&app.join("perigee.json"), &config.to_string());
    let all = ["@acme/chip", "@acme/pin", "@acme/radar"];
    for entry in [
        "local kit = require(\"@acme/kit\")\nlocal all = kit\nreturn all\n",
        "local kit = require(\"@acme/kit\")\nlocal name = \"Pin\"\nreturn (kit :: any)[name]\n",
        "return require(\"@acme/kit\")\n",
        "return require(\"@acme/kit\").Pin\n",
        "local kit = require(\"@acme/kit\").Pin\nreturn kit\n",
        "local kit = require(\"@acme/kit\")\n\t.Pin\nreturn kit\n",
    ] {
        assert_eq!(components(&app, entry), all, "{entry}");
    }
}

#[test]
fn defining_components_by_name_asks_for_every_built_in() {
    let app = kit_app("pack-define");
    let entry = |name: &str| {
        format!("local component = require(\"@perigee/component\")\nreturn component.{name}\n")
    };
    assert_eq!(components(&app, &entry("expand")), Vec::<String>::new());
    let all = components(&app, &entry("define"));
    assert!(all.contains(&"@perigee/slider".to_owned()), "{all:?}");
}

#[test]
fn dev_checks_a_pack_against_every_target() {
    let app = kit_app("pack-targets");
    let main = |name: &str| {
        format!(
            "--!strict\nlocal kit = require(\"@acme/kit\")\nreturn function()\n\treturn kit.{name}({{}})\nend\n"
        )
    };
    assert_eq!(components(&app, &main("Pin")), ["@acme/pin"]);
    match evaluate(&app, &main("Radar")) {
        ReloadOutcome::Rejected(why) => {
            assert!(why.message.contains("@acme/radar"), "{}", why.message)
        }
        ReloadOutcome::Reload(_) => panic!("iOS has no radar"),
    }
}

#[test]
fn a_pack_builds_only_if_the_renderer_draws_its_components() {
    let app = kit_app("pack-renderer");
    let main = "--!strict\nlocal kit = require(\"@acme/kit\")\nreturn function()\n\treturn kit.Pin({})\nend\n";
    write(&app.join("pack/main.luau"), main);
    generate("--app", &app).expect("generate for Compose");
    let pack = app.join("pack");
    let out = app.join("hello.bundle");
    let build = || {
        perigee(&[
            "pack",
            "build",
            pack.to_str().expect("UTF-8"),
            "--out",
            out.to_str().expect("UTF-8"),
        ])
    };
    build().expect("Compose draws the pin");
    fs::remove_file(&out).expect("remove the bundle");

    let path = app.join("perigee.json");
    let config = fs::read_to_string(&path).expect("config");
    write(&path, &config.replace("@perigee/compose", "@perigee/view"));
    let error = build().expect_err("no View draws the pin");
    assert!(
        error.contains("@acme/kit has no provider for @perigee/view")
            && error.contains("pack/main.luau imports @acme/kit"),
        "{error}"
    );
    assert!(!out.exists());
}

#[test]
fn cross_pack_imports_ship_only_the_reachable_graph() {
    let app = folder("cross-pack");
    write(
        &app.join("perigee.json"),
        r#"{
        "id":"app", "targets":{"desktop":{"renderer":"test"}},
        "packs":["app","lib/a","lib/b","other"], "plugins":[]
    }"#,
    );
    for (folder, id, source) in [
        (
            "app",
            "app",
            r#"local root = require("@mod-a")
local a = require("@mod-a/foo")
return function(): string
    local value: string = a
    return value .. root.suffix
end"#,
        ),
        ("lib/a", "mod-a", r#"return {suffix = "!"}"#),
        ("lib/b", "@mod-b", "return {}"),
        ("other", "unused", r#"return require("@mod-a/private")"#),
    ] {
        write(
            &app.join(folder).join("pack.json"),
            &format!(r#"{{"id":"{id}","version":"1.0","entry":"main.luau"}}"#),
        );
        write(
            &app.join(folder).join("main.luau"),
            &format!("--!strict\n{source}\n"),
        );
    }
    write(
        &app.join("lib/a/foo.luau"),
        r#"return require("@mod-b/nested/bar")"#,
    );
    write(&app.join("lib/a/private.luau"), "return 1");
    write(
        &app.join("lib/b/nested/bar.luau"),
        r#"return require("../words")"#,
    );
    let words = app.join("lib/b/words.luau");
    write(&words, r#"return "ok""#);
    generate("--app", &app).unwrap();
    let out = app.join("app.bundle");
    let pack = app.join("app");
    let build = || {
        perigee(&[
            "pack",
            "build",
            pack.to_str().unwrap(),
            "--out",
            out.to_str().unwrap(),
        ])
    };
    build().unwrap();
    let candidate = Candidate::decode(&fs::read(&out).unwrap()).unwrap();
    assert_eq!(candidate.packs.len(), 3);
    for pack in &candidate.packs {
        let manifest = PackManifest::decode(&pack.manifest).unwrap();
        assert!(manifest.modules.is_empty());
        assert!(pack.files.iter().all(|(name, _)| name != "private.luau"));
    }
    write(&words, "return 1");
    let error = build().expect_err("cross-pack type mismatch");
    assert!(error.contains("TypeError"), "{error}");
    #[cfg(unix)]
    {
        std::os::unix::fs::symlink(app.join("app/main.luau"), app.join("lib/a/escape.luau"))
            .unwrap();
        write(&pack.join("main.luau"), "return require('@mod-a/escape')");
        let error = generate("--app", &app).expect_err("cross-pack symlink escape");
        assert!(error.contains("leaves the pack through a link"), "{error}");
    }
    for name in ["@mod-a/../other", "@mod-a/missing", "@missing/foo"] {
        write(
            &pack.join("main.luau"),
            &format!("return require('{name}')"),
        );
        generate("--app", &app).expect_err("unresolved import");
    }
}

#[test]
fn scoped_dependency_uses_html_from_its_init_module() {
    let app = folder("cross-pack-html");
    let config = serde_json::json!({
        "id":"app", "targets":{"android":{"renderer":"@perigee/view"}},
        "packs":["app","lib"],
        "plugins":[repository().join("crates/perigee-builtins"), repository().join("crates/perigee-plugin-html")],
    });
    write(&app.join("perigee.json"), &config.to_string());
    write(
        &app.join("app/pack.json"),
        r#"{"id":"app","version":"1.0","entry":"main.luau","grants":["html.parse"]}"#,
    );
    write(
        &app.join("lib/pack.json"),
        r#"{"id":"@acme/reader","version":"1.0","entry":"init.luau"}"#,
    );
    write(
        &app.join("app/main.luau"),
        r#"--!strict
local reader = require("@acme/reader")
return function(): string return reader("<p>Hi</p>") end"#,
    );
    write(
        &app.join("lib/init.luau"),
        r#"--!strict
local html = require("@perigee/html")
return function(source: string): string
    local doc = html.parse({html = source})
    local text = html.text({doc = doc})
    html.close({doc = doc})
    return text
end"#,
    );
    generate("--app", &app).unwrap();
    let entry = app.join("app");
    perigee(&["check", entry.to_str().unwrap()]).unwrap();
    let out = app.join("app.bundle");
    perigee(&[
        "pack",
        "build",
        entry.to_str().unwrap(),
        "--out",
        out.to_str().unwrap(),
    ])
    .unwrap();
    let candidate = Candidate::decode(&fs::read(out).unwrap()).unwrap();
    assert_eq!(candidate.packs.len(), 2);
    for pack in candidate.packs {
        let manifest = PackManifest::decode(&pack.manifest).unwrap();
        assert_eq!(
            manifest.modules.contains_key("@perigee/html"),
            manifest.id == "@acme/reader"
        );
        assert_eq!(
            manifest.grants.contains(&"html.parse".to_owned()),
            manifest.id == "app"
        );
    }
}
