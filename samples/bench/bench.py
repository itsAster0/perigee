"""Cards benchmarks on the emulator. See docs/benchmarks.md for the procedure and thresholds."""

import argparse
import json
import math
import os
import pathlib
import re
import shutil
import statistics
import subprocess
import sys
import time

ROOT = pathlib.Path(__file__).resolve().parents[2]
SDK = pathlib.Path(os.environ.get("ANDROID_HOME", pathlib.Path.home() / "Library/Android/sdk"))
DEFAULT_DEVICE = "emulator-5554"  # Never a phone.
DEVICE = DEFAULT_DEVICE
OUT = ROOT / "build/bench"
TARGETS = {
    "cards": {"dir": ROOT / "samples/cards/android", "package": "dev.perigee.cards"},
    "view": {"dir": ROOT / "samples/cards/view-android", "package": "dev.perigee.cards.view"},
    "reference": {"dir": ROOT / "samples/cards-reference", "package": "dev.perigee.cards.reference"},
}
ADD = (707, 168)  # Centre of the Add button in pixels. `cold` checks it.

WORKLOADS = ("none", "edit", "reorder", "bulk")
TIMED_WORKLOADS = ("edit", "reorder", "bulk")

COLD_PHASES = ("warmup", "launch", "mounts")
COLD_ALIASES = {
    "all": COLD_PHASES,
    "cold": COLD_PHASES,
    "cold-launch": ("launch",),
    "cold-mounts": ("mounts",),
}

FRAMES_PHASES = (
    "scroll",
    "pss",
    "tap",
    "edit",
    "reorder",
    "bulk",
    "palette",
    "font",
    "alloc",
    "idle",
    "mounts",
)
FRAMES_ALIASES = {
    "all": FRAMES_PHASES,
    "frames": FRAMES_PHASES,
    "updates": ("edit", "reorder", "bulk"),
    "theme": ("palette", "font"),
    "memory": ("pss", "mounts"),
    "host-mounts": ("mounts",),
}

RUN_PHASES = (
    "size",
    "warmup",
    "launch",
    "cold-mounts",
    "scroll",
    "pss",
    "tap",
    "edit",
    "reorder",
    "bulk",
    "palette",
    "font",
    "alloc",
    "idle",
    "host-mounts",
)
RUN_ALIASES = {
    "all": RUN_PHASES,
    "cold": ("warmup", "launch", "cold-mounts"),
    "cold-launch": ("launch",),
    "frames": (
        "scroll",
        "pss",
        "tap",
        "edit",
        "reorder",
        "bulk",
        "palette",
        "font",
        "alloc",
        "idle",
        "host-mounts",
    ),
    "updates": ("edit", "reorder", "bulk"),
    "theme": ("palette", "font"),
    "memory": ("pss", "host-mounts"),
    "mounts": ("cold-mounts", "host-mounts"),
}

PHASE_HELP = {
    "size": "APK, estimated download, DEX and native library sizes",
    "warmup": "Warm-up launch with synthetic Add press verification",
    "launch": "Alternating cold launches (displayed + usable)",
    "cold-mounts": "In-host mount timings inside an empty host",
    "scroll": "Scroll flings with gfxinfo framestats",
    "pss": "Settled PSS, post-run PSS and sampled peak RSS",
    "tap": "Synthetic Add button taps (updates paused)",
    "edit": "Timed single-card edit updates",
    "reorder": "Timed keyed reorder updates",
    "bulk": "Timed 200-card bulk updates",
    "palette": "Light/dark palette toggles",
    "font": "Font scale 1.0/1.3 toggles",
    "alloc": "Java bytes allocated per update (40 updates per workload)",
    "idle": "Idle CPU usage with updates paused",
    "host-mounts": "Empty-host PSS and PSS after repeated warm mount cycles",
}


def run(*args, **kw):
    return subprocess.run([str(a) for a in args], check=True, capture_output=True, text=True, **kw).stdout


def adb(*args):
    return run(SDK / "platform-tools/adb", "-s", DEVICE, *args)


def shell(command):
    return adb("shell", command)


def percentile(values, p):
    if not values:
        return 0.0
    ordered = sorted(values)
    return ordered[max(0, math.ceil(p / 100 * len(ordered)) - 1)]


def summary(values, unit="ms"):
    if not values:
        return "no samples"
    text = f"median {statistics.median(values):.1f}"
    if len(values) >= 100:
        text += f", p95 {percentile(values, 95):.1f}, p99 {percentile(values, 99):.1f}"
    return f"{text}, range {min(values):.1f} to {max(values):.1f} {unit} (n={len(values)})"


def log(pattern):
    return re.findall(pattern, adb("logcat", "-d", "-s", "PERIGEE_BENCH:I", "ActivityTaskManager:I"))


