"""Cards benchmarks on the emulator. See docs/benchmarks.md for the procedure and thresholds."""
import json, math, os, pathlib, re, shutil, statistics, subprocess, sys, time

ROOT = pathlib.Path(__file__).resolve().parents[2]
SDK = pathlib.Path(os.environ.get("ANDROID_HOME", pathlib.Path.home() / "Library/Android/sdk"))
DEVICE = "emulator-5554"  # Never a phone.
OUT = ROOT / "build/bench"
TARGETS = {
    "cards": {"dir": ROOT / "samples/cards/android", "package": "dev.perigee.cards"},
    "reference": {"dir": ROOT / "samples/cards-reference", "package": "dev.perigee.cards.reference"},
}
ADD = (707, 168)  # Centre of the Add button in pixels. `cold` checks it.


def run(*args, **kw):
    return subprocess.run([str(a) for a in args], check=True, capture_output=True, text=True, **kw).stdout


def adb(*args):
    return run(SDK / "platform-tools/adb", "-s", DEVICE, *args)


def shell(command):
    return adb("shell", command)


def percentile(values, p):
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
    project = ROOT if target == "cards" else t["dir"]
    built = list((project / "build/tasks").glob(f"_{t['dir'].name}_buildAndroidRelease/*-unsigned.apk"))
    assert len(built) == 1, built
    shutil.copy(built[0], apk(target))
    # The debug key: these builds are only ever installed on the emulator.
    run(SDK / "build-tools/37.0.0/apksigner", "sign", "--ks", pathlib.Path.home() / ".android/debug.keystore",
        "--ks-pass", "pass:android", apk(target))
    print(f"built {apk(target)}")


def install(target):
    subprocess.run([str(SDK / "platform-tools/adb"), "-s", DEVICE, "uninstall", TARGETS[target]["package"]],
                   capture_output=True)
    adb("install", "--no-incremental", apk(target))
    # One fixed compilation state for every build.
    assert "Success" in shell(f"cmd package compile -m speed -f {TARGETS[target]['package']}")


def start(target, extras="", wait=True):
    p = TARGETS[target]["package"]
    return shell(f"am start {'-W ' if wait else ''}-n {p}/.MainActivity {extras}")


def command(target, name):
    start(target, f"--es do {name}", wait=False)


def stop(target):
    shell(f"am force-stop {TARGETS[target]['package']}")
    adb("logcat", "-c")


def environment():
    props = {k: shell(f"getprop {k}").strip() for k in
             ("ro.build.fingerprint", "ro.product.cpu.abi", "ro.build.version.sdk")}
    props["size"] = shell("wm size").strip().splitlines()[-1]
    props["density"] = shell("wm density").strip().splitlines()[-1]
    props["font_scale"] = shell("settings get system font_scale").strip()
    props["display"] = (re.findall(r"renderFrameRate [\d.]+", shell("dumpsys display")) or ["?"])[0]
    props["host_load"] = os.getloadavg()
    return props


