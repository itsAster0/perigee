//! An app ships what its packs and host need, and can say why.

#![forbid(unsafe_code)]

mod common;

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};

use common::{files, folder, generate, perigee, write};
use serde_json::{Value, json};

/// An app with two packs and plugins around the built-ins:
/// `@acme/chip` requires `@acme/base`, and `@acme/maps` runs on Android only.
struct App(PathBuf);

impl App {
    fn new(test: &str) -> Self {
        let app = Self(folder(test));
        app.plugin("builtins", "@perigee/builtins", json!({}));
        app.plugin("base", "@acme/base", json!({}));
        app.plugin("chip", "@acme/chip", json!({ "requires": ["@acme/base"] }));
        app.plugin("maps", "@acme/maps", json!({ "platforms": ["android"] }));
        app.config(|_| {});
        app.pack(
            "one",
            json!({}),
            "local ui = require(\"@perigee/std\")\nreturn ui",
        );
        app.pack("two", json!({}), "return nil");
        app
    }

    fn plugin(&self, name: &str, id: &str, extra: Value) {
        let package = format!("acme.{}", name.replace('-', "_"));
        let mut json = json!({
            "id": id,
            "version": "1.0",
            "platforms": ["android", "ios"],
            "rust": format!("acme_{name}::Plugin"),
            "android": {
                "package": package,
                "providers": { "@perigee/compose": format!("{package}.Plugin") },
            },
        });
        for (key, value) in extra.as_object().expect("an object") {
            json[key] = value.clone();
        }
        write(
            &self.0.join("plugins").join(name).join("plugin.json"),
            &json.to_string(),
        );
    }

    fn config(&self, change: impl FnOnce(&mut Value)) {
        let mut json = json!({
            "id": "test",
            "targets": {
                "android": { "renderer": "@perigee/compose" },
                "ios": { "renderer": "@perigee/swiftui" },
            },
            "packs": ["one", "two"],
            "plugins": ["plugins/builtins", "plugins/base", "plugins/chip", "plugins/maps"],
        });
        change(&mut json);
        write(&self.0.join("perigee.json"), &json.to_string());
    }

    fn pack(&self, name: &str, extra: Value, main: &str) {
        let mut json = json!({ "id": name, "entry": "main.luau" });
        for (key, value) in extra.as_object().expect("an object") {
            json[key] = value.clone();
        }
        write(&self.0.join(name).join("pack.json"), &json.to_string());
        self.file(&format!("{name}/main.luau"), main);
    }

    fn file(&self, name: &str, content: &str) {
        write(&self.0.join(name), content);
    }

    fn generate(&self) -> Result<(), String> {
        generate("--app", &self.0)
    }

    fn outputs(&self) -> BTreeMap<String, String> {
        files(&self.0.join(".perigee"))
    }

    fn selection(&self, target: &str) -> Value {
        let outputs = self.outputs();
        serde_json::from_str(&outputs[&format!("{target}/selection.json")]).expect("JSON")
    }

    /// Each selected plugin with its reasons.
    fn reasons(&self, target: &str) -> BTreeMap<String, Vec<String>> {
        let selection = self.selection(target);
        let plugins = selection["plugins"].as_array().expect("plugins").iter();
        let text = |value: &Value| value.as_str().expect("a string").to_owned();
        let reasons = |plugin: &Value| {
            plugin["because"]
                .as_array()
                .expect("a list")
                .iter()
                .map(text)
                .collect()
        };
        plugins
            .map(|plugin| (text(&plugin["id"]), reasons(plugin)))
            .collect()
    }

    fn mentions(&self, text: &str) -> Vec<String> {
        let outputs = self.outputs().into_iter();
        outputs
            .filter(|(_, content)| content.contains(text))
            .map(|(name, _)| name)
            .collect()
    }
}

#[test]
fn imports_are_followed_into_every_branch() {
    let app = App::new("branches");
    app.file(
        "one/main.luau",
        "if wide then return require(\"./screens/wide\") end\nreturn nil",
    );
    app.file("one/screens/wide.luau", "return require(\"../shared\")");
    app.file("one/shared.luau", "return require(\"@acme/chip\")");
    app.file("one/unused.luau", "return require(\"@acme/maps\")");
    app.generate().expect("generate");
    assert_eq!(
        app.reasons("android"),
        BTreeMap::from([
            (
                "@acme/chip".to_owned(),
                vec!["one/shared.luau imports @acme/chip".to_owned()]
            ),
            (
                "@acme/base".to_owned(),
                vec!["@acme/chip requires it".to_owned()]
            ),
        ])
    );
}

