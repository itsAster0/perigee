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
        "android": { "package": "com.acme", "providers": { "@perigee/compose": "com.acme.Plugin" } },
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
        "swift/Components.swift",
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
fn android_components_need_a_usable_provider() {
    let root = chip("providers");
    let manifest = |providers: serde_json::Value| {
        let mut json = json!({
            "id": "@acme/chips",
            "version": "1.0",
            "platforms": ["android"],
            "rust": "acme::Plugin",
            "android": { "package": "com.acme" },
        });
        if !providers.is_null() {
            json["android"]["providers"] = providers;
        }
        write(&root.join("plugin.json"), &json.to_string());
        generate("--plugin", &root)
    };
    for (providers, expected) in [
        (json!(null), "lists Android but has no `providers`"),
        (json!({}), "lists Android but has no `providers`"),
        (json!({ "view": "com.acme.Plugin" }), "`view` isn't a name"),
        (
            json!({ "@perigee/view": "Plugin" }),
            "`Plugin` isn't a class",
        ),
        (
            json!({ "@perigee/view": "com.acme.Plugin()" }),
            "isn't a class",
        ),
        (json!({ "@perigee/view": "com..Plugin" }), "isn't a class"),
    ] {
        let error = manifest(providers).expect_err(expected);
        assert!(
            error.contains("plugin.json") && error.contains(expected),
            "{error}"
        );
    }
    manifest(json!({ "@perigee/view": "com.acme.ViewPlugin" })).expect("a plugin for Views alone");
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
        assert!(
            generated["swift/Components.swift"]
                .contains(&format!("public let fingerprint: UInt64 = {number}"))
        );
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
    // The folding header is only on Android, so not every renderer has to fit it.
    let shared = |spec: &&ComponentSpec| spec.name.as_ref() != "@perigee/folding-header";
    assert_eq!(cases.len(), specs.iter().filter(shared).count());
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

#[test]
fn non_json_entries_in_components_folder_are_ignored() {
    let clean = chip("non-json-clean");
    let dirty = chip("non-json-dirty");
    write(&dirty.join("schema/components/.DS_Store"), "binary-ish");
    write(&dirty.join("schema/components/README.md"), "# notes");
    write(
        &dirty.join("schema/components/subdir.json/junk.json"),
        "not a component",
    );
    generate("--plugin", &clean).expect("clean generate");
    generate("--plugin", &dirty).expect("dirty generate");
    assert_eq!(
        files(&clean.join("generated")),
        files(&dirty.join("generated"))
    );
}

#[test]
fn defaults_for_color_percent_space_and_spans_emit_valid_code() {
    let root = folder("defaults-emit");
    plugin(&root, "@acme/defaults");
    let descriptor = json!({
        "component": "@acme/box",
        "luau": "Box",
        "version": "1.0",
        "children": "none",
        "measure": "container",
        "a11y": { "role": "none" },
        "props": [
            {
                "id": 1,
                "name": "tint",
                "type": "color",
                "default": { "kind": "color", "role": "accent", "part": "fill" }
            },
            {
                "id": 2,
                "name": "custom",
                "type": "color",
                "default": { "kind": "color", "light": "#0B57D0", "dark": "#A8C7FA" }
            },
            {
                "id": 3,
                "name": "ratio",
                "type": { "length": { "percent": true } },
                "default": "50%"
            },
            {
                "id": 4,
                "name": "inset",
                "type": { "length": {} },
                "default": { "kind": "space", "id": "md" }
            },
            {
                "id": 5,
                "name": "caption",
                "type": "text",
                "default": [{
                    "text": "Hi",
                    "italic": true,
                    "color": { "kind": "color", "role": "critical", "part": "ink" }
                }]
            }
        ]
    });
    write(
        &root.join("schema/components/box.json"),
        &descriptor.to_string(),
    );
    generate("--plugin", &root).expect("generate");
    let generated = files(&root.join("generated"));
    let kotlin = &generated["kotlin/Components.kt"];
    assert!(
        kotlin
            .contains("val tint: ColorValue = ColorValue.Role(ColorRole.Accent, ColorPart.Fill),"),
        "{kotlin}"
    );
    assert!(
        kotlin.contains("val custom: ColorValue = ColorValue.Literal(0xFF0B57D0.toInt(), 0xFFA8C7FA.toInt(), 0xFF0B57D0.toInt(), 0xFFA8C7FA.toInt()),"),
        "{kotlin}"
    );
    assert!(
        kotlin.contains("val ratio: LengthValue = LengthValue.Percent(50.0),"),
        "{kotlin}"
    );
    assert!(
        kotlin.contains("val inset: LengthValue = LengthValue.Named(Space.Md),"),
        "{kotlin}"
    );
    assert!(
        kotlin.contains("val caption: RichText = RichText(listOf(TextSpan(text = \"Hi\", italic = true, color = ColorValue.Role(ColorRole.Critical, ColorPart.Ink)))),"),
        "{kotlin}"
    );

    let rust = &generated["rust/components.rs"];
    for needed in [
        "Color::Role(ColorRole::Accent, ColorPart::Fill)",
        "Color::Literal(Palette {",
        "Length::Percent(50.0)",
        "Length::Space(Space::Md)",
        "PropValue::Spans(vec![Span { text: \"Hi\".into(), size: None, weight: None, italic: true, color: Some(Color::Role(ColorRole::Critical, ColorPart::Ink)) }])",
    ] {
        assert!(rust.contains(needed), "missing `{needed}` in:\n{rust}");
    }
    assert!(rust.contains("Color, ColorPart, ColorRole"), "{rust}");
    assert!(rust.contains("Palette"), "{rust}");
    assert!(rust.contains("Span"), "{rust}");
}

#[test]
fn kotlin_hard_keywords_including_continue_are_escaped() {
    let root = folder("kotlin-keywords");
    plugin(&root, "@acme/kw");
    let descriptor = json!({
        "component": "@acme/kw",
        "luau": "Kw",
        "version": "1.0",
        "children": "none",
        "measure": "container",
        "a11y": { "role": "none" },
        "props": [
            { "id": 1, "name": "continue", "type": "bool", "default": false },
            { "id": 2, "name": "when", "type": "bool", "default": false }
        ]
    });
    write(
        &root.join("schema/components/kw.json"),
        &descriptor.to_string(),
    );
    generate("--plugin", &root).expect("generate");
    let kotlin = &files(&root.join("generated"))["kotlin/Components.kt"];
    assert!(
        kotlin.contains("val `continue`: Boolean = false,"),
        "{kotlin}"
    );
    assert!(
        kotlin.contains("props.copy(`continue` = value.bool())"),
        "{kotlin}"
    );
    assert!(
        kotlin.contains("props.copy(`continue` = initial.`continue`)"),
        "{kotlin}"
    );
    assert!(kotlin.contains("val `when`: Boolean = false,"), "{kotlin}");
}

#[test]
fn multiline_docs_stay_valid_comments_in_all_languages() {
    let root = folder("multiline-docs");
    plugin(&root, "@acme/docs");
    let descriptor = json!({
        "component": "@acme/note",
        "luau": "Note",
        "version": "1.0",
        "doc": "First line.\nSecond line.\nContains */ safely.",
        "children": "none",
        "measure": "container",
        "a11y": { "role": "none" },
        "props": [
            { "id": 1, "name": "body", "type": "string", "doc": "Prop line one.\nProp line two." }
        ]
    });
    write(
        &root.join("schema/components/note.json"),
        &descriptor.to_string(),
    );
    generate("--plugin", &root).expect("generate");
    let generated = files(&root.join("generated"));

    let rust = &generated["rust/components.rs"];
    assert!(
        rust.contains("/// First line.\n/// Second line.\n/// Contains */ safely.\npub mod note"),
        "{rust}"
    );

    let luau = &generated["luau/docs.luau"];
    assert!(
        luau.contains(
            "-- First line.\n-- Second line.\n-- Contains */ safely.\nexport type NoteProps"
        ),
        "{luau}"
    );
    assert!(
        luau.contains("\t-- Prop line one.\n\t-- Prop line two.\n\tread body:"),
        "{luau}"
    );

    let kotlin = &generated["kotlin/Components.kt"];
    assert!(
        kotlin.contains("/**\n * First line.\n * Second line.\n * Contains * / safely.\n */\npublic data class NoteProps"),
        "{kotlin}"
    );

    let swift = &generated["swift/Components.swift"];
    assert!(
        swift.contains("/// First line.\n/// Second line.\n/// Contains */ safely.\npublic struct NoteProps: Equatable, Hashable, Sendable"),
        "{swift}"
    );
    assert!(
        swift.contains(
            "    /// Prop line one.\n    /// Prop line two.\n    public var body: String?"
        ),
        "{swift}"
    );
}

const ECHO_MODULE: &str = r#"{
  "module": "@acme/echo",
  "version": "1.0",
  "doc": "Echoes messages synchronously, asynchronously, or via streams.",
  "platforms": ["android", "ios", "desktop"],
  "limits": {
    "max_arg_bytes": 16384,
    "max_result_bytes": 65536,
    "max_queue_items": 32,
    "max_queue_bytes": 131072,
    "default_timeout_ms": 5000
  },
  "ops": [
    {
      "id": 1,
      "name": "ping",
      "mode": "sync",
      "doc": "Returns the message immediately.",
      "example": "echo.ping({ message = \"hi\" })",
      "args": {
        "message": "string",
        "times": { "type": "int", "optional": true, "doc": "Repeat count." }
      },
      "result": "string"
    },
    {
      "id": 2,
      "name": "slow",
      "mode": "async",
      "doc": "Echoes after work completes.",
      "grants": ["echo.async"],
      "timeout_ms": 2500,
      "args": {
        "message": { "type": "string", "required": true }
      },
      "result": { "record": { "echoed": "string", "len": "int" } }
    },
    {
      "id": 3,
      "name": "status",
      "mode": "state",
      "doc": "Observes the latest status snapshot.",
      "result": { "choice": ["idle", "busy"] }
    },
    {
      "id": 4,
      "name": "events",
      "mode": "ordered",
      "doc": "Delivers every event in order.",
      "args": {
        "channel": "string"
      },
      "result": { "list": "string" }
    }
  ]
}"#;

