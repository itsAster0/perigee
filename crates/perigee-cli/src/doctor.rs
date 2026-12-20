//! Checks local toolchains, SDKs, emulators, and simulators (`perigee doctor`).

#![forbid(unsafe_code)]

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

use serde::Serialize;

use crate::Result;
use crate::build::{
    NDK_VERSION, android_sdk_dir, extract_uuid, find_adb, find_apksigner, find_ndk_clangxx,
};
use crate::emit::pretty;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum DoctorPlatform {
    All,
    Android,
    Ios,
}

impl DoctorPlatform {
    fn parse(raw: Option<&str>) -> Result<Self> {
        match raw.unwrap_or("all") {
            "all" => Ok(Self::All),
            "android" => Ok(Self::Android),
            "ios" => Ok(Self::Ios),
            other => Err(format!(
                "unknown platform `{other}` (expected `all`, `android`, or `ios`)"
            )),
        }
    }

    fn includes_android(self) -> bool {
        matches!(self, Self::All | Self::Android)
    }

    fn includes_ios(self) -> bool {
        matches!(self, Self::All | Self::Ios)
    }
}

pub struct DoctorOptions {
    pub platform: Option<String>,
    pub json: bool,
    pub strict: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
enum Status {
    Ok,
    Warn,
    Missing,
}

impl Status {
    fn tag(self) -> &'static str {
        match self {
            Self::Ok => "[OK]     ",
            Self::Warn => "[WARN]   ",
            Self::Missing => "[MISSING]",
        }
    }
}

#[derive(Serialize)]
struct CheckItem {
    group: &'static str,
    name: String,
    status: Status,
    detail: String,
    hint: Option<String>,
}

#[derive(Serialize)]
struct DoctorReport {
    ok: bool,
    checks: Vec<CheckItem>,
}

pub fn run(opts: DoctorOptions) -> Result<()> {
    let platform = DoctorPlatform::parse(opts.platform.as_deref())?;
    let mut checks = Vec::new();

    check_core(platform, &mut checks);
    if platform.includes_android() {
        check_android(&mut checks);
    }
    if platform.includes_ios() {
        check_ios(&mut checks);
    }

    let ok = !checks
        .iter()
        .any(|item| item.status == Status::Missing || (opts.strict && item.status == Status::Warn));

    if opts.json {
        let report = DoctorReport { ok, checks };
        let value = serde_json::to_value(&report).map_err(|error| error.to_string())?;
        print!("{}", pretty(&value));
    } else {
        print_human(&checks);
    }

    if ok {
        Ok(())
    } else if opts.json {
        Err(String::new())
    } else {
        Err("doctor reported missing or failing checks".to_owned())
    }
}

fn check_core(platform: DoctorPlatform, out: &mut Vec<CheckItem>) {
    out.push(probe_command(
        "core",
        "rustc",
        "rustc",
        &["--version"],
        "install Rust via rustup or `mise install`",
    ));
    out.push(probe_command(
        "core",
        "cargo",
        "cargo",
        &["--version"],
        "install Rust via rustup or `mise install`",
    ));
    out.push(probe_luau_analyze());
    out.push(probe_command(
        "core",
        "luau-lsp",
        "luau-lsp",
        &["--version"],
        "run `mise install` to install luau-lsp",
    ));
    out.push(probe_command(
        "core",
        "boltffi",
        "boltffi",
        &["--version"],
        "run `mise install` to install boltffi_cli",
    ));

    let installed_targets = rustup_installed_targets();
    if platform.includes_android() {
        out.push(check_rustup_target(
            "aarch64-linux-android",
            installed_targets.as_deref(),
        ));
    }
    if platform.includes_ios() {
        out.push(check_rustup_target(
            "aarch64-apple-ios-sim",
            installed_targets.as_deref(),
        ));
    }
}

