#!/usr/bin/env python3
"""M4 simulator benchmark: the Perigee Cards screen against matched UIKit and SwiftUI apps.

Uses the booted iOS simulator and never changes its state or settings. Installs and removes only the
three dev.perigee.bench.ios.* apps. Everything it writes goes to build/bench-ios/.
"""

import argparse
import hashlib
import itertools
import json
import os
import pathlib
import platform
import re
import statistics
import subprocess
import time

BENCH_DIR = pathlib.Path(__file__).resolve().parent
ROOT = BENCH_DIR.parents[2]
PROJECT = BENCH_DIR / "CardsBench.xcodeproj"
OUT_DIR = ROOT / "build/bench-ios"
DERIVED_DATA = OUT_DIR / "DerivedData"
PRODUCTS = DERIVED_DATA / "Build/Products/Release-iphonesimulator"
BRIDGE = ROOT / "ios/Frameworks/PerigeeBridge.xcframework/ios-arm64-simulator/libperigee_bridge.a"
PACK = ROOT / "samples/cards/android/assets/cards.bundle"
PERIGEE_SOURCES = [ROOT / "ios/Sources", ROOT / "ios/BoltFFI/Sources", ROOT / "samples/cards/ios/Sources", BRIDGE, PACK]

TARGETS = {
    "perigee": ("CardsBenchPerigee", "dev.perigee.bench.ios.perigee", "Perigee"),
    "uikit": ("CardsBenchUIKit", "dev.perigee.bench.ios.uikit", "UIKit"),
    "swiftui": ("CardsBenchSwiftUI", "dev.perigee.bench.ios.swiftui", "SwiftUI"),
}
PLANNED_BURST = {"edit": 10, "reorder": 10, "bulk": 5}


def run_cmd(cmd, env=None, check=True):
    proc = subprocess.run([str(c) for c in cmd], capture_output=True, text=True, env=env)
    if check and proc.returncode != 0:
        raise RuntimeError(f"{' '.join(map(str, cmd))} failed ({proc.returncode})\n{proc.stdout[-3000:]}\n{proc.stderr[-3000:]}")
    return proc


def simctl(*args, **kwargs):
    return run_cmd(["xcrun", "simctl", *args], **kwargs)


def find_booted_ios_simulator():
    devices = json.loads(simctl("list", "devices", "booted", "-j").stdout)["devices"]
    for runtime, entries in devices.items():
        for dev in entries:
            if "iOS" in runtime and dev["state"] == "Booted":
                name = runtime.split("SimRuntime.")[-1].replace("iOS-", "iOS ").replace("-", ".")
                return {"udid": dev["udid"], "name": dev["name"], "runtime": name}
    raise RuntimeError("No booted iOS simulator. Boot one first.")


def fingerprint(paths):
    digest = hashlib.sha256()
    for root in paths:
        for path in sorted(root.rglob("*")) if root.is_dir() else [root]:
            if path.is_file():
                digest.update(str(path.relative_to(ROOT)).encode())
                digest.update(path.read_bytes())
    return digest.hexdigest()


def build(target, udid):
    scheme = TARGETS[target][0]
    run_cmd([
        "xcodebuild", "-project", PROJECT, "-scheme", scheme, "-configuration", "Release",
        "-destination", f"platform=iOS Simulator,id={udid}", "-derivedDataPath", DERIVED_DATA,
        "-quiet", "ONLY_ACTIVE_ARCH=YES", "CODE_SIGNING_ALLOWED=NO", "build",
    ])


def inspect_app(target):
    app = PRODUCTS / f"{TARGETS[target][0]}.app"
    binary = app / TARGETS[target][0]
    linked = run_cmd(["otool", "-L", binary]).stdout
    return {
        "app_bytes": sum(p.stat().st_size for p in app.rglob("*") if p.is_file()),
        "binary_bytes": binary.stat().st_size,
        "links_swiftui": "SwiftUI" in linked,
    }


def stop_app(target, udid):
    scheme, bundle_id, _ = TARGETS[target]
    simctl("terminate", udid, bundle_id, check=False)
    deadline = time.monotonic() + 5
    # pgrep -x can't match: the kernel truncates names to 16 characters.
    while run_cmd(["pgrep", "-f", f"/{scheme}.app/{scheme}"], check=False).returncode == 0:
        if time.monotonic() > deadline:
            raise RuntimeError(f"{scheme} did not exit")
        time.sleep(0.1)


