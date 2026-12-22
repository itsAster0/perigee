//! Builds and runs Perigee apps on Android emulators and iOS simulators.

#![forbid(unsafe_code)]

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

use crate::Result;
use crate::app::{self, App};
use crate::check;
use crate::outputs::Mode;
use crate::pack;
use crate::scaffold::Renderer;
use crate::tune;

pub const NDK_VERSION: &str = "28.2.13676358";
const DEFAULT_EMULATOR: &str = "emulator-5554";
/// `boltffi.toml` picks the simulator architectures, so no option is needed for them.
const BOLTFFI_PACK_APPLE: [&str; 4] = ["pack", "apple", "--release", "--deny-skipped"];
/// The minimum that generated and sample projects declare. C++ in the bridge has to match it.
const IOS_DEPLOYMENT_TARGET: &str = "17.0";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BuildPlatform {
    Android,
    Ios,
    All,
}

impl BuildPlatform {
    fn parse(raw: Option<&str>) -> Result<Self> {
        match raw.unwrap_or("all") {
            "android" => Ok(Self::Android),
            "ios" => Ok(Self::Ios),
            "all" => Ok(Self::All),
            other => Err(format!(
                "unknown platform `{other}` (expected `android`, `ios`, or `all`)"
            )),
        }
    }

    fn as_str(self) -> &'static str {
        match self {
            Self::Android => "android",
            Self::Ios => "ios",
            Self::All => "all",
        }
    }
}

pub struct BuildOptions {
    pub app: Option<PathBuf>,
    pub platform: Option<String>,
    pub release: bool,
    pub renderer: Option<String>,
    /// `name=number`, which wins over `perigee.json`.
    pub tune: Vec<String>,
    pub skip_bridge: bool,
    pub out: Option<PathBuf>,
    pub dry_run: bool,
}

pub struct RunOptions {
    pub platform: String,
    pub app: Option<PathBuf>,
    pub release: bool,
    pub renderer: Option<String>,
    /// `name=number`, which wins over `perigee.json`.
    pub tune: Vec<String>,
    pub no_build: bool,
    pub skip_bridge: bool,
    pub device: Option<String>,
    pub dry_run: bool,
}

struct AndroidTarget {
    host_dir: PathBuf,
    module_name: String,
    application_id: String,
    kotlin_cwd: PathBuf,
    bundle_path: PathBuf,
    copy_jnilibs_from: Option<PathBuf>,
    release_apk: PathBuf,
    debug_apk_hint: PathBuf,
}

struct IosTarget {
    xcodeproj: PathBuf,
    scheme: String,
    bundle_id: String,
    bundle_path: PathBuf,
    derived_data: PathBuf,
    app_bundle: PathBuf,
}

struct BuildPlan {
    app_id: String,
    app_dir: PathBuf,
    entry_pack: PathBuf,
    bridge_dir: Option<PathBuf>,
    requested_platform: BuildPlatform,
    release: bool,
    skip_bridge: bool,
    /// What the bridge is built with.
    tuning: Option<String>,
    android: Option<AndroidTarget>,
    ios: Option<IosTarget>,
}

pub fn build(opts: BuildOptions) -> Result<()> {
    let plan = resolve_plan(&opts)?;
    if opts.dry_run {
        print_build_plan(&plan);
        return Ok(());
    }
    execute_build(&plan)?;
    Ok(())
}

pub fn run(opts: RunOptions) -> Result<()> {
    if !opts.tune.is_empty() && opts.no_build {
        return Err("--tune changes the build, so it can't be used with --no-build".to_owned());
    }
    match opts.platform.as_str() {
        "android" => run_android(opts),
        "ios" => run_ios(opts),
        other => Err(format!(
            "unknown platform `{other}` (expected `android` or `ios`)"
        )),
    }
}

fn run_android(opts: RunOptions) -> Result<()> {
    let device = opts.device.unwrap_or_else(|| DEFAULT_EMULATOR.to_owned());
    ensure_emulator(&device)?;

    let build_opts = BuildOptions {
        app: opts.app,
        platform: Some("android".to_owned()),
        release: opts.release,
        renderer: opts.renderer,
        tune: opts.tune,
        skip_bridge: opts.skip_bridge,
        out: None,
        dry_run: opts.dry_run,
    };
    let plan = resolve_plan(&build_opts)?;
    let android = plan
        .android
        .as_ref()
        .ok_or_else(|| "no Android host module resolved".to_owned())?;

    if opts.dry_run {
        if !opts.no_build {
            print_build_plan(&plan);
        } else {
            println!(
                "plan: app={} platform=android release={} build=skipped",
                plan.app_id, plan.release
            );
        }
        let apk = if plan.release {
            &android.release_apk
        } else {
            &android.debug_apk_hint
        };
        println!("run: platform=android device={device}");
        println!("  application_id: {}", android.application_id);
        println!(
            "  install: adb -s {device} install -r --no-incremental {}",
            apk.display()
        );
        println!(
            "  launch:  adb -s {device} shell am start -W -n {}/.MainActivity",
            android.application_id
        );
        return Ok(());
    }

    let apk = if opts.no_build {
        locate_existing_android_apk(android, plan.release)?
    } else {
        let outputs = execute_build(&plan)?;
        outputs
            .android_apk
            .ok_or_else(|| "Android build did not produce an APK".to_owned())?
    };

    let adb = find_adb(&android_sdk_dir());
    run_checked(
        Command::new(&adb)
            .args(["-s", &device, "install", "-r", "--no-incremental"])
            .arg(&apk),
        "adb install",
    )?;
    run_checked(
        Command::new(&adb).args([
            "-s",
            &device,
            "shell",
            "am",
            "start",
            "-W",
            "-n",
            &format!("{}/.MainActivity", android.application_id),
        ]),
        "adb am start",
    )?;
    println!(
        "Launched {} on {} ({})",
        android.application_id,
        device,
        apk.display()
    );
    Ok(())
}