fn check_android(out: &mut Vec<CheckItem>) {
    let sdk = android_sdk_dir();
    if sdk.is_dir() {
        out.push(CheckItem {
            group: "android",
            name: "android-sdk".to_owned(),
            status: Status::Ok,
            detail: sdk.display().to_string(),
            hint: None,
        });
    } else {
        out.push(CheckItem {
            group: "android",
            name: "android-sdk".to_owned(),
            status: Status::Missing,
            detail: format!("not found at {}", sdk.display()),
            hint: Some(
                "install the Android SDK and set ANDROID_HOME (defaults to ~/Library/Android/sdk)"
                    .to_owned(),
            ),
        });
    }

    let ndk_dir = sdk.join("ndk").join(NDK_VERSION);
    if let Some(clangxx) = find_ndk_clangxx(&sdk) {
        out.push(CheckItem {
            group: "android",
            name: format!("android-ndk-{NDK_VERSION}"),
            status: Status::Ok,
            detail: clangxx.display().to_string(),
            hint: None,
        });
    } else if ndk_dir.is_dir() {
        out.push(CheckItem {
            group: "android",
            name: format!("android-ndk-{NDK_VERSION}"),
            status: Status::Warn,
            detail: format!(
                "{} exists, but aarch64-linux-android28-clang++ was not found",
                ndk_dir.display()
            ),
            hint: Some(format!("reinstall Android NDK {NDK_VERSION}")),
        });
    } else {
        out.push(CheckItem {
            group: "android",
            name: format!("android-ndk-{NDK_VERSION}"),
            status: Status::Missing,
            detail: format!("not found at {}", ndk_dir.display()),
            hint: Some(format!("install NDK {NDK_VERSION} via sdkmanager")),
        });
    }

    let adb_path = find_adb(&sdk);
    out.push(probe_command_path(
        "android",
        "adb",
        &adb_path,
        &["version"],
        "install Android SDK platform-tools",
    ));

    match find_apksigner(&sdk) {
        Some(path) => out.push(CheckItem {
            group: "android",
            name: "apksigner".to_owned(),
            status: Status::Ok,
            detail: path.display().to_string(),
            hint: None,
        }),
        None => out.push(CheckItem {
            group: "android",
            name: "apksigner".to_owned(),
            status: Status::Missing,
            detail: "not found in PATH or $ANDROID_HOME/build-tools".to_owned(),
            hint: Some("install Android SDK build-tools".to_owned()),
        }),
    }

    match find_apkanalyzer(&sdk) {
        Some(path) => out.push(CheckItem {
            group: "android",
            name: "apkanalyzer".to_owned(),
            status: Status::Ok,
            detail: path.display().to_string(),
            hint: None,
        }),
        None => out.push(CheckItem {
            group: "android",
            name: "apkanalyzer".to_owned(),
            status: Status::Missing,
            detail: "not found in PATH or $ANDROID_HOME/cmdline-tools".to_owned(),
            hint: Some("install Android SDK command-line tools".to_owned()),
        }),
    }

    out.push(probe_command(
        "android",
        "kotlin",
        "kotlin",
        &["--version"],
        "run `mise install` to install kotlin-toolchain",
    ));
    out.push(probe_command(
        "android",
        "java",
        "java",
        &["--version"],
        "run `mise install` to install Java 26",
    ));
    out.push(check_android_emulators(&adb_path));
}

fn check_ios(out: &mut Vec<CheckItem>) {
    out.push(probe_command(
        "ios",
        "swift",
        "swift",
        &["--version"],
        "install Xcode command-line tools",
    ));
    out.push(probe_command(
        "ios",
        "xcodebuild",
        "xcodebuild",
        &["-version"],
        "install Xcode and run `xcode-select --switch`",
    ));
    out.push(probe_command(
        "ios",
        "xcrun",
        "xcrun",
        &["--version"],
        "install Xcode command-line tools",
    ));
    out.push(check_ios_simulators());
}

fn probe_command(
    group: &'static str,
    name: &str,
    program: &str,
    args: &[&str],
    hint: &str,
) -> CheckItem {
    probe_command_path(group, name, Path::new(program), args, hint)
}

fn probe_command_path(
    group: &'static str,
    name: &str,
    program: &Path,
    args: &[&str],
    hint: &str,
) -> CheckItem {
    match Command::new(program).args(args).output() {
        Ok(output) if output.status.success() => {
            let line = first_nonempty_line(&output.stdout)
                .or_else(|| first_nonempty_line(&output.stderr))
                .unwrap_or_else(|| program.display().to_string());
            CheckItem {
                group,
                name: name.to_owned(),
                status: Status::Ok,
                detail: line,
                hint: None,
            }
        }
        Ok(output) => {
            let detail = first_nonempty_line(&output.stderr)
                .or_else(|| first_nonempty_line(&output.stdout))
                .unwrap_or_else(|| format!("exited with {}", output.status));
            CheckItem {
                group,
                name: name.to_owned(),
                status: Status::Missing,
                detail,
                hint: Some(hint.to_owned()),
            }
        }
        Err(error) => CheckItem {
            group,
            name: name.to_owned(),
            status: Status::Missing,
            detail: error.to_string(),
            hint: Some(hint.to_owned()),
        },
    }
}

