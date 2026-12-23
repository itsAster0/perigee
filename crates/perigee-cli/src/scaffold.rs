//! Scaffolds new Perigee apps (`perigee new` and `perigee init`).

#![forbid(unsafe_code)]

use std::fs;
use std::path::{Component, Path, PathBuf};

use serde_json::{Map, Value, json};

use crate::Result;
use crate::app;
use crate::emit::pretty;
use crate::outputs::Mode;

const NDK_VERSION: &str = "28.2.13676358";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Renderer {
    View,
    Compose,
}

impl Renderer {
    pub fn parse(raw: Option<&str>) -> Result<Self> {
        match raw.unwrap_or("view") {
            "view" => Ok(Self::View),
            "compose" => Ok(Self::Compose),
            other => Err(format!(
                "unknown renderer `{other}` (expected `view` or `compose`)"
            )),
        }
    }

    fn perigee_name(self) -> &'static str {
        match self {
            Self::View => "@perigee/view",
            Self::Compose => "@perigee/compose",
        }
    }

    fn android_module(self) -> &'static str {
        match self {
            Self::View => "perigee-view",
            Self::Compose => "perigee-compose",
        }
    }
}

pub struct NewOptions {
    pub name: String,
    pub dir: Option<PathBuf>,
    pub renderer: Option<String>,
    pub no_android: bool,
    pub no_ios: bool,
    pub perigee_root: Option<PathBuf>,
}

pub struct InitOptions {
    pub dir: Option<PathBuf>,
    pub name: Option<String>,
    pub renderer: Option<String>,
    pub no_android: bool,
    pub no_ios: bool,
    pub perigee_root: Option<PathBuf>,
}

struct AppNames {
    name: String,
    package_id: String,
    pascal: String,
    display_name: String,
    bundle_name: String,
}

pub fn new_app(opts: NewOptions) -> Result<()> {
    let names = validate_name(&opts.name)?;
    let target_dir = opts.dir.unwrap_or_else(|| PathBuf::from(&names.name));
    if target_dir.exists() {
        if !target_dir.is_dir() {
            return Err(format!(
                "{} already exists and is not a directory",
                target_dir.display()
            ));
        }
        let mut entries = fs::read_dir(&target_dir)
            .map_err(|error| format!("{}: {error}", target_dir.display()))?;
        if entries.next().is_some() {
            return Err(format!(
                "{} already exists and is not empty",
                target_dir.display()
            ));
        }
    }
    let renderer = Renderer::parse(opts.renderer.as_deref())?;
    scaffold(
        &target_dir,
        &names,
        renderer,
        !opts.no_android,
        !opts.no_ios,
        opts.perigee_root.as_deref(),
    )
}

pub fn init_app(opts: InitOptions) -> Result<()> {
    let target_dir = opts.dir.unwrap_or_else(|| PathBuf::from("."));
    if target_dir.exists() && !target_dir.is_dir() {
        return Err(format!(
            "{} already exists and is not a directory",
            target_dir.display()
        ));
    }
    if target_dir.join("perigee.json").exists() {
        return Err(format!(
            "{} already exists; refusing to overwrite",
            target_dir.join("perigee.json").display()
        ));
    }
    let raw_name = match opts.name {
        Some(name) => name,
        None => infer_name(&target_dir)?,
    };
    let names = validate_name(&raw_name)?;
    let renderer = Renderer::parse(opts.renderer.as_deref())?;
    scaffold(
        &target_dir,
        &names,
        renderer,
        !opts.no_android,
        !opts.no_ios,
        opts.perigee_root.as_deref(),
    )
}

fn infer_name(dir: &Path) -> Result<String> {
    let abs = resolve_path(dir)?;
    let base = abs
        .file_name()
        .and_then(|name| name.to_str())
        .ok_or_else(|| format!("cannot infer app name from {}", abs.display()))?;
    let mut sanitized = String::new();
    let mut last_dash = false;
    for ch in base.chars() {
        let lower = ch.to_ascii_lowercase();
        if lower.is_ascii_lowercase() || lower.is_ascii_digit() || lower == '_' {
            sanitized.push(lower);
            last_dash = false;
        } else if !last_dash && !sanitized.is_empty() {
            sanitized.push('-');
            last_dash = true;
        }
    }
    let trimmed = sanitized.trim_matches(['-', '_']);
    if trimmed.is_empty() {
        return Err(format!(
            "cannot infer a valid app name from `{base}`; pass --name"
        ));
    }
    if trimmed.as_bytes()[0].is_ascii_lowercase() {
        Ok(trimmed.to_owned())
    } else {
        Ok(format!("app-{trimmed}"))
    }
}

fn validate_name(name: &str) -> Result<AppNames> {
    if name.is_empty() {
        return Err("app name cannot be empty".to_owned());
    }
    let first = name.as_bytes()[0];
    if !first.is_ascii_lowercase() {
        return Err(format!(
            "invalid app name `{name}`: must start with an ASCII lowercase letter"
        ));
    }
    if !name
        .chars()
        .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-' || c == '_')
    {
        return Err(format!(
            "invalid app name `{name}`: use only ASCII lowercase letters, digits, `-`, or `_`"
        ));
    }
    let ident: String = name.chars().filter(|c| c.is_ascii_alphanumeric()).collect();
    let words: Vec<String> = name
        .split(['-', '_'])
        .filter(|part| !part.is_empty())
        .map(|part| {
            let mut chars = part.chars();
            match chars.next() {
                Some(first) => format!("{}{}", first.to_ascii_uppercase(), chars.as_str()),
                None => String::new(),
            }
        })
        .collect();
    let pascal = words.join("");
    let display_name = words.join(" ");
    Ok(AppNames {
        name: name.to_owned(),
        package_id: format!("dev.perigee.{ident}"),
        pascal,
        display_name,
        bundle_name: format!("{name}.bundle"),
    })
}

