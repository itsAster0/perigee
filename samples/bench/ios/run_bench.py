#!/usr/bin/env python3
"""Reproducible M4 simulator-only native reference benchmark: UIKit vs SwiftUI Cards.

Runs matched eager 200-card UIKit and SwiftUI Release apps against samples/data/cards.json
on the currently booted iOS simulator only, using unique benchmark bundle IDs and an
isolated DerivedData directory under build/bench-ios/.
"""

import argparse
import json
import os
import pathlib
import platform
import statistics
import subprocess
import sys
import time

BENCH_DIR = pathlib.Path(__file__).resolve().parent
ROOT = BENCH_DIR.parents[2]
PROJECT = BENCH_DIR / "CardsBench.xcodeproj"
OUT_DIR = ROOT / "build/bench-ios"
DERIVED_DATA = OUT_DIR / "DerivedData"

TARGETS = {
    "uikit": {
        "scheme": "CardsBenchUIKit",
        "bundle_id": "dev.perigee.bench.ios.uikit",
        "app_name": "CardsBenchUIKit.app",
        "binary_name": "CardsBenchUIKit",
    },
    "swiftui": {
        "scheme": "CardsBenchSwiftUI",
        "bundle_id": "dev.perigee.bench.ios.swiftui",
        "app_name": "CardsBenchSwiftUI.app",
        "binary_name": "CardsBenchSwiftUI",
    },
}


def run_cmd(cmd, env=None, check=True):
    return subprocess.run(
        [str(c) for c in cmd],
        check=check,
        capture_output=True,
        text=True,
        env=env,
    )


def find_booted_ios_simulator():
    proc = run_cmd(["xcrun", "simctl", "list", "devices", "booted", "-j"])
    data = json.loads(proc.stdout)
    booted = []
    for runtime, devices in data.get("devices", {}).items():
        if "iOS" not in runtime:
            continue
        for dev in devices:
            if dev.get("state") == "Booted" and dev.get("isAvailable", True):
                booted.append(
                    {
                        "udid": dev["udid"],
                        "name": dev["name"],
                        "runtime": runtime.split("SimRuntime.")[-1].replace("-", " "),
                    }
                )
    if not booted:
        raise RuntimeError(
            "No booted iOS simulator found. Boot an iOS simulator first; this runner never changes simulator state."
        )
    return booted[0]


def dir_size_bytes(path: pathlib.Path) -> int:
    total = 0
    for p in path.rglob("*"):
        if p.is_file() and not p.is_symlink():
            total += p.stat().st_size
    return total


def build_target(target_key: str, sim_udid: str) -> pathlib.Path:
    info = TARGETS[target_key]
    cmd = [
        "xcodebuild",
        "-project",
        PROJECT,
        "-scheme",
        info["scheme"],
        "-configuration",
        "Release",
        "-destination",
        f"platform=iOS Simulator,id={sim_udid}",
        "-derivedDataPath",
        DERIVED_DATA,
        "ONLY_ACTIVE_ARCH=YES",
        "CODE_SIGNING_ALLOWED=NO",
        "build",
    ]
    proc = run_cmd(cmd, check=False)
    if proc.returncode != 0:
        sys.stderr.write(proc.stdout)
        sys.stderr.write(proc.stderr)
        raise RuntimeError(f"xcodebuild failed for {info['scheme']} (exit {proc.returncode})")
    app_path = DERIVED_DATA / "Build/Products/Release-iphonesimulator" / info["app_name"]
    if not app_path.exists():
        raise RuntimeError(f"Expected built app at {app_path}")
    return app_path


def inspect_binary(target_key: str, app_path: pathlib.Path) -> dict:
    info = TARGETS[target_key]
    binary_path = app_path / info["binary_name"]
    otool = run_cmd(["otool", "-L", binary_path]).stdout
    links_swiftui = "SwiftUI.framework" in otool or "SwiftUICore.framework" in otool
    return {
        "app_bundle_bytes": dir_size_bytes(app_path),
        "binary_bytes": binary_path.stat().st_size,
        "links_swiftui": links_swiftui,
    }


def terminate_app(sim_udid: str, bundle_id: str):
    run_cmd(["xcrun", "simctl", "terminate", sim_udid, bundle_id], check=False)


def uninstall_app(sim_udid: str, bundle_id: str):
    terminate_app(sim_udid, bundle_id)
    run_cmd(["xcrun", "simctl", "uninstall", sim_udid, bundle_id], check=False)


def install_app(sim_udid: str, app_path: pathlib.Path):
    run_cmd(["xcrun", "simctl", "install", sim_udid, app_path])