def launch(target, udid, mode, scroll_secs):
    scheme, bundle_id, _ = TARGETS[target]
    stop_app(target, udid)
    time.sleep(0.8)
    docs = pathlib.Path(simctl("get_app_container", udid, bundle_id, "data").stdout.strip()) / "Documents"
    docs.mkdir(parents=True, exist_ok=True)
    for old in docs.iterdir():
        old.unlink()
    env = {
        **os.environ,
        "SIMCTL_CHILD_BENCH_MODE": mode,
        "SIMCTL_CHILD_BENCH_OUTPUT_NAME": "result.json",
        "SIMCTL_CHILD_BENCH_SCROLL_SECS": f"{scroll_secs:.2f}",
        "SIMCTL_CHILD_BENCH_HOST_LAUNCH_EPOCH_S": f"{time.time():.6f}",
    }
    simctl("launch", udid, bundle_id, env=env)
    return docs


def wait_for(path, target, docs, timeout):
    deadline = time.monotonic() + timeout
    while time.monotonic() < deadline:
        if path.exists():
            return json.loads(path.read_text())
        result = docs / "result.json"
        if result.exists():
            raise RuntimeError(f"{target} stopped early: {json.loads(result.read_text()).get('failure', 'missing stage')}")
        time.sleep(0.1)
    raise TimeoutError(f"{target}: no {path.name} after {timeout} s")


def check_common(target, result):
    if result.get("failure"):
        raise RuntimeError(f"{target}: {result['failure']}")
    if result["cardCount"] != 200 or result["finalCount"] != 1:
        raise RuntimeError(f"{target}: {result['cardCount']} cards rendered, count {result['finalCount']}")


def check_run(target, result):
    check_common(target, result)
    if len(result["updates"]) != result["updatesPlanned"]:
        raise RuntimeError(f"{target}: rendered {len(result['updates'])} of {result['updatesPlanned']} updates")
    burst = [u["kind"] for u in result["updates"] if not u["whileScrolling"]]
    if {k: burst.count(k) for k in PLANNED_BURST} != PLANNED_BURST:
        raise RuntimeError(f"{target}: incomplete burst {burst}")
    if any(u.get("frameMs") is None for u in result["updates"]):
        raise RuntimeError(f"{target}: an update has no following frame")
    if result["scrolledDistancePt"] < 1000:
        raise RuntimeError(f"{target}: the list did not scroll")


def measure(target, udid, scroll_secs, mode="run"):
    load = os.getloadavg()[0]
    docs = launch(target, udid, mode, scroll_secs)
    result = wait_for(docs / "result.json", target, docs, scroll_secs + 60)
    stop_app(target, udid)
    (check_run if mode == "run" else check_common)(target, result)
    result["hostLoad1m"] = load
    return result


def squash(text):
    return re.sub(r"\s+", "", text).lower()


def verify(target, udid, reader):
    """Compares composited screenshots with what each step should show."""
    shots = OUT_DIR / "verify"
    shots.mkdir(exist_ok=True)
    docs = launch(target, udid, "verify", 0)
    evidence = {}
    for name in ("count", "before-edit", "edit", "reorder", "bulk"):
        stage = wait_for(docs / f"stage-{name}.json", target, docs, 60)
        shot = shots / f"{target}-{name}.png"
        simctl("io", udid, "screenshot", shot)
        seen = squash(run_cmd([reader, shot]).stdout)
        for text, least in stage["expect"].items():
            if seen.count(squash(text)) < least:
                raise RuntimeError(f"{target}/{name}: expected {text!r} x{least} in {shot}, read {seen[:600]!r}")
        for text in stage["absent"]:
            if squash(text) in seen:
                raise RuntimeError(f"{target}/{name}: unexpected {text!r} in {shot}")
        evidence[name] = {**stage, "screenshot": str(shot.relative_to(ROOT))}
        (docs / f"ack-{name}").touch()
    result = wait_for(docs / "result.json", target, docs, 30)
    stop_app(target, udid)
    check_common(target, result)
    return {"stages": evidence, "contentHeightPt": result["contentHeightPt"], "maxScrollOffsetPt": result["maxScrollOffsetPt"]}


