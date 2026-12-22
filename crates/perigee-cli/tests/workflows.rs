//! End-to-end tests for `new`, `init`, `build`, `run`, and `doctor`.

#![forbid(unsafe_code)]

mod common;

use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};

use common::{folder, perigee, repository, write};
use serde_json::Value;

fn run_perigee(args: &[&str], cwd: Option<&Path>) -> Output {
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_perigee"));
    cmd.args(args);
    if let Some(dir) = cwd {
        cmd.current_dir(dir);
    }
    cmd.output().expect("run perigee")
}

fn run_ok(args: &[&str], cwd: Option<&Path>) -> String {
    let output = run_perigee(args, cwd);
    let stdout = String::from_utf8(output.stdout).expect("UTF-8 stdout");
    let stderr = String::from_utf8(output.stderr).expect("UTF-8 stderr");
    assert!(
        output.status.success(),
        "perigee {:?} failed:\nstdout:\n{stdout}\nstderr:\n{stderr}",
        args
    );
    stdout
}

fn run_err(args: &[&str], cwd: Option<&Path>) -> String {
    let output = run_perigee(args, cwd);
    let stdout = String::from_utf8(output.stdout).expect("UTF-8 stdout");
    let stderr = String::from_utf8(output.stderr).expect("UTF-8 stderr");
    assert!(
        !output.status.success(),
        "expected perigee {:?} to fail, but it succeeded:\nstdout:\n{stdout}",
        args
    );
    format!("{stdout}{stderr}")
}

#[test]
fn new_scaffolds_view_and_compose_apps_passing_check_and_pack_build() {
    let root = folder("workflows_new");
    let repo = repository();
    let repo_str = repo.to_str().expect("UTF-8 repo");

    // 1. Default view renderer app.
    let view_dir = root.join("my-counter");
    let view_str = view_dir.to_str().expect("UTF-8 path");
    let out = run_ok(
        &[
            "new",
            "my-counter",
            "--dir",
            view_str,
            "--renderer",
            "view",
            "--perigee-root",
            repo_str,
        ],
        None,
    );
    assert!(out.contains("Created Perigee app `my-counter`"), "{out}");

    assert!(view_dir.join("perigee.json").is_file());
    assert!(view_dir.join("lua/pack.json").is_file());
    assert!(view_dir.join("lua/main.luau").is_file());
    assert!(view_dir.join("lua/.luaurc").is_file());
    assert!(view_dir.join(".perigee/luau/perigee/std.luau").is_file());
    assert!(view_dir.join("bridge/Cargo.toml").is_file());
    assert!(view_dir.join("bridge/boltffi.toml").is_file());
    assert!(view_dir.join("bridge/src/lib.rs").is_file());
    assert!(view_dir.join("android/module.yaml").is_file());
    assert!(view_dir.join("android/proguard-rules.pro").is_file());
    assert!(view_dir.join("android/src/AndroidManifest.xml").is_file());
    assert!(view_dir.join("android/src/MainActivity.kt").is_file());
    assert!(view_dir.join("ios/Info.plist").is_file());
    assert!(view_dir.join("ios/Sources/AppDelegate.swift").is_file());
    assert!(
        view_dir
            .join("ios/Sources/MainViewController.swift")
            .is_file()
    );
    assert!(
        view_dir
            .join("ios/MyCounter.xcodeproj/project.pbxproj")
            .is_file()
    );

    let bridge_toml = fs::read_to_string(view_dir.join("bridge/Cargo.toml")).expect("Cargo.toml");
    assert!(!bridge_toml.contains("dev-tools"), "{bridge_toml}");
    let view_yaml = fs::read_to_string(view_dir.join("android/module.yaml")).expect("module.yaml");
    assert!(
        view_yaml.contains("applicationId: dev.perigee.mycounter"),
        "{view_yaml}"
    );
    assert!(view_yaml.contains("enabled: false"), "{view_yaml}");
    assert!(view_yaml.contains("//android/perigee-view"), "{view_yaml}");

    // Must pass real `perigee check` and `perigee pack build`.
    let view_lua = view_dir.join("lua");
    let view_lua_str = view_lua.to_str().expect("UTF-8");
    perigee(&["check", view_lua_str]).expect("view app passes perigee check");
    let view_bundle = view_dir.join("android/assets/my-counter.bundle");
    perigee(&[
        "pack",
        "build",
        view_lua_str,
        "--out",
        view_bundle.to_str().expect("UTF-8"),
    ])
    .expect("view app passes perigee pack build");
    assert!(fs::metadata(&view_bundle).expect("bundle").len() > 0);

    // Refuses non-empty directory.
    let err = run_err(&["new", "my-counter", "--dir", view_str], None);
    assert!(err.contains("not empty"), "{err}");

    // 2. Compose renderer app with --no-ios.
    let compose_dir = root.join("compose-app");
    let compose_str = compose_dir.to_str().expect("UTF-8");
    run_ok(
        &[
            "new",
            "compose-app",
            "--dir",
            compose_str,
            "--renderer",
            "compose",
            "--no-ios",
            "--perigee-root",
            repo_str,
        ],
        None,
    );
    assert!(!compose_dir.join("ios").exists());
    let compose_yaml =
        fs::read_to_string(compose_dir.join("android/module.yaml")).expect("compose module.yaml");
    assert!(compose_yaml.contains("enabled: true"), "{compose_yaml}");
    assert!(
        compose_yaml.contains("//android/perigee-compose"),
        "{compose_yaml}"
    );
    let compose_lua = compose_dir.join("lua");
    perigee(&["check", compose_lua.to_str().expect("UTF-8")])
        .expect("compose app passes perigee check");
    let compose_bundle = compose_dir.join("android/assets/compose-app.bundle");
    perigee(&[
        "pack",
        "build",
        compose_lua.to_str().expect("UTF-8"),
        "--out",
        compose_bundle.to_str().expect("UTF-8"),
    ])
    .expect("compose app passes perigee pack build");

    // 3. iOS-only app (--no-android).
    let ios_only_dir = root.join("ios-only");
    run_ok(
        &[
            "new",
            "ios-only",
            "--dir",
            ios_only_dir.to_str().expect("UTF-8"),
            "--no-android",
            "--perigee-root",
            repo_str,
        ],
        None,
    );
    assert!(!ios_only_dir.join("android").exists());
    assert!(
        ios_only_dir
            .join("ios/IosOnly.xcodeproj/project.pbxproj")
            .is_file()
    );
    perigee(&["check", ios_only_dir.join("lua").to_str().expect("UTF-8")])
        .expect("ios-only app passes perigee check");

    // Invalid name fails.
    let bad = run_err(&["new", "BadName"], Some(&root));
    assert!(bad.contains("invalid app name"), "{bad}");
}