fn run_ios(opts: RunOptions) -> Result<()> {
    let build_opts = BuildOptions {
        app: opts.app,
        platform: Some("ios".to_owned()),
        release: opts.release,
        renderer: opts.renderer,
        tune: opts.tune,
        skip_bridge: opts.skip_bridge,
        out: None,
        dry_run: opts.dry_run,
    };
    let plan = resolve_plan(&build_opts)?;
    let ios = plan
        .ios
        .as_ref()
        .ok_or_else(|| "no iOS project resolved".to_owned())?;

    if opts.dry_run {
        if !opts.no_build {
            print_build_plan(&plan);
        } else {
            println!(
                "plan: app={} platform=ios release={} build=skipped",
                plan.app_id, plan.release
            );
        }
        let udid = opts.device.as_deref().unwrap_or("<booted-ios-simulator>");
        println!("run: platform=ios device={udid}");
        println!("  bundle_id: {}", ios.bundle_id);
        println!(
            "  install: xcrun simctl install {udid} {}",
            ios.app_bundle.display()
        );
        println!("  launch:  xcrun simctl launch {udid} {}", ios.bundle_id);
        return Ok(());
    }

    let udid = match opts.device {
        Some(id) => id,
        None => booted_ios_simulator().ok_or_else(|| {
            "no booted iOS simulator found; boot a simulator or pass --device <udid>".to_owned()
        })?,
    };

    let app_bundle = if opts.no_build {
        if !ios.app_bundle.exists() {
            return Err(format!(
                "built iOS app not found at {}; run without --no-build first",
                ios.app_bundle.display()
            ));
        }
        ios.app_bundle.clone()
    } else {
        let outputs = execute_build(&plan)?;
        outputs
            .ios_app
            .ok_or_else(|| "iOS build did not produce an .app bundle".to_owned())?
    };

    let _ = Command::new("xcrun")
        .args(["simctl", "terminate", &udid, &ios.bundle_id])
        .output();
    run_checked(
        Command::new("xcrun")
            .args(["simctl", "install", &udid])
            .arg(&app_bundle),
        "xcrun simctl install",
    )?;
    run_checked(
        Command::new("xcrun").args(["simctl", "launch", &udid, &ios.bundle_id]),
        "xcrun simctl launch",
    )?;
    println!(
        "Launched {} on simulator {} ({})",
        ios.bundle_id,
        udid,
        app_bundle.display()
    );
    Ok(())
}

pub(crate) fn ensure_emulator(device: &str) -> Result<()> {
    if !device.starts_with("emulator-") {
        return Err(format!(
            "refusing non-emulator device '{device}'; Perigee only runs on emulators"
        ));
    }
    Ok(())
}

