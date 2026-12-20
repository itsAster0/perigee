"""Measure Perigee extension codegen scaling, bridge dependencies and native library cost."""
import json
from pathlib import Path
import shutil
import statistics
import subprocess
import tempfile
import time

ROOT = Path(__file__).resolve().parents[2]
PROVIDER_COUNTS = (0, 1, 10, 50)
TRIALS = 3

CARDS_BRIDGE = ROOT / "samples/cards/bridge/Cargo.toml"
PLUGIN_BRIDGE = ROOT / "tests/extension-host/bridge/Cargo.toml"

CARDS_SO = ROOT / "samples/cards/android/jniLibs/arm64-v8a/libperigee_bridge.so"
PLUGIN_SO = ROOT / "tests/extension-host/chip-host/jniLibs/arm64-v8a/libperigee_bridge.so"

FORBIDDEN_CRATE_PREFIXES = (
    "iroh",
    "gpui",
    "tokio",
    "perigee-cli",
    "perigee-test",
    "argh",
    "criterion",
    "proptest",
    "tempfile",
    "boltffi_cli",
)


def build_perigee_cli() -> Path:
    subprocess.run(
        ["cargo", "build", "--quiet", "--locked", "-p", "perigee-cli"],
        cwd=ROOT,
        check=True,
    )
    binary = ROOT / "target/debug/perigee"
    if not binary.is_file():
        raise FileNotFoundError(f"Expected perigee CLI binary at {binary}")
    return binary


def plugin_manifest() -> dict:
    return {
        "id": "@bench/ext",
        "version": "1.0",
        "platforms": ["android"],
        "rust": "bench_ext::Ext",
        "android": {
            "package": "dev.bench.ext.generated",
            "providers": {"@perigee/compose": "dev.bench.ext.ExtPlugin"},
        },
    }


def component_descriptor(index: int) -> dict:
    return {
        "component": f"@bench/comp-{index:03d}",
        "luau": f"Comp{index:03d}",
        "version": "1.0",
        "doc": f"Synthetic benchmark component {index:03d}.",
        "style": ["item"],
        "children": "none",
        "measure": {
            "text": {
                "text": "label",
                "role": {"fixed": "label"},
                "frame": {"metric": "chip"},
            }
        },
        "a11y": {"role": "button", "name_from": "label"},
        "behaviors": ["accessible_name", "focus", "keyboard", "press"],
        "props": [
            {"id": 1, "name": "label", "type": "string", "required": True},
            {
                "id": 2,
                "name": "icon",
                "type": {"choice": ["add", "check"]},
                "default": "add",
                "effect": "paint",
            },
        ],
        "events": [{"id": 1, "name": "on_press"}],
    }


def module_descriptor(index: int) -> dict:
    return {
        "module": f"@bench/mod-{index:03d}",
        "version": "1.0",
        "doc": f"Synthetic benchmark module {index:03d}.",
        "limits": {"max_queue_items": 128},
        "ops": [
            {
                "id": 1,
                "name": "echo",
                "mode": "sync",
                "doc": "Echoes a bounded string synchronously.",
                "args": {"text": "string"},
                "result": "string",
            },
            {
                "id": 2,
                "name": "compute",
                "mode": "async",
                "doc": "Runs bounded work on the shared worker pool.",
                "args": {"input": "string"},
                "result": "string",
            },
            {
                "id": 3,
                "name": "submit",
                "mode": "async",
                "doc": "Submits a deferred operation.",
                "grants": ["session"],
                "args": {"op_id": "string", "payload": "string"},
                "result": {"record": {"status": "string", "op_id": "string"}},
            },
            {
                "id": 4,
                "name": "status",
                "mode": "state",
                "doc": "Subscribes to the latest state for a topic.",
                "grants": ["session"],
                "args": {"topic": "string"},
                "result": "string",
            },
            {
                "id": 5,
                "name": "events",
                "mode": "ordered",
                "doc": "Subscribes to ordered events for a topic.",
                "grants": ["session"],
                "args": {"topic": "string"},
                "result": "string",
            },
        ],
    }


def file_metrics(path: Path) -> tuple[int, int]:
    if not path.is_file():
        return (0, 0)
    data = path.read_bytes()
    return (len(data), data.count(b"\n"))