fn scaffold(
    target_dir: &Path,
    names: &AppNames,
    renderer: Renderer,
    include_android: bool,
    include_ios: bool,
    explicit_root: Option<&Path>,
) -> Result<()> {
    if !include_android && !include_ios {
        return Err("cannot disable both android and ios targets".to_owned());
    }

    fs::create_dir_all(target_dir).map_err(|error| format!("{}: {error}", target_dir.display()))?;
    let target_abs = resolve_path(target_dir)?;
    let perigee_root = resolve_perigee_root(&target_abs, explicit_root)?;
    let embedded_perigee = perigee_root != target_abs && perigee_root.starts_with(&target_abs);

    let rel_from_app = slash_path(&relative_path(&target_abs, &perigee_root));
    let rel_from_bridge = slash_path(&relative_path(&target_abs.join("bridge"), &perigee_root));
    let rel_from_ios = slash_path(&relative_path(&target_abs.join("ios"), &perigee_root));
    let rel_from_ios_bridge = slash_path(&relative_path(
        &target_abs.join("ios/BoltFFI"),
        &perigee_root,
    ));

    let mut created: Vec<String> = Vec::new();
    let mut write_file = |rel: &str, content: String| -> Result<()> {
        let full = target_abs.join(rel);
        if let Some(parent) = full.parent() {
            fs::create_dir_all(parent).map_err(|error| format!("{}: {error}", parent.display()))?;
        }
        fs::write(&full, content).map_err(|error| format!("{}: {error}", full.display()))?;
        created.push(rel.to_owned());
        Ok(())
    };

    write_file(
        "perigee.json",
        render_perigee_json(names, renderer, include_android, include_ios, &rel_from_app),
    )?;
    write_file("lua/pack.json", render_pack_json(names))?;
    write_file("lua/main.luau", render_main_luau(names))?;

    let kotlin_output = if include_android && embedded_perigee {
        "../android/boltffi/src/generated"
    } else {
        "../build/kotlin-bindings"
    };
    write_file(
        "bridge/Cargo.toml",
        render_bridge_cargo_toml(&rel_from_bridge),
    )?;
    write_file(
        "bridge/boltffi.toml",
        render_bridge_boltffi_toml(kotlin_output),
    )?;
    write_file("bridge/src/lib.rs", render_bridge_lib_rs(names))?;

    if include_android {
        let embedded_rel = embedded_perigee.then_some(rel_from_app.as_str());
        if let Some(rel) = embedded_rel {
            write_file("project.yaml", render_project_yaml(rel, renderer))?;
            write_file(
                "android/boltffi/module.yaml",
                render_android_boltffi_module_yaml(rel),
            )?;
            write_file("android/boltffi/.gitignore", "/src/generated/\n".to_owned())?;
        }
        write_file(
            "android/module.yaml",
            render_android_module_yaml(names, renderer, embedded_rel),
        )?;
        write_file(
            "android/proguard-rules.pro",
            render_android_proguard_rules(),
        )?;
        write_file(
            "android/src/AndroidManifest.xml",
            render_android_manifest(names, renderer),
        )?;
        write_file(
            "android/src/MainActivity.kt",
            render_android_main_activity(names, renderer),
        )?;
        write_file("android/src/Recovery.kt", render_android_recovery(names))?;
    }

    if include_ios {
        let bundle_rel_from_ios = if include_android {
            format!("../android/assets/{}", names.bundle_name)
        } else {
            format!("../build/{}", names.bundle_name)
        };
        write_file("ios/Info.plist", render_ios_info_plist(names))?;
        write_file(
            "ios/Sources/AppDelegate.swift",
            render_ios_app_delegate(names),
        )?;
        write_file(
            "ios/Sources/MainViewController.swift",
            render_ios_view_controller(names),
        )?;
        write_file("ios/Sources/RecoveryView.swift", render_ios_recovery_view())?;
        write_file(
            "ios/BoltFFI/Package.swift",
            render_ios_bridge_package(&join_rel(&rel_from_ios_bridge, "ios")),
        )?;
        write_file(
            "ios/BoltFFI/.gitignore",
            ".build/\n.swiftpm/\nPackage.resolved\n/Frameworks/\n/Sources/PerigeeBridge/\n"
                .to_owned(),
        )?;
        write_file(
            "ios/BoltFFI/FFI/include/module.modulemap",
            "module PerigeeBridgeFFI {\n    header \"ffi.h\"\n    export *\n}\n".to_owned(),
        )?;
        write_file(
            "ios/BoltFFI/FFI/include/ffi.h",
            "#pragma once\n#include <perigee-bridge/perigee-bridge.h>\n".to_owned(),
        )?;
        write_file(
            "ios/BoltFFI/FFI/discovery.c",
            "#include \"include/ffi.h\"\n".to_owned(),
        )?;
        let pbxproj_rel = format!("ios/{}.xcodeproj/project.pbxproj", names.pascal);
        write_file(
            &pbxproj_rel,
            render_ios_pbxproj(names, &rel_from_ios, &bundle_rel_from_ios),
        )?;
        let adapter = "ios/BoltFFI/Sources/PerigeeBoltFFI/BoltFfiEngine.swift";
        link_shared_file(
            &perigee_root.join("ios/Sources/PerigeeBoltFFI/BoltFfiEngine.swift"),
            &target_abs.join(adapter),
        )?;
        created.push(adapter.to_owned());
    }

    if include_android && embedded_perigee {
        let adapter = "android/boltffi/src/BoltFfiEngine.kt";
        link_shared_file(
            &perigee_root.join("android/perigee-boltffi/src/BoltFfiEngine.kt"),
            &target_abs.join(adapter),
        )?;
        created.push(adapter.to_owned());
    }

    let generated = if perigee_root
        .join("crates/perigee-builtins/plugin.json")
        .exists()
    {
        app::generate(&target_abs, None, Mode::Write)?;
        created.push(".perigee/".to_owned());
        created.push("lua/.luaurc".to_owned());
        if include_android {
            let registration = "android/src/Plugins.kt";
            link_shared_file(
                &target_abs.join(".perigee/android/Plugins.kt"),
                &target_abs.join(registration),
            )?;
            created.push(registration.to_owned());
        }
        true
    } else {
        false
    };

    println!(
        "Created Perigee app `{}` in {}",
        names.name,
        target_dir.display()
    );
    for file in &created {
        println!("  {file}");
    }
    if !generated {
        println!(
            "Note: perigee-builtins not found under {}; run `perigee generate --app {}` once configured.",
            perigee_root.display(),
            target_dir.display()
        );
    }
    println!("\nNext steps:");
    println!("  perigee check {}/lua", target_dir.display());
    println!("  perigee build {}", target_dir.display());
    if include_android {
        println!("  perigee run android {}", target_dir.display());
    }
    if include_ios {
        println!("  perigee run ios {}", target_dir.display());
    }
    Ok(())
}

/// Makes a framework source visible inside the app's Swift package, which can't reach outside its
/// own folder. A link keeps one copy of the source.
fn link_shared_file(source: &Path, link: &Path) -> Result<()> {
    let describe = |error: std::io::Error| format!("{}: {error}", link.display());
    let folder = link
        .parent()
        .ok_or_else(|| format!("{}: no parent folder", link.display()))?;
    fs::create_dir_all(folder).map_err(describe)?;
    if fs::symlink_metadata(link).is_ok() {
        fs::remove_file(link).map_err(describe)?;
    }
    #[cfg(unix)]
    std::os::unix::fs::symlink(relative_path(folder, source), link).map_err(describe)?;
    #[cfg(not(unix))]
    fs::copy(source, link).map_err(describe)?;
    Ok(())
}

fn resolve_perigee_root(target_abs: &Path, explicit: Option<&Path>) -> Result<PathBuf> {
    if let Some(root) = explicit {
        return resolve_path(root);
    }
    if let Some(found) = find_perigee_root(target_abs) {
        return Ok(found);
    }
    if let Ok(cwd) = std::env::current_dir()
        && let Some(found) = find_perigee_root(&cwd)
    {
        return Ok(found);
    }
    let manifest_root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..");
    resolve_path(&manifest_root)
}

fn find_perigee_root(start: &Path) -> Option<PathBuf> {
    let abs = resolve_path(start).ok()?;
    for ancestor in abs.ancestors() {
        if ancestor
            .join("crates/perigee-builtins/plugin.json")
            .exists()
        {
            return Some(ancestor.to_path_buf());
        }
    }
    None
}

/// Resolves a path to an absolute canonical path even if its leaf directories do not exist yet.
fn resolve_path(path: &Path) -> Result<PathBuf> {
    let abs = std::path::absolute(path).map_err(|error| format!("{}: {error}", path.display()))?;
    if abs.exists() {
        return abs
            .canonicalize()
            .map_err(|error| format!("{}: {error}", abs.display()));
    }
    let mut missing = Vec::new();
    let mut cursor = abs.as_path();
    while !cursor.exists() {
        let Some(name) = cursor.file_name() else {
            return Ok(abs);
        };
        missing.push(name.to_os_string());
        let Some(parent) = cursor.parent() else {
            return Ok(abs);
        };
        cursor = parent;
    }
    let mut resolved = cursor
        .canonicalize()
        .map_err(|error| format!("{}: {error}", cursor.display()))?;
    for part in missing.into_iter().rev() {
        resolved.push(part);
    }
    Ok(resolved)
}

fn relative_path(from: &Path, to: &Path) -> PathBuf {
    let from_parts: Vec<Component<'_>> = from.components().collect();
    let to_parts: Vec<Component<'_>> = to.components().collect();
    let mut common = 0;
    while common < from_parts.len()
        && common < to_parts.len()
        && from_parts[common] == to_parts[common]
    {
        common += 1;
    }
    if common == 0 {
        return to.to_path_buf();
    }
    let mut rel = PathBuf::new();
    for _ in common..from_parts.len() {
        rel.push("..");
    }
    for part in &to_parts[common..] {
        rel.push(part.as_os_str());
    }
    if rel.as_os_str().is_empty() {
        PathBuf::from(".")
    } else {
        rel
    }
}

fn slash_path(path: &Path) -> String {
    let joined = path
        .iter()
        .filter_map(|part| part.to_str())
        .collect::<Vec<_>>()
        .join("/");
    if joined.is_empty() {
        ".".to_owned()
    } else {
        joined
    }
}

fn join_rel(base: &str, suffix: &str) -> String {
    if base == "." {
        suffix.to_owned()
    } else {
        format!("{base}/{suffix}")
    }
}

fn render_perigee_json(
    names: &AppNames,
    renderer: Renderer,
    include_android: bool,
    include_ios: bool,
    rel_from_app: &str,
) -> String {
    let mut targets = Map::new();
    if include_android {
        targets.insert(
            "android".to_owned(),
            json!({ "renderer": renderer.perigee_name() }),
        );
    }
    if include_ios {
        targets.insert("ios".to_owned(), json!({ "renderer": "@perigee/uikit" }));
    }
    let builtins = join_rel(rel_from_app, "crates/perigee-builtins");
    let doc = json!({
        "id": names.name,
        "targets": Value::Object(targets),
        "packs": ["lua"],
        "plugins": [builtins],
    });
    pretty(&doc)
}

fn render_pack_json(names: &AppNames) -> String {
    let doc = json!({
        "id": names.name,
        "version": "0.1",
        "entry": "main.luau",
        "components": [
            "@perigee/view",
            "@perigee/text",
            "@perigee/button",
            "@perigee/scroll",
        ],
    });
    pretty(&doc)
}