fn probe_luau_analyze() -> CheckItem {
    match Command::new("luau-analyze").arg("-h").output() {
        Ok(output) => {
            let combined = format!(
                "{}\n{}",
                String::from_utf8_lossy(&output.stdout),
                String::from_utf8_lossy(&output.stderr)
            );
            if combined.contains("Usage:") {
                let detail = combined
                    .lines()
                    .find(|line| line.trim_start().starts_with("Usage:"))
                    .map(|line| line.trim().to_owned())
                    .unwrap_or_else(|| "available".to_owned());
                CheckItem {
                    group: "core",
                    name: "luau-analyze".to_owned(),
                    status: Status::Ok,
                    detail,
                    hint: None,
                }
            } else {
                CheckItem {
                    group: "core",
                    name: "luau-analyze".to_owned(),
                    status: Status::Missing,
                    detail: format!("unexpected output (exit {})", output.status),
                    hint: Some("run `mise install` to install luau".to_owned()),
                }
            }
        }
        Err(error) => CheckItem {
            group: "core",
            name: "luau-analyze".to_owned(),
            status: Status::Missing,
            detail: error.to_string(),
            hint: Some("run `mise install` to install luau".to_owned()),
        },
    }
}

fn rustup_installed_targets() -> Option<Vec<String>> {
    let output = Command::new("rustup")
        .args(["target", "list", "--installed"])
        .output()
        .ok()?;
    if !output.status.success() {
        return None;
    }
    let targets = String::from_utf8_lossy(&output.stdout)
        .lines()
        .map(str::trim)
        .filter(|line| !line.is_empty())
        .map(str::to_owned)
        .collect();
    Some(targets)
}

fn check_rustup_target(target: &str, installed: Option<&[String]>) -> CheckItem {
    let name = format!("rustup-target:{target}");
    match installed {
        Some(list) if list.iter().any(|entry| entry == target) => CheckItem {
            group: "core",
            name,
            status: Status::Ok,
            detail: "installed".to_owned(),
            hint: None,
        },
        Some(_) => CheckItem {
            group: "core",
            name,
            status: Status::Missing,
            detail: "not installed".to_owned(),
            hint: Some(format!("run `rustup target add {target}`")),
        },
        None => CheckItem {
            group: "core",
            name,
            status: Status::Missing,
            detail: "rustup not available".to_owned(),
            hint: Some(format!(
                "install rustup and run `rustup target add {target}`"
            )),
        },
    }
}

fn find_apkanalyzer(sdk: &Path) -> Option<PathBuf> {
    if Command::new("apkanalyzer").arg("--help").output().is_ok() {
        return Some(PathBuf::from("apkanalyzer"));
    }
    let cmdline = sdk.join("cmdline-tools");
    let mut dirs: Vec<PathBuf> = fs::read_dir(cmdline)
        .ok()?
        .flatten()
        .map(|entry| entry.path())
        .filter(|path| path.is_dir())
        .collect();
    dirs.sort();
    dirs.reverse();
    for dir in dirs {
        let candidate = dir.join("bin/apkanalyzer");
        if candidate.is_file() {
            return Some(candidate);
        }
    }
    None
}

