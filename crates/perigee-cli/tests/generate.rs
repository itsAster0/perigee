//! A plugin's outputs follow from its descriptors and nothing else.

#![forbid(unsafe_code)]

mod common;

use std::fs;
use std::path::Path;

use common::{files, folder, generate, perigee, repository, write};
use perigee_types::schema::{ComponentSpec, ProviderSpec};
use serde_json::{Value, json};

const CHIP: &str = r#"{
  "component": "@acme/chip",
  "luau": "Chip",
  "version": "1.0",
  "style": ["item"],
  "children": "none",
  "measure": { "text": { "text": "label", "role": { "fixed": "label" } } },
  "a11y": { "role": "button", "name_from": "label" },
  "behaviors": ["press"],
  "variants": { "prop": "tone", "fallbacks": { "loud": "quiet" } },
  "props": [
    { "id": 1, "name": "label", "type": "string", "required": true },
    { "id": 2, "name": "tone", "type": { "choice": ["quiet", "loud"] }, "default": "quiet" },
    { "id": 3, "name": "when", "type": { "number": { "min": 0, "max": 1 } }, "default": 0.5 }
  ],
  "events": [
    { "id": 1, "name": "on_pick", "payload": [
      { "id": 1, "name": "index", "type": { "int": { "min": 0, "max": 9 } }, "required": true }
    ] }
  ]
}"#;

fn plugin(root: &Path, id: &str) {
    let manifest = json!({
        "id": id,
        "version": "1.0",
        "platforms": ["android"],
        "rust": "acme::Plugin",
        "android": { "package": "com.acme", "plugin": "com.acme.Plugin" },
    });
    write(&root.join("plugin.json"), &manifest.to_string());
}

fn chip(test: &str) -> std::path::PathBuf {
    let root = folder(test);
    plugin(&root, "@acme/chips");
    write(&root.join("schema/components/chip.json"), CHIP);
    root
}

fn checked(root: &Path) -> Result<(), String> {
    perigee(&[
        "generate",
        "--plugin",
        root.to_str().expect("UTF-8"),
        "--check",
    ])
}

#[test]
fn builtins_are_up_to_date() {
    checked(&repository().join("crates/perigee-builtins")).expect("no drift");
}

#[test]
fn generate_check_detects_drift() {
    let root = chip("drift");
    let error = checked(&root).expect_err("nothing is generated yet");
    assert!(error.contains("components.rs is out of date"), "{error}");
    generate("--plugin", &root).expect("generate");
    checked(&root).expect("no drift");

    for file in [
        "rust/components.rs",
        "luau/chips.luau",
        "kotlin/Components.kt",
    ] {
        let path = root.join("generated").join(file);
        let original = fs::read_to_string(&path).expect("a generated file");
        write(&path, &format!("{original}\n"));
        let error = checked(&root).expect_err("an edited file");
        assert!(error.contains(file), "{error}");
        generate("--plugin", &root).expect("repair");
        assert_eq!(fs::read_to_string(&path).expect("repaired"), original);
    }

    let schema = root.join("schema/components/chip.json");
    write(&schema, &CHIP.replace("\"max\": 9", "\"max\": 8"));
    assert!(checked(&root).is_err(), "a changed descriptor is drift");
}

#[test]
fn files_made_by_hand_are_never_lost() {
    let root = chip("by-hand");
    generate("--plugin", &root).expect("generate");
    let mine = root.join("generated/notes.txt");
    write(&mine, "mine");
    let error = generate("--plugin", &root).expect_err("a file in the way");
    assert!(error.contains("notes.txt"), "{error}");
    assert_eq!(fs::read_to_string(mine).expect("still there"), "mine");
}

#[test]
fn output_ignores_place_and_file_order() {
    let one = chip("order-one");
    let two = chip("order-two");
    let badge = CHIP
        .replace("@acme/chip", "@acme/badge")
        .replace("\"Chip\"", "\"Badge\"");
    write(&one.join("schema/components/badge.json"), &badge);
    write(&two.join("schema/components/zzz.json"), &badge);
    generate("--plugin", &one).expect("generate");
    let out = two.join("elsewhere");
    let (plugin, out_text) = (two.to_str().expect("UTF-8"), out.to_str().expect("UTF-8"));
    perigee(&["generate", "--plugin", plugin, "--out", out_text]).expect("generate elsewhere");
    assert_eq!(files(&one.join("generated")), files(&out));
    assert!(!two.join("generated").exists());
}

#[test]
fn documentation_does_not_change_the_fingerprint() {
    let root = chip("fingerprint");
    let fingerprint = |content: &str| {
        write(&root.join("schema/components/chip.json"), content);
        generate("--plugin", &root).expect("generate");
        let generated = files(&root.join("generated"));
        let rust = &generated["rust/components.rs"];
        let (_, rest) = rust.split_once("fingerprint: 0x").expect("a fingerprint");
        let number = u64::from_str_radix(&rest[..16], 16).expect("hexadecimal");
        // Every side refers to the same descriptor.
        assert!(generated["kotlin/Components.kt"].contains(&format!("= {number}L")));
        assert!(generated["luau/chips.luau"].contains(&format!("{number:016x}")));
        number
    };
    let first = fingerprint(CHIP);
    let noted = CHIP.replace(
        "\"id\": 1, \"name\": \"label\"",
        "\"doc\": \"Hi.\", \"id\": 1, \"name\": \"label\"",
    );
    assert_ne!(noted, CHIP);
    assert_eq!(fingerprint(&noted), first);
    assert_ne!(fingerprint(&CHIP.replace("0.5", "0.25")), first);
}

