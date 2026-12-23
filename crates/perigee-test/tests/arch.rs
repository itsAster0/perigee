//! Fails on any dependency that breaks the layer table in `docs/ARCHITECTURE.md`.
//!
//! The rules run on a plain list of packages, so each one is also tested against a made-up
//! violation. A rule that can't fail guards nothing.

#![forbid(unsafe_code)]

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::process::Command;

use serde_json::Value;

/// Which Perigee crates each crate may use in production and build code.
const LAYERS: &[(&str, &[&str])] = &[
    ("perigee-types", &[]),
    ("perigee-sdk", &["perigee-types"]),
    ("perigee-vm", &["perigee-types", "perigee-sdk"]),
    (
        "perigee-luau",
        &["perigee-vm", "perigee-sdk", "perigee-types"],
    ),
    ("perigee-pack", &["perigee-types", "perigee-sdk"]),
    ("perigee-builtins", &["perigee-sdk", "perigee-types"]),
    ("perigee-ui", &["perigee-types"]),
    ("perigee-layout", &["perigee-types"]),
    (
        "perigee-core",
        &[
            "perigee-vm",
            "perigee-sdk",
            "perigee-types",
            "perigee-pack",
            "perigee-ui",
            "perigee-layout",
        ],
    ),
    ("perigee-ffi", &["perigee-core", "perigee-types"]),
    (
        "perigee-cli",
        &[
            "perigee-core",
            "perigee-luau",
            "perigee-pack",
            "perigee-types",
            "perigee-builtins",
            "perigee-sdk",
        ],
    ),
    (
        "perigee-test",
        &["perigee-types", "perigee-sdk", "perigee-vm"],
    ),
];

/// Libraries with one owner. The name also covers its helper crates, such as `mlua-sys`.
const OWNED: &[(&str, &str)] = &[
    ("mlua", "perigee-luau"),
    ("taffy", "perigee-layout"),
    ("boltffi", "perigee-ffi"),
];

/// Every other library agreed for the project. Adding one is a decision, not a side effect.
const AGREED: &[&str] = &[
    "argh",
    "async-channel",
    "async-executor",
    "blake3",
    "ed25519-dalek",
    "insta",
    "memchr",
    "proptest",
    "rustix",
    "serde",
    "serde_json",
    "thiserror",
    "tracing",
];

const FAKES: &str = "perigee-test";
const FFI: &str = "perigee-ffi";

#[derive(Clone, Copy, Debug, PartialEq)]
enum Kind {
    Production,
    Build,
    Test,
}

#[derive(Clone, Debug)]
struct Dependency {
    name: String,
    kind: Kind,
    platform: Option<String>,
}

#[derive(Clone, Debug)]
struct Package {
    name: String,
    /// Sample hosts compose the engine, so they may link any layer but own no library.
    sample: bool,
    dependencies: Vec<Dependency>,
}

/// Production and build dependencies of every package in the lock file, for all platforms.
type Closure = BTreeMap<String, BTreeSet<String>>;

fn owner_of(library: &str) -> Option<&'static str> {
    OWNED.iter().find_map(|(name, owner)| {
        let rest = library.strip_prefix(name)?;
        (rest.is_empty() || rest.starts_with(['-', '_'])).then_some(*owner)
    })
}

fn allowed_layers(package: &str) -> Option<&'static [&'static str]> {
    if package.starts_with("perigee-plugin-") {
        return Some(&["perigee-sdk", "perigee-types"]);
    }
    LAYERS
        .iter()
        .find_map(|(name, allowed)| (*name == package).then_some(*allowed))
}

fn direct_violations(packages: &[Package]) -> Vec<String> {
    let members: BTreeSet<&str> = packages.iter().map(|p| p.name.as_str()).collect();
    let mut found = Vec::new();
    for package in packages {
        let name = &package.name;
        let layers = allowed_layers(name);
        if layers.is_none() && !package.sample {
            found.push(format!("{name} is not in the layer table"));
            continue;
        }
        for dependency in &package.dependencies {
            let target = dependency.name.as_str();
            let edge = format!("{name} -> {target}");
            let ships = dependency.kind != Kind::Test;
            if let Some(platform) = &dependency.platform
                && name != FFI
                && !package.sample
            {
                found.push(format!("{edge} depends on the platform {platform}"));
            }
            if let Some(owner) = owner_of(target) {
                if name != owner {
                    found.push(format!("{edge}: only {owner} may use it"));
                }
            } else if members.contains(target) || target.starts_with("perigee-") {
                if ships && target == FAKES {
                    found.push(format!("{edge}: fakes are for tests"));
                } else if ships && layers.is_some_and(|allowed| !allowed.contains(&target)) {
                    found.push(format!("{edge} breaks the layers"));
                }
            } else if !AGREED.contains(&target) {
                found.push(format!("{edge} is not an agreed dependency"));
            }
        }
    }
    found
}