fn render_main_luau(names: &AppNames) -> String {
    format!(
        r#"--!strict

local ui = require("@perigee/std")

local function App(): ui.Node
	local count, setCount = ui.signal(0)

	return ui.View({{
		style = {{ grow = 1, padding = ui.md, gap = ui.md, background = ui.surface.fill }},
		ui.Text({{
			text = "{display_name}",
			role = "title",
			a11y = {{ role = "heading" }},
		}}),
		ui.Scroll({{
			style = {{ grow = 1, basis = 0, gap = ui.md }},
			ui.Text({{
				text = function()
					return `Count: {{count()}}`
				end,
				role = "title",
			}}),
			ui.View({{
				style = {{ direction = "row", gap = ui.sm, align = "center" }},
				ui.Button({{
					label = "Increment",
					variant = "filled",
					style = {{ min_height = 48 }},
					on_press = function()
						setCount(count() + 1)
					end,
				}}),
				ui.Button({{
					label = "Reset",
					variant = "outlined",
					style = {{ min_height = 48 }},
					on_press = function()
						setCount(0)
					end,
				}}),
			}}),
		}}),
	}})
end

return App
"#,
        display_name = names.display_name,
    )
}

fn render_bridge_cargo_toml(rel_from_bridge: &str) -> String {
    let builtins = join_rel(rel_from_bridge, "crates/perigee-builtins");
    let core = join_rel(rel_from_bridge, "crates/perigee-core");
    let ffi = join_rel(rel_from_bridge, "crates/perigee-ffi");
    let luau = join_rel(rel_from_bridge, "crates/perigee-luau");
    let luau0 = join_rel(rel_from_bridge, "vendor/luau0-src");
    format!(
        r#"[workspace]

[package]
name = "perigee-bridge"
version = "0.1.0"
edition = "2024"
publish = false

[lib]
crate-type = ["cdylib", "staticlib", "rlib"]

[dependencies]
perigee-builtins = {{ path = "{builtins}" }}
perigee-core = {{ path = "{core}" }}
perigee-ffi = {{ path = "{ffi}" }}
perigee-luau = {{ path = "{luau}" }}

[profile.release]
opt-level = 3
lto = "thin"
codegen-units = 16
panic = "unwind"
debug = 1

[patch.crates-io]
luau0-src = {{ path = "{luau0}" }}
"#
    )
}

fn render_bridge_boltffi_toml(kotlin_output: &str) -> String {
    format!(
        r#"[package]
name = "perigee-bridge"
crate = "perigee-bridge"

[targets.apple]
enabled = true
output = "../build/apple"
deployment_target = "17.0"
include_macos = false
ios_architectures = []
simulator_architectures = ["arm64"]

[targets.apple.swift]
module_name = "PerigeeBridge"
ffi_module_name = "PerigeeBridgeFFI"
output = "../ios/BoltFFI/Sources/PerigeeBridge"
tools_version = "5.10"
error_style = "throwing"

[targets.apple.xcframework]
output = "../ios/BoltFFI/Frameworks"
name = "PerigeeBridge"

[targets.apple.spm]
layout = "split"
skip_package_swift = true

[targets.android]
output = "../build/android"
min_sdk = 28
ndk_version = "{NDK_VERSION}"
architectures = ["arm64"]

[targets.android.kotlin]
package = "dev.perigee.boltffi.generated"
output = "{kotlin_output}"
library_name = "perigee_bridge"
desktop_loader = "none"

[targets.android.pack]
output = "../android/jniLibs"

[targets.android.link]
export_c_symbols = false
extra_args = ["-Wl,--build-id=sha1", "-Wl,-z,defs", "-lc++_static", "-lc++abi"]

[targets.android.debug_symbols]
enabled = true
output = "../build/symbols"
"#
    )
}

fn render_bridge_lib_rs(names: &AppNames) -> String {
    format!(
        r#"//! Native bridge crate for {display_name}.

#![forbid(unsafe_code)]

extern crate perigee_ffi as boltffi;

perigee_ffi::scaffolding!();

use std::sync::Arc;

use perigee_builtins::{{BundledAssets, Components}};
use perigee_core::{{Admission, EngineBuilder, EngineConfig, Limits}};
use perigee_ffi::{{
    Callbacks, PerigeeEngine, PerigeeError, PerigeeErrorCode, PerigeeHost, PerigeeHostConfig,
    PerigeeRenderer, PerigeeSink, PerigeeTextPort, export, guard, platform,
}};
use perigee_luau::LuauFactory;

/// Starts the Perigee engine with the bundled Luau pack.
#[export]
pub fn perigee_engine(
    renderer: PerigeeRenderer,
    bundle: Vec<u8>,
    debug: bool,
    host_config: PerigeeHostConfig,
    text: Arc<dyn PerigeeTextPort>,
    sink: Arc<dyn PerigeeSink>,
    host: Arc<dyn PerigeeHost>,
) -> Result<PerigeeEngine, PerigeeError> {{
    guard(|| {{
        host_config.apply_host_defaults();
        let admission = Admission::new(Limits::default())
            .map_err(|error| PerigeeError::new(PerigeeErrorCode::Invalid, &error))?;
        let builder = EngineBuilder::new(EngineConfig {{
            admission,
            platform: platform(),
            renderer: Some(renderer.into()),
            debug,
        }})
        .vm_factory(LuauFactory::new().cache_dir(host_config.cache_dir.clone()))
        .plugin(Components)
        .plugin(BundledAssets::new(bundle))
        .provider(BundledAssets::PROVIDER);
        PerigeeEngine::start_with_host_config(builder, Callbacks {{ text, sink, host }}, &host_config)
    }})
}}
"#,
        display_name = names.display_name,
    )
}

fn render_project_yaml(rel_from_app: &str, renderer: Renderer) -> String {
    let renderer_module = renderer.android_module();
    format!(
        r#"modules:
  - {rel_from_app}/android/perigee-api
  - {rel_from_app}/android/{renderer_module}
  - android/boltffi
  - android
"#
    )
}

fn render_android_boltffi_module_yaml(rel_from_app: &str) -> String {
    format!(
        r#"product:
  type: kmp/lib
  platforms: [android]

settings:
  android:
    namespace: dev.perigee.boltffi
    minSdk: 28
  kotlin:
    allWarningsAsErrors: true
  jvm:
    jdk:
      version: 26

dependencies:
  - //{rel_from_app}/android/perigee-api: exported
"#
    )
}

fn render_android_module_yaml(
    names: &AppNames,
    renderer: Renderer,
    embedded_perigee: Option<&str>,
) -> String {
    let (boltffi_dep, renderer_dep) = match embedded_perigee {
        Some(rel) => (
            "//android/boltffi".to_owned(),
            format!("//{rel}/android/{}", renderer.android_module()),
        ),
        None => (
            "//android/perigee-boltffi".to_owned(),
            format!("//android/{}", renderer.android_module()),
        ),
    };
    match renderer {
        Renderer::View => format!(
            r#"product: android/app

settings:
  android:
    applicationId: {pkg}
    namespace: {pkg}
    minSdk: 28
    abiFilters: [arm64-v8a]
  compose:
    enabled: false
  kotlin:
    allWarningsAsErrors: true
  jvm:
    jdk:
      version: 26

dependencies:
  - {boltffi_dep}
  - {renderer_dep}
"#,
            pkg = names.package_id,
        ),
        Renderer::Compose => format!(
            r#"product: android/app

settings:
  android:
    applicationId: {pkg}
    namespace: {pkg}
    minSdk: 28
    abiFilters: [arm64-v8a]
  compose:
    enabled: true
  kotlin:
    allWarningsAsErrors: true
  jvm:
    jdk:
      version: 26

dependencies:
  - {boltffi_dep}
  - {renderer_dep}
  - androidx.activity:activity-compose:1.13.0
"#,
            pkg = names.package_id,
        ),
    }
}

fn render_android_proguard_rules() -> String {
    r#"# JNI looks these up by name. Native methods are covered by the Android default rules.
-keep class dev.perigee.boltffi.generated.*Callbacks { public static <methods>; }
-keep class dev.perigee.boltffi.generated.BoltFfiErrorBufferException { <init>(byte[]); }
"#
    .to_owned()
}