#[test]
fn invalid_descriptors_are_named() {
    let root = chip("invalid");
    let cases = [
        (
            "\"id\": 2, \"name\": \"tone\"",
            "\"id\": 1, \"name\": \"tone\"",
            "both use ID 1",
        ),
        (
            "\"name\": \"tone\"",
            "\"name\": \"label\"",
            "`label` is used twice",
        ),
        (
            "\"name\": \"on_pick\"",
            "\"name\": \"label\"",
            "`label` is used twice",
        ),
        ("\"name\": \"when\"", "\"name\": \"end\"", "Luau keyword"),
        (
            "\"name\": \"when\"",
            "\"name\": \"style\"",
            "`style` is used twice",
        ),
        ("\"id\": 3", "\"id\": 32768", "ID from 1 to 32767"),
        (
            "\"id\": 1, \"name\": \"on_pick\"",
            "\"id\": 33, \"name\": \"on_pick\"",
            "ID from 1 to 32",
        ),
        (
            "\"default\": 0.5",
            "\"default\": 2",
            "the default of `when` is invalid",
        ),
        (
            "\"default\": \"quiet\"",
            "\"default\": \"soft\"",
            "the default of `tone` is invalid",
        ),
        ("\"default\": 0.5", "\"defualt\": 0.5", "unknown field"),
        (
            "\"text\": \"label\"",
            "\"text\": \"when\"",
            "must be a text",
        ),
        (
            "{ \"text\": { \"text\": \"label\", \"role\": { \"fixed\": \"label\" } } }",
            "{ \"scroll\": { \"axis\": \"tone\" } }",
            "must choose between `vertical` and `horizontal`",
        ),
        (
            "{ \"text\": { \"text\": \"label\", \"role\": { \"fixed\": \"label\" } } }",
            "{ \"island\": { \"estimate\": { \"width\": -1, \"height\": 1 } } }",
            "an estimate can't be negative",
        ),
        (
            "\"name_from\": \"label\"",
            "\"name_from\": \"name\"",
            "no prop is called `name`",
        ),
        (
            "\"loud\": \"quiet\"",
            "\"loud\": \"soft\"",
            "isn't a choice",
        ),
        ("[\"item\"]", "[\"items\"]", "no style group"),
        ("\"@acme/chip\"", "\"@other/chip\"", "must be in @acme"),
        (
            "\"version\": \"1.0\"",
            "\"version\": \"1\"",
            "isn't a version",
        ),
    ];
    for (from, to, expected) in cases {
        let changed = CHIP.replacen(from, to, 1);
        assert_ne!(changed, CHIP, "{from}");
        write(&root.join("schema/components/chip.json"), &changed);
        let error = generate("--plugin", &root).expect_err(expected);
        let expected = expected.replace("isn't a version", "is not a version");
        assert!(error.contains(&expected), "{expected}: {error}");
        assert!(error.contains("chip.json"), "{error}");
        assert!(!root.join("generated").exists(), "wrote {to}");
    }
}

#[test]
fn components_defined_twice_name_both_files() {
    let root = chip("twice");
    write(&root.join("schema/components/other.json"), CHIP);
    let error = generate("--plugin", &root).expect_err("a duplicate");
    for part in ["chip.json", "other.json", "@acme/chip"] {
        assert!(error.contains(part), "{error}");
    }
}

/// A getter is data that is read again. A handler runs on delivery. Neither is called to find
/// out which one it is, so the descriptor has to say.
#[test]
fn descriptors_tell_getters_from_handlers() {
    let root = chip("roles");
    generate("--plugin", &root).expect("generate");
    let luau = &files(&root.join("generated"))["luau/chips.luau"];
    assert!(
        luau.contains("read label: component.Value<string>,"),
        "{luau}"
    );
    assert!(
        luau.contains("read on_pick: (({ read index: (number) }) -> ())?,"),
        "{luau}"
    );
    let (_, descriptor) = luau.split_once("component.define(").expect("a descriptor");
    let (props, rest) = descriptor.split_once("required").expect("props");
    assert!(props.contains("label = { 1 }") && !props.contains("on_pick"));
    assert!(rest.contains("events = { on_pick = 1 }"), "{rest}");
}

fn provider(json: &Value) -> ProviderSpec {
    let text = |json: &Value| json.as_str().expect("a string").to_owned();
    let list = |json: &Value| {
        let items = json.as_array().expect("an array").iter();
        items.map(|item| text(item).into()).collect()
    };
    ProviderSpec {
        id: text(&json["id"]).into(),
        design: text(&json["design"]).into(),
        component: text(&json["component"]).into(),
        fingerprint: u64::from_str_radix(&text(&json["fingerprint"]), 16).expect("hexadecimal"),
        behaviors: list(&json["behaviors"]),
        variants: list(&json["variants"]),
    }
}

/// The generated Rust and the generated fixtures agree on what fits.
#[test]
fn provider_fixtures_match_the_rules() {
    let generated = files(&repository().join("crates/perigee-builtins/generated"));
    let fixtures: Value =
        serde_json::from_str(&generated["fixtures/providers.json"]).expect("JSON");
    let specs = perigee_builtins::components::components();
    let cases = fixtures["cases"].as_array().expect("cases");
    assert_eq!(cases.len(), specs.len());
    for case in cases {
        let spec: &ComponentSpec = specs
            .iter()
            .find(|spec| case["component"] == spec.name.as_ref())
            .expect("a generated component");
        for accepted in case["accepted"].as_array().expect("a list") {
            assert_eq!(provider(accepted).gaps(spec), []);
        }
        for refused in case["refused"].as_array().expect("a list") {
            let gaps = provider(&refused["provider"]).gaps(spec);
            assert_eq!(gaps.len(), 1, "{} on {}", refused["why"], spec.name);
        }
    }
}