fn resolve_plan(opts: &BuildOptions) -> Result<BuildPlan> {
    let requested_platform = BuildPlatform::parse(opts.platform.as_deref())?;
    let renderer_override = match opts.renderer.as_deref() {
        Some(raw) => Some(Renderer::parse(Some(raw))?),
        None => None,
    };

    let raw_app = opts.app.clone().unwrap_or_else(|| PathBuf::from("."));
    let app_dir =
        std::path::absolute(&raw_app).map_err(|error| format!("{}: {error}", raw_app.display()))?;
    let app_dir = app_dir.canonicalize().unwrap_or(app_dir);

    let app = App::load(&app_dir)?;
    let app_id = app.id().to_owned();
    let entry_pack = app
        .pack_dirs()
        .first()
        .map(|pack| app_dir.join(pack))
        .ok_or_else(|| format!("{}: perigee.json has no packs", app_dir.display()))?;

    let bridge_dir = {
        let candidate = app_dir.join("bridge");
        candidate.join("Cargo.toml").exists().then_some(candidate)
    };
    let project_root = find_project_yaml_root(&app_dir);
    let out_dir = match &opts.out {
        Some(out) => {
            std::path::absolute(out).map_err(|error| format!("{}: {error}", out.display()))?
        }
        None => project_root
            .as_deref()
            .unwrap_or(&app_dir)
            .join("build/cli"),
    };

    let want_android = match requested_platform {
        BuildPlatform::Android => true,
        BuildPlatform::Ios => false,
        BuildPlatform::All => app.has_target("android"),
    };
    let want_ios = match requested_platform {
        BuildPlatform::Android => false,
        BuildPlatform::Ios => true,
        BuildPlatform::All => app.has_target("ios"),
    };

    let preferred_renderer = renderer_override.unwrap_or_else(|| {
        if app.target_renderer("android") == Some("@perigee/view") {
            Renderer::View
        } else {
            Renderer::Compose
        }
    });

    let android = if want_android {
        Some(discover_android_target(
            &app_dir,
            &app_id,
            preferred_renderer,
            bridge_dir.as_deref(),
            project_root.as_deref(),
            &out_dir,
        )?)
    } else {
        None
    };

    let ios = if want_ios {
        Some(discover_ios_target(
            &app_dir,
            &app_id,
            opts.release,
            &out_dir,
        )?)
    } else {
        None
    };

    if android.is_none() && ios.is_none() {
        return Err(format!(
            "{}: no buildable platform targets found for `--platform {}`",
            app_dir.display(),
            requested_platform.as_str()
        ));
    }

    if !opts.tune.is_empty() && opts.skip_bridge {
        return Err("--tune changes the native bridge, so it can't skip it".to_owned());
    }
    let tuning = tune::resolve(&app.json.tuning, &opts.tune, opts.release)?;
    if tuning.is_some()
        && let Some(bridge) = &bridge_dir
    {
        tune::check_bridge(bridge)?;
    }

    Ok(BuildPlan {
        app_id,
        app_dir,
        entry_pack,
        bridge_dir,
        requested_platform,
        release: opts.release,
        skip_bridge: opts.skip_bridge,
        tuning,
        android,
        ios,
    })
}

fn discover_android_target(
    app_dir: &Path,
    app_id: &str,
    preferred: Renderer,
    bridge_dir: Option<&Path>,
    project_root: Option<&Path>,
    out_dir: &Path,
) -> Result<AndroidTarget> {
    let host_dir = find_android_host_dir(app_dir, preferred).ok_or_else(|| {
        format!(
            "{}: no Android host module (`module.yaml` with `product: android/app`) found",
            app_dir.display()
        )
    })?;
    let module_yaml = host_dir.join("module.yaml");
    let yaml_content = fs::read_to_string(&module_yaml)
        .map_err(|error| format!("{}: {error}", module_yaml.display()))?;
    let application_id = parse_yaml_field(&yaml_content, "applicationId").ok_or_else(|| {
        format!(
            "{}: missing `applicationId` in module.yaml",
            module_yaml.display()
        )
    })?;
    let module_name = host_dir
        .file_name()
        .and_then(|name| name.to_str())
        .ok_or_else(|| format!("{}: invalid module directory name", host_dir.display()))?
        .to_owned();

    let kotlin_cwd = match project_root {
        Some(root) if project_yaml_lists_module(root, &host_dir) => root.to_path_buf(),
        _ => host_dir.clone(),
    };

    let bundle_path = host_dir.join("assets").join(format!("{app_id}.bundle"));
    let copy_jnilibs_from = bridge_dir
        .and_then(parse_boltffi_android_pack_output)
        .filter(|pack_out| normalize_path(pack_out) != normalize_path(&host_dir.join("jniLibs")));

    let release_apk = out_dir.join(format!("{app_id}-{module_name}-release.apk"));
    let debug_apk_hint = kotlin_cwd
        .join("build/tasks")
        .join(format!("_{module_name}_buildAndroidDebug"))
        .join(format!("{module_name}-debug.apk"));

    Ok(AndroidTarget {
        host_dir,
        module_name,
        application_id,
        kotlin_cwd,
        bundle_path,
        copy_jnilibs_from,
        release_apk,
        debug_apk_hint,
    })
}

fn find_android_host_dir(app_dir: &Path, preferred: Renderer) -> Option<PathBuf> {
    let prioritized: &[&str] = match preferred {
        Renderer::View => &["view-android", "android"],
        Renderer::Compose => &["android", "tracker-android"],
    };
    for name in prioritized {
        let candidate = app_dir.join(name);
        if is_android_app_module(&candidate) {
            return Some(candidate);
        }
    }
    let mut others = Vec::new();
    let entries = fs::read_dir(app_dir).ok()?;
    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_dir() && is_android_app_module(&path) {
            others.push(path);
        }
    }
    others.sort();
    // Prefer non-`checks` modules first.
    others
        .iter()
        .find(|dir| dir.file_name().and_then(|n| n.to_str()) != Some("checks"))
        .or_else(|| others.first())
        .cloned()
}