fn check_android_emulators(adb: &Path) -> CheckItem {
    let output = match Command::new(adb).arg("devices").output() {
        Ok(out) if out.status.success() => out,
        Ok(out) => {
            return CheckItem {
                group: "android",
                name: "android-emulators".to_owned(),
                status: Status::Warn,
                detail: first_nonempty_line(&out.stderr)
                    .unwrap_or_else(|| format!("adb devices exited with {}", out.status)),
                hint: Some("ensure adb is running".to_owned()),
            };
        }
        Err(error) => {
            return CheckItem {
                group: "android",
                name: "android-emulators".to_owned(),
                status: Status::Warn,
                detail: format!("could not query adb: {error}"),
                hint: Some("install Android SDK platform-tools".to_owned()),
            };
        }
    };

    let stdout = String::from_utf8_lossy(&output.stdout);
    let mut emulators = Vec::new();
    let mut physical = Vec::new();
    for line in stdout.lines().skip(1) {
        let mut parts = line.split_whitespace();
        let Some(serial) = parts.next() else {
            continue;
        };
        let state = parts.next().unwrap_or("unknown");
        if serial.starts_with("emulator-") {
            emulators.push(format!("{serial} ({state})"));
        } else {
            physical.push(format!("{serial} ({state})"));
        }
    }

    if !physical.is_empty() {
        let emu_note = if emulators.is_empty() {
            "no running emulators".to_owned()
        } else {
            format!("emulators: {}", emulators.join(", "))
        };
        CheckItem {
            group: "android",
            name: "android-emulators".to_owned(),
            status: Status::Warn,
            detail: format!(
                "{emu_note}; physical device(s) attached: {} (Perigee will never target physical devices)",
                physical.join(", ")
            ),
            hint: Some(
                "use an Android emulator (`emulator-*`); physical phones are always refused"
                    .to_owned(),
            ),
        }
    } else if !emulators.is_empty() {
        CheckItem {
            group: "android",
            name: "android-emulators".to_owned(),
            status: Status::Ok,
            detail: emulators.join(", "),
            hint: None,
        }
    } else {
        CheckItem {
            group: "android",
            name: "android-emulators".to_owned(),
            status: Status::Warn,
            detail: "no running Android emulators".to_owned(),
            hint: Some("start an AVD before running `perigee run android`".to_owned()),
        }
    }
}

fn check_ios_simulators() -> CheckItem {
    let output = match Command::new("xcrun")
        .args(["simctl", "list", "devices", "available"])
        .output()
    {
        Ok(out) if out.status.success() => out,
        Ok(out) => {
            return CheckItem {
                group: "ios",
                name: "ios-simulators".to_owned(),
                status: Status::Warn,
                detail: first_nonempty_line(&out.stderr)
                    .unwrap_or_else(|| format!("simctl exited with {}", out.status)),
                hint: Some("install Xcode iOS Simulator runtime".to_owned()),
            };
        }
        Err(error) => {
            return CheckItem {
                group: "ios",
                name: "ios-simulators".to_owned(),
                status: Status::Warn,
                detail: format!("could not query simctl: {error}"),
                hint: Some("Xcode simulator tools are required for iOS builds".to_owned()),
            };
        }
    };

    let stdout = String::from_utf8_lossy(&output.stdout);
    let mut available = 0usize;
    let mut booted = Vec::new();
    for line in stdout.lines() {
        if extract_uuid(line).is_some() {
            available += 1;
            if line.contains("(Booted)") {
                booted.push(line.trim().to_owned());
            }
        }
    }

    if !booted.is_empty() {
        CheckItem {
            group: "ios",
            name: "ios-simulators".to_owned(),
            status: Status::Ok,
            detail: format!(
                "{} booted ({available} available): {}",
                booted.len(),
                booted.join("; ")
            ),
            hint: None,
        }
    } else if available > 0 {
        CheckItem {
            group: "ios",
            name: "ios-simulators".to_owned(),
            status: Status::Warn,
            detail: format!("0 booted ({available} available)"),
            hint: Some(
                "boot a simulator in Simulator.app or via `xcrun simctl boot <udid>`".to_owned(),
            ),
        }
    } else {
        CheckItem {
            group: "ios",
            name: "ios-simulators".to_owned(),
            status: Status::Warn,
            detail: "no available iOS simulators".to_owned(),
            hint: Some("install an iOS Simulator runtime in Xcode".to_owned()),
        }
    }
}

fn first_nonempty_line(bytes: &[u8]) -> Option<String> {
    String::from_utf8_lossy(bytes)
        .lines()
        .map(str::trim)
        .find(|line| !line.is_empty())
        .map(str::to_owned)
}

fn print_human(checks: &[CheckItem]) {
    let mut current_group = "";
    for item in checks {
        if item.group != current_group {
            if !current_group.is_empty() {
                println!();
            }
            let heading = match item.group {
                "core" => "Core",
                "android" => "Android",
                "ios" => "iOS",
                other => other,
            };
            println!("{heading}:");
            current_group = item.group;
        }
        println!("  {} {}: {}", item.status.tag(), item.name, item.detail);
        if item.status != Status::Ok
            && let Some(hint) = &item.hint
        {
            println!("            hint: {hint}");
        }
    }
}