fn reachable(graph: &Closure, start: &str) -> BTreeSet<String> {
    let mut seen = BTreeSet::new();
    let mut next = vec![start.to_owned()];
    while let Some(name) = next.pop() {
        for dependency in graph.get(&name).into_iter().flatten() {
            if seen.insert(dependency.clone()) {
                next.push(dependency.clone());
            }
        }
    }
    seen
}

/// The layers that a package may use, and those that they may use in turn.
fn layers_below(package: &str) -> Option<BTreeSet<&'static str>> {
    let mut found = BTreeSet::new();
    let mut next = allowed_layers(package)?.to_vec();
    while let Some(layer) = next.pop() {
        if found.insert(layer) {
            next.extend(allowed_layers(layer).unwrap_or_default());
        }
    }
    Some(found)
}

/// Catches what a direct check can't see, such as a library that pulls in `mlua` by itself.
fn transitive_violations(packages: &[Package], graph: &Closure) -> Vec<String> {
    let mut found = Vec::new();
    for package in packages {
        let name = &package.name;
        let reached = reachable(graph, name);
        if name != FAKES && reached.contains(FAKES) {
            found.push(format!("{name} ships {FAKES}"));
        }
        let Some(allowed) = layers_below(name) else {
            continue;
        };
        for target in &reached {
            let expected = match owner_of(target) {
                Some(owner) => name == owner || reached.contains(owner),
                None if target.starts_with("perigee-") => allowed.contains(target.as_str()),
                None => true,
            };
            if !expected {
                found.push(format!("{name} reaches {target}"));
            }
        }
    }
    found
}

fn metadata() -> Value {
    let output = Command::new(env!("CARGO"))
        .args([
            "metadata",
            "--format-version=1",
            "--locked",
            "--offline",
            "--all-features",
        ])
        .current_dir(workspace())
        .output()
        .expect("run cargo metadata");
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    serde_json::from_slice(&output.stdout).expect("parse cargo metadata")
}

fn workspace() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn text(value: &Value) -> &str {
    value.as_str().expect("a string")
}

fn list(value: &Value) -> &[Value] {
    value.as_array().expect("an array")
}

fn is_member(metadata: &Value, package: &Value) -> bool {
    list(&metadata["workspace_members"]).contains(&package["id"])
}

fn packages(metadata: &Value) -> Vec<Package> {
    let samples = format!("{}/samples/", text(&metadata["workspace_root"]));
    list(&metadata["packages"])
        .iter()
        .filter(|package| is_member(metadata, package))
        .map(|package| Package {
            name: text(&package["name"]).to_owned(),
            sample: text(&package["manifest_path"]).starts_with(&samples),
            dependencies: list(&package["dependencies"])
                .iter()
                .map(|dependency| Dependency {
                    name: text(&dependency["name"]).to_owned(),
                    kind: match dependency["kind"].as_str() {
                        None => Kind::Production,
                        Some("build") => Kind::Build,
                        Some("dev") => Kind::Test,
                        Some(other) => panic!("unknown dependency kind {other}"),
                    },
                    platform: dependency["target"].as_str().map(str::to_owned),
                })
                .collect(),
        })
        .collect()
}

fn shipped_graph(metadata: &Value) -> Closure {
    let names: BTreeMap<&str, &str> = list(&metadata["packages"])
        .iter()
        .map(|package| (text(&package["id"]), text(&package["name"])))
        .collect();
    list(&metadata["resolve"]["nodes"])
        .iter()
        .map(|node| {
            let dependencies = list(&node["deps"])
                .iter()
                .filter(|dependency| {
                    list(&dependency["dep_kinds"])
                        .iter()
                        .any(|kind| kind["kind"].as_str() != Some("dev"))
                })
                .map(|dependency| names[text(&dependency["pkg"])].to_owned())
                .collect();
            (names[text(&node["id"])].to_owned(), dependencies)
        })
        .collect()
}