#[test]
fn init_scaffolds_current_dir_and_refuses_existing_perigee_json() {
    let root = folder("workflows_init");
    let app_dir = root.join("Sample_App");
    write(&app_dir.join("README.md"), "# Existing notes\n");

    let repo = repository();
    let out = run_ok(
        &["init", "--perigee-root", repo.to_str().expect("UTF-8 repo")],
        Some(&app_dir),
    );
    assert!(out.contains("Created Perigee app `sample_app`"), "{out}");
    assert!(app_dir.join("README.md").is_file());
    assert!(app_dir.join("perigee.json").is_file());
    assert!(app_dir.join("lua/.luaurc").is_file());

    perigee(&["check", app_dir.join("lua").to_str().expect("UTF-8")])
        .expect("initialized app passes perigee check");

    // Running init a second time must refuse.
    let err = run_err(&["init"], Some(&app_dir));
    assert!(err.contains("already exists"), "{err}");
}

#[test]
fn build_dry_run_resolves_cards_tracker_and_scaffolded_apps() {
    let repo = repository();
    let cards = repo.join("samples/cards");
    let cards_str = cards.to_str().expect("UTF-8");

    // Cards Compose (default from perigee.json).
    let out = run_ok(&["build", cards_str, "--dry-run"], None);
    assert!(
        out.contains("plan: app=cards platform=all release=false"),
        "{out}"
    );
    assert!(out.contains("application_id: dev.perigee.cards"), "{out}");
    assert!(out.contains("kotlin build -m android -v debug"), "{out}");
    assert!(out.contains("cards.bundle"), "{out}");

    // Cards retained View renderer override.
    let out = run_ok(
        &["build", cards_str, "--renderer", "view", "--dry-run"],
        None,
    );
    assert!(
        out.contains("application_id: dev.perigee.cards.view"),
        "{out}"
    );
    assert!(
        out.contains("kotlin build -m view-android -v debug"),
        "{out}"
    );
    assert!(out.contains("copy jniLibs"), "{out}");

    // Cards iOS (explicitly requested even though perigee.json only lists android).
    let out = run_ok(
        &["build", cards_str, "--platform", "ios", "--dry-run"],
        None,
    );
    assert!(
        out.contains("plan: app=cards platform=ios release=false"),
        "{out}"
    );
    assert!(out.contains("PerigeeCards.xcodeproj"), "{out}");
    assert!(out.contains("scheme:       PerigeeCards"), "{out}");
    assert!(out.contains("bundle_id:    dev.perigee.cards.ios"), "{out}");
    assert!(out.contains("xcodebuild -project"), "{out}");

    // Cards release mode includes dev-tools hygiene check and apksigner.
    let out = run_ok(&["build", cards_str, "--release", "--dry-run"], None);
    assert!(
        out.contains("plan: app=cards platform=all release=true"),
        "{out}"
    );
    assert!(out.contains("verify no dev-tools"), "{out}");
    assert!(out.contains("kotlin build -m android -v release"), "{out}");
    assert!(out.contains("cards-android-release.apk"), "{out}");
    assert!(out.contains("apksigner"), "{out}");

    // Tracker sample.
    let tracker = repo.join("samples/tracker");
    let out = run_ok(
        &["build", tracker.to_str().expect("UTF-8"), "--dry-run"],
        None,
    );
    assert!(out.contains("plan: app=tracker"), "{out}");
    assert!(out.contains("application_id: dev.perigee.tracker"), "{out}");
    assert!(
        out.contains("kotlin build -m tracker-android -v debug"),
        "{out}"
    );
    assert!(out.contains("tracker.bundle"), "{out}");

    // Scaffolded app with both Android and iOS builds both under `--platform all`.
    let root = folder("workflows_build_scaffolded");
    let app_dir = root.join("demo-app");
    run_ok(
        &[
            "new",
            "demo-app",
            "--dir",
            app_dir.to_str().expect("UTF-8"),
            "--perigee-root",
            repo.to_str().expect("UTF-8"),
        ],
        None,
    );
    let out = run_ok(
        &[
            "build",
            app_dir.to_str().expect("UTF-8"),
            "--platform",
            "all",
            "--dry-run",
        ],
        None,
    );
    assert!(out.contains("application_id: dev.perigee.demoapp"), "{out}");
    assert!(
        out.contains("bundle_id:    dev.perigee.demoapp.ios"),
        "{out}"
    );
    assert!(out.contains("DemoApp.xcodeproj"), "{out}");
}