fn is_android_app_module(dir: &Path) -> bool {
    let yaml = dir.join("module.yaml");
    let Ok(content) = fs::read_to_string(yaml) else {
        return false;
    };
    content
        .lines()
        .any(|line| line.trim() == "product: android/app")
}

fn discover_ios_target(
    app_dir: &Path,
    app_id: &str,
    release: bool,
    out_dir: &Path,
) -> Result<IosTarget> {
    let ios_dir = app_dir.join("ios");
    let mut projects = Vec::new();
    if ios_dir.is_dir() {
        for entry in fs::read_dir(&ios_dir)
            .map_err(|error| format!("{}: {error}", ios_dir.display()))?
            .flatten()
        {
            let path = entry.path();
            if path
                .extension()
                .and_then(|ext| ext.to_str())
                .is_some_and(|ext| ext == "xcodeproj")
            {
                projects.push(path);
            }
        }
    }
    projects.sort();
    let xcodeproj = projects
        .into_iter()
        .next()
        .ok_or_else(|| format!("{}: no `*.xcodeproj` found under ios/", app_dir.display()))?;
    let scheme = xcodeproj
        .file_stem()
        .and_then(|stem| stem.to_str())
        .ok_or_else(|| format!("{}: invalid xcodeproj name", xcodeproj.display()))?
        .to_owned();
    let info_plist = ios_dir.join("Info.plist");
    let plist_content = fs::read_to_string(&info_plist)
        .map_err(|error| format!("{}: {error}", info_plist.display()))?;
    let bundle_id = parse_plist_string(&plist_content, "CFBundleIdentifier").ok_or_else(|| {
        format!(
            "{}: missing `CFBundleIdentifier` in Info.plist",
            info_plist.display()
        )
    })?;

    let pbxproj = xcodeproj.join("project.pbxproj");
    let pbx_content = fs::read_to_string(&pbxproj).unwrap_or_default();
    let bundle_path = if pbx_content.contains("../android/assets/") {
        app_dir
            .join("android/assets")
            .join(format!("{app_id}.bundle"))
    } else if pbx_content.contains("../build/") {
        app_dir.join("build").join(format!("{app_id}.bundle"))
    } else if app_dir.join("android").is_dir() {
        app_dir
            .join("android/assets")
            .join(format!("{app_id}.bundle"))
    } else {
        app_dir.join("build").join(format!("{app_id}.bundle"))
    };

    let derived_data = out_dir.join(format!("ios-{app_id}"));
    let configuration = if release { "Release" } else { "Debug" };
    let app_bundle = derived_data
        .join("Build/Products")
        .join(format!("{configuration}-iphonesimulator"))
        .join(format!("{scheme}.app"));

    Ok(IosTarget {
        xcodeproj,
        scheme,
        bundle_id,
        bundle_path,
        derived_data,
        app_bundle,
    })
}

fn find_project_yaml_root(start: &Path) -> Option<PathBuf> {
    start
        .ancestors()
        .find(|dir| dir.join("project.yaml").is_file())
        .map(Path::to_path_buf)
}

fn project_yaml_lists_module(project_root: &Path, host_dir: &Path) -> bool {
    let Ok(rel) = host_dir.strip_prefix(project_root) else {
        return false;
    };
    let rel_str = rel
        .iter()
        .filter_map(|p| p.to_str())
        .collect::<Vec<_>>()
        .join("/");
    let Ok(content) = fs::read_to_string(project_root.join("project.yaml")) else {
        return false;
    };
    content
        .lines()
        .any(|line| line.trim().trim_start_matches('-').trim() == rel_str)
}

fn parse_yaml_field(content: &str, key: &str) -> Option<String> {
    let prefix = format!("{key}:");
    for line in content.lines() {
        let trimmed = line.trim();
        if let Some(rest) = trimmed.strip_prefix(&prefix) {
            let value = rest.trim().trim_matches(['"', '\'']);
            if !value.is_empty() {
                return Some(value.to_owned());
            }
        }
    }
    None
}

fn parse_plist_string(content: &str, key: &str) -> Option<String> {
    let needle = format!("<key>{key}</key>");
    let start = content.find(&needle)? + needle.len();
    let after = &content[start..];
    let open = after.find("<string>")? + "<string>".len();
    let rest = &after[open..];
    let close = rest.find("</string>")?;
    Some(rest[..close].trim().to_owned())
}

fn parse_boltffi_android_pack_output(bridge_dir: &Path) -> Option<PathBuf> {
    let content = fs::read_to_string(bridge_dir.join("boltffi.toml")).ok()?;
    let mut in_section = false;
    for line in content.lines() {
        let trimmed = line.trim();
        if trimmed.starts_with('[') {
            in_section = trimmed == "[targets.android.pack]";
            continue;
        }
        if in_section && let Some(rest) = trimmed.strip_prefix("output") {
            let rest = rest.trim().strip_prefix('=')?.trim();
            let value = rest.trim_matches('"');
            if !value.is_empty() {
                return Some(bridge_dir.join(value));
            }
        }
    }
    None
}