def cold(labels):
    """Ten launches and ten in-host mounts per label, alternating the order."""
    results = {i: {"label": l, "displayed": [], "usable": [], "mount": []} for i, l in enumerate(labels)}
    for l in set(labels):
        install(l)
    for i, l in enumerate(labels):  # One warm-up launch each, not counted. It also proves the marker.
        stop(l)
        start(l, f"--ez press true --ef x {ADD[0]} --ef y {ADD[1]} --es workload none")
        if l == "cards":
            wait_log(r"Fully (drawn)")
            continue
        assert wait_log(r"press count=(\d+)")[0] == "1", "the usable viewport ignored a press"
    for round_ in range(10):
        order = list(results) if round_ % 2 == 0 else list(results)[::-1]
        for i in order:
            stop(labels[i])
            time.sleep(1)
            out = start(labels[i])
            assert "COLD" in out, out
            results[i]["displayed"].append(int(re.search(r"TotalTime: (\d+)", out)[1]))
            full = wait_log(r"Fully drawn \S+: (?:\+)?(?:(\d+)s)?(\d+)ms")[0]
            results[i]["usable"].append(int(full[0] or 0) * 1000 + int(full[1]))
    for i, l in enumerate(labels):
        if l == "cards":
            print(f"cards: displayed {summary(results[i]['displayed'])}")
            print(f"cards: usable {summary(results[i]['usable'])}")
            continue
        stop(l)
        start(l, "--ez host true --es workload none")
        time.sleep(1)
        command(l, "mounts:11")
        wait_log(r"mounts (done)")
        results[i]["mount"] = probes("mount")[1:]  # The first one loads classes.
        results[i]["first_mount"] = probes("mount")[:1]
    for r in results.values():
        if r["label"] == "cards":
            continue
        print(f"{r['label']}: displayed {summary(r['displayed'])}")
        print(f"{r['label']}: usable    {summary(r['usable'])}")
        print(f"{r['label']}: in-host mount, first {r['first_mount'][0]:.1f} ms, then {summary(r['mount'])}")
    return list(results.values())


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


