//! End-to-end tests for `new`, `init`, `build`, `run`, and `doctor`.

#![forbid(unsafe_code)]

mod common;

use std::fs;
use std::path::Path;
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