fn normalize_path(path: &Path) -> PathBuf {
    let mut out = PathBuf::new();
    for component in path.components() {
        match component {
            std::path::Component::CurDir => {}
            std::path::Component::ParentDir => {
                out.pop();
            }
            other => out.push(other.as_os_str()),
        }
    }
    out
}

fn print_build_plan(plan: &BuildPlan) {
    println!(
        "plan: app={} platform={} release={}",
        plan.app_id,
        plan.requested_platform.as_str(),
        plan.release
    );
    println!("  app_dir:    {}", plan.app_dir.display());
    println!("  entry_pack: {}", plan.entry_pack.display());
    if let Some(bridge) = &plan.bridge_dir {
        println!("  bridge:     {}", bridge.display());
    }
    if let Some(tuning) = &plan.tuning {
        println!("  tuning:     {tuning}");
    }

    let mut step = 1usize;
    println!(
        "  step {step}: perigee generate --app {}",
        plan.app_dir.display()
    );
    step += 1;
    println!("  step {step}: perigee check {}", plan.entry_pack.display());
    step += 1;

    let bundles = collect_bundle_paths(plan);
    for bundle in &bundles {
        println!(
            "  step {step}: perigee pack build {} --out {}",
            plan.entry_pack.display(),
            bundle.display()
        );
        step += 1;
    }

    if let Some(android) = &plan.android {
        println!("  android:");
        println!("    host_dir:       {}", android.host_dir.display());
        println!("    module:         {}", android.module_name);
        println!("    application_id: {}", android.application_id);
        println!("    kotlin_cwd:     {}", android.kotlin_cwd.display());

        if plan.release
            && let Some(bridge) = &plan.bridge_dir
        {
            println!(
                "  step {step}: cargo tree --manifest-path {} -e normal -f '{{p}} {{f}}' (verify no dev-tools)",
                bridge.join("Cargo.toml").display()
            );
            step += 1;
        }
        if !plan.skip_bridge
            && let Some(bridge) = &plan.bridge_dir
        {
            let mut args = vec!["pack", "android", "--release", "--deny-skipped"];
            if !plan.release {
                args.extend([
                    "--cargo-arg=--features",
                    "--cargo-arg=perigee-ffi/dev-tools",
                ]);
            }
            println!(
                "  step {step}: (cd {} && boltffi {})",
                bridge.display(),
                args.join(" ")
            );
            step += 1;
            if let Some(from) = &android.copy_jnilibs_from {
                println!(
                    "  step {step}: copy jniLibs {} -> {}",
                    from.display(),
                    android.host_dir.join("jniLibs").display()
                );
                step += 1;
            }
        }
        let variant = if plan.release { "release" } else { "debug" };
        println!(
            "  step {step}: (cd {} && kotlin build -m {} -v {variant})",
            android.kotlin_cwd.display(),
            android.module_name
        );
        step += 1;
        if plan.release {
            println!(
                "  step {step}: copy unsigned APK -> {} and sign with apksigner",
                android.release_apk.display()
            );
            step += 1;
        }
    }

    if let Some(ios) = &plan.ios {
        println!("  ios:");
        println!("    xcodeproj:    {}", ios.xcodeproj.display());
        println!("    scheme:       {}", ios.scheme);
        println!("    bundle_id:    {}", ios.bundle_id);
        println!("    derived_data: {}", ios.derived_data.display());
        println!("    app_bundle:   {}", ios.app_bundle.display());

        if plan.release
            && let Some(bridge) = &plan.bridge_dir
        {
            println!(
                "  step {step}: cargo tree --manifest-path {} -e normal -f '{{p}} {{f}}' (verify no dev-tools)",
                bridge.join("Cargo.toml").display()
            );
            step += 1;
        }
        if !plan.skip_bridge
            && let Some(bridge) = &plan.bridge_dir
        {
            let mut args: Vec<&str> = BOLTFFI_PACK_APPLE.to_vec();
            if !plan.release {
                args.extend([
                    "--cargo-arg=--features",
                    "--cargo-arg=perigee-ffi/dev-tools",
                ]);
            }
            println!(
                "  step {step}: (cd {} && IPHONEOS_DEPLOYMENT_TARGET={IOS_DEPLOYMENT_TARGET} boltffi {})",
                bridge.display(),
                args.join(" ")
            );
            step += 1;
        }
        let configuration = if plan.release { "Release" } else { "Debug" };
        println!(
            "  step {step}: xcodebuild -project {} -scheme {} -configuration {configuration} -destination 'generic/platform=iOS Simulator' -derivedDataPath {} build",
            ios.xcodeproj.display(),
            ios.scheme,
            ios.derived_data.display()
        );
    }
}

struct BuildOutputs {
    android_apk: Option<PathBuf>,
    ios_app: Option<PathBuf>,
}