fn module_plugin(root: &Path, id: &str) {
    let manifest = json!({
        "id": id,
        "version": "1.0",
        "rust": "acme_echo::Plugin",
    });
    write(&root.join("plugin.json"), &manifest.to_string());
}

fn echo_plugin(test: &str) -> std::path::PathBuf {
    let root = folder(test);
    module_plugin(&root, "@acme/echo");
    write(&root.join("schema/modules/echo.json"), ECHO_MODULE);
    root
}

#[test]
fn external_plugin_is_up_to_date() {
    checked(&repository().join("tests/external-plugin")).expect("no drift");
}

#[test]
fn module_descriptor_generates_rust_dispatch_and_strict_luau() {
    let root = echo_plugin("module-gen");
    generate("--plugin", &root).expect("generate");
    checked(&root).expect("no drift");

    let generated = files(&root.join("generated"));
    assert!(generated.contains_key("rust/modules.rs"));
    assert!(generated.contains_key("luau/echo.luau"));
    // Pure module plugin does not emit empty component outputs.
    assert!(!generated.contains_key("rust/components.rs"));

    let rust = &generated["rust/modules.rs"];
    for needed in [
        "pub fn spec_echo() -> ModuleSpec",
        "pub mod echo",
        "pub const NAME: &str = \"@acme/echo\";",
        "pub const OP_PING: OpId = OpId(1);",
        "pub const OP_SLOW: OpId = OpId(2);",
        "pub const OP_STATUS: OpId = OpId(3);",
        "pub const OP_EVENTS: OpId = OpId(4);",
        "OpMode::Sync",
        "OpMode::Async",
        "OpMode::Stream(StreamMode::State)",
        "OpMode::Stream(StreamMode::Ordered)",
        ".grant(\"echo.async\")",
        ".timeout_ms(2500)",
        "max_arg_bytes: 16384",
        "max_result_bytes: 65536",
        "max_queue_items: 32",
        "max_queue_bytes: 131072",
        "default_timeout_ms: 5000",
        "pub trait EchoModule",
        "pub struct PingArgs",
        "pub times: Option<i64>",
        "pub struct SlowResult",
        "pub enum StatusResult",
        "pub type EventsResult = Vec<String>",
        "args: echo::PingArgs) -> Result<echo::PingResult, ModuleFault>",
        "args: echo::SlowArgs) -> Result<Pending<echo::SlowResult>, ModuleFault>",
        "args: echo::StatusArgs) -> Result<Stream<echo::StatusResult>, ModuleFault>",
        "args: echo::EventsArgs) -> Result<Stream<echo::EventsResult>, ModuleFault>",
        "pub struct EchoAdapter<T>(pub T);",
        "impl<T: EchoModule> Module for EchoAdapter<T>",
        "reply.matches_mode(expected)",
    ] {
        assert!(rust.contains(needed), "missing `{needed}` in:\n{rust}");
    }

    let luau = &generated["luau/echo.luau"];
    for needed in [
        "--!strict",
        "export type PingArgs = {",
        "read message: string,",
        "read times: number?,",
        "export type PingResult = string",
        "export type SlowResult = { read echoed: string, read len: number }",
        "export type StatusResult = \"idle\" | \"busy\"",
        "export type EventsResult = { string }",
        "export type Echo = {",
        "read ping: (args: PingArgs) -> PingResult,",
        "read slow: (args: SlowArgs) -> Pending<SlowResult>,",
        "read status: () -> StateStream<StatusResult>,",
        "read events: (args: EventsArgs, on_item: (item: EventsResult) -> (), options: OrderedOptions?) -> OrderedStream,",
        "std.call_sync(\"@acme/echo\", 1, args)",
        "std.call_async(\"@acme/echo\", 2, args)",
        "std.subscribe_state(\"@acme/echo\", 3, nil)",
        "std.subscribe_ordered(\"@acme/echo\", 4, args, on_item, options)",
        "table.freeze(",
    ] {
        assert!(luau.contains(needed), "missing `{needed}` in:\n{luau}");
    }

    // Drift detection catches edits to generated module files.
    let rust_path = root.join("generated/rust/modules.rs");
    let original = fs::read_to_string(&rust_path).expect("modules.rs");
    write(&rust_path, &format!("{original}\n"));
    let error = checked(&root).expect_err("drifted modules.rs");
    assert!(error.contains("modules.rs"), "{error}");
    generate("--plugin", &root).expect("repair");
    checked(&root).expect("repaired");
}

#[test]
fn module_output_is_deterministic_and_docs_preserve_structure() {
    let one = folder("mod-order-one");
    let two = folder("mod-order-two");
    module_plugin(&one, "@acme/suite");
    module_plugin(&two, "@acme/suite");
    let second = ECHO_MODULE.replace("@acme/echo", "@acme/beta");
    write(&one.join("schema/modules/echo.json"), ECHO_MODULE);
    write(&one.join("schema/modules/beta.json"), &second);
    write(&two.join("schema/modules/zzz.json"), ECHO_MODULE);
    write(&two.join("schema/modules/aaa.json"), &second);
    generate("--plugin", &one).expect("one");
    generate("--plugin", &two).expect("two");
    assert_eq!(files(&one.join("generated")), files(&two.join("generated")));

    // Changing only doc text preserves op constants, trait methods and Luau signatures.
    let noted = ECHO_MODULE.replace(
        "Returns the message immediately.",
        "Updated documentation line.",
    );
    write(&one.join("schema/modules/echo.json"), &noted);
    generate("--plugin", &one).expect("doc change");
    let rust = &files(&one.join("generated"))["rust/modules.rs"];
    assert!(rust.contains("pub const OP_PING: OpId = OpId(1);"));
    assert!(rust.contains(
        "fn ping(&mut self, cx: &mut Call<'_>, args: echo::PingArgs) -> Result<echo::PingResult, ModuleFault>;"
    ));
    let luau = &files(&one.join("generated"))["luau/echo.luau"];
    assert!(luau.contains("read ping: (args: PingArgs) -> PingResult,"));
}