def get_data_container(sim_udid: str, bundle_id: str) -> pathlib.Path:
    out = run_cmd(["xcrun", "simctl", "get_app_container", sim_udid, bundle_id, "data"]).stdout.strip()
    return pathlib.Path(out)


def wait_until_exited(binary_name: str, timeout_secs: float = 5.0):
    deadline = time.monotonic() + timeout_secs
    while time.monotonic() < deadline:
        proc = run_cmd(["pgrep", "-x", binary_name], check=False)
        if proc.returncode != 0:
            return
        time.sleep(0.1)


def run_single(
    target_key: str,
    sim_udid: str,
    run_index: int,
    scroll_secs: float,
    timeout_secs: float,
    warmup_only: bool = False,
) -> dict:
    info = TARGETS[target_key]
    bundle_id = info["bundle_id"]
    terminate_app(sim_udid, bundle_id)
    wait_until_exited(info["binary_name"])
    time.sleep(0.8)

    container = get_data_container(sim_udid, bundle_id)
    docs_dir = container / "Documents"
    docs_dir.mkdir(parents=True, exist_ok=True)
    out_name = f"bench_run_{run_index}.json"
    result_file = docs_dir / out_name
    if result_file.exists():
        result_file.unlink()

    log_dir = OUT_DIR / "logs"
    log_dir.mkdir(parents=True, exist_ok=True)
    stdout_log = log_dir / f"{target_key}_{run_index}.out.log"
    stderr_log = log_dir / f"{target_key}_{run_index}.err.log"
    stdout_log.unlink(missing_ok=True)
    stderr_log.unlink(missing_ok=True)

    env = os.environ.copy()
    env["SIMCTL_CHILD_BENCH_AUTORUN"] = "1"
    env["SIMCTL_CHILD_BENCH_OUTPUT_NAME"] = out_name
    env["SIMCTL_CHILD_BENCH_SCROLL_SECS"] = f"{scroll_secs:.2f}"
    env["SIMCTL_CHILD_BENCH_HOST_LAUNCH_EPOCH_S"] = f"{time.time():.6f}"
    if warmup_only:
        env["SIMCTL_CHILD_BENCH_WARMUP_ONLY"] = "1"

    launch_proc = run_cmd(
        [
            "xcrun",
            "simctl",
            "launch",
            "--terminate-running-process",
            f"--stdout={stdout_log}",
            f"--stderr={stderr_log}",
            sim_udid,
            bundle_id,
        ],
        env=env,
        check=False,
    )
    if launch_proc.returncode != 0:
        raise RuntimeError(
            f"simctl launch failed for {bundle_id}: {launch_proc.stdout}\n{launch_proc.stderr}"
        )

    deadline = time.monotonic() + timeout_secs
    while time.monotonic() < deadline:
        if result_file.exists() and result_file.stat().st_size > 0:
            raw = result_file.read_text(encoding="utf-8")
            try:
                parsed = json.loads(raw)
                break
            except json.JSONDecodeError:
                pass
        time.sleep(0.15)
    else:
        terminate_app(sim_udid, bundle_id)
        wait_until_exited(info["binary_name"])
        err_tail = stderr_log.read_text(encoding="utf-8", errors="replace")[-500:] if stderr_log.exists() else ""
        raise TimeoutError(
            f"Timed out waiting for {bundle_id} result at {result_file}. stderr={err_tail!r}"
        )

    terminate_app(sim_udid, bundle_id)
    wait_until_exited(info["binary_name"])
    result_file.unlink(missing_ok=True)

    # Sanity assertions: matched workload verified.
    if parsed.get("cardCount") != 200:
        raise RuntimeError(f"{target_key}: expected 200 cards, got {parsed.get('cardCount')}")
    if parsed.get("finalCount") != 1:
        raise RuntimeError(f"{target_key}: usability Add verification failed (finalCount={parsed.get('finalCount')})")
    if not warmup_only and parsed.get("scrolledDistancePt", 0) < 1000:
        raise RuntimeError(f"{target_key}: scroll did not advance ({parsed.get('scrolledDistancePt')} pt)")
    return parsed


def median_and_range(values):
    if not values:
        return {"median": 0.0, "min": 0.0, "max": 0.0, "n": 0}
    return {
        "median": statistics.median(values),
        "min": min(values),
        "max": max(values),
        "n": len(values),
    }