def stat(values):
    return {"median": statistics.median(values), "min": min(values), "max": max(values), "n": len(values)}


METRICS = [
    ("Process start to app entry", "ms", lambda r: r["preMainMs"]),
    ("Process start to all 200 cards committed", "ms", lambda r: r["firstFrameMs"]),
    ("Process start to first Add shown", "ms", lambda r: r["usableViewportMs"]),
    ("Add press to new count committed", "ms", lambda r: r["usableAckMs"]),
    ("Scroll with edits: hitch time", "ms/s", lambda r: r["scrollHitch"]["hitchMsPerSecond"]),
    ("Scroll with edits: worst frame", "ms", lambda r: r["scrollHitch"]["frameMaxMs"]),
    ("Update burst: hitch time", "ms/s", lambda r: r["updatesHitch"]["hitchMsPerSecond"]),
    ("Footprint, settled", "MiB", lambda r: r["settledFootprintMiB"]),
    ("Footprint, sampled peak", "MiB", lambda r: r["peakFootprintMiB"]),
    ("Footprint, after the run", "MiB", lambda r: r["postRunFootprintMiB"]),
]


def update_values(runs, kind, scrolling, field):
    return [u[field] for r in runs for u in r["updates"] if u["kind"] == kind and u["whileScrolling"] == scrolling]