#[test]
fn invalid_module_descriptors_are_rejected_with_details() {
    let root = echo_plugin("mod-invalid");
    let cases = [
        (
            r#""message": "string""#,
            r#""a_b": {"record": {}}, "a": {"record": {"b": {"record": {}}}}"#,
            "same Rust name",
        ),
        (r#""idle", "busy""#, r#""idle", "idle_""#, "same Rust name"),
        (
            r#""message": "string""#,
            r#""self": "string""#,
            "reserved Rust",
        ),
        (r#""name": "slow""#, r#""name": "ping_""#, "same Rust name"),
        (
            r#""name": "slow""#,
            r#""name": "on_session_change""#,
            "reserved",
        ),
        ("\"id\": 2,", "\"id\": 1,", "both use op ID 1"),
        ("\"id\": 1,", "\"id\": 0,", "ID must be at least 1"),
        (
            "\"name\": \"slow\",",
            "\"name\": \"ping\",",
            "`ping` is used twice",
        ),
        (
            "\"mode\": \"sync\",",
            "\"mode\": \"bogus\",",
            "invalid mode `bogus`",
        ),
        (
            "\"max_arg_bytes\": 16384,",
            "\"max_arg_bytes\": 0,",
            "max_arg_bytes must be positive",
        ),
        (
            "\"max_queue_items\": 32,",
            "\"max_queue_items\": 0,",
            "max_queue_items must be positive",
        ),
        (
            "\"default_timeout_ms\": 5000",
            "\"default_timeout_ms\": 0",
            "default_timeout_ms must be positive",
        ),
        (
            "\"timeout_ms\": 2500,",
            "\"timeout_ms\": 0,",
            "timeout_ms must be positive",
        ),
        ("\"@acme/echo\"", "\"@other/echo\"", "must be in @acme"),
        (
            "\"version\": \"1.0\"",
            "\"version\": \"bad\"",
            "is not a version",
        ),
    ];
    for (from, to, expected) in cases {
        let changed = ECHO_MODULE.replacen(from, to, 1);
        assert_ne!(changed, ECHO_MODULE, "{from}");
        write(&root.join("schema/modules/echo.json"), &changed);
        let error = generate("--plugin", &root).expect_err(expected);
        assert!(
            error.contains(expected),
            "expected `{expected}` in: {error}"
        );
        assert!(error.contains("echo.json"), "{error}");
        assert!(!root.join("generated").exists(), "wrote output for {to}");
    }
}

#[test]
fn a_module_publishes_methods_on_its_own_required_handles_only() {
    let root = echo_plugin("mod-receiver");
    let handle = |provider: &str, required: bool| json!({ "type": "handle", "provider": provider, "resource": "table", "required": required });
    let own = handle("@acme/echo", true);
    for (receiver, args, expected) in [
        ("table", json!({ "table": own }), None),
        (
            "rows",
            json!({ "table": own }),
            Some("isn't one of its arguments"),
        ),
        (
            "by",
            json!({ "table": own, "by": "string" }),
            Some("must be a handle"),
        ),
        (
            "table",
            json!({ "table": handle("@acme/echo", false) }),
            Some("must be required"),
        ),
        (
            "table",
            json!({ "table": handle("@acme/other", true) }),
            Some("@acme/other, which alone can add methods"),
        ),
    ] {
        let module = json!({
            "module": "@acme/echo",
            "version": "1.0",
            "ops": [{ "id": 1, "name": "sort", "mode": "sync", "receiver": receiver, "args": args }],
        });
        write(&root.join("schema/modules/echo.json"), &module.to_string());
        let result = generate("--plugin", &root);
        match expected {
            None => {
                result.expect("its own handle");
                fs::remove_dir_all(root.join("generated")).expect("clean");
            }
            Some(expected) => {
                let error = result.expect_err(expected);
                assert!(error.contains(expected), "{error}");
            }
        }
    }
}

#[test]
fn duplicate_modules_across_files_name_both_files() {
    let root = echo_plugin("mod-twice");
    write(&root.join("schema/modules/other.json"), ECHO_MODULE);
    let error = generate("--plugin", &root).expect_err("duplicate module");
    for part in ["echo.json", "other.json", "@acme/echo"] {
        assert!(error.contains(part), "{error}");
    }
}

#[test]
fn multi_provider_scaling_generates_deterministically() {
    for count in [0usize, 1, 10, 50] {
        let one = folder(&format!("scale-{count}-a"));
        let two = folder(&format!("scale-{count}-b"));
        plugin(&one, "@acme/scale");
        plugin(&two, "@acme/scale");
        for i in 0..count {
            let comp = CHIP
                .replace("@acme/chip", &format!("@acme/comp-{i:02}"))
                .replace("\"Chip\"", &format!("\"Comp{i:02}\""));
            let module = ECHO_MODULE.replace("@acme/echo", &format!("@acme/mod-{i:02}"));
            write(&one.join(format!("schema/components/c-{i:02}.json")), &comp);
            write(&one.join(format!("schema/modules/m-{i:02}.json")), &module);
            let rev = count - 1 - i;
            write(
                &two.join(format!("schema/components/z-{rev:02}.json")),
                &comp,
            );
            write(
                &two.join(format!("schema/modules/z-{rev:02}.json")),
                &module,
            );
        }
        generate("--plugin", &one).expect("generate one");
        checked(&one).expect("check one");
        generate("--plugin", &two).expect("generate two");
        let gen_one = files(&one.join("generated"));
        let gen_two = files(&two.join("generated"));
        assert_eq!(gen_one, gen_two, "deterministic for count={count}");
        if count == 0 {
            assert!(!gen_one.contains_key("rust/modules.rs"));
        } else {
            assert!(gen_one.contains_key("rust/modules.rs"));
            assert!(gen_one.contains_key("rust/components.rs"));
            for i in 0..count {
                assert!(
                    gen_one.contains_key(&format!("luau/mod-{i:02}.luau")),
                    "missing mod-{i:02}.luau"
                );
            }
        }
    }
}

#[test]
fn m2_event_payloads_and_fields_generate_rust_luau_and_kotlin() {
    let root = folder("m2-event-payloads");
    plugin(&root, "@acme/controls");

    let switch = json!({
        "component": "@acme/switch",
        "luau": "Switch",
        "version": "1.0",
        "children": "none",
        "measure": { "fixed": { "metric": "switch" } },
        "a11y": { "role": "switch" },
        "props": [
            { "id": 1, "name": "checked", "type": "bool", "default": false }
        ],
        "events": [
            {
                "id": 1,
                "name": "on_change",
                "fields": [
                    { "id": 1, "name": "checked", "type": "bool", "required": true }
                ]
            }
        ]
    });
    let slider = json!({
        "component": "@acme/slider",
        "luau": "Slider",
        "version": "1.0",
        "children": "none",
        "measure": { "fixed": "slider" },
        "a11y": { "role": "slider" },
        "props": [
            { "id": 1, "name": "value", "type": "number", "default": 0.0 }
        ],
        "events": [
            {
                "id": 1,
                "name": "on_change",
                "fields": [
                    { "id": 1, "name": "value", "type": "number", "required": true }
                ]
            }
        ]
    });
    let text_input = json!({
        "component": "@acme/text-input",
        "luau": "TextInput",
        "version": "1.0",
        "children": "none",
        "measure": { "island": { "width": 200, "height": 48 } },
        "a11y": { "role": "text_field" },
        "props": [
            { "id": 1, "name": "value", "type": "string", "default": "" }
        ],
        "events": [
            {
                "id": 1,
                "name": "on_edit",
                "fields": [
                    { "id": 1, "name": "text", "type": "string", "required": true },
                    { "id": 2, "name": "seq", "type": "int", "required": true },
                    { "id": 3, "name": "selection_start", "type": "int" },
                    { "id": 4, "name": "selection_end", "type": "int" }
                ]
            }
        ]
    });
    let stack = json!({
        "component": "@acme/stack",
        "luau": "Stack",
        "version": "1.0",
        "children": "many",
        "measure": "container",
        "a11y": { "role": "none" },
        "events": [
            {
                "id": 1,
                "name": "on_transition",
                "payload": [
                    { "id": 1, "name": "token", "type": "int", "required": true },
                    {
                        "id": 2,
                        "name": "phase",
                        "type": { "choice": ["began", "committed", "cancelled"] },
                        "required": true
                    }
                ]
            }
        ]
    });

    write(
        &root.join("schema/components/switch.json"),
        &switch.to_string(),
    );
    write(
        &root.join("schema/components/slider.json"),
        &slider.to_string(),
    );
    write(
        &root.join("schema/components/text_input.json"),
        &text_input.to_string(),
    );
    write(
        &root.join("schema/components/stack.json"),
        &stack.to_string(),
    );

    generate("--plugin", &root).expect("generate M2 controls");
    checked(&root).expect("no drift");

    let generated = files(&root.join("generated"));
    let rust = &generated["rust/components.rs"];
    for needed in [
        "Measure::Fixed(\"switch\".into())",
        "Measure::Fixed(\"slider\".into())",
        "Measure::Island(Some((200.0, 48.0)))",
        "PropSpec::new(1, \"checked\", Kind::Bool).required()",
        "PropSpec::new(1, \"value\", Kind::Number { min: f64::MIN, max: f64::MAX }).required()",
        "PropSpec::new(1, \"text\", Kind::Str).required()",
        "PropSpec::new(2, \"seq\", Kind::Int { min: i32::MIN, max: i32::MAX }).required()",
        "PropSpec::new(3, \"selection_start\", Kind::Int { min: i32::MIN, max: i32::MAX })",
        "PropSpec::new(2, \"phase\", Kind::Choice(vec![\"began\".into(), \"committed\".into(), \"cancelled\".into()])).required()",
    ] {
        assert!(rust.contains(needed), "missing `{needed}` in:\n{rust}");
    }

    let luau = &generated["luau/controls.luau"];
    for needed in [
        "read on_change: (({ read checked: (boolean) }) -> ())?,",
        "read on_change: (({ read value: (number) }) -> ())?,",
        "read on_edit: (({ read text: (string), read seq: (number), read selection_start: (number)?, read selection_end: (number)? }) -> ())?,",
        "read on_transition: (({ read token: (number), read phase: (\"began\" | \"committed\" | \"cancelled\") }) -> ())?,",
    ] {
        assert!(luau.contains(needed), "missing `{needed}` in:\n{luau}");
    }

    let kotlin = &generated["kotlin/Components.kt"];
    for needed in [
        "public fun onChange(checked: Boolean): EventPayload = EventPayload.of(ON_CHANGE, 1 to checked)",
        "public fun onChange(value: Double): EventPayload = EventPayload.of(ON_CHANGE, 1 to value)",
        "public fun onEdit(text: String, seq: Int, selectionStart: Int? = null, selectionEnd: Int? = null): EventPayload = EventPayload.of(ON_EDIT, 1 to text, 2 to seq, 3 to selectionStart, 4 to selectionEnd)",
        "public enum class StackOnTransitionPhase { Began, Committed, Cancelled }",
        "public fun onTransition(token: Int, phase: StackOnTransitionPhase): EventPayload = EventPayload.of(ON_TRANSITION, 1 to token, 2 to phase)",
    ] {
        assert!(kotlin.contains(needed), "missing `{needed}` in:\n{kotlin}");
    }
}

#[test]
fn m2_island_and_fixed_measure_variants_validate_and_generate() {
    let root = folder("m2-measures");
    plugin(&root, "@acme/measures");

    let bare_island = json!({
        "component": "@acme/bare-island",
        "luau": "BareIsland",
        "version": "1.0",
        "children": "none",
        "measure": "island",
        "a11y": { "role": "none" }
    });
    let direct_island = json!({
        "component": "@acme/direct-island",
        "luau": "DirectIsland",
        "version": "1.0",
        "children": "none",
        "measure": { "island": { "width": 160, "height": 44 } },
        "a11y": { "role": "none" }
    });
    let nested_island = json!({
        "component": "@acme/nested-island",
        "luau": "NestedIsland",
        "version": "1.0",
        "children": "none",
        "measure": { "island": { "estimate": { "width": 120.5, "height": 36.0 } } },
        "a11y": { "role": "none" }
    });
    let fixed_obj = json!({
        "component": "@acme/fixed-obj",
        "luau": "FixedObj",
        "version": "1.0",
        "children": "none",
        "measure": { "fixed": { "metric": "toggle" } },
        "a11y": { "role": "switch" }
    });

    write(
        &root.join("schema/components/bare_island.json"),
        &bare_island.to_string(),
    );
    write(
        &root.join("schema/components/direct_island.json"),
        &direct_island.to_string(),
    );
    write(
        &root.join("schema/components/nested_island.json"),
        &nested_island.to_string(),
    );
    write(
        &root.join("schema/components/fixed_obj.json"),
        &fixed_obj.to_string(),
    );

    generate("--plugin", &root).expect("generate measure variants");
    let rust = &files(&root.join("generated"))["rust/components.rs"];
    assert!(rust.contains("measure: Measure::Island(None),"), "{rust}");
    assert!(
        rust.contains("measure: Measure::Island(Some((160.0, 44.0))),"),
        "{rust}"
    );
    assert!(
        rust.contains("measure: Measure::Island(Some((120.5, 36.0))),"),
        "{rust}"
    );
    assert!(
        rust.contains("measure: Measure::Fixed(\"toggle\".into()),"),
        "{rust}"
    );

    // Invalid measure forms are rejected cleanly.
    let invalid_cases = [
        (
            json!({ "island": { "width": -1, "height": 10 } }),
            "an estimate can't be negative",
        ),
        (
            json!({ "island": { "width": 10 } }),
            "needs both `width` and `height`",
        ),
        (
            json!({ "island": { "width": 10, "height": 20, "estimate": { "width": 10, "height": 20 } } }),
            "cannot set both `estimate` and `width`/`height`",
        ),
        (
            json!({ "fixed": { "metric": "   " } }),
            "fixed metric name cannot be empty",
        ),
    ];
    for (idx, (measure, expected)) in invalid_cases.into_iter().enumerate() {
        let bad = folder(&format!("m2-measures-bad-{idx}"));
        plugin(&bad, "@acme/bad");
        let descriptor = json!({
            "component": "@acme/item",
            "luau": "Item",
            "version": "1.0",
            "children": "none",
            "measure": measure,
            "a11y": { "role": "none" }
        });
        write(
            &bad.join("schema/components/item.json"),
            &descriptor.to_string(),
        );
        let error = generate("--plugin", &bad).expect_err(expected);
        assert!(
            error.contains(expected),
            "expected `{expected}` in: {error}"
        );
    }
}

#[test]
fn all_optional_module_args_compile_with_rustc_and_decode_null() {
    use std::process::Command;

    let root = folder("mod-optional-args");
    module_plugin(&root, "@acme/opts");
    let descriptor = json!({
        "module": "@acme/opts",
        "version": "1.0",
        "doc": "Exercises all-optional args and optional type fields.",
        "ops": [
            {
                "id": 1,
                "name": "search",
                "mode": "sync",
                "args": {
                    "query": { "type": "string", "optional": true },
                    "limit": { "type": { "optional": "int" }, "required": false }
                },
                "result": "string"
            },
            {
                "id": 2,
                "name": "refresh",
                "mode": "async",
                "args": {
                    "force": { "type": "bool", "optional": true }
                },
                "result": "bool"
            },
            {
                "id": 3,
                "name": "feed",
                "mode": "state",
                "args": {
                    "filter": { "type": "string", "optional": true }
                },
                "result": "string"
            },
            {
                "id": 4,
                "name": "log",
                "mode": "ordered",
                "args": {
                    "since": { "type": "int", "optional": true }
                },
                "result": "string"
            }
        ]
    });
    write(
        &root.join("schema/modules/opts.json"),
        &descriptor.to_string(),
    );
    generate("--plugin", &root).expect("generate optional-args module");
    checked(&root).expect("no drift");

    let generated = files(&root.join("generated"));
    let luau = &generated["luau/opts.luau"];
    for needed in [
        "read search: (args: SearchArgs?) -> SearchResult,",
        "std.call_sync(\"@acme/opts\", 1, args or {})",
        "read refresh: (args: RefreshArgs?) -> Pending<RefreshResult>,",
        "std.call_async(\"@acme/opts\", 2, args or {})",
        "read feed: (args: FeedArgs?) -> StateStream<FeedResult>,",
        "std.subscribe_state(\"@acme/opts\", 3, args or {})",
        "read log: (args: LogArgs?, on_item: (item: LogResult) -> (), options: OrderedOptions?) -> OrderedStream,",
        "std.subscribe_ordered(\"@acme/opts\", 4, args or {}, on_item, options)",
    ] {
        assert!(luau.contains(needed), "missing `{needed}` in:\n{luau}");
    }

    let rust = &generated["rust/modules.rs"];
    assert!(
        !rust.contains("Option<Option<"),
        "must not emit double Option<Option<T>>:\n{rust}"
    );
    assert!(rust.contains("pub limit: Option<i64>,"), "{rust}");
    assert!(rust.contains("Value::Null => BTreeMap::new(),"), "{rust}");

    // Compile the generated Rust module adapter with `rustc` and execute round-trip checks.
    // Support both classic `target/<profile>/deps` and fine-grained `target/<profile>/build/*/*/out`.
    let bin_dir = Path::new(env!("CARGO_BIN_EXE_perigee"))
        .parent()
        .expect("target profile dir");
    let mut search_dirs = Vec::new();
    let deps_dir = bin_dir.join("deps");
    if deps_dir.is_dir() {
        search_dirs.push(deps_dir);
    }
    let build_dir = bin_dir.join("build");
    if build_dir.is_dir() {
        for pkg in fs::read_dir(&build_dir).expect("read build dir").flatten() {
            if !pkg.path().is_dir() {
                continue;
            }
            for hash in fs::read_dir(pkg.path()).into_iter().flatten().flatten() {
                let out = hash.path().join("out");
                if out.is_dir() {
                    search_dirs.push(out);
                }
            }
        }
    }
    let find_rlib = |prefix: &str| {
        let mut matches: Vec<_> = search_dirs
            .iter()
            .flat_map(|dir| fs::read_dir(dir).into_iter().flatten().flatten())
            .map(|entry| entry.path())
            .filter(|path| {
                path.file_name()
                    .and_then(|name| name.to_str())
                    .is_some_and(|name| name.starts_with(prefix) && name.ends_with(".rlib"))
            })
            .collect();
        matches.sort_by_key(|path| fs::metadata(path).and_then(|meta| meta.modified()).ok());
        matches
            .pop()
            .unwrap_or_else(|| panic!("missing {prefix}*.rlib in {}", bin_dir.display()))
    };
    let sdk_rlib = find_rlib("libperigee_sdk-");
    let types_rlib = find_rlib("libperigee_types-");

    let generated_rs = root.join("generated/rust/modules.rs");
    let harness_rs = root.join("harness.rs");
    let harness_bin = root.join("harness");
    let harness_src = format!(
        r#"
#[path = {path:?}]
mod generated_modules;

use std::collections::BTreeMap;
use generated_modules::ModuleValue;
use generated_modules::opts::{{SearchArgs, RefreshArgs}};
use perigee_types::Value;

fn main() {{
    let decoded = SearchArgs::from_module_value(Value::Null).expect("Value::Null decodes");
    assert_eq!(decoded, SearchArgs {{ query: None, limit: None }});

    let empty = SearchArgs::from_module_value(Value::Record(BTreeMap::new())).expect("empty record");
    assert_eq!(empty, SearchArgs {{ query: None, limit: None }});

    let filled = SearchArgs {{ query: Some("hello".into()), limit: Some(10) }};
    let round_trip = SearchArgs::from_module_value(filled.clone().into_module_value().expect("encode"))
        .expect("decode filled");
    assert_eq!(round_trip, filled);

    assert!(SearchArgs::from_module_value(Value::Number(1.0)).is_err());

    let refresh = RefreshArgs::from_module_value(Value::Null).expect("RefreshArgs null");
    assert_eq!(refresh, RefreshArgs {{ force: None }});
}}
"#,
        path = generated_rs
    );
    write(&harness_rs, &harness_src);

    let mut rustc = Command::new("rustc");
    rustc.arg("--edition=2024");
    for dir in &search_dirs {
        rustc.arg("-L").arg(format!("dependency={}", dir.display()));
    }
    let compile = rustc
        .arg("--extern")
        .arg(format!("perigee_sdk={}", sdk_rlib.display()))
        .arg("--extern")
        .arg(format!("perigee_types={}", types_rlib.display()))
        .arg(&harness_rs)
        .arg("-o")
        .arg(&harness_bin)
        .output()
        .expect("invoke rustc");
    assert!(
        compile.status.success(),
        "rustc failed:\nstdout: {}\nstderr: {}",
        String::from_utf8_lossy(&compile.stdout),
        String::from_utf8_lossy(&compile.stderr),
    );

    let run = Command::new(&harness_bin)
        .output()
        .expect("run compiled harness");
    assert!(
        run.status.success(),
        "harness failed:\nstdout: {}\nstderr: {}",
        String::from_utf8_lossy(&run.stdout),
        String::from_utf8_lossy(&run.stderr),
    );
}

#[test]
fn component_grants_and_handle_props_generate_validate_and_fingerprint() {
    let root = folder("comp-handles");
    plugin(&root, "@acme/media");
    let make_surface = |provider: &str, resource: &str, grants: &[&str]| {
        json!({
            "component": "@acme/video-surface",
            "luau": "VideoSurface",
            "version": "1.0",
            "children": "none",
            "measure": { "island": { "width": 320.0, "height": 180.0 } },
            "a11y": { "role": "none" },
            "grants": grants,
            "props": [
                {
                    "id": 1,
                    "name": "session",
                    "type": "handle",
                    "provider": provider,
                    "resource": resource,
                    "required": true
                },
                {
                    "id": 2,
                    "name": "overlay",
                    "type": { "handle": { "provider": provider, "resource": "overlay" } }
                }
            ]
        })
        .to_string()
    };

    let read_fingerprint = |content: &str| {
        write(&root.join("schema/components/video_surface.json"), content);
        generate("--plugin", &root).expect("generate");
        let generated = files(&root.join("generated"));
        let rust = &generated["rust/components.rs"];
        let (_, rest) = rust.split_once("fingerprint: 0x").expect("fingerprint");
        u64::from_str_radix(&rest[..16], 16).expect("hex")
    };

    let base_fp = read_fingerprint(&make_surface("@acme/player", "session", &["media.play"]));
    let generated = files(&root.join("generated"));

    // Rust codegen checks.
    let rust = &generated["rust/components.rs"];
    assert!(
        rust.contains(
            r#"Kind::Handle { provider: std::borrow::Cow::Borrowed("@acme/player"), resource: std::borrow::Cow::Borrowed("session") }"#
        ),
        "{rust}"
    );
    assert!(
        rust.contains(
            r#"Kind::Handle { provider: std::borrow::Cow::Borrowed("@acme/player"), resource: std::borrow::Cow::Borrowed("overlay") }"#
        ),
        "{rust}"
    );
    assert!(
        rust.contains(r#"grants: vec!["media.play".into()],"#),
        "{rust}"
    );

    // Luau codegen checks.
    let luau = &generated["luau/media.luau"];
    assert!(
        luau.contains(
            r#"export type Handle_acme_player_session = { read __perigee_handle_kind: "@acme/player:session" }"#
        ),
        "{luau}"
    );
    assert!(
        luau.contains("read session: component.Value<Handle_acme_player_session>,"),
        "{luau}"
    );
    assert!(
        luau.contains("read overlay: component.Value<Handle_acme_player_overlay?>?,"),
        "{luau}"
    );

    // Kotlin codegen checks (imports HandleLease when used, maps to HandleLease? = null, decodes via value.handle()).
    let kotlin = &generated["kotlin/Components.kt"];
    assert!(
        kotlin.contains("import dev.perigee.api.HandleLease\n"),
        "{kotlin}"
    );
    assert!(
        kotlin.contains("val session: HandleLease? = null,"),
        "{kotlin}"
    );
    assert!(
        kotlin.contains("val overlay: HandleLease? = null,"),
        "{kotlin}"
    );
    assert!(
        kotlin.contains("1 -> props.copy(session = value.handle())"),
        "{kotlin}"
    );
    assert!(
        kotlin.contains("1 -> props.copy(session = initial.session)"),
        "{kotlin}"
    );

    // Builtins without handle props must NOT import HandleLease.
    let builtins_kt = fs::read_to_string(
        repository().join("crates/perigee-builtins/generated/kotlin/Components.kt"),
    )
    .expect("builtins Components.kt");
    assert!(
        !builtins_kt.contains("HandleLease"),
        "unused HandleLease import in builtins"
    );

    // Fingerprint changes when provider, resource, or grants change.
    let diff_provider = read_fingerprint(&make_surface("@acme/other", "session", &["media.play"]));
    let diff_resource = read_fingerprint(&make_surface("@acme/player", "stream", &["media.play"]));
    let diff_grants = read_fingerprint(&make_surface("@acme/player", "session", &["media.record"]));
    assert_ne!(base_fp, diff_provider);
    assert_ne!(base_fp, diff_resource);
    assert_ne!(base_fp, diff_grants);

    // Reject defaults on handle props.
    let with_default = json!({
        "component": "@acme/video-surface",
        "luau": "VideoSurface",
        "version": "1.0",
        "children": "none",
        "measure": "island",
        "a11y": { "role": "none" },
        "props": [
            {
                "id": 1,
                "name": "session",
                "type": "handle",
                "provider": "@acme/player",
                "resource": "session",
                "default": "bad"
            }
        ]
    });
    write(
        &root.join("schema/components/video_surface.json"),
        &with_default.to_string(),
    );
    let err = generate("--plugin", &root).expect_err("handle default rejected");
    assert!(
        err.contains("handle prop `session` cannot have a default"),
        "{err}"
    );

    // Reject handles in event payloads.
    let with_event_handle = json!({
        "component": "@acme/video-surface",
        "luau": "VideoSurface",
        "version": "1.0",
        "children": "none",
        "measure": "island",
        "a11y": { "role": "none" },
        "events": [
            {
                "id": 1,
                "name": "on_ready",
                "payload": [
                    {
                        "id": 1,
                        "name": "session",
                        "type": "handle",
                        "provider": "@acme/player",
                        "resource": "session"
                    }
                ]
            }
        ]
    });
    write(
        &root.join("schema/components/video_surface.json"),
        &with_event_handle.to_string(),
    );
    let err = generate("--plugin", &root).expect_err("event handle rejected");
    assert!(
        err.contains("event payload `session` cannot be a handle"),
        "{err}"
    );

    // Reject duplicate / invalid component grants.
    let dup_grants = make_surface("@acme/player", "session", &["media.play", "media.play"]);
    write(
        &root.join("schema/components/video_surface.json"),
        &dup_grants,
    );
    let err = generate("--plugin", &root).expect_err("duplicate grant rejected");
    assert!(err.contains("duplicate grant"), "{err}");
}

#[test]
fn module_grants_and_typed_handles_compile_validate_and_typecheck_across_plugins() {
    use std::process::Command;

    let app = folder("handles-e2e");
    let builtins = repository()
        .join("crates/perigee-builtins")
        .canonicalize()
        .expect("builtins");

    // Plugin A provides `@example/player` module (with module-level grant and handle args/results).
    let player_dir = app.join("plugins/player");
    write(
        &player_dir.join("plugin.json"),
        &json!({
            "id": "@example/player",
            "version": "1.0",
            "rust": "example_player::Plugin",
        })
        .to_string(),
    );
    write(
        &player_dir.join("schema/modules/player.json"),
        &json!({
            "module": "@example/player",
            "version": "1.0",
            "grants": ["media.play"],
            "ops": [
                {
                    "id": 1,
                    "name": "open",
                    "mode": "sync",
                    "args": { "url": "string" },
                    "result": { "type": "handle", "provider": "@example/player", "resource": "session" }
                },
                {
                    "id": 2,
                    "name": "play",
                    "mode": "sync",
                    "receiver": "session",
                    "args": {
                        "session": { "type": "handle", "provider": "@example/player", "resource": "session" },
                        "backup": { "type": "handle", "provider": "@example/player", "resource": "session", "optional": true }
                    },
                    "result": {
                        "record": {
                            "active": { "type": "handle", "provider": "@example/player", "resource": "session" },
                            "ok": "bool"
                        }
                    }
                },
                {
                    "id": 3,
                    "name": "open_other",
                    "mode": "sync",
                    "result": { "type": "handle", "provider": "@example/player", "resource": "audio" }
                },
                {
                    "id": 4,
                    "name": "open_later",
                    "mode": "async",
                    "result": { "type": "handle", "provider": "@example/player", "resource": "session" }
                },
                {
                    "id": 5,
                    "name": "sessions",
                    "mode": "state",
                    "result": { "list": { "type": "handle", "provider": "@example/player", "resource": "session" } }
                },
                {
                    "id": 6,
                    "name": "opened",
                    "mode": "ordered",
                    "result": { "record": {
                        "session": { "type": "handle", "provider": "@example/player", "resource": "session" }
                    } }
                },
                {
                    "id": 7,
                    "name": "seek",
                    "mode": "async",
                    "receiver": "session",
                    "args": {
                        "session": { "type": "handle", "provider": "@example/player", "resource": "session" },
                        "to": "int"
                    },
                    "result": "int"
                },
                {
                    "id": 8,
                    "name": "events",
                    "mode": "ordered",
                    "receiver": "session",
                    "args": {
                        "session": { "type": "handle", "provider": "@example/player", "resource": "session" }
                    },
                    "result": "string"
                }
            ]
        })
        .to_string(),
    );
    generate("--plugin", &player_dir).expect("generate player plugin");

    // Plugin B (separate plugin!) provides `@other/video` component accepting `@example/player:session`.
    let video_dir = app.join("plugins/video");
    plugin(&video_dir, "@other/video");
    write(
        &video_dir.join("schema/components/video_view.json"),
        &json!({
            "component": "@other/video-view",
            "luau": "VideoView",
            "version": "1.0",
            "children": "none",
            "measure": "island",
            "a11y": { "role": "none" },
            "grants": ["media.play"],
            "props": [
                {
                    "id": 1,
                    "name": "session",
                    "type": "handle",
                    "provider": "@example/player",
                    "resource": "session",
                    "required": true
                }
            ]
        })
        .to_string(),
    );
    generate("--plugin", &video_dir).expect("generate video plugin");

    // Verify generated Rust module & component compile and enforce kind_hash at runtime.
    let player_rs = player_dir.join("generated/rust/modules.rs");
    let video_rs = video_dir.join("generated/rust/components.rs");
    let player_code = fs::read_to_string(&player_rs).expect("modules.rs");
    assert!(
        player_code.contains(r#"grants: vec!["media.play".into()],"#),
        "{player_code}"
    );
    assert!(
        player_code.contains("pub fn decode_handle("),
        "{player_code}"
    );
    assert!(
        player_code.contains("pub fn encode_handle("),
        "{player_code}"
    );

    let bin_dir = Path::new(env!("CARGO_BIN_EXE_perigee"))
        .parent()
        .expect("target profile dir");
    let mut search_dirs = Vec::new();
    let deps_dir = bin_dir.join("deps");
    if deps_dir.is_dir() {
        search_dirs.push(deps_dir);
    }
    let build_dir = bin_dir.join("build");
    if build_dir.is_dir() {
        for pkg in fs::read_dir(&build_dir).expect("read build dir").flatten() {
            if !pkg.path().is_dir() {
                continue;
            }
            for hash in fs::read_dir(pkg.path()).into_iter().flatten().flatten() {
                let out = hash.path().join("out");
                if out.is_dir() {
                    search_dirs.push(out);
                }
            }
        }
    }
    let find_rlib = |prefix: &str| {
        let mut matches: Vec<_> = search_dirs
            .iter()
            .flat_map(|dir| fs::read_dir(dir).into_iter().flatten().flatten())
            .map(|entry| entry.path())
            .filter(|path| {
                path.file_name()
                    .and_then(|name| name.to_str())
                    .is_some_and(|name| name.starts_with(prefix) && name.ends_with(".rlib"))
            })
            .collect();
        matches.sort_by_key(|path| fs::metadata(path).and_then(|meta| meta.modified()).ok());
        matches
            .pop()
            .unwrap_or_else(|| panic!("missing {prefix}*.rlib in {}", bin_dir.display()))
    };
    let sdk_rlib = find_rlib("libperigee_sdk-");
    let types_rlib = find_rlib("libperigee_types-");

    let harness_rs = app.join("handle_harness.rs");
    let harness_bin = app.join("handle_harness");
    write(
        &harness_rs,
        &format!(
            r#"
#[path = {player_path:?}]
mod player_mod;
#[path = {video_path:?}]
mod video_mod;

use std::collections::BTreeMap;
use player_mod::{{ModuleValue, PlayerAdapter, PlayerModule, decode_handle, encode_handle}};
use player_mod::{{Pending, Stream}};
use player_mod::player::{{EventsArgs, EventsResult, SeekArgs, SeekResult, 
    OpenArgs, OpenLaterResult, OpenResult, OpenedResult, PlayArgs, PlayResult, SessionsResult,
}};
use perigee_types::schema::Kind;
use perigee_types::{{HandleRef, ModuleFault, Value, handle_kind_hash}};

struct FakePlayer;
impl PlayerModule for FakePlayer {{
    fn open(&mut self, _cx: &mut perigee_sdk::Call<'_>, _args: OpenArgs) -> Result<OpenResult, ModuleFault> {{
        Ok(HandleRef {{
            slot: 1,
            generation: 1,
            kind_hash: handle_kind_hash("@example/player", "session"),
        }})
    }}
    fn play(&mut self, _cx: &mut perigee_sdk::Call<'_>, args: PlayArgs) -> Result<PlayResult, ModuleFault> {{
        Ok(PlayResult {{ active: args.session, ok: true }})
    }}
    fn open_other(&mut self, _cx: &mut perigee_sdk::Call<'_>, _args: ()) -> Result<HandleRef, ModuleFault> {{
        Ok(HandleRef {{
            slot: 2,
            generation: 1,
            kind_hash: handle_kind_hash("@example/player", "audio"),
        }})
    }}
    fn open_later(&mut self, _cx: &mut perigee_sdk::Call<'_>, _args: ()) -> Result<Pending<OpenLaterResult>, ModuleFault> {{
        Err(ModuleFault::internal("unused"))
    }}
    fn sessions(&mut self, _cx: &mut perigee_sdk::Call<'_>, _args: ()) -> Result<Stream<SessionsResult>, ModuleFault> {{
        Err(ModuleFault::internal("unused"))
    }}
    fn opened(&mut self, _cx: &mut perigee_sdk::Call<'_>, _args: ()) -> Result<Stream<OpenedResult>, ModuleFault> {{
        Err(ModuleFault::internal("unused"))
    }}
    fn seek(&mut self, _cx: &mut perigee_sdk::Call<'_>, _args: SeekArgs) -> Result<Pending<SeekResult>, ModuleFault> {{
        Err(ModuleFault::internal("unused"))
    }}
    fn events(&mut self, _cx: &mut perigee_sdk::Call<'_>, _args: EventsArgs) -> Result<Stream<EventsResult>, ModuleFault> {{
        Err(ModuleFault::internal("unused"))
    }}
}}