def aggregate_target(runs: list) -> dict:
    def vals(fn):
        return [fn(r) for r in runs]

    return {
        "runs": len(runs),
        "pre_main_ms": median_and_range(vals(lambda r: r["preMainMs"])),
        "first_frame_ms": median_and_range(vals(lambda r: r["firstFrameMs"])),
        "usable_viewport_ms": median_and_range(vals(lambda r: r["usableViewportMs"])),
        "usable_ack_ms": median_and_range(vals(lambda r: r["usableAckMs"])),
        "wall_first_frame_ms": median_and_range(
            [r["wallFirstFrameMs"] for r in runs if r.get("wallFirstFrameMs") is not None]
        ),
        "scroll_hitch_ms_per_s": median_and_range(vals(lambda r: r["scrollHitch"]["hitchMsPerSecond"])),
        "scroll_total_hitch_ms": median_and_range(vals(lambda r: r["scrollHitch"]["totalHitchMs"])),
        "scroll_hitch_pct": median_and_range(vals(lambda r: r["scrollHitch"]["hitchPct"])),
        "scroll_frame_p95_ms": median_and_range(vals(lambda r: r["scrollHitch"]["frameP95Ms"])),
        "scroll_frame_max_ms": median_and_range(vals(lambda r: r["scrollHitch"]["frameMaxMs"])),
        "updates_hitch_ms_per_s": median_and_range(vals(lambda r: r["updatesHitch"]["hitchMsPerSecond"])),
        "updates_total_hitch_ms": median_and_range(vals(lambda r: r["updatesHitch"]["totalHitchMs"])),
        "updates_frame_p95_ms": median_and_range(vals(lambda r: r["updatesHitch"]["frameP95Ms"])),
        "updates_frame_max_ms": median_and_range(vals(lambda r: r["updatesHitch"]["frameMaxMs"])),
        "overall_hitch_ms_per_s": median_and_range(vals(lambda r: r["overallHitch"]["hitchMsPerSecond"])),
        "overall_total_hitch_ms": median_and_range(vals(lambda r: r["overallHitch"]["totalHitchMs"])),
        "edit_median_ms": median_and_range(vals(lambda r: r["updateLatency"]["editMedianMs"])),
        "reorder_median_ms": median_and_range(vals(lambda r: r["updateLatency"]["reorderMedianMs"])),
        "bulk_median_ms": median_and_range(vals(lambda r: r["updateLatency"]["bulkMedianMs"])),
        "settled_footprint_mib": median_and_range(vals(lambda r: r["settledFootprintMiB"])),
        "peak_footprint_mib": median_and_range(vals(lambda r: r["peakFootprintMiB"])),
        "post_run_footprint_mib": median_and_range(vals(lambda r: r["postRunFootprintMiB"])),
        "peak_resident_mib": median_and_range(vals(lambda r: r["peakResidentMiB"])),
        "content_height_pt": median_and_range(vals(lambda r: r["contentHeightPt"])),
        "scrolled_distance_pt": median_and_range(vals(lambda r: r["scrolledDistancePt"])),
    }


def fmt_stat(stat: dict, unit: str, decimals: int = 1) -> str:
    m = stat["median"]
    lo = stat["min"]
    hi = stat["max"]
    return f"{m:.{decimals}f} ({lo:.{decimals}f}–{hi:.{decimals}f}) {unit}"