fn rust_files(directory: &Path, found: &mut Vec<PathBuf>) {
    for entry in std::fs::read_dir(directory).expect("read a source directory") {
        let path = entry.expect("read an entry").path();
        if path.is_dir() {
            rust_files(&path, found);
        } else if path.extension().is_some_and(|extension| extension == "rs") {
            found.push(path);
        }
    }
}

fn assert_clean(found: &[String]) {
    assert!(found.is_empty(), "\n{}\n", found.join("\n"));
}

#[test]
fn workspace_follows_the_layers() {
    let metadata = metadata();
    let packages = packages(&metadata);
    assert_clean(&direct_violations(&packages));
    assert_clean(&transitive_violations(&packages, &shipped_graph(&metadata)));
}

#[test]
fn every_layer_exists() {
    let metadata = metadata();
    let packages = packages(&metadata);
    for (name, _) in LAYERS {
        assert!(
            packages.iter().any(|package| package.name == *name),
            "{name} is missing"
        );
    }
}

#[test]
fn only_ffi_may_use_unsafe() {
    let metadata = metadata();
    let mut missing = Vec::new();
    for package in list(&metadata["packages"]) {
        if !is_member(&metadata, package) || package["name"] == FFI {
            continue;
        }
        // Every target is its own crate, so an attribute in lib.rs doesn't cover tests.
        for target in list(&package["targets"]) {
            let path = text(&target["src_path"]);
            let source = std::fs::read_to_string(path).expect("read a crate root");
            if !source.lines().any(|line| line == "#![forbid(unsafe_code)]") {
                missing.push(format!("{path} lacks #![forbid(unsafe_code)]"));
            }
        }
    }
    assert_clean(&missing);
}

#[test]
fn only_ffi_knows_the_platform() {
    let mut found = Vec::new();
    for (name, _) in LAYERS.iter().filter(|(name, _)| *name != FFI) {
        let mut files = Vec::new();
        rust_files(
            &workspace().join("crates").join(name).join("src"),
            &mut files,
        );
        assert!(!files.is_empty(), "{name} has no sources");
        for file in files {
            let source = std::fs::read_to_string(&file).expect("read a source file");
            if source.contains("target_os") {
                found.push(format!("{} branches on target_os", file.display()));
            }
        }
    }
    assert_clean(&found);
}

// The rules against violations that the workspace doesn't contain.

fn package(name: &str, dependencies: &[(&str, Kind)]) -> Package {
    Package {
        name: name.to_owned(),
        sample: false,
        dependencies: dependencies
            .iter()
            .map(|(name, kind)| Dependency {
                name: (*name).to_owned(),
                kind: *kind,
                platform: None,
            })
            .collect(),
    }
}

fn graph(edges: &[(&str, &[&str])]) -> Closure {
    edges
        .iter()
        .map(|(name, to)| {
            (
                (*name).to_owned(),
                to.iter().map(|name| (*name).to_owned()).collect(),
            )
        })
        .collect()
}