#[test]
fn tuning_reaches_the_bridge_or_says_why_not() {
    let repo = repository();
    let root = folder("workflows_tuning");
    let app = root.join("demo-app");
    let app_str = app.to_str().expect("UTF-8");
    let perigee_root = repo.to_str().expect("UTF-8");
    let new = [
        "new",
        "demo-app",
        "--dir",
        app_str,
        "--perigee-root",
        perigee_root,
    ];
    run_ok(&new, None);
    let build = |more: &[&'static str]| {
        let mut args = vec!["build", app_str, "--dry-run", "--platform", "android"];
        args.extend(more);
        args
    };
    let tune = ["--tune", "limits.turn_ms=400"];

    // A bridge that ignores the numbers would look as if they had no effect.
    let err = run_err(&build(&tune), None);
    assert!(err.contains("never reads PERIGEE_TUNING"), "{err}");

    let bridge = app.join("bridge/src/lib.rs");
    let source = std::fs::read_to_string(&bridge).expect("a bridge");
    let reads =
        format!("{source}\npub const TUNING: Option<&str> = option_env!(\"PERIGEE_TUNING\");\n");
    std::fs::write(&bridge, reads).expect("written");
    let manifest = app.join("perigee.json");
    let text = std::fs::read_to_string(&manifest).expect("a manifest");
    let mut json: serde_json::Value = serde_json::from_str(&text).expect("JSON");
    json["tuning"] = serde_json::json!({
        "all": { "limits.turn_ms": 300 },
        "release": { "insights.detail_rate": 0.05 },
    });
    std::fs::write(&manifest, json.to_string()).expect("written");

    let out = run_ok(&build(&["--release"]), None);
    let expected = "tuning:     insights.detail_rate=0.05,limits.turn_ms=300";
    assert!(out.contains(expected), "{out}");
    let out = run_ok(&build(&tune), None);
    assert!(out.contains("tuning:     limits.turn_ms=400\n"), "{out}");

    let err = run_err(&build(&["--tune", "limits.turn=1"]), None);
    assert!(err.contains("no such limit"), "{err}");
    let err = run_err(&build(&[tune[0], tune[1], "--skip-bridge"]), None);
    assert!(
        err.contains("--skip-bridge") || err.contains("can't skip"),
        "{err}"
    );
}