fn main() {{
    let mod_spec = player_mod::spec_player();
    assert_eq!(mod_spec.grants, vec!["media.play".to_owned()]);
    let receiver = mod_spec.ops[1].receiver.as_ref().expect("play is a method");
    assert_eq!((receiver.arg.as_str(), receiver.resource.as_str()), ("session", "session"));
    assert!(mod_spec.ops[0].receiver.is_none());

    let comp_spec = video_mod::video_view::spec();
    assert_eq!(comp_spec.grants, vec![std::borrow::Cow::Borrowed("media.play")]);
    assert_eq!(
        comp_spec.props[0].kind,
        Kind::Handle {{
            provider: "@example/player".into(),
            resource: "session".into(),
        }}
    );

    let good = HandleRef {{
        slot: 3,
        generation: 7,
        kind_hash: handle_kind_hash("@example/player", "session"),
    }};
    let wrong = HandleRef {{
        slot: 4,
        generation: 1,
        kind_hash: handle_kind_hash("@example/player", "audio"),
    }};

    let expected_hash = handle_kind_hash("@example/player", "session");
    assert_eq!(decode_handle(Value::Handle(good), expected_hash).unwrap(), good);
    assert!(decode_handle(Value::Handle(wrong), expected_hash).is_err());
    assert!(decode_handle(Value::Str("nope".into()), expected_hash).is_err());
    assert_eq!(encode_handle(good, expected_hash).unwrap(), Value::Handle(good));
    assert!(encode_handle(wrong, expected_hash).is_err());

    let args = PlayArgs {{ session: good, backup: Some(good) }};
    let encoded = args.clone().into_module_value().expect("encode valid PlayArgs");
    let decoded = PlayArgs::from_module_value(encoded).expect("decode valid PlayArgs");
    assert_eq!(decoded, args);

    let mut bad_fields = BTreeMap::new();
    bad_fields.insert("session".to_owned(), Value::Handle(wrong));
    assert!(PlayArgs::from_module_value(Value::Record(bad_fields)).is_err());

    let bad_args = PlayArgs {{ session: wrong, backup: None }};
    assert!(bad_args.into_module_value().is_err());

    // Async and stream results are encoded away from the adapter, so their types check the kind.
    assert_eq!(OpenLaterResult(good).into_module_value().unwrap(), Value::Handle(good));
    assert!(OpenLaterResult(wrong).into_module_value().is_err());
    assert_eq!(OpenLaterResult::from_module_value(Value::Handle(good)).unwrap(), OpenLaterResult(good));
    assert!(OpenLaterResult::from_module_value(Value::Handle(wrong)).is_err());
    assert_eq!(
        SessionsResult(vec![good]).into_module_value().unwrap(),
        Value::List(vec![Value::Handle(good)]),
    );
    assert!(SessionsResult(vec![good, wrong]).into_module_value().is_err());
    assert!(OpenedResult {{ session: good }}.into_module_value().is_ok());
    assert!(OpenedResult {{ session: wrong }}.into_module_value().is_err());

    let _adapter = PlayerAdapter(FakePlayer);
}}
"#,
            player_path = player_rs,
            video_path = video_rs,
        ),
    );

    let mut rustc = Command::new("rustc");
    rustc.arg("--edition=2024");
    for dir in &search_dirs {
        rustc.arg("-L").arg(format!("dependency={}", dir.display()));
    }
    let compile = rustc
        .arg("--extern")
        .arg(format!("perigee_sdk={}", sdk_rlib.display()))
        .arg("--extern")
        .arg(format!("perigee_types={}", types_rlib.display()))
        .arg(&harness_rs)
        .arg("-o")
        .arg(&harness_bin)
        .output()
        .expect("invoke rustc");
    assert!(
        compile.status.success(),
        "rustc failed:\nstdout: {}\nstderr: {}",
        String::from_utf8_lossy(&compile.stdout),
        String::from_utf8_lossy(&compile.stderr),
    );
    let run = Command::new(&harness_bin)
        .output()
        .expect("run handle harness");
    assert!(
        run.status.success(),
        "handle harness failed:\nstdout: {}\nstderr: {}",
        String::from_utf8_lossy(&run.stdout),
        String::from_utf8_lossy(&run.stderr),
    );

    // Wire an app with both plugins and verify strict `luau-analyze` typechecking!
    write(
        &app.join("perigee.json"),
        &json!({
            "id": "app",
            "targets": { "android": { "renderer": "@perigee/compose" } },
            "packs": ["pack"],
            "plugins": [builtins, "plugins/player", "plugins/video"],
        })
        .to_string(),
    );
    let pack = app.join("pack");
    write(
        &pack.join("pack.json"),
        &json!({
            "id": "demo",
            "version": "1.0",
            "entry": "main.luau",
            "modules": ["@example/player"],
            "grants": ["media.play"]
        })
        .to_string(),
    );

    // 1. Valid usage: module handle -> component handle prop (direct and reactive getter) + module call.
    let valid_luau = r#"--!strict