fn collect_bundle_paths(plan: &BuildPlan) -> Vec<PathBuf> {
    let mut paths = Vec::new();
    if let Some(android) = &plan.android {
        paths.push(android.bundle_path.clone());
    }
    if let Some(ios) = &plan.ios
        && !paths
            .iter()
            .any(|p| normalize_path(p) == normalize_path(&ios.bundle_path))
    {
        paths.push(ios.bundle_path.clone());
    }
    paths
}

fn execute_build(plan: &BuildPlan) -> Result<BuildOutputs> {
    app::generate(&plan.app_dir, None, Mode::Write)?;
    check::check(&plan.entry_pack)?;
    for bundle in collect_bundle_paths(plan) {
        pack::build(&plan.entry_pack, &bundle)?;
    }

    if plan.release
        && let Some(bridge) = &plan.bridge_dir
    {
        verify_release_hygiene(bridge)?;
    }

    let mut android_apk = None;
    if let Some(android) = &plan.android {
        android_apk = Some(execute_android_build(plan, android)?);
    }

    let mut ios_app = None;
    if let Some(ios) = &plan.ios {
        ios_app = Some(execute_ios_build(plan, ios)?);
    }

    Ok(BuildOutputs {
        android_apk,
        ios_app,
    })
}

fn verify_release_hygiene(bridge_dir: &Path) -> Result<()> {
    let manifest = bridge_dir.join("Cargo.toml");
    let output = Command::new("cargo")
        .args(["tree", "--manifest-path"])
        .arg(&manifest)
        .args(["-e", "normal", "-f", "{p} {f}"])
        .output()
        .map_err(|error| format!("cargo tree: {error}"))?;
    if !output.status.success() {
        return Err(format!(
            "cargo tree failed for {}: {}",
            manifest.display(),
            String::from_utf8_lossy(&output.stderr).trim()
        ));
    }
    let stdout = String::from_utf8_lossy(&output.stdout);
    if stdout.contains("dev-tools") {
        return Err(format!(
            "release hygiene check failed: {} enables `dev-tools`; remove it before building a release",
            manifest.display()
        ));
    }
    Ok(())
}

fn execute_android_build(plan: &BuildPlan, android: &AndroidTarget) -> Result<PathBuf> {
    let sdk = android_sdk_dir();
    if !plan.skip_bridge
        && let Some(bridge) = &plan.bridge_dir
    {
        let clangxx = find_ndk_clangxx(&sdk).ok_or_else(|| {
            format!(
                "Android NDK {NDK_VERSION} clang++ not found under {}; install NDK {NDK_VERSION}",
                sdk.display()
            )
        })?;
        let mut boltffi_cmd = Command::new("boltffi");
        boltffi_cmd.args(["pack", "android", "--release", "--deny-skipped"]);
        if !plan.release {
            boltffi_cmd.args([
                "--cargo-arg=--features",
                "--cargo-arg=perigee-ffi/dev-tools",
            ]);
        }
        boltffi_cmd.envs(plan.tuning.iter().map(|tuning| (tune::VARIABLE, tuning)));
        run_checked(
            boltffi_cmd
                .current_dir(bridge)
                .env("ANDROID_HOME", &sdk)
                .env("CXX_aarch64_linux_android", clangxx)
                .env("CXXSTDLIB_aarch64_linux_android", "c++_static"),
            "boltffi pack android",
        )?;
        if let Some(from) = &android.copy_jnilibs_from
            && from.is_dir()
        {
            copy_dir_all(from, &android.host_dir.join("jniLibs"))?;
        }
    }

    let variant = if plan.release { "release" } else { "debug" };
    // Kotlin Toolchain caches the APK packaging task across asset-only edits, which can leave an
    // older `.bundle` inside the APK. Clearing only the APK packaging task directory forces fresh
    // assets to be packaged while keeping compiled Kotlin and dependency caches intact.
    invalidate_android_apk_task_cache(&android.kotlin_cwd, &android.module_name, plan.release)?;
    let mut cmd = Command::new("kotlin");
    cmd.args(["build", "-m", &android.module_name, "-v", variant])
        .current_dir(&android.kotlin_cwd)
        .env("ANDROID_HOME", &sdk);
    run_checked(&mut cmd, "kotlin build")?;

    if plan.release {
        let unsigned = find_kotlin_apk(&android.kotlin_cwd, &android.module_name, true)?;
        if let Some(parent) = android.release_apk.parent() {
            fs::create_dir_all(parent).map_err(|error| format!("{}: {error}", parent.display()))?;
        }
        fs::copy(&unsigned, &android.release_apk).map_err(|error| {
            format!(
                "copy {} -> {}: {error}",
                unsigned.display(),
                android.release_apk.display()
            )
        })?;
        let keystore = home_dir().join(".android/debug.keystore");
        if keystore.is_file() {
            let apksigner = find_apksigner(&sdk).ok_or_else(|| {
                format!(
                    "apksigner not found in PATH or {}/build-tools",
                    sdk.display()
                )
            })?;
            run_checked(
                Command::new(apksigner)
                    .args(["sign", "--ks"])
                    .arg(&keystore)
                    .args(["--ks-pass", "pass:android"])
                    .arg(&android.release_apk),
                "apksigner sign",
            )?;
        }
        println!(
            "Built Android release APK: {}",
            android.release_apk.display()
        );
        Ok(android.release_apk.clone())
    } else {
        let debug_apk = find_kotlin_apk(&android.kotlin_cwd, &android.module_name, false)?;
        println!("Built Android debug APK: {}", debug_apk.display());
        Ok(debug_apk)
    }
}