#[test]
fn computed_and_unknown_imports_are_refused() {
    let app = App::new("refused");
    for (source, expected) in [
        (
            "\nreturn require(name)",
            "one/main.luau:2: `require` needs a literal name",
        ),
        (
            "return require(\"@acme/none\")",
            "no plugin provides @acme/none",
        ),
        (
            "return require(\"@perigee/ui\")",
            "can't import @perigee/ui",
        ),
        ("return require(\"./none\")", "`./none` doesn't exist"),
        ("return require(\"../two/main\")", "leaves the pack"),
        ("return require(\"none\")", "leaves the pack or has no `./`"),
    ] {
        app.file("one/main.luau", source);
        let error = app.generate().expect_err(expected);
        assert!(error.contains(expected), "{error}");
        assert!(
            !app.0.join(".perigee").exists(),
            "wrote output for {source}"
        );
    }
}

#[test]
fn removing_the_last_use_removes_the_outputs() {
    let app = App::new("removal");
    app.file("one/main.luau", "return require(\"@acme/chip\")");
    app.file("two/main.luau", "return require(\"@acme/base\")");
    app.generate().expect("generate");
    assert_eq!(app.reasons("ios")["@acme/base"].len(), 2);
    assert!(app.outputs().contains_key("luau/acme/chip.luau"));

    // Base survives its first consumer, because the other pack still needs it.
    app.file("one/main.luau", "return nil");
    let root = app.0.to_str().expect("UTF-8");
    let error = perigee(&["generate", "--app", root, "--check"]).expect_err("drift");
    assert!(
        error.contains("chip.luau is no longer generated"),
        "{error}"
    );
    app.generate().expect("generate");
    assert_eq!(app.mentions("acme_chip"), Vec::<String>::new());
    assert!(!app.outputs().contains_key("luau/acme/chip.luau"));
    assert_eq!(
        app.reasons("ios")["@acme/base"],
        ["two/main.luau imports @acme/base"]
    );

    app.file("two/main.luau", "return nil");
    app.generate().expect("generate");
    assert_eq!(app.mentions("acme"), Vec::<String>::new());
    assert!(!app.0.join(".perigee/luau/acme").exists());

    // The same as if it had never been there.
    let clean = app.0.join("clean");
    perigee(&[
        "generate",
        "--app",
        root,
        "--out",
        clean.to_str().expect("UTF-8"),
    ])
    .expect("clean");
    assert_eq!(files(&clean), app.outputs());
}

#[test]
fn optional_imports_fall_back_where_unsupported() {
    let app = App::new("fallback");
    app.file("one/main.luau", "return require(\"@acme/maps\")");
    let error = app.generate().expect_err("iOS has no maps");
    assert!(
        error.contains("@acme/maps doesn't support this target"),
        "{error}"
    );
    assert!(error.contains("one/main.luau imports"), "{error}");

    let optional = json!({ "optional": { "@acme/maps": "shows the address as text" } });
    app.pack("one", optional, "return require(\"@acme/maps\")");
    app.generate().expect("generate");
    assert!(app.reasons("android").contains_key("@acme/maps"));
    assert!(app.reasons("ios").is_empty());
    assert_eq!(app.selection("android")["missing"], json!([]));
    assert_eq!(
        app.selection("ios")["missing"],
        json!([{ "module": "@acme/maps", "pack": "one", "fallback": "shows the address as text" }])
    );
}

#[test]
fn host_choices_are_declared_and_checked() {
    let app = App::new("host");
    app.config(|json| {
        json["targets"]["android"]["include"] = json!({ "@acme/base": "crash reports" });
    });
    app.generate().expect("generate");
    assert_eq!(
        app.reasons("android")["@acme/base"],
        ["the host includes it: crash reports"]
    );
    assert!(!app.reasons("ios").contains_key("@acme/base"));

    app.config(|json| json["targets"]["ios"]["include"] = json!({ "@acme/none": "?" }));
    assert!(
        app.generate()
            .expect_err("unknown")
            .contains("no plugin provides @acme/none")
    );
    app.config(|json| json["targets"]["ios"]["controls"] = json!({ "@acme/pin": "@acme/flat" }));
    assert!(
        app.generate()
            .expect_err("unselected")
            .contains("which isn't selected")
    );
}