#[test]
fn forbidden_direct_edges_are_named() {
    let cases = [
        (
            "perigee-types",
            "perigee-ui",
            Kind::Production,
            "breaks the layers",
        ),
        (
            "perigee-ui",
            "perigee-layout",
            Kind::Build,
            "breaks the layers",
        ),
        (
            "perigee-builtins",
            "perigee-core",
            Kind::Production,
            "breaks the layers",
        ),
        (
            "perigee-plugin-ota",
            "perigee-core",
            Kind::Production,
            "breaks the layers",
        ),
        (
            "perigee-plugin-storage",
            "perigee-core",
            Kind::Production,
            "breaks the layers",
        ),
        (
            "perigee-plugin-http",
            "perigee-core",
            Kind::Production,
            "breaks the layers",
        ),
        (
            "perigee-plugin-websocket",
            "perigee-core",
            Kind::Production,
            "breaks the layers",
        ),
        (
            "perigee-plugin-crypto",
            "perigee-core",
            Kind::Production,
            "breaks the layers",
        ),
        (
            "perigee-plugin-util",
            "perigee-core",
            Kind::Production,
            "breaks the layers",
        ),
        (
            "perigee-plugin-table",
            "perigee-core",
            Kind::Production,
            "breaks the layers",
        ),
        (
            "perigee-plugin-html",
            "perigee-core",
            Kind::Production,
            "breaks the layers",
        ),
        (
            "perigee-plugin-documents",
            "perigee-core",
            Kind::Production,
            "breaks the layers",
        ),
        (
            "perigee-plugin-system",
            "perigee-core",
            Kind::Production,
            "breaks the layers",
        ),
        (
            "perigee-core",
            "mlua",
            Kind::Production,
            "only perigee-luau",
        ),
        ("perigee-core", "mlua-sys", Kind::Test, "only perigee-luau"),
        (
            "perigee-ui",
            "taffy",
            Kind::Production,
            "only perigee-layout",
        ),
        ("perigee-core", "boltffi", Kind::Build, "only perigee-ffi"),
        (
            "perigee-core",
            "perigee-test",
            Kind::Production,
            "fakes are for tests",
        ),
        (
            "perigee-core",
            "tokio",
            Kind::Production,
            "not an agreed dependency",
        ),
        (
            "todo-app",
            "serde",
            Kind::Production,
            "not in the layer table",
        ),
    ];
    for (name, target, kind, reason) in cases {
        let found = direct_violations(&[package(name, &[(target, kind)])]);
        assert_eq!(found.len(), 1, "{name} -> {target}: {found:?}");
        assert!(found[0].contains(reason), "{}", found[0]);
    }
}

#[test]
fn allowed_direct_edges_pass() {
    let packages = [
        package("perigee-luau", &[("mlua", Kind::Production)]),
        package("perigee-layout", &[("taffy", Kind::Production)]),
        package("perigee-ffi", &[("boltffi", Kind::Production)]),
        // Integration tests may link a real backend and the fakes.
        package(
            "perigee-core",
            &[
                ("perigee-luau", Kind::Test),
                ("perigee-test", Kind::Test),
                ("perigee-ui", Kind::Production),
            ],
        ),
    ];
    assert_clean(&direct_violations(&packages));
}

#[test]
fn platform_dependencies_belong_to_ffi() {
    let mut core = package("perigee-core", &[("tracing", Kind::Production)]);
    core.dependencies[0].platform = Some("cfg(unix)".to_owned());
    assert_eq!(direct_violations(std::slice::from_ref(&core)).len(), 1);
    core.name = FFI.to_owned();
    assert_clean(&direct_violations(&[core]));
}

#[test]
fn sample_bridge_links_layers_but_not_boltffi() {
    let mut bridge = package(
        "perigee-bridge",
        &[
            ("perigee-ffi", Kind::Production),
            ("perigee-luau", Kind::Production),
        ],
    );
    bridge.sample = true;
    assert_clean(&direct_violations(std::slice::from_ref(&bridge)));
    bridge.dependencies[0].name = "boltffi".to_owned();
    assert_eq!(direct_violations(&[bridge]).len(), 1);
}

#[test]
fn forbidden_transitive_edges_are_named() {
    let builtins = [package("perigee-builtins", &[])];
    let found = transitive_violations(
        &builtins,
        &graph(&[
            ("perigee-builtins", &["perigee-sdk"]),
            ("perigee-sdk", &["perigee-types", "perigee-core"]),
        ]),
    );
    assert_eq!(found, ["perigee-builtins reaches perigee-core"]);

    // A library that isn't ours can also smuggle in an owned one.
    let found = transitive_violations(
        &[package("perigee-vm", &[])],
        &graph(&[("perigee-vm", &["helper"]), ("helper", &["mlua"])]),
    );
    assert_eq!(found, ["perigee-vm reaches mlua"]);

    let found = transitive_violations(
        &[package("perigee-ffi", &[])],
        &graph(&[
            ("perigee-ffi", &["perigee-core"]),
            ("perigee-core", &["helper"]),
            ("helper", &["perigee-test"]),
        ]),
    );
    assert!(found.contains(&"perigee-ffi ships perigee-test".to_owned()));
}

#[test]
fn owned_libraries_may_arrive_through_their_owner() {
    let cli = [package("perigee-cli", &[])];
    let graph = graph(&[
        ("perigee-cli", &["perigee-luau"]),
        ("perigee-luau", &["mlua"]),
    ]);
    assert_clean(&transitive_violations(&cli, &graph));
}