fn render_android_manifest(names: &AppNames, renderer: Renderer) -> String {
    let theme = match renderer {
        Renderer::View => "@android:style/Theme.DeviceDefault.Light.NoActionBar",
        Renderer::Compose => "@android:style/Theme.Material.Light.NoActionBar",
    };
    let file_provider = match renderer {
        Renderer::View => format!(
            r#"
        <provider
            android:name="dev.perigee.view.PerigeeFileProvider"
            android:authorities="{pkg}.perigee.files"
            android:exported="false"
            android:grantUriPermissions="true" />"#,
            pkg = names.package_id
        ),
        Renderer::Compose => String::new(),
    };
    format!(
        r#"<?xml version="1.0" encoding="utf-8"?>
<manifest xmlns:android="http://schemas.android.com/apk/res/android">
    <queries>
        <intent>
            <action android:name="android.intent.action.VIEW" />
            <data android:mimeType="*/*" />
        </intent>
    </queries>
    <application
        android:label="{display_name}"
        android:theme="{theme}">
        <activity
            android:name="{pkg}.MainActivity"
            android:exported="true"
            android:launchMode="singleTop">
            <intent-filter>
                <action android:name="android.intent.action.MAIN" />
                <category android:name="android.intent.category.LAUNCHER" />
            </intent-filter>
        </activity>{file_provider}
    </application>
</manifest>
"#,
        display_name = names.display_name,
        theme = theme,
        pkg = names.package_id,
        file_provider = file_provider,
    )
}

fn render_android_main_activity(names: &AppNames, renderer: Renderer) -> String {
    match renderer {
        Renderer::View => format!(
            r#"package {pkg}

import android.app.Activity
import android.content.pm.ApplicationInfo
import android.os.Bundle
import android.os.Handler
import android.os.Looper
import android.util.Log
import android.view.View
import dev.perigee.api.DevReloadClient
import dev.perigee.api.HostConfig
import dev.perigee.api.MountEventKind
import dev.perigee.api.PerigeeEngine
import dev.perigee.api.PerigeeException
import dev.perigee.boltffi.BoltFfiEngine
import dev.perigee.app.plugins
import dev.perigee.builtins.generated.ButtonProps
import dev.perigee.view.PerigeeViewHost
import dev.perigee.view.PerigeeViewSurface
import dev.perigee.view.ViewBuiltinsPlugin
import dev.perigee.view.ViewPalette
import dev.perigee.view.ViewPlatformRegistry
import dev.perigee.view.ViewTextPort
import kotlin.concurrent.thread

private const val TAG = "{pascal}"
private const val BUNDLE_ASSET = "{bundle_name}"
private const val CONFIRM_INTERVAL_MS = 100L

class MainActivity : Activity() {{
    private val main = Handler(Looper.getMainLooper())
    private var surface: PerigeeViewSurface? = null
    private var engine: PerigeeEngine? = null
    private var host: PerigeeViewHost? = null
    private var devClient: DevReloadClient? = null

    /** Increases with every start and stop, so that a late start can't replace a newer one. */
    private var run = 0

    /** The problem the last retry was for. If it returns, another retry won't help. */
    private var retriedCode: String? = null

    override fun onCreate(savedInstanceState: Bundle?) {{
        super.onCreate(savedInstanceState)
        window.decorView.setBackgroundColor(ViewPalette.fromContext(this).surface)
        start()
    }}

    private fun start() {{
        val mine = ++run
        val shown = PerigeeViewSurface(this)
        surface = shown
        setContentView(shown)

        val appContext = applicationContext
        val isDebuggable = (applicationInfo.flags and ApplicationInfo.FLAG_DEBUGGABLE) != 0
        val devUrl = if (isDebuggable) intent?.getStringExtra("perigee_dev_url")?.trim() else null
        thread(name = "perigee-start") {{
            val result = runCatching {{
                val registry = ViewPlatformRegistry(
                    plugins(),
                    design = ViewBuiltinsPlugin.DESIGN,
                )
                val textPort = ViewTextPort(appContext)
                val bundle = appContext.assets.open(BUNDLE_ASSET).use {{ it.readBytes() }}
                val hostConfig = HostConfig(
                    dataDir = appContext.filesDir.absolutePath,
                    cacheDir = appContext.cacheDir.absolutePath,
                )
                val started = BoltFfiEngine(
                    textPort,
                    registry.controls,
                    registry.design,
                    registry.overrides,
                    bundle = bundle,
                    debug = isDebuggable,
                    hostConfig = hostConfig,
                )
                val initialHash = runCatching {{ started.loadBundle() }}.onFailure {{ started.close() }}.getOrThrow()
                Pair(Triple(started, textPort, registry), initialHash)
            }}
            main.post {{
                if (mine != run) {{
                    result.onSuccess {{ (triple) -> triple.first.close() }}
                    return@post
                }}
                val (triple, initialHash) = result.getOrElse {{ error ->
                    val code = (error as? PerigeeException)?.code?.name?.lowercase() ?: "start"
                    setContentView(recovery(code, "$error"))
                    return@post
                }}
                val (started, textPort, registry) = triple
                engine = started
                val createdHost = PerigeeViewHost(
                    engine = started,
                    textPort = textPort,
                    registry = registry,
                    surface = 1,
                    onEvent = {{ event -> if (event.kind == MountEventKind.Healthy) retriedCode = null }},
                )
                host = createdHost
                shown.bind(createdHost) {{ problem -> recovery(problem.code, problem.message) }}
                confirmWhenUsable(createdHost)
                if (!devUrl.isNullOrEmpty()) {{
                    devClient = DevReloadClient.fromUrl(devUrl, started, initialHash = initialHash)?.also {{ it.start() }}
                }}
            }}
        }}
    }}

    /** What usable means is up to the app. Here somebody can press a button. */
    private fun confirmWhenUsable(shown: PerigeeViewHost) {{
        val failed = shown.problem != null && shown.mount == null
        if (host !== shown || failed) return
        if (shown.problem == null && shown.presented > 0L && shown.shows {{ it is ButtonProps }}) {{
            shown.confirmHealthy()
        }} else {{
            main.postDelayed({{ confirmWhenUsable(shown) }}, CONFIRM_INTERVAL_MS)
        }}
    }}

    private fun stop() {{
        run++
        devClient?.close()
        devClient = null
        surface?.unbind()
        surface = null
        host?.dispose()
        host = null
        engine?.close()
        engine = null
    }}

    private fun recovery(code: String, message: String): View {{
        Log.w(TAG, "surface problem [$code]: $message")
        val retry = {{
            retriedCode = code
            stop()
            start()
        }}
        return recoveryView(this, code, retry.takeIf {{ retriedCode != code }})
    }}

    override fun onDestroy() {{
        stop()
        super.onDestroy()
    }}
}}
"#,
            pkg = names.package_id,
            pascal = names.pascal,
            bundle_name = names.bundle_name,
        ),
        Renderer::Compose => format!(
            r#"package {pkg}

import android.content.pm.ApplicationInfo
import android.os.Bundle
import android.os.Handler
import android.os.Looper
import android.util.Log
import androidx.activity.ComponentActivity
import androidx.activity.compose.setContent
import androidx.activity.enableEdgeToEdge
import androidx.compose.foundation.background
import androidx.compose.foundation.isSystemInDarkTheme
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.darkColorScheme
import androidx.compose.material3.lightColorScheme
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import androidx.compose.runtime.snapshotFlow
import androidx.compose.ui.Modifier
import dev.perigee.api.DevReloadClient
import dev.perigee.api.HostConfig
import dev.perigee.api.MountEventKind
import dev.perigee.api.PerigeeEngine
import dev.perigee.api.PerigeeException
import dev.perigee.boltffi.BoltFfiEngine
import dev.perigee.builtins.BuiltinsPlatformPlugin
import dev.perigee.app.plugins
import dev.perigee.builtins.generated.ButtonProps
import dev.perigee.compose.ComposeTextPort
import dev.perigee.compose.PerigeeSurface
import dev.perigee.compose.PlatformRegistry
import dev.perigee.compose.SurfaceHost
import kotlin.concurrent.thread
import kotlinx.coroutines.flow.first

private const val TAG = "{pascal}"
private const val BUNDLE_ASSET = "{bundle_name}"

class MainActivity : ComponentActivity() {{
    private val main = Handler(Looper.getMainLooper())
    private var engine: PerigeeEngine? = null
    private var host by mutableStateOf<SurfaceHost?>(null)
    private var devClient: DevReloadClient? = null

    /** Increases with every start and stop, so that a late start can't replace a newer one. */
    private var run = 0

    /** The problem the last retry was for. If it returns, another retry won't help. */
    private var retriedCode: String? = null

    override fun onCreate(savedInstanceState: Bundle?) {{
        super.onCreate(savedInstanceState)
        enableEdgeToEdge()
        start()
    }}

    private fun start() {{
        val mine = ++run
        showSurface()

        val appContext = applicationContext
        val isDebuggable = (applicationInfo.flags and ApplicationInfo.FLAG_DEBUGGABLE) != 0
        val devUrl = if (isDebuggable) intent?.getStringExtra("perigee_dev_url")?.trim() else null
        thread(name = "perigee-start") {{
            val result = runCatching {{
                val registry = PlatformRegistry(
                    plugins(),
                    design = BuiltinsPlatformPlugin.DESIGN,
                )
                val textPort = ComposeTextPort(appContext)
                val bundle = appContext.assets.open(BUNDLE_ASSET).use {{ it.readBytes() }}
                val hostConfig = HostConfig(
                    dataDir = appContext.filesDir.absolutePath,
                    cacheDir = appContext.cacheDir.absolutePath,
                )
                val started = BoltFfiEngine(
                    textPort,
                    registry.controls,
                    registry.design,
                    registry.overrides,
                    bundle = bundle,
                    debug = isDebuggable,
                    hostConfig = hostConfig,
                )
                val initialHash = runCatching {{ started.loadBundle() }}.onFailure {{ started.close() }}.getOrThrow()
                Pair(Triple(started, textPort, registry), initialHash)
            }}
            main.post {{
                if (mine != run) {{
                    result.onSuccess {{ (triple) -> triple.first.close() }}
                    return@post
                }}
                val (triple, initialHash) = result.getOrElse {{ error ->
                    val code = (error as? PerigeeException)?.code?.name?.lowercase() ?: "start"
                    showRecovery(code, "$error")
                    return@post
                }}
                val (started, textPort, registry) = triple
                engine = started
                host = SurfaceHost(
                    started,
                    textPort,
                    registry,
                    onEvent = {{ event -> if (event.kind == MountEventKind.Healthy) retriedCode = null }},
                )
                if (!devUrl.isNullOrEmpty()) {{
                    devClient = DevReloadClient.fromUrl(devUrl, started, initialHash = initialHash)?.also {{ it.start() }}
                }}
            }}
        }}
    }}

    private fun showSurface() = setContent {{
        MaterialTheme(if (isSystemInDarkTheme()) darkColorScheme() else lightColorScheme()) {{
            Box(Modifier.fillMaxSize().background(MaterialTheme.colorScheme.surface)) {{
                host?.let {{ shown ->
                    PerigeeSurface(shown, Modifier.fillMaxSize()) {{ problem ->
                        LaunchedEffect(problem) {{ showRecovery(problem.code, problem.message) }}
                    }}
                    LaunchedEffect(shown) {{ confirmWhenUsable(shown) }}
                }}
            }}
        }}
    }}

    /** What usable means is up to the app. Here somebody can press a button. */
    private suspend fun confirmWhenUsable(shown: SurfaceHost) {{
        snapshotFlow {{ shown.presented > 0L && shown.shows {{ it is ButtonProps }} }}.first {{ it }}
        shown.confirmHealthy()
    }}

    private fun showRecovery(code: String, message: String) {{
        Log.w(TAG, "surface problem [$code]: $message")
        val retry = {{
            retriedCode = code
            stop()
            start()
        }}
        setContentView(recoveryView(this, code, retry.takeIf {{ retriedCode != code }}))
    }}

    private fun stop() {{
        run++
        devClient?.close()
        devClient = null
        host?.dispose()
        host = null
        engine?.close()
        engine = null
    }}

    override fun onDestroy() {{
        stop()
        super.onDestroy()
    }}
}}
"#,
            pkg = names.package_id,
            pascal = names.pascal,
            bundle_name = names.bundle_name,
        ),
    }
}