#[test]
fn permissions_and_startup_work_need_a_selected_plugin_and_consent() {
    let app = App::new("consent");
    let android = json!({
        "package": "acme.maps",
        "providers": { "@perigee/compose": "acme.maps.Plugin" },
        "permissions": ["android.permission.CAMERA"],
        "keep": ["-keep class acme.maps.Native { *; }"],
        "startup": ["loads tiles"],
    });
    app.plugin(
        "maps",
        "@acme/maps",
        json!({ "android": android, "platforms": ["android"] }),
    );
    app.generate().expect("an unused plugin asks for nothing");
    assert_eq!(app.mentions("CAMERA"), Vec::<String>::new());
    assert_eq!(app.mentions("acme.maps"), Vec::<String>::new());

    let include = json!({ "@acme/maps": "shows places" });
    app.config(|json| json["targets"]["android"]["include"] = include.clone());
    let error = app.generate().expect_err("no consent");
    assert!(
        error.contains("@acme/maps needs android.permission.CAMERA"),
        "{error}"
    );

    app.config(|json| {
        json["targets"]["android"]["include"] = include;
        json["targets"]["android"]["permissions"] = json!(["android.permission.CAMERA"]);
    });
    app.generate().expect("generate");
    assert_eq!(
        app.mentions("CAMERA"),
        ["android/AndroidManifest.xml", "android/selection.json"]
    );
    assert_eq!(
        app.selection("android")["startup"],
        json!({ "loads tiles": ["@acme/maps"] })
    );
    assert!(app.outputs()["android/keep-rules.pro"].contains("acme.maps.Native"));
}

#[test]
fn plugin_order_changes_nothing() {
    let app = App::new("plugin-order");
    app.file("one/main.luau", "return require(\"@acme/chip\")");
    app.generate().expect("generate");
    let first = app.outputs();
    app.config(|json| json["plugins"].as_array_mut().expect("a list").reverse());
    app.generate().expect("generate");
    assert_eq!(app.outputs(), first);
}

#[test]
fn a_config_written_by_hand_is_kept() {
    let app = App::new("config");
    app.file("one/.luaurc", "{}");
    let error = app.generate().expect_err("a file in the way");
    assert!(error.contains(".luaurc is in the way"), "{error}");
    assert_eq!(
        fs::read_to_string(app.0.join("one/.luaurc")).expect("kept"),
        "{}"
    );
}

#[test]
fn packs_stay_inside_the_app() {
    let app = App::new("outside");
    for path in ["../one", "/one"] {
        app.config(|json| json["packs"] = json!([path]));
        assert!(
            app.generate()
                .expect_err(path)
                .contains("must be inside its app")
        );
    }
    let _: &Path = &app.0;
}

#[test]
fn platform_specific_components_do_not_misalign_ids() {
    let app = App::new("platform-ids");
    app.plugin("mixed", "@acme/mixed", json!({}));
    app.config(|json| {
        json["plugins"]
            .as_array_mut()
            .expect("a list")
            .push(json!("plugins/mixed"));
    });
    let alpha = json!({
        "component": "@acme/alpha",
        "luau": "Alpha",
        "version": "1.0",
        "children": "none",
        "measure": "container",
        "a11y": { "role": "none" },
        "platforms": ["android"],
    });
    let beta = json!({
        "component": "@acme/beta",
        "luau": "Beta",
        "version": "1.0",
        "children": "none",
        "measure": "container",
        "a11y": { "role": "none" },
    });
    app.file(
        "plugins/mixed/schema/components/alpha.json",
        &alpha.to_string(),
    );
    app.file(
        "plugins/mixed/schema/components/beta.json",
        &beta.to_string(),
    );
    app.file("one/main.luau", "return require(\"@acme/mixed\")");
    app.generate().expect("generate");

    let ids = |target: &str| -> Vec<(u64, String)> {
        app.selection(target)["components"]
            .as_array()
            .expect("components")
            .iter()
            .map(|c| {
                (
                    c["id"].as_u64().expect("id"),
                    c["name"].as_str().expect("name").to_owned(),
                )
            })
            .collect()
    };
    assert_eq!(
        ids("android"),
        vec![(1, "@acme/alpha".to_owned()), (2, "@acme/beta".to_owned()),]
    );
    assert_eq!(ids("ios"), vec![(1, "@acme/beta".to_owned())]);

    app.config(|json| {
        json["plugins"]
            .as_array_mut()
            .expect("a list")
            .push(json!("plugins/mixed"));
        json["targets"]["ios"]["controls"] = json!({ "@acme/alpha": "@acme/flat" });
    });
    assert!(
        app.generate()
            .expect_err("android-only component on ios")
            .contains("which isn't selected")
    );
}