def wait_log(pattern, count=1, timeout=60):
    end = time.time() + timeout
    while time.time() < end:
        found = log(pattern)
        if len(found) >= count:
            return found
        time.sleep(0.25)
    raise SystemExit(f"timed out waiting for {count} of {pattern!r}, got {len(log(pattern))}")


def probes(name):
    return [int(v) / 1000 for v in log(rf"PERIGEE_BENCH: {name} (\d+) us")]


def apk(target):
    return OUT / f"{target}.apk"


def build(target):
    t = TARGETS[target]
    OUT.mkdir(parents=True, exist_ok=True)
    (t["dir"] / "assets").mkdir(exist_ok=True)
    shutil.copy(ROOT / "samples/data/cards.json", t["dir"] / "assets/cards.json")
    subprocess.run(["kotlin", "build", "-v", "release"], cwd=t["dir"], check=True)
    project = ROOT if target in ("cards", "view") else t["dir"]
    built = list((project / "build/tasks").glob(f"_{t['dir'].name}_buildAndroidRelease/*-unsigned.apk"))
    assert len(built) == 1, built
    shutil.copy(built[0], apk(target))
    # The debug key: these builds are only ever installed on the emulator.
    run(
        SDK / "build-tools/37.0.0/apksigner",
        "sign",
        "--ks",
        pathlib.Path.home() / ".android/debug.keystore",
        "--ks-pass",
        "pass:android",
        apk(target),
    )
    print(f"built {apk(target)}")


def is_installed(target):
    proc = subprocess.run(
        [str(SDK / "platform-tools/adb"), "-s", DEVICE, "shell", f"pm path {TARGETS[target]['package']}"],
        capture_output=True,
        text=True,
    )
    return proc.returncode == 0 and "package:" in proc.stdout


def install(target, compile_speed=True):
    subprocess.run(
        [str(SDK / "platform-tools/adb"), "-s", DEVICE, "uninstall", TARGETS[target]["package"]],
        capture_output=True,
    )
    adb("install", "--no-incremental", apk(target))
    if compile_speed:
        # One fixed compilation state for every build.
        assert "Success" in shell(f"cmd package compile -m speed -f {TARGETS[target]['package']}")


def prepare_targets(labels, do_install=True, compile_speed=True):
    seen = []
    for l in labels:
        if l not in seen:
            seen.append(l)
    for l in seen:
        if do_install:
            install(l, compile_speed=compile_speed)
        elif not is_installed(l):
            raise SystemExit(
                f"{TARGETS[l]['package']} is not installed on {DEVICE}; re-run without --no-install."
            )


def start(target, extras="", wait=True):
    p = TARGETS[target]["package"]
    return shell(f"am start {'-W ' if wait else ''}-n {p}/.MainActivity {extras}")


def command(target, name):
    start(target, f"--es do {name}", wait=False)


def stop(target):
    shell(f"am force-stop {TARGETS[target]['package']}")
    adb("logcat", "-c")


def environment():
    props = {
        k: shell(f"getprop {k}").strip()
        for k in ("ro.build.fingerprint", "ro.product.cpu.abi", "ro.build.version.sdk")
    }
    props["size"] = shell("wm size").strip().splitlines()[-1]
    props["density"] = shell("wm density").strip().splitlines()[-1]
    props["font_scale"] = shell("settings get system font_scale").strip()
    props["display"] = (re.findall(r"renderFrameRate [\d.]+", shell("dumpsys display")) or ["?"])[0]
    props["host_load"] = os.getloadavg()
    return props


def framestats(target, seen):
    """Adds new frames. The platform keeps only the last 120, so call this often."""
    text = shell(f"dumpsys gfxinfo {TARGETS[target]['package']} framestats")
    for block in re.findall(r"---PROFILEDATA---\n(.*?)---PROFILEDATA---", text, re.S):
        rows = [r.rstrip(",").split(",") for r in block.strip().splitlines()]
        head = rows[0]
        for row in rows[1:]:
            f = dict(zip(head, map(int, row)))
            if f["Flags"] == 0 and f["FrameCompleted"] > 0:
                seen[f["IntendedVsync"]] = f