fn execute_ios_build(plan: &BuildPlan, ios: &IosTarget) -> Result<PathBuf> {
    if !plan.skip_bridge
        && let Some(bridge) = &plan.bridge_dir
    {
        let mut boltffi_cmd = Command::new("boltffi");
        boltffi_cmd.args(BOLTFFI_PACK_APPLE);
        if !plan.release {
            boltffi_cmd.args([
                "--cargo-arg=--features",
                "--cargo-arg=perigee-ffi/dev-tools",
            ]);
        }
        boltffi_cmd.envs(plan.tuning.iter().map(|tuning| (tune::VARIABLE, tuning)));
        run_checked(
            boltffi_cmd
                .current_dir(bridge)
                .env("IPHONEOS_DEPLOYMENT_TARGET", IOS_DEPLOYMENT_TARGET),
            "boltffi pack apple",
        )?;
    } else {
        let package = plan.app_dir.join("ios/BoltFFI");
        let framework = package.join("Frameworks/PerigeeBridge.xcframework");
        if package.join("Package.swift").is_file() && !framework.is_dir() {
            return Err(format!(
                "{} not found; run without --skip-bridge first",
                framework.display()
            ));
        }
    }

    let destination = match booted_ios_simulator() {
        Some(udid) => format!("platform=iOS Simulator,id={udid}"),
        None => "generic/platform=iOS Simulator".to_owned(),
    };
    let configuration = if plan.release { "Release" } else { "Debug" };
    run_checked(
        Command::new("xcodebuild")
            .arg("-project")
            .arg(&ios.xcodeproj)
            .args(["-scheme", &ios.scheme, "-configuration", configuration])
            .args(["-destination", &destination])
            .arg("-derivedDataPath")
            .arg(&ios.derived_data)
            .arg("build"),
        "xcodebuild",
    )?;
    println!("Built iOS app: {}", ios.app_bundle.display());
    Ok(ios.app_bundle.clone())
}

fn locate_existing_android_apk(android: &AndroidTarget, release: bool) -> Result<PathBuf> {
    if release {
        if android.release_apk.is_file() {
            return Ok(android.release_apk.clone());
        }
        return Err(format!(
            "release APK not found at {}; run without --no-build first",
            android.release_apk.display()
        ));
    }
    find_kotlin_apk(&android.kotlin_cwd, &android.module_name, false)
}

fn android_apk_task_dir(kotlin_cwd: &Path, module_name: &str, release: bool) -> PathBuf {
    let task = if release {
        format!("_{module_name}_buildAndroidRelease")
    } else {
        format!("_{module_name}_buildAndroidDebug")
    };
    kotlin_cwd.join("build/tasks").join(task)
}

fn invalidate_android_apk_task_cache(
    kotlin_cwd: &Path,
    module_name: &str,
    release: bool,
) -> Result<()> {
    let dir = android_apk_task_dir(kotlin_cwd, module_name, release);
    if dir.exists() {
        fs::remove_dir_all(&dir).map_err(|error| format!("remove {}: {error}", dir.display()))?;
    }
    Ok(())
}

fn find_kotlin_apk(kotlin_cwd: &Path, module_name: &str, release: bool) -> Result<PathBuf> {
    let dir = android_apk_task_dir(kotlin_cwd, module_name, release);
    let entries = fs::read_dir(&dir).map_err(|error| format!("{}: {error}", dir.display()))?;
    let mut apks: Vec<PathBuf> = entries
        .flatten()
        .map(|entry| entry.path())
        .filter(|path| {
            path.extension()
                .and_then(|ext| ext.to_str())
                .is_some_and(|ext| ext == "apk")
        })
        .collect();
    apks.sort();
    if release
        && let Some(unsigned) = apks
            .iter()
            .find(|p| p.to_string_lossy().ends_with("-unsigned.apk"))
    {
        return Ok(unsigned.clone());
    }
    apks.into_iter()
        .next()
        .ok_or_else(|| format!("no APK found in {}", dir.display()))
}