#[test]
fn pack_entry_must_stay_inside_the_pack() {
    let app = App::new("entry-escape");
    for bad in [
        "../two/main.luau",
        "/etc/passwd",
        "sub/../../two/main.luau",
        "",
        ".",
    ] {
        app.pack("one", json!({ "entry": bad }), "return nil");
        let error = app.generate().expect_err(bad);
        assert!(error.contains("must be inside the pack"), "{bad}: {error}");
        assert!(!app.0.join(".perigee").exists(), "wrote output for {bad}");
    }
}

#[test]
fn dot_slash_pack_path_computes_correct_luaurc_depth() {
    let app = App::new("dot-slash");
    app.config(|json| json["packs"] = json!(["./one"]));
    app.generate().expect("generate");
    let rc = fs::read_to_string(app.0.join("one/.luaurc")).expect(".luaurc");
    assert!(rc.contains("\"../.perigee/luau/perigee\""), "{rc}");
    assert!(!rc.contains("../../.perigee"), "{rc}");
}

#[test]
fn android_only_plugin_builds_with_and_without_it_and_validates_dependencies() {
    let app = App::new("android-only-lifecycle");
    app.plugin(
        "sensor",
        "@acme/sensor",
        json!({
            "platforms": ["android"],
            "requires_plugins": ["@acme/missing"],
        }),
    );
    app.config(|json| {
        json["plugins"]
            .as_array_mut()
            .expect("a list")
            .push(json!("plugins/sensor"));
    });

    // Builds cleanly without selecting the Android-only plugin.
    app.generate().expect("builds without android-only plugin");
    assert_eq!(app.mentions("acme_sensor"), Vec::<String>::new());

    // Selecting it fails with a missing dependency naming both plugins.
    app.config(|json| {
        json["plugins"]
            .as_array_mut()
            .expect("a list")
            .push(json!("plugins/sensor"));
        json["targets"]["android"]["include"] = json!({ "@acme/sensor": "device telemetry" });
    });
    let error = app.generate().expect_err("missing dependency");
    assert!(error.contains("@acme/sensor"), "{error}");
    assert!(error.contains("@acme/missing"), "{error}");

    // Switching dependency to an existing plugin allows Android build while iOS omits it.
    app.plugin(
        "sensor",
        "@acme/sensor",
        json!({
            "platforms": ["android"],
            "requires_plugins": ["@acme/base"],
        }),
    );
    app.generate().expect("builds with android-only plugin");
    assert!(app.reasons("android").contains_key("@acme/sensor"));
    assert!(app.reasons("android").contains_key("@acme/base"));
    assert!(!app.reasons("ios").contains_key("@acme/sensor"));
}

