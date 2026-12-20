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
        let mut json = json!({
            "id": id,
            "version": "1.0",
            "platforms": ["android", "ios"],
            "rust": format!("acme_{name}::Plugin"),
            "android": { "package": format!("acme.{name}"), "plugin": format!("acme.{name}.Plugin") },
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
        "plugin": "acme.maps.Plugin",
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