#[test]
fn run_dry_run_enforces_emulator_only_and_resolves_android_and_ios() {
    let repo = repository();
    let cards = repo.join("samples/cards");
    let cards_str = cards.to_str().expect("UTF-8");

    // Physical device serial MUST be rejected, even in --dry-run.
    let err = run_err(
        &[
            "run",
            "android",
            cards_str,
            "--device",
            "R5CT12345",
            "--dry-run",
        ],
        None,
    );
    assert!(
        err.contains("refusing non-emulator device 'R5CT12345'"),
        "{err}"
    );

    // Emulator serial succeeds and prints adb install + launch.
    let out = run_ok(
        &[
            "run",
            "android",
            cards_str,
            "--device",
            "emulator-5554",
            "--dry-run",
        ],
        None,
    );
    assert!(
        out.contains("run: platform=android device=emulator-5554"),
        "{out}"
    );
    assert!(
        out.contains("adb -s emulator-5554 install -r --no-incremental"),
        "{out}"
    );
    assert!(
        out.contains("adb -s emulator-5554 shell am start -W -n dev.perigee.cards/.MainActivity"),
        "{out}"
    );

    // iOS simulator run resolves xcrun simctl install + launch.
    let out = run_ok(&["run", "ios", cards_str, "--dry-run"], None);
    assert!(out.contains("run: platform=ios"), "{out}");
    assert!(out.contains("bundle_id: dev.perigee.cards.ios"), "{out}");
    assert!(out.contains("xcrun simctl install"), "{out}");
    assert!(
        out.contains("xcrun simctl launch") && out.contains("dev.perigee.cards.ios"),
        "{out}"
    );
}

#[test]
fn doctor_runs_and_emits_valid_json() {
    let text_out = run_perigee(&["doctor"], None);
    let stdout = String::from_utf8(text_out.stdout).expect("UTF-8 stdout");
    assert!(stdout.contains("Core:"), "{stdout}");
    assert!(stdout.contains("rustc"), "{stdout}");
    assert!(stdout.contains("cargo"), "{stdout}");

    let json_out = run_perigee(&["doctor", "--json"], None);
    let json_stdout = String::from_utf8(json_out.stdout).expect("UTF-8 stdout");
    let parsed: Value = serde_json::from_str(&json_stdout)
        .unwrap_or_else(|error| panic!("invalid doctor --json ({error}):\n{json_stdout}"));
    assert!(parsed.get("ok").and_then(Value::as_bool).is_some());
    let checks = parsed
        .get("checks")
        .and_then(Value::as_array)
        .expect("checks array");
    assert!(!checks.is_empty());

    let find = |name: &str| {
        checks
            .iter()
            .find(|item| item.get("name").and_then(Value::as_str) == Some(name))
            .unwrap_or_else(|| panic!("missing check `{name}` in {json_stdout}"))
    };
    assert_eq!(find("rustc")["status"], "ok");
    assert_eq!(find("cargo")["status"], "ok");
    assert_eq!(find("luau-analyze")["status"], "ok");
}

/// Creates an app against this repository and returns its folder.
fn scaffold_app(root: &Path, name: &str, extra: &[&str]) -> PathBuf {
    let dir = root.join(name);
    let repo = repository();
    let mut args = vec![
        "new",
        name,
        "--dir",
        dir.to_str().expect("UTF-8"),
        "--perigee-root",
        repo.to_str().expect("UTF-8"),
    ];
    args.extend_from_slice(extra);
    run_ok(&args, None);
    dir
}