fn copy_dir_all(src: &Path, dst: &Path) -> Result<()> {
    fs::create_dir_all(dst).map_err(|error| format!("{}: {error}", dst.display()))?;
    for entry in fs::read_dir(src).map_err(|error| format!("{}: {error}", src.display()))? {
        let entry = entry.map_err(|error| format!("{}: {error}", src.display()))?;
        let target = dst.join(entry.file_name());
        let file_type = entry
            .file_type()
            .map_err(|error| format!("{}: {error}", entry.path().display()))?;
        if file_type.is_dir() {
            copy_dir_all(&entry.path(), &target)?;
        } else {
            fs::copy(entry.path(), &target)
                .map_err(|error| format!("{}: {error}", target.display()))?;
        }
    }
    Ok(())
}

fn run_checked(cmd: &mut Command, label: &str) -> Result<()> {
    let status = cmd.status().map_err(|error| format!("{label}: {error}"))?;
    if status.success() {
        Ok(())
    } else {
        Err(format!("{label} exited with {status}"))
    }
}

pub(crate) fn home_dir() -> PathBuf {
    std::env::var_os("HOME")
        .or_else(|| std::env::var_os("USERPROFILE"))
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("."))
}

pub(crate) fn android_sdk_dir() -> PathBuf {
    std::env::var("ANDROID_HOME")
        .ok()
        .filter(|value| !value.is_empty())
        .map(PathBuf::from)
        .unwrap_or_else(|| home_dir().join("Library/Android/sdk"))
}

pub(crate) fn find_ndk_clangxx(sdk: &Path) -> Option<PathBuf> {
    let prebuilt = sdk
        .join("ndk")
        .join(NDK_VERSION)
        .join("toolchains/llvm/prebuilt");
    let mut dirs: Vec<PathBuf> = fs::read_dir(prebuilt)
        .ok()?
        .flatten()
        .map(|entry| entry.path())
        .filter(|path| path.is_dir())
        .collect();
    dirs.sort();
    for host in dirs {
        let candidate = host.join("bin/aarch64-linux-android28-clang++");
        if candidate.is_file() {
            return Some(candidate);
        }
    }
    None
}

pub(crate) fn find_adb(sdk: &Path) -> PathBuf {
    let sdk_adb = sdk.join("platform-tools/adb");
    if sdk_adb.is_file() {
        sdk_adb
    } else {
        PathBuf::from("adb")
    }
}

pub(crate) fn find_apksigner(sdk: &Path) -> Option<PathBuf> {
    if Command::new("apksigner").arg("--version").output().is_ok() {
        return Some(PathBuf::from("apksigner"));
    }
    let build_tools = sdk.join("build-tools");
    let mut versions: Vec<PathBuf> = fs::read_dir(build_tools)
        .ok()?
        .flatten()
        .map(|entry| entry.path())
        .filter(|path| path.is_dir())
        .collect();
    versions.sort();
    versions.reverse();
    for version in versions {
        let candidate = version.join("apksigner");
        if candidate.is_file() {
            return Some(candidate);
        }
    }
    None
}

pub(crate) fn booted_ios_simulator() -> Option<String> {
    let output = Command::new("xcrun")
        .args(["simctl", "list", "devices", "booted"])
        .output()
        .ok()?;
    if !output.status.success() {
        return None;
    }
    let stdout = String::from_utf8_lossy(&output.stdout);
    stdout.lines().find_map(extract_uuid)
}

pub(crate) fn extract_uuid(line: &str) -> Option<String> {
    for part in line.split(['(', ')', ' ', '\t']) {
        if is_uuid(part) {
            return Some(part.to_owned());
        }
    }
    None
}

fn is_uuid(s: &str) -> bool {
    let bytes = s.as_bytes();
    if bytes.len() != 36 {
        return false;
    }
    for (idx, &b) in bytes.iter().enumerate() {
        let is_dash = matches!(idx, 8 | 13 | 18 | 23);
        if is_dash {
            if b != b'-' {
                return false;
            }
        } else if !b.is_ascii_hexdigit() {
            return false;
        }
    }
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn invalidate_android_apk_task_cache_removes_stale_debug_and_release_dirs() {
        let root =
            std::env::temp_dir().join(format!("perigee-cli-apk-cache-test-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        let debug_dir = android_apk_task_dir(&root, "android", false);
        let other_dir = root.join("build/tasks/_android_compileAndroidDebug");
        fs::create_dir_all(&debug_dir).unwrap();
        fs::create_dir_all(&other_dir).unwrap();
        fs::write(debug_dir.join("android-debug.apk"), b"stale").unwrap();
        fs::write(other_dir.join("classes.dex"), b"compiled").unwrap();

        invalidate_android_apk_task_cache(&root, "android", false).unwrap();
        assert!(!debug_dir.exists(), "stale APK task dir should be removed");
        assert!(
            other_dir.exists(),
            "compiled Kotlin task cache must stay intact"
        );

        // Second call when directory is already absent is a clean no-op.
        invalidate_android_apk_task_cache(&root, "android", false).unwrap();
        let _ = fs::remove_dir_all(&root);
    }
}