def p95(values):
    return sorted(values)[max(0, -(-95 * len(values) // 100) - 1)]


def summarize(runs):
    summary = {name: {"unit": unit, **stat([fn(r) for r in runs])} for name, unit, fn in METRICS}
    for label, kind, scrolling in [
        ("Edit", "edit", False), ("Reorder", "reorder", False), ("Bulk", "bulk", False), ("Edit while scrolling", "edit", True),
    ]:
        for field, end in (("commitMs", "commit"), ("frameMs", "next frame")):
            values = update_values(runs, kind, scrolling, field)
            summary[f"{label} to {end}"] = {"unit": "ms", **stat(values), "p95": p95(values)}
    return summary


def cell(value):
    text = f"{value['median']:.1f} ({value['min']:.1f} to {value['max']:.1f})"
    return text + (f", p95 {value['p95']:.1f}" if "p95" in value else "")


def format_report(payload):
    env, summary = payload["environment"], payload["summary"]
    keys = list(TARGETS)
    lines = [
        "# Cards on the iOS simulator: Perigee, UIKit and SwiftUI",
        "",
        f"- {env['simulator']['name']}, {env['simulator']['runtime']}, {env['screen']}, text size {env['text_size']}",
        f"- {env['host']}, {env['xcode']}, Release builds, {env['rounds']} cold runs each in rotating order",
        f"- Host load average before a run: {env['load']['median']:.1f} ({env['load']['min']:.1f} to {env['load']['max']:.1f}) on {env['cores']} cores",
        f"- Engine library `{payload['inputs']['bridge_sha256'][:12]}`, pack `{payload['inputs']['pack_sha256'][:12]}`",
        "- Every update in every run was confirmed rendered. Screenshots in `build/bench-ios/verify/` were checked first.",
        "",
        "Median, with the full range in brackets. Update rows pool every update of every run.",
        "",
        "| | " + " | ".join(TARGETS[k][2] for k in keys) + " |",
        "|---|" + "---|" * len(keys),
    ]
    for name, value in summary[keys[0]].items():
        lines.append(f"| {name}, {value['unit']} | " + " | ".join(cell(summary[k][name]) for k in keys) + " |")
    lines.append("| Content height, pt | " + " | ".join(f"{payload['runs'][k][0]['contentHeightPt']:.0f}" for k in keys) + " |")
    lines.append("| Executable, bytes | " + " | ".join(f"{payload['apps'][k]['binary_bytes']:,}" for k in keys) + " |")
    if env["load"]["max"] > env["cores"]:
        lines += ["", "**The host was busier than its core count during this run. Don't quote these numbers.**"]
    return "\n".join(lines) + "\n\nSee `samples/bench/ios/README.md` for the method and its limits.\n"


def main():
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument("--rounds", type=int, default=6, help="cold runs per target; 6 covers every order once")
    parser.add_argument("--scroll-secs", type=float, default=5.0)
    parser.add_argument("--skip-build", action="store_true", help="reuse the builds of an earlier run")
    parser.add_argument("--verify-only", action="store_true", help="stop after the screenshot check")
    parser.add_argument("--max-load", type=float, default=0, help="wait up to 10 minutes before each run for this load average")
    args = parser.parse_args()

    OUT_DIR.mkdir(parents=True, exist_ok=True)
    sim = find_booted_ios_simulator()
    udid = sim["udid"]
    inputs_file = OUT_DIR / "inputs.json"
    if not args.skip_build:
        before = fingerprint(PERIGEE_SOURCES)
        for target in TARGETS:
            print(f"Building {TARGETS[target][0]}", flush=True)
            build(target, udid)
        if fingerprint(PERIGEE_SOURCES) != before:
            raise RuntimeError("Perigee sources changed during the build. Run again when they are still.")
        inputs_file.write_text(json.dumps({
            "perigee_sources_sha256": before, "bridge_sha256": fingerprint([BRIDGE]), "pack_sha256": fingerprint([PACK]),
        }))
    inputs = json.loads(inputs_file.read_text())
    reader = OUT_DIR / "read_screen"
    run_cmd(["xcrun", "swiftc", "-O", BENCH_DIR / "read_screen.swift", "-o", reader])
    apps = {t: inspect_app(t) for t in TARGETS}
    if apps["uikit"]["links_swiftui"]:
        raise RuntimeError("The UIKit reference links SwiftUI")

    runs = {t: [] for t in TARGETS}
    try:
        for target in TARGETS:
            simctl("install", udid, PRODUCTS / f"{TARGETS[target][0]}.app")
        checks = {}
        for target in TARGETS:
            checks[target] = verify(target, udid, reader)
            print(f"Verified {target}: content {checks[target]['contentHeightPt']:.1f} pt", flush=True)
        heights = [c["contentHeightPt"] for c in checks.values()]
        if max(heights) - min(heights) > 0.02 * min(heights):
            raise RuntimeError(f"Content heights differ by more than 2%: {heights}")
        if args.verify_only:
            return
        for target in TARGETS:
            measure(target, udid, 0, mode="warmup")
        orders = list(itertools.permutations(TARGETS))
        for index in range(args.rounds):
            for target in orders[index % len(orders)]:
                deadline = time.monotonic() + 600
                while args.max_load and os.getloadavg()[0] > args.max_load and time.monotonic() < deadline:
                    time.sleep(5)
                result = measure(target, udid, args.scroll_secs)
                runs[target].append(result)
                print(f"{index + 1}/{args.rounds} {target}: cards {result['firstFrameMs']:.0f} ms, load {result['hostLoad1m']:.1f}", flush=True)
    finally:
        for target in TARGETS:
            simctl("terminate", udid, TARGETS[target][1], check=False)
            simctl("uninstall", udid, TARGETS[target][1], check=False)

    first = runs["uikit"][0]
    for key in ("contentSizeCategory", "darkMode", "screenMaxFps"):
        if len({r[key] for rs in runs.values() for r in rs}) != 1:
            raise RuntimeError(f"{key} changed during the run")
    payload = {
        "environment": {
            "simulator": sim,
            "host": f"{run_cmd(['sysctl', '-n', 'machdep.cpu.brand_string']).stdout.strip()}, macOS {platform.mac_ver()[0]}",
            "xcode": run_cmd(["xcodebuild", "-version"]).stdout.strip().replace("\n", " "),
            "rounds": args.rounds,
            "screen": f"{first['screenWidthPt']:.0f} x {first['screenHeightPt']:.0f} pt at {first['screenMaxFps']} Hz",
            "text_size": first["contentSizeCategory"].removeprefix("UICTContentSizeCategory"),
            "cores": os.cpu_count(),
            "load": stat([r["hostLoad1m"] for rs in runs.values() for r in rs]),
        },
        "inputs": inputs,
        "apps": apps,
        "verification": checks,
        "summary": {t: summarize(rs) for t, rs in runs.items()},
        "runs": runs,
    }
    (OUT_DIR / "results.json").write_text(json.dumps(payload, indent=2) + "\n")
    report = format_report(payload)
    (OUT_DIR / "report.md").write_text(report)
    print("\n" + report)


if __name__ == "__main__":
    main()