#[test]
fn unaccepted_and_conflicting_native_requirements_are_rejected() {
    let app = App::new("native-reqs");
    app.plugin(
        "receiver-a",
        "@acme/receiver-a",
        json!({
            "platforms": ["android"],
            "requirements": [
                {
                    "platform": "android",
                    "kind": "manifest_entry",
                    "name": "acme.sync.mode",
                    "value": "strict"
                },
                {
                    "platform": "android",
                    "kind": "receiver",
                    "name": "com.acme.ACTION_SYNC",
                    "value": "com.acme.ReceiverA"
                }
            ]
        }),
    );
    app.plugin(
        "receiver-b",
        "@acme/receiver-b",
        json!({
            "platforms": ["android"],
            "requirements": [
                {
                    "platform": "android",
                    "kind": "receiver",
                    "name": "com.acme.ACTION_SYNC",
                    "value": "com.acme.ReceiverB"
                }
            ]
        }),
    );
    app.plugin(
        "manifest-conflict",
        "@acme/manifest-conflict",
        json!({
            "platforms": ["android"],
            "requirements": [
                {
                    "platform": "android",
                    "kind": "manifest_entry",
                    "name": "acme.sync.mode",
                    "value": "relaxed"
                }
            ]
        }),
    );

    // Unaccepted requirement fails naming plugin and requirement.
    app.config(|json| {
        let plugins = json["plugins"].as_array_mut().expect("plugins");
        plugins.push(json!("plugins/receiver-a"));
        plugins.push(json!("plugins/receiver-b"));
        plugins.push(json!("plugins/manifest-conflict"));
        json["targets"]["android"]["include"] = json!({ "@acme/receiver-a": "sync" });
    });
    let error = app.generate().expect_err("unaccepted requirement");
    assert!(error.contains("@acme/receiver-a"), "{error}");
    assert!(error.contains("manifest_entry"), "{error}");
    assert!(error.contains("acme.sync.mode"), "{error}");

    // Accepting requirements allows the build to succeed.
    app.config(|json| {
        let plugins = json["plugins"].as_array_mut().expect("plugins");
        plugins.push(json!("plugins/receiver-a"));
        plugins.push(json!("plugins/receiver-b"));
        plugins.push(json!("plugins/manifest-conflict"));
        json["targets"]["android"]["include"] = json!({ "@acme/receiver-a": "sync" });
        json["targets"]["android"]["accept_requirements"] = json!([
            { "kind": "manifest_entry", "name": "acme.sync.mode", "value": "strict" },
            { "kind": "receiver", "name": "com.acme.ACTION_SYNC", "value": "com.acme.ReceiverA" }
        ]);
    });
    app.generate().expect("accepted requirements succeed");
    let selection = app.selection("android");
    let reqs = selection["requirements"].as_array().expect("requirements");
    assert_eq!(reqs.len(), 2);

    // Conflicting receiver channel across two plugins fails naming both plugins.
    app.config(|json| {
        let plugins = json["plugins"].as_array_mut().expect("plugins");
        plugins.push(json!("plugins/receiver-a"));
        plugins.push(json!("plugins/receiver-b"));
        json["targets"]["android"]["include"] = json!({
            "@acme/receiver-a": "sync a",
            "@acme/receiver-b": "sync b"
        });
    });
    let error = app.generate().expect_err("conflicting receiver");
    assert!(error.contains("@acme/receiver-a"), "{error}");
    assert!(error.contains("@acme/receiver-b"), "{error}");
    assert!(error.contains("com.acme.ACTION_SYNC"), "{error}");

    // Conflicting manifest_entry value across two plugins fails naming both plugins.
    app.config(|json| {
        let plugins = json["plugins"].as_array_mut().expect("plugins");
        plugins.push(json!("plugins/receiver-a"));
        plugins.push(json!("plugins/manifest-conflict"));
        json["targets"]["android"]["include"] = json!({
            "@acme/receiver-a": "sync a",
            "@acme/manifest-conflict": "sync c"
        });
    });
    let error = app.generate().expect_err("conflicting manifest_entry");
    assert!(error.contains("@acme/receiver-a"), "{error}");
    assert!(error.contains("@acme/manifest-conflict"), "{error}");
    assert!(error.contains("acme.sync.mode"), "{error}");
}

#[test]
fn platform_specific_module_optional_falls_back_and_required_blocks() {
    let app = App::new("module-platform");
    app.plugin(
        "builtins",
        "@perigee/builtins",
        json!({ "platforms": ["android", "ios", "desktop"] }),
    );
    app.plugin(
        "sensors",
        "@acme/sensors",
        json!({ "platforms": ["android"] }),
    );
    let module = json!({
        "module": "@acme/sensors",
        "version": "1.0",
        "platforms": ["android"],
        "ops": [
            { "id": 1, "name": "read_step", "mode": "sync", "result": "int" }
        ]
    });
    app.file(
        "plugins/sensors/schema/modules/sensors.json",
        &module.to_string(),
    );
    app.config(|json| {
        json["plugins"]
            .as_array_mut()
            .expect("plugins")
            .push(json!("plugins/sensors"));
        json["targets"]["desktop"] = json!({ "renderer": "@perigee/desktop" });
    });

    // Required module in pack.json fails on unsupported desktop/iOS targets.
    app.pack("one", json!({ "modules": ["@acme/sensors"] }), "return nil");
    let error = app
        .generate()
        .expect_err("required android module on desktop/ios");
    assert!(error.contains("@acme/sensors"), "{error}");
    assert!(error.contains("doesn't support this target"), "{error}");

    // Optional module in pack.json succeeds: active on Android, omitted cleanly on iOS & desktop.
    app.pack(
        "one",
        json!({ "optional": { "@acme/sensors": "falls back to manual count" } }),
        "return require(\"@acme/sensors\")",
    );
    app.generate().expect("optional fallback succeeds");
    assert!(app.reasons("android").contains_key("@acme/sensors"));
    assert!(!app.reasons("ios").contains_key("@acme/sensors"));
    assert!(!app.reasons("desktop").contains_key("@acme/sensors"));
    assert_eq!(
        app.selection("android")["modules"],
        json!([{ "name": "@acme/sensors", "version": "1.0", "plugin": "@acme/sensors" }])
    );
    assert_eq!(app.selection("ios")["modules"], json!([]));
    assert_eq!(app.selection("desktop")["modules"], json!([]));
    assert_eq!(
        app.selection("desktop")["missing"],
        json!([{ "module": "@acme/sensors", "pack": "one", "fallback": "falls back to manual count" }])
    );
}