def format_markdown(env_info: dict, binaries: dict, summary: dict) -> str:
    u = summary["uikit"]
    s = summary["swiftui"]
    lines = [
        "# iOS Simulator Native Reference Benchmark (UIKit vs SwiftUI)",
        "",
        f"- **Simulator:** {env_info['simulator']['name']} ({env_info['simulator']['runtime']}), "
        f"{env_info['screen']} @ {env_info['screen_fps']} Hz",
        f"- **Host:** {env_info['host_cpu']} ({env_info['host_arch']}), {env_info['xcode']}",
        f"- **Build:** Release (`-O`, whole-module, `SWIFT_VERSION=6.0`), isolated DerivedData (`build/bench-ios/DerivedData`)",
        f"- **Workload:** 200 eager cards from `samples/data/cards.json`, {env_info['rounds']} alternating cold runs/target",
        f"- **Binary check:** UIKit links SwiftUI = `{binaries['uikit']['links_swiftui']}` "
        f"({binaries['uikit']['binary_bytes']:,} B binary / {binaries['uikit']['app_bundle_bytes']:,} B bundle); "
        f"SwiftUI links SwiftUI = `{binaries['swiftui']['links_swiftui']}` "
        f"({binaries['swiftui']['binary_bytes']:,} B binary / {binaries['swiftui']['app_bundle_bytes']:,} B bundle)",
        "",
        "| Metric (median, min–max) | Native UIKit | Native SwiftUI |",
        "|---|---|---|",
        f"| Pre-main (`p_starttime` → entry) | {fmt_stat(u['pre_main_ms'], 'ms')} | {fmt_stat(s['pre_main_ms'], 'ms')} |",
        f"| Launch to first frame (`p_starttime` → commit) | {fmt_stat(u['first_frame_ms'], 'ms')} | {fmt_stat(s['first_frame_ms'], 'ms')} |",
        f"| First usable viewport (verified Add 0→1) | {fmt_stat(u['usable_viewport_ms'], 'ms')} | {fmt_stat(s['usable_viewport_ms'], 'ms')} |",
        f"| Wall launch (`simctl launch` → first frame) | {fmt_stat(u['wall_first_frame_ms'], 'ms')} | {fmt_stat(s['wall_first_frame_ms'], 'ms')} |",
        f"| Scroll + 500 ms edit hitch ratio | {fmt_stat(u['scroll_hitch_ms_per_s'], 'ms/s')} | {fmt_stat(s['scroll_hitch_ms_per_s'], 'ms/s')} |",
        f"| Scroll + 500 ms edit frame p95 / max | {u['scroll_frame_p95_ms']['median']:.1f} / {u['scroll_frame_max_ms']['median']:.1f} ms | {s['scroll_frame_p95_ms']['median']:.1f} / {s['scroll_frame_max_ms']['median']:.1f} ms |",
        f"| Updates burst (`edit`/`reorder`/`bulk`) hitch ratio | {fmt_stat(u['updates_hitch_ms_per_s'], 'ms/s')} | {fmt_stat(s['updates_hitch_ms_per_s'], 'ms/s')} |",
        f"| Overall hitch ratio (scroll + updates) | {fmt_stat(u['overall_hitch_ms_per_s'], 'ms/s')} | {fmt_stat(s['overall_hitch_ms_per_s'], 'ms/s')} |",
        f"| Update commit median (`edit` / `reorder` / `bulk`) | {u['edit_median_ms']['median']:.1f} / {u['reorder_median_ms']['median']:.1f} / {u['bulk_median_ms']['median']:.1f} ms | {s['edit_median_ms']['median']:.1f} / {s['reorder_median_ms']['median']:.1f} / {s['bulk_median_ms']['median']:.1f} ms |",
        f"| Memory `phys_footprint` settled | {fmt_stat(u['settled_footprint_mib'], 'MiB')} | {fmt_stat(s['settled_footprint_mib'], 'MiB')} |",
        f"| Memory `phys_footprint` peak | {fmt_stat(u['peak_footprint_mib'], 'MiB')} | {fmt_stat(s['peak_footprint_mib'], 'MiB')} |",
        f"| Memory `phys_footprint` post-run | {fmt_stat(u['post_run_footprint_mib'], 'MiB')} | {fmt_stat(s['post_run_footprint_mib'], 'MiB')} |",
        f"| Kernel `resident_size_peak` | {fmt_stat(u['peak_resident_mib'], 'MiB')} | {fmt_stat(s['peak_resident_mib'], 'MiB')} |",
        f"| Content height / scroll distance | {u['content_height_pt']['median']:.0f} / {u['scrolled_distance_pt']['median']:.0f} pt | {s['content_height_pt']['median']:.0f} / {s['scrolled_distance_pt']['median']:.0f} pt |",
        "",
        "## Simulator Limitations",
        "- Simulator executes native host macOS Apple Silicon binaries, not iOS device binaries, Jetsam limits, or mobile thermal/DVFS throttling.",
        "- Core Animation / Metal compositing runs on the Mac GPU via the simulator compositor at the simulated refresh rate (typically 60 Hz), not a 120 Hz ProMotion panel; `CADisplayLink` measures commit-side cadence, not glass-to-glass presentation.",
        "- Launch times exclude iOS app-signing, fairplay/page-in, and real NAND cold-page costs; `simctl launch` IPC overhead is separated from `p_starttime`.",
        "- Memory numbers reflect macOS Simulator `task_vm_info.phys_footprint` / `resident_size_peak` and are not directly comparable to physical iPhone Jetsam budgets or Android emulator PSS.",
    ]
    return "\n".join(lines) + "\n"