local ui = require("@perigee/std")
local player = require("@example/player")
local video = require("@other/video")
return function()
	local session = player.open({ url = "https://example.invalid/a.mp4" })
	local res = player.play({ session = session })
	local also = session:play()
	local _active: player.Handle_example_player_session = session:play({ backup = also.active }).active
	ui.spawn(function()
		local _at: number = ui.await(session:seek({ to = 5 }))
	end)
	session:events(function(name: string)
		print(name)
	end)
	-- Another module knows the handle without its methods.
	local plain: { read __perigee_handle_kind: "@example/player:session" } = session
	player.play({ session = plain })
	return ui.View({
		video.VideoView({ session = res.active }),
		video.VideoView({
			session = function()
				return session
			end,
		}),
	})
end
"#;
    write(&pack.join("main.luau"), valid_luau);
    generate("--app", &app).expect("generate app");
    perigee(&["check", pack.to_str().expect("UTF-8")]).expect("valid handle usage typechecks");

    // 2. Invalid usages MUST fail `luau-analyze --mode=strict`!
    let bad_cases = [
        (
            "wrong handle resource",
            r#"--!strict
local ui = require("@perigee/std")
local player = require("@example/player")
local video = require("@other/video")
return function()
	local audio = player.open_other()
	return ui.View({ video.VideoView({ session = audio }) })
end
"#,
        ),
        (
            "string instead of handle",
            r#"--!strict
local ui = require("@perigee/std")
local _player = require("@example/player")
local video = require("@other/video")
return function()
	return ui.View({ video.VideoView({ session = "not-a-handle" }) })
end
"#,
        ),
        (
            "number instead of handle",
            r#"--!strict
local ui = require("@perigee/std")
local _player = require("@example/player")
local video = require("@other/video")
return function()
	return ui.View({ video.VideoView({ session = 42 }) })
end
"#,
        ),
        (
            "missing required handle prop",
            r#"--!strict
local ui = require("@perigee/std")
local _player = require("@example/player")
local video = require("@other/video")
return function()
	return ui.View({ video.VideoView({}) })
end
"#,
        ),
        (
            "a method nobody published",
            r#"--!strict
local ui = require("@perigee/std")
local player = require("@example/player")
local _video = require("@other/video")
return function()
	local session = player.open({ url = "https://example.invalid/a.mp4" })
	session:rewind()
	return ui.View({})
end
"#,
        ),
        (
            "a method without a required argument",
            r#"--!strict
local ui = require("@perigee/std")
local player = require("@example/player")
local _video = require("@other/video")
return function()
	local session = player.open({ url = "https://example.invalid/a.mp4" })
	session:seek({})
	return ui.View({})
end
"#,
        ),
        (
            "a method with a wrong argument",
            r#"--!strict
local ui = require("@perigee/std")
local player = require("@example/player")
local _video = require("@other/video")
return function()
	local session = player.open({ url = "https://example.invalid/a.mp4" })
	session:seek({ to = "end" })
	return ui.View({})
end
"#,
        ),
        (
            "a method of another kind",
            r#"--!strict
local ui = require("@perigee/std")
local player = require("@example/player")
local _video = require("@other/video")
return function()
	local session = player.open({ url = "https://example.invalid/a.mp4" })
	player.open_other():play()
	return ui.View({})
end
"#,
        ),
        (
            "mutating handle field",
            r#"--!strict
local ui = require("@perigee/std")
local player = require("@example/player")
local video = require("@other/video")
return function()
	local session = player.open({ url = "https://example.invalid/a.mp4" })
	session.__perigee_handle_kind = "@example/player:session"
	return ui.View({ video.VideoView({ session = session }) })
end
"#,
        ),
    ];

    for (label, source) in bad_cases {
        write(&pack.join("main.luau"), source);
        let err = perigee(&["check", pack.to_str().expect("UTF-8")])
            .expect_err(&format!("expected strict Luau error for: {label}"));
        assert!(err.contains("has type errors"), "{label}: {err}");
    }
}