fn read(path: &Path) -> String {
    fs::read_to_string(path).unwrap_or_else(|error| panic!("{}: {error}", path.display()))
}

/// The Swift function that starts with `signature`, up to the next member.
fn swift_member<'a>(source: &'a str, signature: &str) -> &'a str {
    let start = source
        .find(signature)
        .unwrap_or_else(|| panic!("no `{signature}` in:\n{source}"));
    let rest = &source[start..];
    &rest[..rest.find("\n    }\n").expect("end of member")]
}

/// Every Apple output in `boltffi.toml`, resolved from the bridge folder.
fn apple_outputs(app: &Path) -> Vec<PathBuf> {
    let toml = read(&app.join("bridge/boltffi.toml"));
    let mut section = "";
    let mut found = Vec::new();
    for line in toml.lines() {
        if line.starts_with('[') {
            section = line;
        } else if section.starts_with("[targets.apple")
            && let Some(value) = line.strip_prefix("output = ")
        {
            let mut path = app.join("bridge");
            for part in value.trim_matches('"').split('/') {
                if part == ".." {
                    path.pop();
                } else {
                    path.push(part);
                }
            }
            found.push(path);
        }
    }
    found
}

#[test]
fn generated_ios_bridges_stay_inside_their_own_app() {
    let root = folder("workflows_ios_paths");
    for name in ["first-app", "second-app"] {
        let app = scaffold_app(&root, name, &[]);
        let outputs = apple_outputs(&app);
        assert_eq!(outputs.len(), 3, "{outputs:?}");
        for output in outputs {
            assert!(
                output.starts_with(&app),
                "{} leaves the app",
                output.display()
            );
        }

        let package = app.join("ios/BoltFFI");
        let manifest = read(&package.join("Package.swift"));
        assert!(
            manifest.contains("Frameworks/PerigeeBridge.xcframework"),
            "{manifest}"
        );
        // The adapter stays shared. Only the generated bridge belongs to the app.
        let adapter = package.join("Sources/PerigeeBoltFFI/BoltFfiEngine.swift");
        assert_eq!(
            read(&adapter),
            read(&repository().join("ios/Sources/PerigeeBoltFFI/BoltFfiEngine.swift"))
        );
        assert!(package.join("FFI/include/module.modulemap").is_file());

        let project = if name == "first-app" {
            "ios/FirstApp.xcodeproj/project.pbxproj"
        } else {
            "ios/SecondApp.xcodeproj/project.pbxproj"
        };
        let project = read(&app.join(project));
        assert!(project.contains("relativePath = \"BoltFFI\";"), "{project}");
        assert!(!project.contains("ios/BoltFFI"), "{project}");
    }

    let android_only = scaffold_app(&root, "android-only", &["--no-ios"]);
    assert!(!android_only.join("ios").exists());
}

#[test]
fn generated_ios_host_recovers_confirms_and_repaints() {
    let root = folder("workflows_ios_host");
    let app = scaffold_app(&root, "host-app", &[]);
    let controller = read(&app.join("ios/Sources/MainViewController.swift"));

    let style = swift_member(&controller, "func paletteChanged()");
    assert!(style.contains("themeRevision &+= 1"), "{style}");
    assert!(!style.contains("metricsGeneration"), "{style}");
    let metrics = swift_member(&controller, "func textSizeChanged()");
    assert!(metrics.contains("metricsGeneration &+= 1"), "{metrics}");
    assert!(!metrics.contains("themeRevision"), "{metrics}");
    let offer = swift_member(&controller, "func offerSurroundings()");
    assert!(
        offer.contains("traitCollection: traitCollection,"),
        "{offer}"
    );

    assert!(controller.contains("onProblem:"), "{controller}");
    assert!(controller.contains("usableRoot:"), "{controller}");

    let recovery = read(&app.join("ios/Sources/RecoveryView.swift"));
    assert!(!recovery.contains("import Perigee"), "{recovery}");
    assert!(controller.contains("\"Try again\""), "{controller}");
    assert!(controller.contains("\"Close\""), "{controller}");
    let project = read(&app.join("ios/HostApp.xcodeproj/project.pbxproj"));
    assert!(
        project.contains("RecoveryView.swift in Sources */,"),
        "{project}"
    );
}