fn render_android_recovery(names: &AppNames) -> String {
    format!(
        r#"package {pkg}

import android.app.Activity
import android.view.Gravity
import android.view.View
import android.widget.Button
import android.widget.LinearLayout
import android.widget.TextView

/**
 * What the app shows when it has no screen. It uses nothing but the platform, so it works without
 * the engine, its plugins and its theme.
 */
fun recoveryView(activity: Activity, code: String, retry: (() -> Unit)?): View = LinearLayout(activity).apply {{
    orientation = LinearLayout.VERTICAL
    gravity = Gravity.CENTER
    val space = (24 * resources.displayMetrics.density).toInt()
    setPadding(space, space, space, space)
    addView(
        TextView(activity).apply {{
            text = "This screen can't be shown right now."
            textSize = 18f
            gravity = Gravity.CENTER
            isAccessibilityHeading = true
        }},
    )
    addView(TextView(activity).apply {{ text = "Code: $code"; gravity = Gravity.CENTER }})
    if (retry != null) addView(Button(activity).apply {{ text = "Try again"; setOnClickListener {{ retry() }} }})
    addView(Button(activity).apply {{ text = "Close"; setOnClickListener {{ activity.finish() }} }})
}}
"#,
        pkg = names.package_id,
    )
}

fn render_ios_info_plist(names: &AppNames) -> String {
    format!(
        r#"<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
	<key>CFBundleDevelopmentRegion</key>
	<string>en</string>
	<key>CFBundleDisplayName</key>
	<string>{display_name}</string>
	<key>CFBundleExecutable</key>
	<string>$(EXECUTABLE_NAME)</string>
	<key>CFBundleIdentifier</key>
	<string>{pkg}.ios</string>
	<key>CFBundleInfoDictionaryVersion</key>
	<string>6.0</string>
	<key>CFBundleName</key>
	<string>{pascal}</string>
	<key>CFBundlePackageType</key>
	<string>APPL</string>
	<key>CFBundleShortVersionString</key>
	<string>0.1</string>
	<key>CFBundleVersion</key>
	<string>1</string>
	<key>UIApplicationSceneManifest</key>
	<dict>
		<key>UIApplicationSupportsMultipleScenes</key>
		<false/>
		<key>UISceneConfigurations</key>
		<dict>
			<key>UIWindowSceneSessionRoleApplication</key>
			<array>
				<dict>
					<key>UISceneConfigurationName</key>
					<string>Default Configuration</string>
					<key>UISceneDelegateClassName</key>
					<string>$(PRODUCT_MODULE_NAME).SceneDelegate</string>
				</dict>
			</array>
		</dict>
	</dict>
	<key>UILaunchScreen</key>
	<dict/>
	<key>UISupportedInterfaceOrientations</key>
	<array>
		<string>UIInterfaceOrientationPortrait</string>
		<string>UIInterfaceOrientationLandscapeLeft</string>
		<string>UIInterfaceOrientationLandscapeRight</string>
	</array>
</dict>
</plist>
"#,
        display_name = names.display_name,
        pkg = names.package_id,
        pascal = names.pascal,
    )
}

fn render_ios_app_delegate(_names: &AppNames) -> String {
    r#"import UIKit

@main
final class AppDelegate: UIResponder, UIApplicationDelegate {
    func application(
        _ application: UIApplication,
        configurationForConnecting connectingSceneSession: UISceneSession,
        options: UIScene.ConnectionOptions
    ) -> UISceneConfiguration {
        let config = UISceneConfiguration(name: "Default Configuration", sessionRole: connectingSceneSession.role)
        config.delegateClass = SceneDelegate.self
        return config
    }
}

final class SceneDelegate: UIResponder, UIWindowSceneDelegate {
    var window: UIWindow?

    func scene(
        _ scene: UIScene,
        willConnectTo session: UISceneSession,
        options connectionOptions: UIScene.ConnectionOptions
    ) {
        guard let windowScene = scene as? UIWindowScene else { return }
        let window = UIWindow(windowScene: windowScene)
        let nav = UINavigationController(rootViewController: MainViewController())
        window.rootViewController = nav
        window.makeKeyAndVisible()
        self.window = window
    }
}
"#
    .to_owned()
}