#[test]
fn swift_codegen_covers_types_keywords_handles_fingerprints_and_parses() {
    use std::process::Command;

    let root = folder("swift-codegen");
    plugin(&root, "@acme/swift-kit");

    let widget = json!({
        "component": "@acme/widget",
        "luau": "Widget",
        "version": "1.2",
        "doc": "Widget overview.\nSecond doc line.",
        "children": "none",
        "measure": "island",
        "a11y": { "role": "button", "name_from": "title" },
        "props": [
            { "id": 1, "name": "title", "type": "text", "required": true, "doc": "Primary heading.\nSupports spans." },
            { "id": 2, "name": "tint", "type": "color", "default": { "kind": "color", "role": "accent", "part": "fill" } },
            { "id": 3, "name": "custom_color", "type": "color", "default": { "kind": "color", "light": "#0B57D0", "dark": "#A8C7FA" } },
            { "id": 4, "name": "width_auto", "type": { "length": { "auto": true } }, "default": "auto" },
            { "id": 5, "name": "ratio", "type": { "length": { "percent": true } }, "default": "50%" },
            { "id": 6, "name": "inset", "type": { "length": {} }, "default": { "kind": "space", "id": "md" } },
            { "id": 7, "name": "gap", "type": { "length": {} }, "default": 12.5 },
            {
                "id": 8,
                "name": "caption",
                "type": "text",
                "default": [{
                    "text": "Hi \\(world)",
                    "size": 14.0,
                    "weight": 600,
                    "italic": true,
                    "color": { "kind": "color", "role": "critical", "part": "ink" }
                }]
            },
            { "id": 9, "name": "controller", "type": "handle", "provider": "@acme/player", "resource": "session" },
            { "id": 10, "name": "default", "type": "bool", "default": false },
            { "id": 11, "name": "class", "type": "string", "default": "a" },
            { "id": 12, "name": "struct", "type": "int", "default": 7 },
            { "id": 13, "name": "self", "type": "string", "default": "me" },
            { "id": 14, "name": "init", "type": "bool", "default": true },
            { "id": 15, "name": "continue", "type": "bool", "default": false },
            { "id": 16, "name": "where", "type": { "choice": ["default", "repeat", "in", "nil", "true", "false", "case", "switch"] }, "default": "default" }
        ],
        "events": [
            { "id": 1, "name": "on_tap" },
            {
                "id": 2,
                "name": "protocol",
                "payload": [
                    { "id": 1, "name": "self", "type": "string", "required": true },
                    { "id": 2, "name": "try", "type": { "choice": ["catch", "throw", "var", "let", "func"] }, "required": true },
                    { "id": 3, "name": "switch", "type": "int" },
                    { "id": 4, "name": "note", "type": "text" }
                ]
            }
        ]
    });
    let empty = json!({
        "component": "@acme/empty",
        "luau": "Empty",
        "version": "1.0",
        "children": "none",
        "measure": "container",
        "a11y": { "role": "none" }
    });
    write(
        &root.join("schema/components/widget.json"),
        &widget.to_string(),
    );
    write(
        &root.join("schema/components/empty.json"),
        &empty.to_string(),
    );

    generate("--plugin", &root).expect("generate swift-kit");
    checked(&root).expect("no drift");

    let generated = files(&root.join("generated"));
    let swift = &generated["swift/Components.swift"];
    let rust = &generated["rust/components.rs"];
    let kotlin = &generated["kotlin/Components.kt"];

    // Exact fingerprint parity across Rust, Kotlin, and Swift.
    let (_, rest) = rust.split_once("pub mod widget").expect("widget rust");
    let (_, fp_rest) = rest.split_once("fingerprint: 0x").expect("fingerprint");
    let fp = u64::from_str_radix(&fp_rest[..16], 16).expect("hex");
    assert!(kotlin.contains(&format!("override val fingerprint: Long = {fp}L")));
    assert!(swift.contains(&format!("public let fingerprint: UInt64 = {fp}")));

    for needed in [
        "// Generated by `perigee generate`. Do not edit by hand.",
        "import Foundation\nimport PerigeeAPI",
        "public enum WidgetWhere: UInt16, CaseIterable, Equatable, Hashable, Sendable {",
        "    case `default` = 0",
        "    case `repeat` = 1",
        "    case `in` = 2",
        "    case `nil` = 3",
        "    case `true` = 4",
        "    case `false` = 5",
        "    case `case` = 6",
        "    case `switch` = 7",
        "public enum WidgetProtocolTry: UInt16, CaseIterable, Equatable, Hashable, Sendable {",
        "    case `catch` = 0",
        "    case `throw` = 1",
        "    case `var` = 2",
        "    case `let` = 3",
        "    case `func` = 4",
        "public enum WidgetEvents {",
        "    public static let onTap: UInt8 = 1",
        "    public static let `protocol`: UInt8 = 2",
        "/// Widget overview.\n/// Second doc line.\npublic struct WidgetProps: Equatable, Hashable, Sendable {",
        "    /// Primary heading.\n    /// Supports spans.\n    public var title: RichText",
        "        title: RichText = RichText(\"\"),",
        "        tint: ColorValue = ColorValue.role(.accent, .fill),",
        "        customColor: ColorValue = ColorValue.literal(light: 0xFF0B57D0, dark: 0xFFA8C7FA, lightContrast: 0xFF0B57D0, darkContrast: 0xFFA8C7FA),",
        "        widthAuto: LengthValue = LengthValue.auto,",
        "        ratio: LengthValue = LengthValue.percent(50.0),",
        "        inset: LengthValue = LengthValue.named(.md),",
        "        gap: LengthValue = LengthValue.fixed(12.5),",
        "        caption: RichText = RichText(spans: [SpanValue(text: \"Hi \\\\(world)\", size: 14.0, weight: 600, italic: true, color: ColorValue.role(.critical, .ink))]),",
        "        controller: HandleLease? = nil,",
        "        `default`: Bool = false,",
        "        `class`: String = \"a\",",
        "        `struct`: Int32 = 7,",
        "        `self` _self: String = \"me\",",
        "        `init`: Bool = true,",
        "        `continue`: Bool = false,",
        "        `where`: WidgetWhere = WidgetWhere.`default`",
        "        self.`self` = _self",
        "        case 9: copy.controller = try value.handleValue()",
        "        case 10: copy.`default` = try value.boolValue()",
        "        case 13: copy.`self` = try value.stringValue()",
        "        case 16: copy.`where` = try value.choiceValue(WidgetWhere.allCases)",
        "        case 13: copy.`self` = initial.`self`",
        "    public static func onTap() -> EventPayload {\n        EventPayload.unchecked(event: WidgetEvents.onTap)\n    }",
        "    public static func `protocol`(`self` _self: String, `try`: WidgetProtocolTry, `switch`: Int32? = nil, note: RichText? = nil) -> EventPayload {",
        "            1: .string(_self),",
        "            2: .choice(`try`.rawValue),",
        "        if let _value = `switch` { _fields[3] = .whole(_value) }",
        "        if let _value = note { _fields[4] = .spans(_value.spans) }",
        "public struct EmptyProps: Equatable, Hashable, Sendable {\n    public init() {}\n}",
        "public enum SwiftKitComponents {",
        "    public static let pluginId: String = \"@acme/swift-kit\"",
        "    public static let all: [any ComponentCodec] = [",
        "        EmptyCodec.shared,",
        "        WidgetCodec.shared,",
    ] {
        assert!(swift.contains(needed), "missing `{needed}` in:\n{swift}");
    }

    // Pure-module plugins do not emit swift/Components.swift.
    let pure_mod = echo_plugin("swift-pure-mod");
    generate("--plugin", &pure_mod).expect("generate pure module");
    assert!(!files(&pure_mod.join("generated")).contains_key("swift/Components.swift"));

    // Verify generated Swift files parse cleanly with `swiftc -parse` when available.
    let swiftc = if Path::new("/usr/bin/swiftc").exists() {
        Some(Path::new("/usr/bin/swiftc"))
    } else {
        None
    };
    if let Some(swiftc) = swiftc {
        let swift_files = [
            root.join("generated/swift/Components.swift"),
            repository().join("crates/perigee-builtins/generated/swift/Components.swift"),
            repository().join("tests/external-plugin/generated/swift/Components.swift"),
        ];
        for file in swift_files {
            let output = Command::new(swiftc)
                .arg("-parse")
                .arg(&file)
                .output()
                .expect("run swiftc -parse");
            assert!(
                output.status.success(),
                "swiftc -parse failed for {}:\nstdout: {}\nstderr: {}",
                file.display(),
                String::from_utf8_lossy(&output.stdout),
                String::from_utf8_lossy(&output.stderr),
            );
        }
    }
}