def main():
    parser = argparse.ArgumentParser(description="Run M4 iOS Simulator UIKit vs SwiftUI reference benchmark.")
    parser.add_argument("--rounds", type=int, default=5, help="Alternating cold rounds per target (default: 5)")
    parser.add_argument("--scroll-secs", type=float, default=5.0, help="Scroll + edit phase duration in seconds (default: 5.0)")
    parser.add_argument("--skip-build", action="store_true", help="Reuse existing Release builds in build/bench-ios/DerivedData")
    parser.add_argument("--no-warmup", action="store_true", help="Skip the unmeasured post-install warmup launch")
    parser.add_argument("--keep-installed", action="store_true", help="Keep benchmark apps installed on the simulator after finishing")
    args = parser.parse_args()

    OUT_DIR.mkdir(parents=True, exist_ok=True)
    sim = find_booted_ios_simulator()
    print(f"Using booted simulator: {sim['name']} ({sim['runtime']}, {sim['udid']})")

    app_paths = {}
    binaries = {}
    for key in ("uikit", "swiftui"):
        if args.skip_build:
            app_path = DERIVED_DATA / "Build/Products/Release-iphonesimulator" / TARGETS[key]["app_name"]
            if not app_path.exists():
                raise RuntimeError(f"--skip-build set, but {app_path} does not exist")
        else:
            print(f"Building {TARGETS[key]['scheme']} (Release)...")
            app_path = build_target(key, sim["udid"])
        app_paths[key] = app_path
        binaries[key] = inspect_binary(key, app_path)

    if binaries["uikit"]["links_swiftui"]:
        raise RuntimeError("CardsBenchUIKit unexpectedly links SwiftUI!")

    try:
        for key in ("uikit", "swiftui"):
            install_app(sim["udid"], app_paths[key])

        if not args.no_warmup:
            for idx, key in enumerate(("uikit", "swiftui"), start=1):
                print(f"Warmup {key}...", flush=True)
                run_single(key, sim["udid"], -idx, args.scroll_secs, timeout_secs=30.0, warmup_only=True)

        raw_runs = {"uikit": [], "swiftui": []}
        retries = 0
        run_counter = 0
        for r in range(args.rounds):
            order = ("uikit", "swiftui") if r % 2 == 0 else ("swiftui", "uikit")
            for key in order:
                run_counter += 1
                print(f"Round {r + 1}/{args.rounds}: running {key}...", flush=True)
                try:
                    result = run_single(key, sim["udid"], run_counter, args.scroll_secs, timeout_secs=35.0)
                except TimeoutError as exc:
                    retries += 1
                    print(f"  retrying {key} after simulator timeout ({exc})", flush=True)
                    run_counter += 1
                    result = run_single(key, sim["udid"], run_counter, args.scroll_secs, timeout_secs=35.0)
                raw_runs[key].append(result)
                print(
                    f"  {key}: first_frame={result['firstFrameMs']:.1f}ms "
                    f"usable={result['usableViewportMs']:.1f}ms "
                    f"scroll_hitch={result['scrollHitch']['hitchMsPerSecond']:.1f}ms/s "
                    f"updates_hitch={result['updatesHitch']['hitchMsPerSecond']:.1f}ms/s "
                    f"peak_fp={result['peakFootprintMiB']:.1f}MiB",
                    flush=True,
                )
    finally:
        if not args.keep_installed:
            for key in ("uikit", "swiftui"):
                uninstall_app(sim["udid"], TARGETS[key]["bundle_id"])

    xcode_ver = " ".join(run_cmd(["xcodebuild", "-version"]).stdout.strip().splitlines())
    cpu_brand = run_cmd(["sysctl", "-n", "machdep.cpu.brand_string"], check=False).stdout.strip() or platform.processor()
    sample0 = raw_runs["uikit"][0]
    env_info = {
        "simulator": sim,
        "host_cpu": cpu_brand,
        "host_arch": platform.machine(),
        "xcode": xcode_ver,
        "rounds": args.rounds,
        "scroll_secs": args.scroll_secs,
        "screen": f"{int(sample0['screenWidthPt'])}x{int(sample0['screenHeightPt'])} pt @{int(sample0['screenScale'])}x",
        "screen_fps": sample0["screenMaxFps"],
    }

    summary = {key: aggregate_target(raw_runs[key]) for key in ("uikit", "swiftui")}
    payload = {
        "environment": env_info,
        "binaries": binaries,
        "summary": summary,
        "raw_runs": raw_runs,
    }
    results_json = OUT_DIR / "results.json"
    results_json.write_text(json.dumps(payload, indent=2) + "\n", encoding="utf-8")

    md = format_markdown(env_info, binaries, summary)
    report_md = OUT_DIR / "report.md"
    report_md.write_text(md, encoding="utf-8")

    print("\n" + md)
    print(f"Saved raw results to {results_json}")


if __name__ == "__main__":
    main()