#[test]
fn generated_luau_module_typechecks_in_strict_mode_with_fake_swap() {
    let app = App::new("module-strict-check");
    let builtins = common::repository()
        .join("crates/perigee-builtins")
        .canonicalize()
        .expect("builtins");
    app.plugin(
        "echo",
        "@acme/echo",
        json!({ "platforms": ["android", "ios"] }),
    );
    let module = json!({
        "module": "@acme/echo",
        "version": "1.0",
        "ops": [
            {
                "id": 1,
                "name": "ping",
                "mode": "sync",
                "args": { "message": "string" },
                "result": "string"
            },
            {
                "id": 2,
                "name": "slow",
                "mode": "async",
                "args": { "message": "string" },
                "result": "string"
            },
            {
                "id": 3,
                "name": "status",
                "mode": "state",
                "result": { "choice": ["idle", "busy"] }
            },
            {
                "id": 4,
                "name": "events",
                "mode": "ordered",
                "result": "string"
            }
        ]
    });
    app.file("plugins/echo/schema/modules/echo.json", &module.to_string());
    generate("--plugin", &app.0.join("plugins/echo")).expect("generate echo plugin");
    app.config(|json| {
        json["plugins"] = json!([builtins, "plugins/echo"]);
    });
    let main_luau = r#"--!strict
local ui = require("@perigee/std")
local echo = require("@acme/echo")

local function useService(service: echo.Echo): string
	local reply = service.ping({ message = "hello" })
	local task = service.slow({ message = reply })
	local state = service.status()
	local stream = service.events(function(item: string)
		local _seen = item
	end)
	local _s = state.value()
	stream.close()
	task.cancel()
	return reply
end

local fake: echo.Echo = {
	ping = function(args: echo.PingArgs): echo.PingResult
		return args.message
	end,
	slow = function(_args: echo.SlowArgs): echo.Pending<echo.SlowResult>
		return {
			kind = "pending" :: "pending",
			cancel = function() end,
		}
	end,
	status = function(): echo.StateStream<echo.StatusResult>
		return {
			value = function(): echo.StatusResult?
				return "idle"
			end,
			version = function(): number?
				return 1
			end,
			error = function(): echo.Fault?
				return nil
			end,
			closed = function(): boolean
				return false
			end,
			close = function() end,
		}
	end,
	events = function(
		on_item: (item: echo.EventsResult) -> (),
		_options: echo.OrderedOptions?
	): echo.OrderedStream
		on_item("ok")
		return {
			closed = function(): boolean
				return true
			end,
			close = function() end,
		}
	end,
}

return function()
	local a = useService(echo)
	local b = useService(fake)
	return ui.Text({ text = a .. b })
end
"#;
    app.pack("one", json!({}), main_luau);
    app.generate().expect("generate app");
    perigee(&["check", app.0.join("one").to_str().expect("UTF-8")]).expect("strict luau check");
}

#[test]
fn portable_plugin_omits_android_only_module_on_other_targets() {
    let app = App::new("mixed-modules");
    app.plugin(
        "kit",
        "@acme/kit",
        json!({ "platforms": ["android", "ios", "desktop"] }),
    );
    app.file(
        "plugins/kit/schema/modules/portable.json",
        &json!({
            "module": "@acme/portable",
            "version": "1.0",
            "ops": [{ "id": 1, "name": "ping", "mode": "sync", "result": "string" }]
        })
        .to_string(),
    );
    app.file(
        "plugins/kit/schema/modules/android-only.json",
        &json!({
            "module": "@acme/android-only",
            "version": "1.0",
            "platforms": ["android"],
            "ops": [{ "id": 1, "name": "vibrate", "mode": "sync" }]
        })
        .to_string(),
    );
    app.config(|json| {
        json["plugins"]
            .as_array_mut()
            .expect("plugins")
            .push(json!("plugins/kit"));
        json["targets"]["desktop"] = json!({ "renderer": "@perigee/desktop" });
    });
    app.pack(
        "one",
        json!({
            "modules": ["@acme/portable"],
            "optional": { "@acme/android-only": "no haptics" }
        }),
        "local p = require(\"@acme/portable\")\nlocal a = require(\"@acme/android-only\")\nreturn { p, a }",
    );
    app.generate().expect("mixed modules generate");
    assert_eq!(
        app.selection("android")["modules"],
        json!([
            { "name": "@acme/android-only", "version": "1.0", "plugin": "@acme/kit" },
            { "name": "@acme/portable", "version": "1.0", "plugin": "@acme/kit" },
        ])
    );
    assert_eq!(
        app.selection("ios")["modules"],
        json!([
            { "name": "@acme/portable", "version": "1.0", "plugin": "@acme/kit" },
        ])
    );
    assert_eq!(
        app.selection("desktop")["modules"],
        json!([
            { "name": "@acme/portable", "version": "1.0", "plugin": "@acme/kit" },
        ])
    );
    assert_eq!(
        app.selection("ios")["missing"],
        json!([{ "module": "@acme/android-only", "pack": "one", "fallback": "no haptics" }])
    );
}