fn render_ios_view_controller(names: &AppNames) -> String {
    format!(
        r#"import Foundation
import PerigeeAPI
import PerigeeBoltFFI
import PerigeeUIKit
import UIKit

private struct MissingBundle: Error {{}}

final class MainViewController: UIViewController {{
    private let surfaceContainer = UIView()
    private let statusLabel = UILabel()
    private var recoveryView: RecoveryView?
    private var engine: BoltFfiEngine?
    private var host: SurfaceHost?
    private var textPort: TextKit2Port?
    #if DEBUG
    private var devClient: DevReloadClient?
    #endif
    private var themeRevision: Int32 = 1
    private var metricsGeneration: Int32 = 1
    /// Increases with every start and stop, so that a late start can't replace a newer one.
    private var run = 0
    /// The problem the last retry was for. If it returns, another retry won't help.
    private var retriedCode: String?

    override func viewDidLoad() {{
        super.viewDidLoad()
        title = "{display_name}"
        view.backgroundColor = .systemBackground

        surfaceContainer.translatesAutoresizingMaskIntoConstraints = false
        view.addSubview(surfaceContainer)
        NSLayoutConstraint.activate([
            surfaceContainer.leadingAnchor.constraint(equalTo: view.safeAreaLayoutGuide.leadingAnchor),
            surfaceContainer.trailingAnchor.constraint(equalTo: view.safeAreaLayoutGuide.trailingAnchor),
            surfaceContainer.topAnchor.constraint(equalTo: view.safeAreaLayoutGuide.topAnchor),
            surfaceContainer.bottomAnchor.constraint(equalTo: view.bottomAnchor),
        ])

        statusLabel.text = "Starting…"
        statusLabel.textColor = .secondaryLabel
        statusLabel.translatesAutoresizingMaskIntoConstraints = false
        view.addSubview(statusLabel)
        NSLayoutConstraint.activate([
            statusLabel.centerXAnchor.constraint(equalTo: view.centerXAnchor),
            statusLabel.centerYAnchor.constraint(equalTo: view.centerYAnchor),
        ])

        registerForTraitChanges(
            [UITraitUserInterfaceStyle.self, UITraitAccessibilityContrast.self]
        ) {{ (self: Self, _) in
            self.paletteChanged()
        }}
        registerForTraitChanges([UITraitPreferredContentSizeCategory.self]) {{ (self: Self, _) in
            self.textSizeChanged()
        }}

        startEngine()
    }}

    override func viewDidLayoutSubviews() {{
        super.viewDidLayoutSubviews()
        offerSurroundings()
    }}

    deinit {{
        #if DEBUG
        devClient?.close()
        #endif
        host?.dispose()
        engine?.close()
    }}

    /// Colors only. Text measurements stay valid, so the engine keeps its layout.
    private func paletteChanged() {{
        themeRevision &+= 1
        offerSurroundings()
    }}

    private func textSizeChanged() {{
        metricsGeneration &+= 1
        offerSurroundings()
    }}

    // MARK: - Start and stop

    private func startEngine() {{
        stopEngine()
        hideRecovery()
        statusLabel.isHidden = false

        let mine = run
        let traits = traitCollection
        let generation = metricsGeneration
        DispatchQueue.global(qos: .userInitiated).async {{ [weak self] in
            let result = Result {{ try Self.makeEngine(traits: traits, generation: generation) }}
            DispatchQueue.main.async {{
                guard let self, self.run == mine else {{
                    if case let .success(started) = result {{ started.engine.close() }}
                    return
                }}
                self.finishStart(result)
            }}
        }}
    }}

    private struct Started {{
        let engine: BoltFfiEngine
        let textPort: TextKit2Port
        let registry: UIKitPlatformRegistry
        let initialHash: String
    }}

    nonisolated private static func makeEngine(traits: UITraitCollection, generation: Int32) throws -> Started {{
        guard let bundleURL = Bundle.main.url(forResource: "{name}", withExtension: "bundle") else {{
            throw MissingBundle()
        }}
        let bundle = try Data(contentsOf: bundleURL)
        let port = TextKit2Port(traitCollection: traits, cacheCapacity: 1024)
        port.update(traitCollection: traits, generation: generation)
        let registry = try UIKitPlatformRegistry(
            plugins: [BuiltinsUIKitPlugin()],
            design: BuiltinsUIKitPlugin.design
        )
        let fm = FileManager.default
        let dataDir = try? fm.url(for: .applicationSupportDirectory, in: .userDomainMask, appropriateFor: nil, create: true).path
        let cacheDir = fm.urls(for: .cachesDirectory, in: .userDomainMask).first?.path
        #if DEBUG
        let isDebug = true
        #else
        let isDebug = false
        #endif
        let engine = try BoltFfiEngine(
            bundle: bundle,
            debug: isDebug,
            text: port,
            controls: registry.controls,
            design: registry.design,
            hostConfig: HostConfig(dataDir: dataDir, cacheDir: cacheDir)
        )
        let initialHash: String
        do {{
            initialHash = try engine.loadBundle()
        }} catch {{
            engine.close()
            throw error
        }}
        return Started(engine: engine, textPort: port, registry: registry, initialHash: initialHash)
    }}

    private func finishStart(_ result: Result<Started, Error>) {{
        do {{
            let started = try result.get()
            engine = started.engine
            textPort = started.textPort
            host = try SurfaceHost(
                engine: started.engine,
                textPort: started.textPort,
                registry: started.registry,
                surface: 1,
                input: .object([:]),
                rootView: surfaceContainer,
                onProblem: {{ [weak self] problem in
                    MainActor.assumeIsolated {{ self?.showRecovery(problem) }}
                }},
                // The host confirms the screen once a frame with a usable action was presented.
                usableRoot: {{ root in
                    MainActor.assumeIsolated {{ Self.hasUsableAction(in: root) }}
                }},
                onEvent: {{ [weak self] event in
                    MainActor.assumeIsolated {{ self?.heard(event) }}
                }}
            )
            statusLabel.isHidden = true
            offerSurroundings()
            #if DEBUG
            if let devUrl = ProcessInfo.processInfo.environment["PERIGEE_DEV_URL"], !devUrl.isEmpty {{
                let client = DevReloadClient(
                    urlString: devUrl,
                    target: started.engine,
                    initialHash: started.initialHash
                )
                devClient = client
                client?.start()
            }}
            #endif
        }} catch {{
            stopEngine()
            let code = (error as? PerigeeAPI.PerigeeError)?.code.rawValue.lowercased()
                ?? (error is MissingBundle ? "missing_bundle" : "start")
            showRecovery(SurfaceProblem(code: code, message: "\(error)"))
        }}
    }}

    private func stopEngine() {{
        run += 1
        #if DEBUG
        devClient?.close()
        devClient = nil
        #endif
        host?.dispose()
        host = nil
        engine?.close()
        engine = nil
        textPort = nil
    }}

    private func heard(_ event: MountEvent) {{
        switch event.kind {{
        case .healthy:
            retriedCode = nil
        case .resumed:
            guard let host, host.problem == nil, recoveryView != nil else {{ return }}
            hideRecovery()
            // The frame may have been presented while it was hidden.
            if Self.hasUsableAction(in: surfaceContainer) {{ host.confirmHealthy() }}
        default:
            break
        }}
    }}

    /// What usable means is up to the app. Here somebody can press a button.
    private static func hasUsableAction(in view: UIView) -> Bool {{
        guard !view.isHidden, view.alpha > 0.01 else {{ return false }}
        if let control = view as? UIControl, control.isEnabled, !control.bounds.isEmpty {{ return true }}
        return view.subviews.contains {{ hasUsableAction(in: $0) }}
    }}

    // MARK: - Recovery

    private func showRecovery(_ problem: SurfaceProblem) {{
        NSLog("Perigee surface problem [%@]: %@", problem.code, problem.message)
        var actions: [RecoveryView.Action] = []
        if retriedCode != problem.code {{
            actions.append(.init(title: "Try again") {{ [weak self] in
                self?.retriedCode = problem.code
                self?.startEngine()
            }})
        }}
        actions.append(.init(title: "Close") {{ [weak self] in self?.close() }})
        present(RecoveryView(
            heading: "This screen can't be shown right now.",
            detail: "Code: \(problem.code)",
            actions: actions
        ))
    }}

    /// iOS apps don't quit themselves, so closing releases the engine and offers a fresh start.
    private func close() {{
        stopEngine()
        retriedCode = nil
        present(RecoveryView(
            heading: "{display_name} is closed.",
            detail: nil,
            actions: [.init(title: "Open") {{ [weak self] in self?.startEngine() }}]
        ))
    }}

    private func present(_ recovery: RecoveryView) {{
        recoveryView?.removeFromSuperview()
        statusLabel.isHidden = true
        surfaceContainer.endEditing(true)
        surfaceContainer.isHidden = true
        recovery.frame = view.bounds
        recovery.autoresizingMask = [.flexibleWidth, .flexibleHeight]
        view.addSubview(recovery)
        recoveryView = recovery
        UIAccessibility.post(notification: .screenChanged, argument: recovery.headingLabel)
    }}

    private func hideRecovery() {{
        recoveryView?.removeFromSuperview()
        recoveryView = nil
        surfaceContainer.isHidden = false
    }}

    // MARK: - Surroundings

    private func offerSurroundings() {{
        guard let host, let textPort else {{ return }}
        let bounds = surfaceContainer.bounds
        guard bounds.width > 0 && bounds.height > 0 else {{ return }}

        let scale = max(1.0, view.window?.screen.scale ?? traitCollection.displayScale)
        let palette = UIKitPalette.from(traitCollection: traitCollection)
        view.backgroundColor = palette.surface
        textPort.update(traitCollection: traitCollection, generation: metricsGeneration)

        var controls: [String: ControlMetrics] = [:]
        for binding in host.activeComponents {{
            for (key, value) in binding.metrics {{
                controls[key] = value
            }}
        }}

        let env = Environment(
            width: Int32((bounds.width * scale).rounded()),
            height: Int32((bounds.height * scale).rounded()),
            insets: Edges(
                start: 0,
                top: 0,
                end: 0,
                bottom: Int32((view.safeAreaInsets.bottom * scale).rounded())
            ),
            density: Float(scale),
            fontScale: Float(UIFontMetrics.default.scaledValue(for: 17.0, compatibleWith: traitCollection) / 17.0),
            locale: Locale.current.identifier,
            rtl: view.effectiveUserInterfaceLayoutDirection == .rightToLeft,
            contrast: traitCollection.accessibilityContrast == .high ? .high : .standard,
            reducedMotion: UIAccessibility.isReduceMotionEnabled,
            reducedTransparency: UIAccessibility.isReduceTransparencyEnabled,
            differentiateWithoutColor: UIAccessibility.shouldDifferentiateWithoutColor,
            fontRevision: 1,
            themeRevision: themeRevision,
            metrics: Metrics(generation: metricsGeneration, controls: controls),
            dark: traitCollection.userInterfaceStyle == .dark,
            appVersionName: Bundle.main.object(forInfoDictionaryKey: "CFBundleShortVersionString") as? String ?? "",
            appVersionBuild: Bundle.main.object(forInfoDictionaryKey: "CFBundleVersion") as? String ?? ""
        )
        host.offer(UIKitSurroundings(
            environment: env,
            palette: palette,
            traitCollection: traitCollection,
            textPort: textPort
        ))
    }}
}}
"#,
        display_name = names.display_name,
        name = names.name,
    )
}