#[test]
fn generated_android_hosts_recover_and_confirm() {
    let root = folder("workflows_android_host");
    for renderer in ["view", "compose"] {
        let app = scaffold_app(
            &root,
            &format!("{renderer}-host"),
            &["--renderer", renderer, "--no-ios"],
        );
        let activity = read(&app.join("android/src/MainActivity.kt"));
        assert!(activity.contains("confirmHealthy()"), "{activity}");
        assert!(activity.contains("recoveryView("), "{activity}");
        // A queued start has to run even after a stop, because it closes its own late engine.
        assert!(
            !activity.contains("removeCallbacksAndMessages"),
            "{activity}"
        );
        // Registration follows perigee.json, so a new plugin needs no change here.
        assert!(
            activity.contains("import dev.perigee.app.plugins\n"),
            "{activity}"
        );
        assert!(activity.contains("plugins(),"), "{activity}");
        assert!(!activity.contains("Plugin()"), "{activity}");
        let registration = read(&app.join("android/src/Plugins.kt"));
        assert_eq!(registration, read(&app.join(".perigee/android/Plugins.kt")));
        let interface = format!("import dev.perigee.{renderer}.");
        assert!(registration.contains(&interface), "{registration}");
        // Generated bridge types stay behind the adapter.
        assert!(!activity.contains("boltffi.generated"), "{activity}");

        let recovery = read(&app.join("android/src/Recovery.kt"));
        assert!(recovery.contains("\"Try again\""), "{recovery}");
        assert!(recovery.contains("\"Close\""), "{recovery}");
        // Recovery must work when the engine, its plugins and Compose do not.
        assert!(!recovery.contains("import dev.perigee"), "{recovery}");
        assert!(!recovery.contains("import androidx"), "{recovery}");
    }
}

/// Puts stand-ins for the native tools first on `PATH`. `boltffi` accepts only the options of
/// `pack apple` in the pinned 0.32.1 and every call is logged.
#[cfg(unix)]
fn fake_native_tools(dir: &Path) -> (std::ffi::OsString, PathBuf) {
    use std::os::unix::fs::PermissionsExt;

    let log = dir.join("calls.log");
    let record = format!("echo \"${{0##*/}} $*\" >> '{}'\n", log.display());
    let boltffi = format!(
        "#!/bin/sh\n{record}test \"$1 $2\" = 'pack apple' || exit 2\nshift 2\n\
         for arg in \"$@\"; do case \"$arg\" in --release|--deny-skipped|--cargo-arg=*) ;; *) exit 2 ;; esac; done\n\
         test \"$IPHONEOS_DEPLOYMENT_TARGET\" = 17.0 || exit 3\n"
    );
    write(&dir.join("boltffi"), &boltffi);
    write(&dir.join("xcodebuild"), &format!("#!/bin/sh\n{record}"));
    write(&dir.join("xcrun"), "#!/bin/sh\nexit 1\n");
    for tool in ["boltffi", "xcodebuild", "xcrun"] {
        fs::set_permissions(dir.join(tool), fs::Permissions::from_mode(0o755)).expect("chmod");
    }
    let mut paths = vec![dir.to_path_buf()];
    paths.extend(std::env::split_paths(
        &std::env::var_os("PATH").unwrap_or_default(),
    ));
    (std::env::join_paths(paths).expect("PATH"), log)
}