#[cfg(unix)]
#[test]
fn imports_through_links_stay_inside_the_pack() {
    use std::os::unix::fs::symlink;

    let app = App::new("linked-imports");
    app.file("secret/card.luau", "return \"outside\"");
    app.file("one/main.luau", "return require(\"./card\")");

    let link = app.0.join("one/card.luau");
    symlink(app.0.join("secret/card.luau"), &link).expect("link a file");
    let error = app.generate().expect_err("a linked file");
    assert!(
        error.contains("one/main.luau: `./card` leaves the pack"),
        "{error}"
    );
    assert!(!app.0.join(".perigee").exists());

    // The same through a linked folder, from a file that isn't the entry.
    fs::remove_file(&link).expect("unlink");
    app.file("one/main.luau", "return require(\"./screens/home\")");
    app.file(
        "one/screens/home.luau",
        "return require(\"../linked/card\")",
    );
    symlink(app.0.join("secret"), app.0.join("one/linked")).expect("link a folder");
    let error = app.generate().expect_err("a linked folder");
    assert!(
        error.contains("one/screens/home.luau: `../linked/card` leaves the pack"),
        "{error}"
    );

    // A link that stays inside is just another path.
    fs::remove_file(app.0.join("one/linked")).expect("unlink");
    app.file("one/shared/card.luau", "return nil");
    symlink(app.0.join("one/shared"), app.0.join("one/linked")).expect("link a folder");
    app.generate().expect("a link inside the pack");
}

/// Gives `@acme/base` one component for Android and iOS, drawn by these classes on Android.
fn base_draws(app: &App, providers: Value) {
    app.plugin(
        "base",
        "@acme/base",
        json!({ "android": { "package": "acme.base", "providers": providers } }),
    );
    app.file(
        "plugins/base/schema/components/pin.json",
        &json!({
            "component": "@acme/pin",
            "luau": "Pin",
            "version": "1.0",
            "children": "none",
            "measure": "container",
            "a11y": { "role": "none" },
            "platforms": ["android", "ios"],
        })
        .to_string(),
    );
}

#[test]
fn registration_follows_the_renderer() {
    let app = App::new("renderer-registration");
    app.file("one/main.luau", "return require(\"@acme/chip\")");
    base_draws(
        &app,
        json!({ "@perigee/compose": "acme.base.Plugin", "@perigee/view": "acme.base.ViewPlugin" }),
    );
    app.generate().expect("generate for Compose");
    assert_eq!(
        app.outputs()["android/Plugins.kt"],
        "// Generated by `perigee generate`.\npackage dev.perigee.app\n\n\
         import dev.perigee.compose.PerigeePlugin\n\n\
         internal fun plugins(): List<PerigeePlugin> = listOf(\n    \
         acme.base.Plugin(),\n    acme.chip.Plugin(),\n)\n"
    );

    // `@acme/chip` draws nothing, so it doesn't need a class for Views.
    app.config(|json| json["targets"]["android"]["renderer"] = json!("@perigee/view"));
    app.generate().expect("generate for Views");
    assert_eq!(
        app.outputs()["android/Plugins.kt"],
        "// Generated by `perigee generate`.\npackage dev.perigee.app\n\n\
         import dev.perigee.view.PerigeeViewPlugin\n\n\
         internal fun plugins(): List<PerigeeViewPlugin> = listOf(\n    \
         acme.base.ViewPlugin(),\n)\n"
    );
    assert_eq!(app.mentions("dev.perigee.compose"), Vec::<String>::new());
    assert!(app.outputs()["android/plugins.rs"].contains("acme_chip::Plugin"));

    // A renderer from elsewhere registers its own controls.
    app.config(|json| json["targets"]["android"]["renderer"] = json!("@acme/canvas"));
    app.generate().expect("generate for another renderer");
    let outputs = app.outputs();
    assert!(!outputs.contains_key("android/Plugins.kt"));
    assert!(outputs.contains_key("android/keep-rules.pro"));
    assert!(outputs.contains_key("android/AndroidManifest.xml"));
}