#[test]
fn container_frame_delimited_when_emits_schema_predicate_and_validates_inputs() {
    let root = folder("framed-container-when");
    plugin(&root, "@acme/bars");

    let ribbon = |when: Value, extra_prop: Option<Value>| {
        let mut props = vec![
            json!({ "id": 1, "name": "items", "type": "string", "default": "" }),
            json!({ "id": 2, "name": "enabled", "type": "bool", "default": false }),
            json!({ "id": 3, "name": "paint_only", "type": "string", "default": "", "effect": "paint" }),
        ];
        if let Some(p) = extra_prop {
            props.push(p);
        }
        json!({
            "component": "@acme/ribbon",
            "luau": "Ribbon",
            "version": "1.0",
            "style": ["container", "item"],
            "children": "many",
            "measure": {
                "container": {
                    "metric": "ribbon.strip",
                    "when": when
                }
            },
            "a11y": { "role": "none" },
            "props": props
        })
        .to_string()
    };

    // Valid delimited `when` emits `FrameWhen::Delimited`.
    let delimited = ribbon(json!({ "prop": "items", "delimiters": ["|", ","] }), None);
    write(&root.join("schema/components/ribbon.json"), &delimited);
    generate("--plugin", &root).expect("generate delimited ribbon");
    checked(&root).expect("no drift");

    let rust = files(&root.join("generated"))["rust/components.rs"].clone();
    assert!(
        rust.contains(
            r#"Measure::FramedContainer(ContainerFrame { metric: "ribbon.strip".into(), when: Some(FrameWhen::Delimited { prop: PropId(1), delimiters: vec!["|".into(), ",".into()] }), by: None, edge_to_edge: None, visible: None, refine: None, over: None })"#
        ),
        "unexpected emitted measure:\n{rust}"
    );
    let (_, fp_rest) = rust.split_once("fingerprint: 0x").expect("fingerprint");
    let fp_delimited = u64::from_str_radix(&fp_rest[..16], 16).expect("hex");

    // Changing delimiters changes the fingerprint.
    let reordered = ribbon(json!({ "prop": "items", "delimiters": [";", "/"] }), None);
    write(&root.join("schema/components/ribbon.json"), &reordered);
    generate("--plugin", &root).expect("generate reordered delimiters");
    let rust2 = files(&root.join("generated"))["rust/components.rs"].clone();
    let (_, fp_rest2) = rust2.split_once("fingerprint: 0x").expect("fingerprint");
    let fp_reordered = u64::from_str_radix(&fp_rest2[..16], 16).expect("hex");
    assert_ne!(fp_delimited, fp_reordered);

    // String shorthand `when` emits `FrameWhen::Present`.
    let present = ribbon(json!("items"), None);
    write(&root.join("schema/components/ribbon.json"), &present);
    generate("--plugin", &root).expect("generate present ribbon");
    let rust3 = files(&root.join("generated"))["rust/components.rs"].clone();
    assert!(
        rust3.contains(
            r#"Measure::FramedContainer(ContainerFrame { metric: "ribbon.strip".into(), when: Some(FrameWhen::Present(PropId(1))), by: None, edge_to_edge: None, visible: None, refine: None, over: None })"#
        ),
        "unexpected emitted present measure:\n{rust3}"
    );

    // Invalid `when` configurations are rejected with clear diagnostics.
    let invalid_cases = [
        (
            json!({ "prop": "items", "delimiters": [] }),
            "at least one delimiter",
        ),
        (
            json!({ "prop": "items", "delimiters": [""] }),
            "delimiter cannot be empty",
        ),
        (
            json!({ "prop": "items", "delimiters": ["|", "|"] }),
            "duplicate container frame delimiter",
        ),
        (
            json!({ "prop": "enabled", "delimiters": ["|"] }),
            "must be a string",
        ),
        (
            json!({ "prop": "paint_only", "delimiters": ["|"] }),
            "must have geometry effect",
        ),
        (
            json!({ "prop": "items", "delimiters": ["|"], "extra": true }),
            "unknown field",
        ),
        (json!(42), "must be a prop name or"),
    ];
    for (bad_when, expected) in invalid_cases {
        let bad_root = folder("framed-container-invalid");
        plugin(&bad_root, "@acme/bars");
        write(
            &bad_root.join("schema/components/ribbon.json"),
            &ribbon(bad_when.clone(), None),
        );
        let err = generate("--plugin", &bad_root).expect_err(&format!("must reject {bad_when}"));
        assert!(
            err.contains(expected),
            "expected `{expected}` for {bad_when}, got: {err}"
        );
    }
}