def scroll(target):
    """Twenty flings, ten down and ten up, while one card updates every 500 ms."""
    command(target, "workload:edit")
    time.sleep(1)
    shell(f"dumpsys gfxinfo {TARGETS[target]['package']} reset")
    seen, gaps = {}, 0
    floor = int(shell("cat /proc/uptime").split()[0].replace(".", "")) * 10_000_000
    for i in range(20):
        a, b = (1900, 700) if i < 10 else (700, 1900)
        shell(f"input swipe 540 {a} 540 {b} 120")
        time.sleep(1)
        before = set(seen)
        framestats(target, seen)
        gaps += len(set(seen) - before) >= 120
    frames = [f for k, f in seen.items() if k > floor]
    total = [(f["FrameCompleted"] - f["IntendedVsync"]) / 1e6 for f in frames]
    over = [max(0, f["FrameCompleted"] - f["FrameDeadline"]) / 1e6 for f in frames]
    return {"frames": total, "overrun": over, "missed": sum(o > 0 for o in over) / len(over), "full_polls": gaps}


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
    for _ in range(count // 100):
        shell(f"i=0; while [ $i -lt 100 ]; do input tap {ADD[0]} {ADD[1]}; sleep 0.0$((3 + i % 7)); i=$((i+1)); done")
    time.sleep(1)
    missed = len(log(r"PERIGEE_BENCH: missed (tap)"))
    return probes("tap"), missed


def frames(labels, quick=False):
    results = {i: {"label": l, "scroll": []} for i, l in enumerate(labels)}
    for l in set(labels):
        install(l)
    for round_ in range(1 if quick else 3):
        order = list(results) if round_ % 2 == 0 else list(results)[::-1]
        for i in order:
            stop(labels[i])
            start(labels[i])
            wait_log(r"Fully (drawn)")
            time.sleep(3)
            results[i]["scroll"].append(scroll(labels[i]))
    if "cards" in labels:
        for r in results.values():
            for run_data in r["scroll"]:
                print(r["label"], summary(run_data["frames"]), "missed", run_data["missed"])
        return list(results.values())
    for i, l in enumerate(labels):
        r = results[i]
        stop(l)
        start(l, "--es workload none")
        wait_log(r"Fully (drawn)")
        peak = max(rss(l) for _ in range(10))
        time.sleep(5)
        r["pss_start"] = pss(l)
        r["tap"], r["tap_missed"] = taps(l, 100 if quick else 1000)
        for name in ("edit", "reorder", "bulk"):
            adb("logcat", "-c")
            command(l, f"time:{name}")
            time.sleep(10 if quick else 55)
            r[f"update-{name}"] = probes(f"update-{name}")
            peak = max(peak, rss(l))
        command(l, "workload:none")
        for name in ("palette", "font"):
            adb("logcat", "-c")
            for n in range(4 if quick else 20):
                command(l, name)
                wait_log(rf"PERIGEE_BENCH: {name} (\d+) us", n + 1)
                time.sleep(0.4)
            r[name] = probes(name)
        for name in ("none", "edit", "reorder", "bulk"):
            command(l, f"alloc:{name}")
            r[f"alloc-{name}"] = int(wait_log(rf"alloc-{name} (\d+) bytes")[0])
        command(l, "workload:none")
        time.sleep(10)
        before = cpu_ms(l)
        time.sleep(10 if quick else 60)
        r["idle_cpu_ms"] = cpu_ms(l) - before
        r["pss_end"], r["rss_peak"] = pss(l), max(peak, rss(l))
        stop(l)
        start(l, "--ez host true --es workload none")
        time.sleep(3)
        r["pss_host"] = pss(l)
        r["pss_after_mounts"] = []
        for _ in range(1 if quick else 3):
            adb("logcat", "-c")
            command(l, "mounts:20")
            wait_log(r"mounts (done)")
            time.sleep(5)
            r["pss_after_mounts"].append(pss(l))
    for r in results.values():
        l = r["label"]
        for n, s in enumerate(r["scroll"], 1):
            print(f"{l}: scroll {n}: {summary(s['frames'])}; overrun p95 {percentile(s['overrun'], 95):.1f} ms, "
                  f"missed {s['missed']:.1%}, saturated polls {s['full_polls']}")
        for name in ("tap", "update-edit", "update-reorder", "update-bulk", "palette", "font"):
            print(f"{l}: {name}: {summary(r[name])}")
        print(f"{l}: taps overtaken by the next one: {r['tap_missed']}")
        print(f"{l}: Java bytes per update: " + ", ".join(f"{n} {r['alloc-' + n]}" for n in ("none", "edit", "reorder", "bulk")))
        print(f"{l}: idle CPU over 60 s: {r['idle_cpu_ms']} ms")
        print(f"{l}: PSS MiB settled {r['pss_start']:.1f}, after the run {r['pss_end']:.1f}; sampled peak RSS {r['rss_peak']:.1f}")
        print(f"{l}: PSS MiB empty host {r['pss_host']:.1f}, after each 20 mounts " +
              ", ".join(f"{v:.1f}" for v in r["pss_after_mounts"]))
    return list(results.values())


def size(labels):
    results = []
    analyzer = SDK / "cmdline-tools/latest/bin/apkanalyzer"
    for l in labels:
        r = {"label": l, "apk": apk(l).stat().st_size, "download": int(run(analyzer, "apk", "download-size", apk(l)))}
        listing = run("unzip", "-lv", apk(l))
        for kind, pattern in (("dex", r"\.dex$"), ("native", r"\.so$")):
            rows = [x.split() for x in listing.splitlines() if re.search(pattern, x)]
            r[kind] = {x[-1]: int(x[0]) for x in rows}
        print(f"{l}: APK {r['apk']:,} bytes, estimated download {r['download']:,} bytes")
        print(f"{l}: DEX {sum(r['dex'].values()):,} bytes")
        for name, n in r["native"].items():
            print(f"{l}: {name} {n:,} bytes")
        results.append(r)
    return results


def main():
    kind, *args = sys.argv[1:]
    quick = "--quick" in args
    labels = [a for a in args if a != "--quick"] or ["reference"]
    for l in labels:
        if l not in TARGETS:
            raise SystemExit(f"unknown target {l}. Known: {', '.join(TARGETS)}")
        if kind != "build" and not apk(l).exists():
            raise SystemExit(f"{apk(l)} is missing. Run `mise run {l}-build`.")
    if kind == "build":
        for l in labels:
            build(l)
        return
    env = environment() if kind != "size" else {}
    for k, v in env.items():
        print(f"{k}: {v}")
    result = {"cold": cold, "size": size, "frames": lambda l: frames(l, quick)}[kind](labels)
    path = OUT / f"{kind}-{time.strftime('%Y%m%d-%H%M%S')}.json"
    path.write_text(json.dumps({"environment": env, "results": result}))
    print(f"raw samples: {path}")


main()