def scroll(target, flings=20, workload="edit"):
    """Flings (half down, half up) while `workload` runs."""
    command(target, f"workload:{workload}")
    time.sleep(1)
    shell(f"dumpsys gfxinfo {TARGETS[target]['package']} reset")
    seen, gaps = {}, 0
    floor = int(shell("cat /proc/uptime").split()[0].replace(".", "")) * 10_000_000
    down = max(1, flings // 2)
    for i in range(flings):
        a, b = (1900, 700) if i < down else (700, 1900)
        shell(f"input swipe 540 {a} 540 {b} 120")
        time.sleep(1)
        before = set(seen)
        framestats(target, seen)
        gaps += len(set(seen) - before) >= 120
    frames_list = [f for k, f in seen.items() if k > floor]
    total = [(f["FrameCompleted"] - f["IntendedVsync"]) / 1e6 for f in frames_list]
    over = [max(0, f["FrameCompleted"] - f["FrameDeadline"]) / 1e6 for f in frames_list]
    missed = sum(o > 0 for o in over) / len(over) if over else 0.0
    return {"frames": total, "overrun": over, "missed": missed, "full_polls": gaps}


def pid(target):
    return shell(f"pidof {TARGETS[target]['package']}").strip()


def pss(target):
    text = shell(f"dumpsys meminfo {TARGETS[target]['package']}")
    return int(re.search(r"TOTAL PSS:\s+(\d+)", text)[1]) / 1024


def rss(target):
    return int(shell(f"ps -o RSS= -p {pid(target)}").split()[-1]) / 1024


def cpu_ms(target):
    fields = shell(f"cat /proc/{pid(target)}/stat").rsplit(")", 1)[1].split()
    return (int(fields[11]) + int(fields[12])) * 10  # utime and stime, in 10 ms ticks


def taps(target, count):
    """Presses with updates paused. Device-side loop, about 12 per second."""
    command(target, "workload:none")
    time.sleep(1)
    adb("logcat", "-c")
    adb("logcat", "-G", "8M")
    remaining = count
    while remaining > 0:
        batch = min(100, remaining)
        shell(
            f"i=0; while [ $i -lt {batch} ]; do input tap {ADD[0]} {ADD[1]}; "
            f"sleep 0.0$((3 + i % 7)); i=$((i+1)); done"
        )
        remaining -= batch
    time.sleep(1)
    missed = len(log(r"PERIGEE_BENCH: missed (tap)"))
    return probes("tap"), missed


def size_one(label):
    analyzer = SDK / "cmdline-tools/latest/bin/apkanalyzer"
    r = {"label": label, "apk": apk(label).stat().st_size, "download": int(run(analyzer, "apk", "download-size", apk(label)))}
    listing = run("unzip", "-lv", apk(label))
    for kind, pattern in (("dex", r"\.dex$"), ("native", r"\.so$")):
        rows = [x.split() for x in listing.splitlines() if re.search(pattern, x)]
        r[kind] = {x[-1]: int(x[0]) for x in rows}
    return r


def print_size(r):
    l = r["label"]
    print(f"{l}: APK {r['apk']:,} bytes, estimated download {r['download']:,} bytes")
    print(f"{l}: DEX {sum(r['dex'].values()):,} bytes")
    for name, n in r["native"].items():
        print(f"{l}: {name} {n:,} bytes")


def size(labels):
    results = []
    for l in labels:
        r = size_one(l)
        print_size(r)
        results.append(r)
    return results


def run_cold_phases(labels, phases, cfg, results):
    if "warmup" in phases:
        for l in labels:
            stop(l)
            start(l, f"--ez press true --ef x {ADD[0]} --ef y {ADD[1]} --es workload none")
            assert wait_log(r"press count=(\d+)")[0] == "1", "the usable viewport ignored a press"
    if "launch" in phases:
        for i in results:
            results[i]["displayed"] = []
            results[i]["usable"] = []
        for round_ in range(cfg["launches"]):
            order = list(results) if round_ % 2 == 0 else list(results)[::-1]
            for i in order:
                stop(labels[i])
                if cfg["launch_delay"] > 0:
                    time.sleep(cfg["launch_delay"])
                out = start(labels[i])
                assert "COLD" in out, out
                results[i]["displayed"].append(int(re.search(r"TotalTime: (\d+)", out)[1]))
                full = wait_log(r"Fully drawn \S+: (?:\+)?(?:(\d+)s)?(\d+)ms")[0]
                results[i]["usable"].append(int(full[0] or 0) * 1000 + int(full[1]))
    if "cold-mounts" in phases:
        mount_count = cfg["mounts"]
        for i, l in enumerate(labels):
            stop(l)
            start(l, "--ez host true --es workload none")
            time.sleep(1)
            command(l, f"mounts:{mount_count}")
            wait_log(r"mounts (done)", timeout=max(120, mount_count * 10))
            samples = probes("mount")
            results[i]["first_mount"] = samples[:1]
            results[i]["mount"] = samples[1:]  # The first one loads classes.


def print_cold(results, phases):
    for r in results.values():
        l = r["label"]
        if "launch" in phases:
            print(f"{l}: displayed {summary(r['displayed'])}")
            print(f"{l}: usable    {summary(r['usable'])}")
        if "cold-mounts" in phases:
            first = f"{r['first_mount'][0]:.1f} ms" if r["first_mount"] else "no samples"
            print(f"{l}: in-host mount, first {first}, then {summary(r['mount'])}")


def run_frames_phases(labels, phases, cfg, results):
    if "scroll" in phases:
        for i in results:
            results[i]["scroll"] = []
        for round_ in range(cfg["scroll_rounds"]):
            order = list(results) if round_ % 2 == 0 else list(results)[::-1]
            for i in order:
                stop(labels[i])
                start(labels[i])
                wait_log(r"Fully (drawn)")
                if cfg["scroll_settle"] > 0:
                    time.sleep(cfg["scroll_settle"])
                results[i]["scroll"].append(
                    scroll(labels[i], flings=cfg["flings"], workload=cfg["scroll_workload"])
                )

    main_session_phases = {"pss", "tap", "edit", "reorder", "bulk", "palette", "font", "alloc", "idle"}
    need_main = bool(phases & main_session_phases)
    need_host = "host-mounts" in phases

    for i, l in enumerate(labels):
        r = results[i]
        if need_main:
            stop(l)
            start(l, "--es workload none")
            wait_log(r"Fully (drawn)")
            peak = 0.0
            if "pss" in phases:
                peak = max(rss(l) for _ in range(10))
                if cfg["settle_secs"] > 0:
                    time.sleep(cfg["settle_secs"])
                r["pss_start"] = pss(l)
            if "tap" in phases:
                r["tap"], r["tap_missed"] = taps(l, cfg["taps"])
            ran_update = False
            for name in TIMED_WORKLOADS:
                if name not in phases:
                    continue
                ran_update = True
                adb("logcat", "-c")
                command(l, f"time:{name}")
                time.sleep(cfg["update_secs"])
                r[f"update-{name}"] = probes(f"update-{name}")
                if "pss" in phases:
                    peak = max(peak, rss(l))
            if ran_update:
                command(l, "workload:none")
                time.sleep(1)
            for name in ("palette", "font"):
                if name not in phases:
                    continue
                adb("logcat", "-c")
                for n in range(cfg["theme_samples"]):
                    command(l, name)
                    wait_log(rf"PERIGEE_BENCH: {name} (\d+) us", n + 1)
                    if cfg["theme_delay"] > 0:
                        time.sleep(cfg["theme_delay"])
                r[name] = probes(name)
            if "alloc" in phases:
                for name in cfg["alloc_workloads"]:
                    adb("logcat", "-c")
                    command(l, f"alloc:{name}")
                    r[f"alloc-{name}"] = int(wait_log(rf"alloc-{name} (\d+) bytes")[0])
            if "idle" in phases:
                command(l, "workload:none")
                if cfg["idle_rest"] > 0:
                    time.sleep(cfg["idle_rest"])
                before = cpu_ms(l)
                time.sleep(cfg["idle_secs"])
                r["idle_cpu_ms"] = cpu_ms(l) - before
            if "pss" in phases:
                r["pss_end"], r["rss_peak"] = pss(l), max(peak, rss(l))

        if need_host:
            stop(l)
            start(l, "--ez host true --es workload none")
            time.sleep(3)
            r["pss_host"] = pss(l)
            r["pss_after_mounts"] = []
            batch = cfg["mount_batch"]
            for _ in range(cfg["mount_cycles"]):
                adb("logcat", "-c")
                command(l, f"mounts:{batch}")
                wait_log(r"mounts (done)", timeout=max(120, batch * 6))
                if cfg["mount_settle"] > 0:
                    time.sleep(cfg["mount_settle"])
                r["pss_after_mounts"].append(pss(l))


def print_frames(results, phases, cfg):
    for r in results.values():
        l = r["label"]
        if "scroll" in phases:
            for n, s in enumerate(r["scroll"], 1):
                print(
                    f"{l}: scroll {n}: {summary(s['frames'])}; overrun p95 {percentile(s['overrun'], 95):.1f} ms, "
                    f"missed {s['missed']:.1%}, saturated polls {s['full_polls']}"
                )
        for phase, key in (
            ("tap", "tap"),
            ("edit", "update-edit"),
            ("reorder", "update-reorder"),
            ("bulk", "update-bulk"),
            ("palette", "palette"),
            ("font", "font"),
        ):
            if phase in phases:
                print(f"{l}: {key}: {summary(r[key])}")
        if "tap" in phases:
            print(f"{l}: taps overtaken by the next one: {r['tap_missed']}")
        if "alloc" in phases:
            parts = [f"{n} {r['alloc-' + n]}" for n in cfg["alloc_workloads"]]
            print(f"{l}: Java bytes per update: " + ", ".join(parts))
        if "idle" in phases:
            secs = int(cfg["idle_secs"]) if float(cfg["idle_secs"]).is_integer() else cfg["idle_secs"]
            print(f"{l}: idle CPU over {secs} s: {r['idle_cpu_ms']} ms")
        if "pss" in phases:
            print(
                f"{l}: PSS MiB settled {r['pss_start']:.1f}, after the run {r['pss_end']:.1f}; "
                f"sampled peak RSS {r['rss_peak']:.1f}"
            )
        if "host-mounts" in phases:
            print(
                f"{l}: PSS MiB empty host {r['pss_host']:.1f}, after each {cfg['mount_batch']} mounts "
                + ", ".join(f"{v:.1f}" for v in r["pss_after_mounts"])
            )


def expand_tokens(raw_values, valid, aliases, label="phase"):
    out = []
    for raw in raw_values or []:
        for tok in raw.split(","):
            tok = tok.strip()
            if not tok:
                continue
            if tok in aliases:
                out.extend(aliases[tok])
            elif tok in valid:
                out.append(tok)
            else:
                known = ", ".join(list(valid) + sorted(aliases))
                raise SystemExit(f"unknown {label} {tok!r}. Known: {known}")
    return out


def resolve_phases(valid, aliases, only, skip):
    if only:
        chosen = set(expand_tokens(only, valid, aliases))
    else:
        chosen = set(valid)
    if skip:
        chosen -= set(expand_tokens(skip, valid, aliases))
    ordered = [p for p in valid if p in chosen]
    if not ordered:
        raise SystemExit("no phases selected after applying --only / --skip.")
    return ordered


def resolve_alloc_workloads(raw):
    if not raw:
        return list(WORKLOADS)
    selected = expand_tokens(raw, WORKLOADS, {"all": WORKLOADS}, label="workload")
    ordered = [w for w in WORKLOADS if w in set(selected)]
    if not ordered:
        raise SystemExit("no alloc workloads selected.")
    return ordered


def estimate_seconds(labels, phases, cfg, do_install, compile_speed):
    n = len(labels)
    unique = len(set(labels))
    est = 0.0
    if do_install and (set(phases) - {"size"}):
        est += unique * (18.0 if compile_speed else 4.0)
    if "size" in phases:
        est += n * 1.0
    if "warmup" in phases:
        est += n * 2.5
    if "launch" in phases:
        est += n * cfg["launches"] * (cfg["launch_delay"] + 1.5)
    if "cold-mounts" in phases:
        est += n * (3.0 + cfg["mounts"] * 0.4)
    if "scroll" in phases:
        est += n * cfg["scroll_rounds"] * (cfg["scroll_settle"] + 3.0 + cfg["flings"] * 1.2)
    main_set = {"pss", "tap", "edit", "reorder", "bulk", "palette", "font", "alloc", "idle"}
    if set(phases) & main_set:
        est += n * 2.0
    if "pss" in phases:
        est += n * (cfg["settle_secs"] + 2.0)
    if "tap" in phases:
        est += n * (2.0 + cfg["taps"] / 12.0)
    for w in TIMED_WORKLOADS:
        if w in phases:
            est += n * cfg["update_secs"]
    if set(phases) & set(TIMED_WORKLOADS):
        est += n * 1.0
    for theme in ("palette", "font"):
        if theme in phases:
            est += n * cfg["theme_samples"] * (cfg["theme_delay"] + 0.35)
    if "alloc" in phases:
        est += n * len(cfg["alloc_workloads"]) * 5.0
    if "idle" in phases:
        est += n * (cfg["idle_rest"] + cfg["idle_secs"])
    if "host-mounts" in phases:
        est += n * (4.0 + cfg["mount_cycles"] * (cfg["mount_batch"] * 0.35 + cfg["mount_settle"]))
    return est


def format_duration(seconds):
    s = int(round(seconds))
    if s < 60:
        return f"{s}s"
    m, s = divmod(s, 60)
    return f"{m}m {s:02d}s"


def positive_int(value):
    n = int(value)
    if n < 1:
        raise argparse.ArgumentTypeError("must be >= 1")
    return n


def non_negative_float(value):
    v = float(value)
    if v < 0:
        raise argparse.ArgumentTypeError("must be >= 0")
    return v


def positive_float(value):
    v = float(value)
    if v <= 0:
        raise argparse.ArgumentTypeError("must be > 0")
    return v


def emulator_serial(value):
    if not value.startswith("emulator-"):
        raise argparse.ArgumentTypeError("device must be an emulator (serial starting with 'emulator-')")
    return value


def add_common_flags(p, with_device=True, with_install=True):
    p.add_argument("--build", action="store_true", help="Build and sign target APKs before running")
    if with_install:
        p.add_argument("--no-install", action="store_true", help="Reuse already-installed APKs on the emulator")
        p.add_argument(
            "--no-compile",
            action="store_true",
            help="Skip `cmd package compile -m speed -f` during install (faster, not comparable to release gate)",
        )
    if with_device:
        p.add_argument(
            "--device",
            type=emulator_serial,
            default=DEFAULT_DEVICE,
            help=f"Emulator serial (default: {DEFAULT_DEVICE}; physical devices rejected)",
        )
    p.add_argument("--dry-run", action="store_true", help="Print resolved plan and estimated time without running")
    p.add_argument("--out", type=pathlib.Path, help="Write JSON output to this exact path")
    p.add_argument("--tag", help="Append a short tag to the generated JSON filename")
    p.add_argument("--no-save", action="store_true", help="Do not write a JSON file to build/bench/")
    p.add_argument("targets", nargs="*", help=f"Targets to measure (default: reference). Known: {', '.join(TARGETS)}")


def add_phase_flags(p, valid, aliases):
    p.add_argument(
        "--only",
        action="append",
        metavar="PHASES",
        help=f"Run only these comma-separated phases/aliases ({', '.join(valid)}; aliases: {', '.join(sorted(aliases))})",
    )
    p.add_argument(
        "--skip",
        action="append",
        metavar="PHASES",
        help="Skip these comma-separated phases/aliases",
    )


def add_cold_flags(p):
    p.add_argument("--no-warmup", action="store_true", help="Skip warm-up press verification (same as --skip warmup)")
    p.add_argument("--launches", type=positive_int, help="Cold launch rounds per target (default: 10, --quick: 2)")
    p.add_argument("--mounts", type=positive_int, help="In-host mount samples including first (default: 11, --quick: 4)")
    p.add_argument("--launch-delay", type=non_negative_float, default=1.0, help="Seconds between stop and launch (default: 1.0)")


def add_frames_flags(p):
    p.add_argument("--scroll-rounds", type=positive_int, help="Scroll rounds per target (default: 3, --quick: 1)")
    p.add_argument("--flings", type=positive_int, default=20, help="Total flings per scroll round (default: 20)")
    p.add_argument(
        "--scroll-workload",
        choices=WORKLOADS,
        default="edit",
        help="Background workload during scroll (default: edit)",
    )
    p.add_argument("--scroll-settle", type=non_negative_float, default=3.0, help="Seconds after launch before scroll (default: 3.0)")
    p.add_argument("--taps", type=positive_int, help="Synthetic taps to inject (default: 1000, --quick: 100)")
    p.add_argument("--update-secs", type=positive_float, help="Seconds per timed update workload (default: 55, --quick: 10)")
    p.add_argument("--theme-samples", type=positive_int, help="Toggles for palette and font (default: 20, --quick: 4)")
    p.add_argument("--theme-delay", type=non_negative_float, default=0.4, help="Seconds between palette/font toggles (default: 0.4)")
    p.add_argument(
        "--alloc-workloads",
        action="append",
        metavar="LIST",
        help="Comma-separated workloads for alloc (default: none,edit,reorder,bulk)",
    )
    p.add_argument("--idle-rest", type=non_negative_float, default=10.0, help="Rest seconds before idle CPU window (default: 10.0)")
    p.add_argument("--idle-secs", type=positive_float, help="Idle CPU window in seconds (default: 60, --quick: 10)")
    p.add_argument("--settle-secs", type=non_negative_float, default=5.0, help="Seconds before settled PSS (default: 5.0)")
    p.add_argument("--mount-cycles", type=positive_int, help="Warm mount-cycle PSS iterations (default: 3, --quick: 1)")
    p.add_argument("--mount-batch", type=positive_int, default=20, help="Mounts per warm mount cycle (default: 20)")
    p.add_argument("--mount-settle", type=non_negative_float, default=5.0, help="Seconds after each mount cycle before PSS (default: 5.0)")


def build_parser():
    parser = argparse.ArgumentParser(
        prog="bench.py",
        description="Cards emulator benchmarks with fine-grained phase selection and sample counts.",
        formatter_class=argparse.RawDescriptionHelpFormatter,
        epilog=(
            "Examples:\n"
            "  bench.py list\n"
            "  bench.py frames --no-install --only edit,alloc --update-secs 10 --alloc-workloads edit cards\n"
            "  bench.py frames --no-install --only scroll --scroll-rounds 1 --flings 10 reference cards\n"
            "  bench.py cold --no-install --only launch --launches 3 cards\n"
            "  bench.py run --no-install --only size,cold-mounts,palette --mounts 5 --theme-samples 6 cards\n"
        ),
    )
    sub = parser.add_subparsers(dest="command", required=True)

    sub.add_parser("list", help="List available targets, phases, group aliases, and defaults")

    p_build = sub.add_parser("build", help="Build and sign release APKs")
    p_build.add_argument("targets", nargs="*", help=f"Targets to build (default: reference). Known: {', '.join(TARGETS)}")

    p_size = sub.add_parser("size", help="Measure APK, download, DEX, and native sizes")
    add_common_flags(p_size, with_device=False, with_install=False)

    p_cold = sub.add_parser("cold", help="Measure cold launches and in-host mounts")
    p_cold.add_argument("--quick", action="store_true", help="Short counts (2 launches, 4 mounts)")
    add_phase_flags(p_cold, COLD_PHASES, COLD_ALIASES)
    add_cold_flags(p_cold)
    add_common_flags(p_cold)

    p_frames = sub.add_parser("frames", help="Measure scroll, taps, updates, theme, alloc, idle, and memory")
    p_frames.add_argument("--quick", action="store_true", help="Short counts (1 scroll, 100 taps, 10s updates/idle, 4 theme, 1 mount cycle)")
    add_phase_flags(p_frames, FRAMES_PHASES, FRAMES_ALIASES)
    add_frames_flags(p_frames)
    add_common_flags(p_frames)

    p_run = sub.add_parser("run", help="Mix any phases across size, cold, and frames in a single install pass")
    p_run.add_argument("--quick", action="store_true", help="Short counts across cold and frames phases")
    add_phase_flags(p_run, RUN_PHASES, RUN_ALIASES)
    add_cold_flags(p_run)
    add_frames_flags(p_run)
    add_common_flags(p_run)

    return parser, {
        "list": sub.choices["list"],
        "build": p_build,
        "size": p_size,
        "cold": p_cold,
        "frames": p_frames,
        "run": p_run,
    }


def print_listing():
    print("Targets:", ", ".join(TARGETS))
    print("\nPhases:")
    for name in RUN_PHASES:
        print(f"  {name:<12} {PHASE_HELP[name]}")
    print("\nAliases:")
    print("  cold         warmup, launch, cold-mounts")
    print("  frames       scroll, pss, tap, edit, reorder, bulk, palette, font, alloc, idle, host-mounts")
    print("  updates      edit, reorder, bulk")
    print("  theme        palette, font")
    print("  memory       pss, host-mounts")
    print("  mounts       cold-mounts, host-mounts (in `run`; `cold`/`frames` use `mounts` directly)")
    print("\nDefaults (full / --quick):")
    print("  launches=10/2, mounts=11/4, scroll-rounds=3/1, flings=20, taps=1000/100,")
    print("  update-secs=55/10, theme-samples=20/4, idle-secs=60/10, mount-cycles=3/1")
    print("\nFast iteration tips:")
    print("  --no-install                  Skip uninstall/install/dexopt (saves ~18s per target)")
    print("  --only edit,alloc --update-secs 10 --alloc-workloads edit")
    print("  --only scroll --scroll-rounds 1 --flings 10 --scroll-workload none")
    print("  --only tap --taps 50")
    print("  --dry-run                     Preview resolved phases and estimated duration")


def make_config(args):
    quick = getattr(args, "quick", False)
    return {
        "quick": quick,
        "launches": getattr(args, "launches", None) or (2 if quick else 10),
        "mounts": getattr(args, "mounts", None) or (4 if quick else 11),
        "launch_delay": getattr(args, "launch_delay", 1.0),
        "scroll_rounds": getattr(args, "scroll_rounds", None) or (1 if quick else 3),
        "flings": getattr(args, "flings", 20),
        "scroll_workload": getattr(args, "scroll_workload", "edit"),
        "scroll_settle": getattr(args, "scroll_settle", 3.0),
        "taps": getattr(args, "taps", None) or (100 if quick else 1000),
        "update_secs": getattr(args, "update_secs", None) or (10.0 if quick else 55.0),
        "theme_samples": getattr(args, "theme_samples", None) or (4 if quick else 20),
        "theme_delay": getattr(args, "theme_delay", 0.4),
        "alloc_workloads": resolve_alloc_workloads(getattr(args, "alloc_workloads", None)),
        "idle_rest": getattr(args, "idle_rest", 10.0),
        "idle_secs": getattr(args, "idle_secs", None) or (10.0 if quick else 60.0),
        "settle_secs": getattr(args, "settle_secs", 5.0),
        "mount_cycles": getattr(args, "mount_cycles", None) or (1 if quick else 3),
        "mount_batch": getattr(args, "mount_batch", 20),
        "mount_settle": getattr(args, "mount_settle", 5.0),
    }


def parse_cli(argv):
    parser, choices = build_parser()
    if not argv or argv[0] in ("-h", "--help"):
        parser.parse_args(argv)
    cmd = argv[0]
    if cmd not in choices:
        parser.parse_args(argv)
    # parse_intermixed_args allows flags before, between, or after target names (e.g. `reference --quick cards`).
    args = choices[cmd].parse_intermixed_args(argv[1:])
    args.command = cmd
    return args


def save_output(kind, args, payload):
    if getattr(args, "no_save", False):
        return None
    OUT.mkdir(parents=True, exist_ok=True)
    if args.out:
        path = args.out
        path.parent.mkdir(parents=True, exist_ok=True)
    else:
        stamp = time.strftime("%Y%m%d-%H%M%S")
        suffix = f"-{re.sub(r'[^A-Za-z0-9._-]+', '-', args.tag.strip('-'))}" if args.tag else ""
        path = OUT / f"{kind}{suffix}-{stamp}.json"
    path.write_text(json.dumps(payload, indent=2) + "\n")
    print(f"raw samples: {path}")
    return path


def main(argv=None):
    global DEVICE
    args = parse_cli(sys.argv[1:] if argv is None else argv)
    kind = args.command
    if kind == "list":
        print_listing()
        return

    labels = args.targets or ["reference"]
    for l in labels:
        if l not in TARGETS:
            raise SystemExit(f"unknown target {l!r}. Known: {', '.join(TARGETS)}")

    if kind == "build":
        for l in dict.fromkeys(labels):
            build(l)
        return

    DEVICE = getattr(args, "device", DEFAULT_DEVICE)
    do_build = getattr(args, "build", False)
    do_install = not getattr(args, "no_install", False)
    compile_speed = not getattr(args, "no_compile", False)
    cfg = make_config(args)

    if kind == "size":
        phases = ["size"]
        do_install = False
    elif kind == "cold":
        skip = list(args.skip or [])
        if args.no_warmup:
            skip.append("warmup")
        raw_phases = resolve_phases(COLD_PHASES, COLD_ALIASES, args.only, skip)
        phases = ["cold-mounts" if p == "mounts" else p for p in raw_phases]
    elif kind == "frames":
        raw_phases = resolve_phases(FRAMES_PHASES, FRAMES_ALIASES, args.only, args.skip)
        phases = ["host-mounts" if p == "mounts" else p for p in raw_phases]
    else:  # run
        skip = list(args.skip or [])
        if args.no_warmup:
            skip.append("warmup")
        phases = resolve_phases(RUN_PHASES, RUN_ALIASES, args.only, skip)

    need_device = bool(set(phases) - {"size"})
    need_apk = do_build or ("size" in phases) or (need_device and do_install)
    if need_apk and not do_build:
        for l in dict.fromkeys(labels):
            if not apk(l).exists():
                raise SystemExit(f"{apk(l)} is missing. Run `mise run {l}-build` or pass --build.")

    est = estimate_seconds(labels, phases, cfg, do_install=do_install and need_device, compile_speed=compile_speed)
    install_desc = "skip" if not (need_device and do_install) else ("speed" if compile_speed else "no-compile")
    print(
        f"plan: command={kind} targets=[{', '.join(labels)}] phases=[{', '.join(phases)}] "
        f"install={install_desc} est=~{format_duration(est)}"
    )
    if args.dry_run:
        return

    started = time.monotonic()
    if do_build:
        for l in dict.fromkeys(labels):
            build(l)

    env = environment() if need_device else {}
    for k, v in env.items():
        print(f"{k}: {v}")

    if need_device:
        prepare_targets(labels, do_install=do_install, compile_speed=compile_speed)

    phase_set = set(phases)
    if kind == "size":
        result = size(labels)
    else:
        results = {i: {"label": l} for i, l in enumerate(labels)}
        if "size" in phase_set:
            for i, l in enumerate(labels):
                s = size_one(l)
                print_size(s)
                results[i]["size"] = {k: v for k, v in s.items() if k != "label"}
        if phase_set & {"warmup", "launch", "cold-mounts"}:
            run_cold_phases(labels, phase_set, cfg, results)
            print_cold(results, phase_set)
        if phase_set & {"scroll", "pss", "tap", "edit", "reorder", "bulk", "palette", "font", "alloc", "idle", "host-mounts"}:
            run_frames_phases(labels, phase_set, cfg, results)
            print_frames(results, phase_set, cfg)
        result = list(results.values())

    elapsed = time.monotonic() - started
    print(f"elapsed: {format_duration(elapsed)}")

    payload = {
        "command": kind,
        "phases": phases,
        "options": {
            "targets": labels,
            "install": do_install and need_device,
            "compile_speed": compile_speed if (do_install and need_device) else False,
            **cfg,
        },
        "elapsed_s": round(elapsed, 2),
        "environment": env,
        "results": result,
    }
    save_output(kind, args, payload)


if __name__ == "__main__":
    main()