#[test]
fn components_need_a_provider_for_the_renderer() {
    let app = App::new("renderer-provider");
    let view = |json: &mut Value| json["targets"]["android"]["renderer"] = json!("@perigee/view");
    app.file("one/main.luau", "return require(\"@acme/chip\")");
    base_draws(&app, json!({ "@perigee/compose": "acme.base.Plugin" }));
    app.config(view);
    let error = app.generate().expect_err("nothing draws the pin");
    assert!(
        error.contains("test for android: @acme/base has no provider for @perigee/view")
            && error.contains("but @acme/chip requires it"),
        "{error}"
    );
    assert!(!app.0.join(".perigee").exists());

    // A plugin can support Views alone.
    base_draws(&app, json!({ "@perigee/view": "acme.base.ViewPlugin" }));
    app.generate().expect("a provider for Views");
    app.config(|_| {});
    let error = app.generate().expect_err("no provider for Compose");
    assert!(
        error.contains("@acme/base has no provider for @perigee/compose"),
        "{error}"
    );

    // An optional import falls back, as it does on a platform without the plugin.
    app.pack(
        "one",
        json!({ "optional": { "@acme/base": "a plain label" } }),
        "return require(\"@acme/base\")",
    );
    app.generate().expect("an optional import");
    assert!(!app.reasons("android").contains_key("@acme/base"));
    assert!(app.reasons("ios").contains_key("@acme/base"));
    assert_eq!(
        app.selection("android")["missing"],
        json!([{ "module": "@acme/base", "pack": "one", "fallback": "a plain label" }])
    );
}

/// The registration is Kotlin that only an app compiles, so look for the classes here.
#[test]
fn built_in_providers_exist_for_both_renderers() {
    let root = common::repository();
    let manifest =
        fs::read_to_string(root.join("crates/perigee-builtins/plugin.json")).expect("the manifest");
    let manifest: Value = serde_json::from_str(&manifest).expect("JSON");
    for (renderer, module, interface) in [
        ("@perigee/compose", "perigee-compose", "PerigeePlugin"),
        ("@perigee/view", "perigee-view", "PerigeeViewPlugin"),
    ] {
        let class = manifest["android"]["providers"][renderer]
            .as_str()
            .expect(renderer);
        let (package, name) = class.rsplit_once('.').expect("a package");
        let sources = files(&root.join("android").join(module).join("src"));
        assert!(
            sources.values().any(|source| {
                source.contains(&format!("package {package}\n"))
                    && (source.contains(&format!("class {name} : {interface}"))
                        || source.contains(&format!("object {name} : {interface}")))
            }),
            "{class}"
        );
    }
}

#[cfg(unix)]
#[test]
fn a_linked_pack_stays_inside_the_app() {
    use std::os::unix::fs::symlink;

    let app = App::new("linked-pack");
    let outside = folder("linked-pack-outside");
    write(
        &outside.join("pack.json"),
        "{ \"id\": \"away\", \"entry\": \"main.luau\" }",
    );
    write(&outside.join("main.luau"), "return nil");
    symlink(&outside, app.0.join("away")).expect("link a folder");
    app.config(|json| json["packs"] = json!(["away"]));
    let error = app.generate().expect_err("a pack elsewhere");
    assert!(
        error.contains("away: a pack must be inside its app"),
        "{error}"
    );
    assert!(!outside.join(".luaurc").exists());

    // The same through a folder above the pack.
    fs::remove_file(app.0.join("away")).expect("unlink");
    write(
        &outside.join("deep/pack.json"),
        "{ \"id\": \"away\", \"entry\": \"main.luau\" }",
    );
    write(&outside.join("deep/main.luau"), "return nil");
    symlink(&outside, app.0.join("packs")).expect("link a folder");
    app.config(|json| json["packs"] = json!(["packs/deep"]));
    let error = app.generate().expect_err("a pack below a link");
    assert!(
        error.contains("packs/deep: a pack must be inside its app"),
        "{error}"
    );

    // The app itself can be reached through a link.
    app.config(|_| {});
    let link = outside.join("app");
    symlink(&app.0, &link).expect("link the app");
    generate("--app", &link).expect("a linked app");
}