def dir_metrics(folder: Path, pattern: str) -> tuple[int, int]:
    if not folder.is_dir():
        return (0, 0)
    total_bytes = 0
    total_lines = 0
    for path in sorted(folder.glob(pattern)):
        b, lines = file_metrics(path)
        total_bytes += b
        total_lines += lines
    return (total_bytes, total_lines)


def write_synthetic_plugin(root: Path, count: int) -> None:
    (root / "schema/components").mkdir(parents=True, exist_ok=True)
    (root / "schema/modules").mkdir(parents=True, exist_ok=True)
    (root / "plugin.json").write_text(json.dumps(plugin_manifest(), indent=2) + "\n")
    for idx in range(1, count + 1):
        comp_path = root / f"schema/components/comp-{idx:03d}.json"
        comp_path.write_text(json.dumps(component_descriptor(idx), indent=2) + "\n")
        mod_path = root / f"schema/modules/mod-{idx:03d}.json"
        mod_path.write_text(json.dumps(module_descriptor(idx), indent=2) + "\n")


def measure_providers(perigee_bin: Path, count: int) -> dict:
    with tempfile.TemporaryDirectory(prefix=f"perigee-cost-{count}-") as tmp:
        plugin_dir = Path(tmp)
        write_synthetic_plugin(plugin_dir, count)
        generated_dir = plugin_dir / "generated"

        timings_ms = []
        for _ in range(TRIALS):
            if generated_dir.exists():
                shutil.rmtree(generated_dir)
            start = time.perf_counter()
            subprocess.run(
                [str(perigee_bin), "generate", "--plugin", str(plugin_dir)],
                check=True,
                stdout=subprocess.DEVNULL,
            )
            elapsed_ms = (time.perf_counter() - start) * 1000.0
            timings_ms.append(elapsed_ms)

        rust_comp_b, rust_comp_l = file_metrics(generated_dir / "rust/components.rs")
        rust_mod_b, rust_mod_l = file_metrics(generated_dir / "rust/modules.rs")
        luau_b, luau_l = dir_metrics(generated_dir / "luau", "*.luau")
        kotlin_b, kotlin_l = file_metrics(generated_dir / "kotlin/Components.kt")

        return {
            "count": count,
            "time_ms": statistics.median(timings_ms),
            "rust_comp_bytes": rust_comp_b,
            "rust_comp_lines": rust_comp_l,
            "rust_mod_bytes": rust_mod_b,
            "rust_mod_lines": rust_mod_l,
            "luau_bytes": luau_b,
            "luau_lines": luau_l,
            "kotlin_bytes": kotlin_b,
            "kotlin_lines": kotlin_l,
            "total_bytes": rust_comp_b + rust_mod_b + luau_b + kotlin_b,
            "total_lines": rust_comp_l + rust_mod_l + luau_l + kotlin_l,
        }


def is_forbidden(crate_name: str) -> bool:
    for prefix in FORBIDDEN_CRATE_PREFIXES:
        if crate_name == prefix or crate_name.startswith(f"{prefix}-") or crate_name.startswith(f"{prefix}_"):
            return True
    return False


def bridge_crates(manifest: Path) -> set[str]:
    out = subprocess.check_output(
        [
            "cargo",
            "tree",
            "--manifest-path",
            str(manifest),
            "--edges",
            "normal",
            "--prefix",
            "none",
            "--format",
            "{p}",
        ],
        cwd=ROOT,
        text=True,
    )
    crates = set()
    for line in out.splitlines():
        stripped = line.strip()
        if not stripped:
            continue
        crates.add(stripped.split()[0])
    return crates


def format_size(path: Path) -> str:
    if not path.is_file():
        return "not built"
    size = path.stat().st_size
    return f"{size:,} B ({size / (1024 * 1024):.2f} MiB)"


def format_pair(byte_count: int, line_count: int) -> str:
    return f"{byte_count:,} B / {line_count:,} L"