fn render_ios_recovery_view() -> String {
    r#"import UIKit

/// What the app shows when it has no screen. It uses nothing but UIKit, so it works without the
/// engine, its plugins and its theme.
final class RecoveryView: UIView {
    struct Action {
        let title: String
        let run: () -> Void
    }

    let headingLabel = UILabel()

    init(heading: String, detail: String?, actions: [Action]) {
        super.init(frame: .zero)
        backgroundColor = .systemBackground
        accessibilityViewIsModal = true

        headingLabel.text = heading
        headingLabel.font = .preferredFont(forTextStyle: .headline)
        headingLabel.accessibilityTraits = .header
        let detailLabel = UILabel()
        detailLabel.text = detail
        detailLabel.font = .preferredFont(forTextStyle: .subheadline)
        detailLabel.textColor = .secondaryLabel
        detailLabel.isHidden = detail == nil

        let stack = UIStackView(arrangedSubviews: [headingLabel, detailLabel])
        stack.axis = .vertical
        stack.alignment = .center
        stack.spacing = 16
        for label in [headingLabel, detailLabel] {
            label.adjustsFontForContentSizeCategory = true
            label.textAlignment = .center
            label.numberOfLines = 0
        }
        for (index, action) in actions.enumerated() {
            let button = UIButton(
                configuration: index == 0 ? .filled() : .bordered(),
                primaryAction: UIAction(title: action.title) { _ in action.run() }
            )
            stack.addArrangedSubview(button)
        }

        stack.translatesAutoresizingMaskIntoConstraints = false
        addSubview(stack)
        NSLayoutConstraint.activate([
            stack.centerXAnchor.constraint(equalTo: safeAreaLayoutGuide.centerXAnchor),
            stack.centerYAnchor.constraint(equalTo: safeAreaLayoutGuide.centerYAnchor),
            stack.leadingAnchor.constraint(greaterThanOrEqualTo: safeAreaLayoutGuide.leadingAnchor, constant: 24),
            stack.trailingAnchor.constraint(lessThanOrEqualTo: safeAreaLayoutGuide.trailingAnchor, constant: -24),
        ])
    }

    @available(*, unavailable)
    required init?(coder: NSCoder) { fatalError("init(coder:) has not been implemented") }
}
"#
    .to_owned()
}

fn render_ios_bridge_package(framework_package: &str) -> String {
    format!(
        r#"// swift-tools-version: 5.10
import PackageDescription

// This app's own bridge. `perigee build` fills Frameworks and Sources/PerigeeBridge.
let package = Package(
    name: "PerigeeBoltFFI",
    platforms: [
        .iOS(.v17),
    ],
    products: [
        .library(name: "PerigeeBoltFFI", targets: ["PerigeeBoltFFI"]),
    ],
    dependencies: [
        .package(path: "{framework_package}"),
    ],
    targets: [
        .binaryTarget(
            name: "PerigeeBridgeBinary",
            path: "Frameworks/PerigeeBridge.xcframework"
        ),
        .target(
            name: "PerigeeBridgeFFI",
            dependencies: ["PerigeeBridgeBinary"],
            path: "FFI",
            publicHeadersPath: "include",
            linkerSettings: [
                .linkedLibrary("c++"),
            ]
        ),
        .target(
            name: "PerigeeBridge",
            dependencies: ["PerigeeBridgeFFI"],
            path: "Sources/PerigeeBridge"
        ),
        .target(
            name: "PerigeeBoltFFI",
            dependencies: [
                .product(name: "PerigeeAPI", package: "ios"),
                "PerigeeBridge",
            ],
            path: "Sources/PerigeeBoltFFI"
        ),
    ]
)
"#
    )
}