#[cfg(unix)]
#[test]
fn ios_build_calls_boltffi_with_supported_options() {
    let root = folder("workflows_ios_build");
    let app = scaffold_app(&root, "build-app", &["--no-android"]);
    let app_str = app.to_str().expect("UTF-8");

    let plan = run_ok(&["build", app_str, "--platform", "ios", "--dry-run"], None);
    assert!(
        plan.contains(
            "IPHONEOS_DEPLOYMENT_TARGET=17.0 boltffi pack apple --release --deny-skipped --cargo-arg=--features --cargo-arg=perigee-ffi/dev-tools"
        ),
        "{plan}"
    );
    assert!(!plan.contains("--simulator-only"), "{plan}");
    let release_plan = run_ok(
        &[
            "build",
            app_str,
            "--platform",
            "ios",
            "--release",
            "--dry-run",
        ],
        None,
    );
    assert!(
        release_plan.contains("boltffi pack apple --release --deny-skipped\n")
            || !release_plan.contains("--cargo-arg=perigee-ffi/dev-tools"),
        "{release_plan}"
    );

    let (path, log) = fake_native_tools(&root.join("tools"));
    let build = |extra: &[&str]| {
        Command::new(env!("CARGO_BIN_EXE_perigee"))
            .args(["build", app_str, "--platform", "ios"])
            .args(extra)
            .env("PATH", &path)
            .output()
            .expect("run perigee")
    };

    // Another app's bridge must never stand in for one that was not built.
    let skipped = build(&["--skip-bridge"]);
    assert!(!skipped.status.success());
    let message = String::from_utf8_lossy(&skipped.stderr).into_owned();
    assert!(message.contains("without --skip-bridge"), "{message}");
    assert!(!log.exists(), "{}", read(&log));

    let built = build(&[]);
    assert!(
        built.status.success(),
        "{}",
        String::from_utf8_lossy(&built.stderr)
    );
    let calls = read(&log);
    assert!(
        calls.starts_with("boltffi pack apple --release --deny-skipped --cargo-arg=--features --cargo-arg=perigee-ffi/dev-tools\nxcodebuild "),
        "{calls}"
    );
}

#[cfg(unix)]
#[test]
fn init_with_embedded_perigee_scaffolds_isolated_android_project() {
    let root = folder("workflows_embedded_perigee");
    let app = root.join("my-app");
    let embedded = app.join("perigee");
    let repo = repository();

    fs::create_dir_all(embedded.join("android/perigee-boltffi/src")).expect("android dir");
    fs::create_dir_all(embedded.join("ios/Sources/PerigeeBoltFFI")).expect("ios dir");
    std::os::unix::fs::symlink(repo.join("crates"), embedded.join("crates")).expect("crates link");
    std::os::unix::fs::symlink(repo.join("lua"), embedded.join("lua")).expect("lua link");
    fs::copy(
        repo.join("android/perigee-boltffi/src/BoltFfiEngine.kt"),
        embedded.join("android/perigee-boltffi/src/BoltFfiEngine.kt"),
    )
    .expect("copy BoltFfiEngine.kt");
    fs::copy(
        repo.join("ios/Sources/PerigeeBoltFFI/BoltFfiEngine.swift"),
        embedded.join("ios/Sources/PerigeeBoltFFI/BoltFfiEngine.swift"),
    )
    .expect("copy BoltFfiEngine.swift");

    let app_str = app.to_str().expect("UTF-8 app");
    run_ok(
        &[
            "init",
            "--dir",
            app_str,
            "--name",
            "my-app",
            "--perigee-root",
            embedded.to_str().expect("UTF-8 embedded"),
        ],
        None,
    );

    let project_yaml = read(&app.join("project.yaml"));
    assert!(
        project_yaml.contains("- perigee/android/perigee-api"),
        "{project_yaml}"
    );
    assert!(
        project_yaml.contains("- perigee/android/perigee-view"),
        "{project_yaml}"
    );
    assert!(project_yaml.contains("- android/boltffi"), "{project_yaml}");
    assert!(project_yaml.contains("- android\n"), "{project_yaml}");

    let boltffi_yaml = read(&app.join("android/boltffi/module.yaml"));
    assert!(
        boltffi_yaml.contains("- //perigee/android/perigee-api: exported"),
        "{boltffi_yaml}"
    );
    assert!(app.join("android/boltffi/src/BoltFfiEngine.kt").exists());
    assert!(
        read(&app.join("android/boltffi/.gitignore")).contains("/src/generated/"),
        "boltffi .gitignore"
    );

    let app_yaml = read(&app.join("android/module.yaml"));
    assert!(app_yaml.contains("- //android/boltffi"), "{app_yaml}");
    assert!(
        app_yaml.contains("- //perigee/android/perigee-view"),
        "{app_yaml}"
    );

    let boltffi_toml = read(&app.join("bridge/boltffi.toml"));
    assert!(
        boltffi_toml.contains(r#"output = "../android/boltffi/src/generated""#),
        "{boltffi_toml}"
    );

    let plan = run_ok(
        &["build", app_str, "--platform", "android", "--dry-run"],
        None,
    );
    assert!(plan.contains("kotlin build -m android -v debug"), "{plan}");
}