def main() -> None:
    perigee_bin = build_perigee_cli()
    rows = [measure_providers(perigee_bin, n) for n in PROVIDER_COUNTS]
    by_count = {row["count"]: row for row in rows}
    base = by_count[0]
    top = by_count[50]

    cards_crates = bridge_crates(CARDS_BRIDGE)
    plugin_crates = bridge_crates(PLUGIN_BRIDGE)

    for label, crates in (("minimal (cards)", cards_crates), ("plugin (extension-host)", plugin_crates)):
        forbidden = sorted(name for name in crates if is_forbidden(name))
        assert not forbidden, f"Forbidden crates in {label} bridge: {forbidden}"

    added_crates = sorted(plugin_crates - cards_crates)
    removed_crates = sorted(cards_crates - plugin_crates)

    print("### Codegen Scaling Matrix (1 component + 1 module per synthetic provider)")
    print()
    print("| Providers (N) | Generate (ms) | `components.rs` | `modules.rs` | Luau (`.luau`) | Kotlin (`Components.kt`) | Total Generated |")
    print("|---:|---:|---:|---:|---:|---:|---:|")
    for row in rows:
        print(
            f"| {row['count']} "
            f"| {row['time_ms']:.2f} "
            f"| {format_pair(row['rust_comp_bytes'], row['rust_comp_lines'])} "
            f"| {format_pair(row['rust_mod_bytes'], row['rust_mod_lines'])} "
            f"| {format_pair(row['luau_bytes'], row['luau_lines'])} "
            f"| {format_pair(row['kotlin_bytes'], row['kotlin_lines'])} "
            f"| {format_pair(row['total_bytes'], row['total_lines'])} |"
        )

    per_time = (top["time_ms"] - base["time_ms"]) / 50.0
    per_comp_b = (top["rust_comp_bytes"] - base["rust_comp_bytes"]) / 50.0
    per_comp_l = (top["rust_comp_lines"] - base["rust_comp_lines"]) / 50.0
    per_mod_b = (top["rust_mod_bytes"] - base["rust_mod_bytes"]) / 50.0
    per_mod_l = (top["rust_mod_lines"] - base["rust_mod_lines"]) / 50.0
    per_luau_b = (top["luau_bytes"] - base["luau_bytes"]) / 50.0
    per_luau_l = (top["luau_lines"] - base["luau_lines"]) / 50.0
    per_kt_b = (top["kotlin_bytes"] - base["kotlin_bytes"]) / 50.0
    per_kt_l = (top["kotlin_lines"] - base["kotlin_lines"]) / 50.0
    per_tot_b = (top["total_bytes"] - base["total_bytes"]) / 50.0
    per_tot_l = (top["total_lines"] - base["total_lines"]) / 50.0

    print()
    print(
        f"Per-provider marginal cost (N=0 -> N=50): "
        f"{per_time:.2f} ms, "
        f"`components.rs` +{per_comp_b:.0f} B / +{per_comp_l:.1f} L, "
        f"`modules.rs` +{per_mod_b:.0f} B / +{per_mod_l:.1f} L, "
        f"Luau +{per_luau_b:.0f} B / +{per_luau_l:.1f} L, "
        f"Kotlin +{per_kt_b:.0f} B / +{per_kt_l:.1f} L, "
        f"Total +{per_tot_b:.0f} B / +{per_tot_l:.1f} L."
    )

    print()
    print("### Bridge Dependency & Native Library Comparison")
    print()
    print("| Bridge | Unique Normal Crates | Delta vs Minimal | Forbidden (`iroh`/`gpui`/`tokio`/dev) | `arm64-v8a/libperigee_bridge.so` |")
    print("|---|---:|---|---:|---:|")
    print(
        f"| Minimal (`samples/cards/bridge`) | {len(cards_crates)} | baseline | 0 | {format_size(CARDS_SO)} |"
    )
    added_desc = ", ".join(f"`{c}`" for c in added_crates) if added_crates else "none"
    delta_desc = f"+{len(added_crates)} ({added_desc})"
    if removed_crates:
        delta_desc += f", -{len(removed_crates)} ({', '.join(f'`{c}`' for c in removed_crates)})"
    print(
        f"| Plugin (`tests/extension-host/bridge`) | {len(plugin_crates)} | {delta_desc} | 0 | {format_size(PLUGIN_SO)} |"
    )

    if CARDS_SO.is_file() and PLUGIN_SO.is_file():
        delta_bytes = PLUGIN_SO.stat().st_size - CARDS_SO.stat().st_size
        print()
        print(f"Native `.so` delta (plugin - minimal): {delta_bytes:+,} B ({delta_bytes / 1024:+.1f} KiB).")


if __name__ == "__main__":
    main()