fn render_ios_pbxproj(names: &AppNames, rel_from_ios: &str, bundle_rel_from_ios: &str) -> String {
    let ios_pkg = join_rel(rel_from_ios, "ios");
    format!(
        r#"// !$*UTF8*$!
{{
	archiveVersion = 1;
	classes = {{
	}};
	objectVersion = 56;
	objects = {{

/* Begin PBXBuildFile section */
		110000010000000000000001 /* AppDelegate.swift in Sources */ = {{isa = PBXBuildFile; fileRef = 110000020000000000000001 /* AppDelegate.swift */; }};
		110000010000000000000002 /* MainViewController.swift in Sources */ = {{isa = PBXBuildFile; fileRef = 110000020000000000000002 /* MainViewController.swift */; }};
		110000010000000000000004 /* RecoveryView.swift in Sources */ = {{isa = PBXBuildFile; fileRef = 110000020000000000000004 /* RecoveryView.swift */; }};
		110000010000000000000003 /* {bundle_name} in Resources */ = {{isa = PBXBuildFile; fileRef = 110000020000000000000003 /* {bundle_name} */; }};
		110000010000000000000010 /* PerigeeAPI in Frameworks */ = {{isa = PBXBuildFile; productRef = 110000090000000000000001 /* PerigeeAPI */; }};
		110000010000000000000011 /* PerigeeUIKit in Frameworks */ = {{isa = PBXBuildFile; productRef = 110000090000000000000002 /* PerigeeUIKit */; }};
		110000010000000000000012 /* PerigeeBoltFFI in Frameworks */ = {{isa = PBXBuildFile; productRef = 110000090000000000000003 /* PerigeeBoltFFI */; }};
/* End PBXBuildFile section */

/* Begin PBXFileReference section */
		110000020000000000000001 /* AppDelegate.swift */ = {{isa = PBXFileReference; lastKnownFileType = sourcecode.swift; path = Sources/AppDelegate.swift; sourceTree = "<group>"; }};
		110000020000000000000002 /* MainViewController.swift */ = {{isa = PBXFileReference; lastKnownFileType = sourcecode.swift; path = Sources/MainViewController.swift; sourceTree = "<group>"; }};
		110000020000000000000004 /* RecoveryView.swift */ = {{isa = PBXFileReference; lastKnownFileType = sourcecode.swift; path = Sources/RecoveryView.swift; sourceTree = "<group>"; }};
		110000020000000000000003 /* {bundle_name} */ = {{isa = PBXFileReference; lastKnownFileType = file; name = "{bundle_name}"; path = "{bundle_rel_from_ios}"; sourceTree = "<group>"; }};
		110000020000000000000005 /* Info.plist */ = {{isa = PBXFileReference; lastKnownFileType = text.plist.xml; path = Info.plist; sourceTree = "<group>"; }};
		110000020000000000000006 /* {pascal}.app */ = {{isa = PBXFileReference; explicitFileType = wrapper.application; includeInIndex = 0; path = "{pascal}.app"; sourceTree = BUILT_PRODUCTS_DIR; }};
/* End PBXFileReference section */

/* Begin PBXFrameworksBuildPhase section */
		110000030000000000000001 /* Frameworks */ = {{
			isa = PBXFrameworksBuildPhase;
			buildActionMask = 2147483647;
			files = (
				110000010000000000000010 /* PerigeeAPI in Frameworks */,
				110000010000000000000011 /* PerigeeUIKit in Frameworks */,
				110000010000000000000012 /* PerigeeBoltFFI in Frameworks */,
			);
			runOnlyForDeploymentPostprocessing = 0;
		}};
/* End PBXFrameworksBuildPhase section */

/* Begin PBXGroup section */
		110000040000000000000001 = {{
			isa = PBXGroup;
			children = (
				110000020000000000000001 /* AppDelegate.swift */,
				110000020000000000000002 /* MainViewController.swift */,
				110000020000000000000004 /* RecoveryView.swift */,
				110000020000000000000003 /* {bundle_name} */,
				110000020000000000000005 /* Info.plist */,
				110000040000000000000002 /* Products */,
			);
			sourceTree = "<group>";
		}};
		110000040000000000000002 /* Products */ = {{
			isa = PBXGroup;
			children = (
				110000020000000000000006 /* {pascal}.app */,
			);
			name = Products;
			sourceTree = "<group>";
		}};
/* End PBXGroup section */

/* Begin PBXNativeTarget section */
		110000050000000000000001 /* {pascal} */ = {{
			isa = PBXNativeTarget;
			buildConfigurationList = 110000070000000000000002 /* Build configuration list for PBXNativeTarget "{pascal}" */;
			buildPhases = (
				110000060000000000000001 /* Sources */,
				110000030000000000000001 /* Frameworks */,
				110000060000000000000002 /* Resources */,
			);
			buildRules = (
			);
			dependencies = (
			);
			name = {pascal};
			packageProductDependencies = (
				110000090000000000000001 /* PerigeeAPI */,
				110000090000000000000002 /* PerigeeUIKit */,
				110000090000000000000003 /* PerigeeBoltFFI */,
			);
			productName = {pascal};
			productReference = 110000020000000000000006 /* {pascal}.app */;
			productType = "com.apple.product-type.application";
		}};
/* End PBXNativeTarget section */

/* Begin PBXProject section */
		110000080000000000000001 /* Project object */ = {{
			isa = PBXProject;
			attributes = {{
				BuildIndependentTargetsInParallel = 1;
				LastSwiftUpdateCheck = 1600;
				LastUpgradeCheck = 1600;
			}};
			buildConfigurationList = 110000070000000000000001 /* Build configuration list for PBXProject "{pascal}" */;
			compatibilityVersion = "Xcode 14.0";
			developmentRegion = en;
			hasScannedForEncodings = 0;
			knownRegions = (
				en,
			);
			mainGroup = 110000040000000000000001;
			packageReferences = (
				1100000A0000000000000001 /* XCLocalSwiftPackageReference "{ios_pkg}" */,
				1100000A0000000000000002 /* XCLocalSwiftPackageReference "BoltFFI" */,
			);
			productRefGroup = 110000040000000000000002 /* Products */;
			projectDirPath = "";
			projectRoot = "";
			targets = (
				110000050000000000000001 /* {pascal} */,
			);
		}};
/* End PBXProject section */

/* Begin PBXResourcesBuildPhase section */
		110000060000000000000002 /* Resources */ = {{
			isa = PBXResourcesBuildPhase;
			buildActionMask = 2147483647;
			files = (
				110000010000000000000003 /* {bundle_name} in Resources */,
			);
			runOnlyForDeploymentPostprocessing = 0;
		}};
/* End PBXResourcesBuildPhase section */

/* Begin PBXSourcesBuildPhase section */
		110000060000000000000001 /* Sources */ = {{
			isa = PBXSourcesBuildPhase;
			buildActionMask = 2147483647;
			files = (
				110000010000000000000001 /* AppDelegate.swift in Sources */,
				110000010000000000000002 /* MainViewController.swift in Sources */,
				110000010000000000000004 /* RecoveryView.swift in Sources */,
			);
			runOnlyForDeploymentPostprocessing = 0;
		}};
/* End PBXSourcesBuildPhase section */

/* Begin XCBuildConfiguration section */
		1100000B0000000000000001 /* Debug */ = {{
			isa = XCBuildConfiguration;
			buildSettings = {{
				ALWAYS_SEARCH_USER_PATHS = NO;
				CLANG_ENABLE_MODULES = YES;
				IPHONEOS_DEPLOYMENT_TARGET = 17.0;
				SDKROOT = iphoneos;
				SWIFT_VERSION = 5.0;
			}};
			name = Debug;
		}};
		1100000B0000000000000002 /* Release */ = {{
			isa = XCBuildConfiguration;
			buildSettings = {{
				ALWAYS_SEARCH_USER_PATHS = NO;
				CLANG_ENABLE_MODULES = YES;
				IPHONEOS_DEPLOYMENT_TARGET = 17.0;
				SDKROOT = iphoneos;
				SWIFT_VERSION = 5.0;
			}};
			name = Release;
		}};
		1100000B0000000000000003 /* Debug */ = {{
			isa = XCBuildConfiguration;
			buildSettings = {{
				CODE_SIGNING_ALLOWED = NO;
				"EXCLUDED_ARCHS[sdk=iphonesimulator*]" = x86_64;
				GENERATE_INFOPLIST_FILE = NO;
				INFOPLIST_FILE = Info.plist;
				LD_RUNPATH_SEARCH_PATHS = (
					"$(inherited)",
					"@executable_path/Frameworks",
				);
				PRODUCT_BUNDLE_IDENTIFIER = {pkg}.ios;
				PRODUCT_NAME = {pascal};
				SWIFT_OPTIMIZATION_LEVEL = "-Onone";
				TARGETED_DEVICE_FAMILY = "1,2";
			}};
			name = Debug;
		}};
		1100000B0000000000000004 /* Release */ = {{
			isa = XCBuildConfiguration;
			buildSettings = {{
				CODE_SIGNING_ALLOWED = NO;
				"EXCLUDED_ARCHS[sdk=iphonesimulator*]" = x86_64;
				GENERATE_INFOPLIST_FILE = NO;
				INFOPLIST_FILE = Info.plist;
				LD_RUNPATH_SEARCH_PATHS = (
					"$(inherited)",
					"@executable_path/Frameworks",
				);
				PRODUCT_BUNDLE_IDENTIFIER = {pkg}.ios;
				PRODUCT_NAME = {pascal};
				TARGETED_DEVICE_FAMILY = "1,2";
			}};
			name = Release;
		}};
/* End XCBuildConfiguration section */

/* Begin XCConfigurationList section */
		110000070000000000000001 /* Build configuration list for PBXProject "{pascal}" */ = {{
			isa = XCConfigurationList;
			buildConfigurations = (
				1100000B0000000000000001 /* Debug */,
				1100000B0000000000000002 /* Release */,
			);
			defaultConfigurationIsVisible = 0;
			defaultConfigurationName = Debug;
		}};
		110000070000000000000002 /* Build configuration list for PBXNativeTarget "{pascal}" */ = {{
			isa = XCConfigurationList;
			buildConfigurations = (
				1100000B0000000000000003 /* Debug */,
				1100000B0000000000000004 /* Release */,
			);
			defaultConfigurationIsVisible = 0;
			defaultConfigurationName = Debug;
		}};
/* End XCConfigurationList section */

/* Begin XCLocalSwiftPackageReference section */
		1100000A0000000000000001 /* XCLocalSwiftPackageReference "{ios_pkg}" */ = {{
			isa = XCLocalSwiftPackageReference;
			relativePath = "{ios_pkg}";
		}};
		1100000A0000000000000002 /* XCLocalSwiftPackageReference "BoltFFI" */ = {{
			isa = XCLocalSwiftPackageReference;
			relativePath = "BoltFFI";
		}};
/* End XCLocalSwiftPackageReference section */

/* Begin XCSwiftPackageProductDependency section */
		110000090000000000000001 /* PerigeeAPI */ = {{
			isa = XCSwiftPackageProductDependency;
			package = 1100000A0000000000000001 /* XCLocalSwiftPackageReference "{ios_pkg}" */;
			productName = PerigeeAPI;
		}};
		110000090000000000000002 /* PerigeeUIKit */ = {{
			isa = XCSwiftPackageProductDependency;
			package = 1100000A0000000000000001 /* XCLocalSwiftPackageReference "{ios_pkg}" */;
			productName = PerigeeUIKit;
		}};
		110000090000000000000003 /* PerigeeBoltFFI */ = {{
			isa = XCSwiftPackageProductDependency;
			package = 1100000A0000000000000002 /* XCLocalSwiftPackageReference "BoltFFI" */;
			productName = PerigeeBoltFFI;
		}};
/* End XCSwiftPackageProductDependency section */
	}};
	rootObject = 110000080000000000000001 /* Project object */;
}}
"#,
        bundle_name = names.bundle_name,
        bundle_rel_from_ios = bundle_rel_from_ios,
        pascal = names.pascal,
        pkg = names.package_id,
        ios_pkg = ios_pkg,
    )
}