#[test]
fn narrower_control_metrics_emit_and_validate_their_props() {
    let props = || {
        json!([
            { "id": 1, "name": "label", "type": "string", "required": true },
            { "id": 2, "name": "icon", "type": "string", "default": "" },
            { "id": 3, "name": "size", "type": { "choice": ["small", "large"] }, "default": "small" },
            { "id": 4, "name": "tint", "type": "string", "default": "", "effect": "paint" },
            { "id": 5, "name": "zoom", "type": "number", "default": 1 },
        ])
    };
    let component = |measure: Value| {
        json!({
            "component": "@acme/badge",
            "luau": "Badge",
            "version": "1.0",
            "style": ["item"],
            "children": "none",
            "measure": measure,
            "a11y": { "role": "none" },
            "props": props()
        })
        .to_string()
    };
    let labelled = |with: &str| {
        component(json!({
            "text": {
                "text": "label",
                "role": { "fixed": "label" },
                "frame": { "metric": "badge", "refine": "size", "with": with }
            }
        }))
    };
    let dial = |fixed: Value| component(json!({ "fixed": fixed }));

    let root = folder("narrower-metrics");
    plugin(&root, "@acme/badges");
    write(
        &root.join("schema/components/badge.json"),
        &labelled("icon"),
    );
    generate("--plugin", &root).expect("generate badge");
    checked(&root).expect("no drift");
    let rust = files(&root.join("generated"))["rust/components.rs"].clone();
    assert!(
        rust.contains(r#"Some(Frame { metric: "badge".into(), by: None, refine: Some(PropId(3)), with: Some(PropId(2)) })"#),
        "unexpected emitted frame:\n{rust}"
    );

    write(
        &root.join("schema/components/badge.json"),
        &dial(json!({ "metric": "dial", "by": "size" })),
    );
    generate("--plugin", &root).expect("generate dial");
    let rust = files(&root.join("generated"))["rust/components.rs"].clone();
    assert!(
        rust.contains(r#"Measure::FixedBy { metric: "dial".into(), by: PropId(3) }"#),
        "unexpected emitted measure:\n{rust}"
    );

    let invalid = [
        (labelled("tint"), "must have geometry effect"),
        (labelled("zoom"), "string or boolean"),
        (dial(json!({ "metric": "dial", "by": "icon" })), "choice"),
        (
            dial(json!({ "metric": "dial", "by": "tint" })),
            "must be a choice",
        ),
        (
            dial(json!({ "metric": "dial", "by": "size", "size": "zoom" })),
            "not both",
        ),
    ];
    for (schema, expected) in invalid {
        let bad = folder("narrower-metrics-invalid");
        plugin(&bad, "@acme/badges");
        write(&bad.join("schema/components/badge.json"), &schema);
        let err = generate("--plugin", &bad).expect_err("must reject");
        assert!(err.contains(expected), "expected `{expected}`, got: {err}");
    }
}
