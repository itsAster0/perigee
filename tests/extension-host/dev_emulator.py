"""Exercise an installed debug chip host against a disposable copy of its pack."""
import json
from pathlib import Path
import shutil
import subprocess
import sys
import tempfile
import time

HOST = Path(__file__).resolve().parent
ROOT = HOST.parents[1]
APP = "dev.example.chiphost"
PORT = "tcp:8089"
MARKER = "cache/perigee-dev"


def adb(*args):
    return subprocess.check_output(["adb", "-s", "emulator-5554", *args], text=True)


def run_cleanup(label, fn):
    try:
        fn()
    except Exception as err:
        print(f"WARN cleanup {label}: {err}", file=sys.stderr)


def ensure_perigee_cli():
    cli = ROOT / "target/debug/perigee"
    if not cli.is_file():
        subprocess.run(
            ["cargo", "build", "--quiet", "--locked", "-p", "perigee-cli"],
            cwd=ROOT,
            check=True,
        )
        if not cli.is_file():
            raise FileNotFoundError(f"Expected perigee CLI binary at {cli}")
    return cli


def launch():
    adb("shell", "am", "start", "-S", "-W", "-n", APP + "/.MainActivity")
    return adb("shell", "pidof", APP).strip()


def wait_status(pid, status):
    deadline = time.monotonic() + 15
    while time.monotonic() < deadline:
        logs = adb("logcat", "-d", "--pid", pid, "-s", "PerigeeDev:I")
        if status in logs:
            return
        time.sleep(0.2)
    raise AssertionError(f"Missing {status}: {logs}")


def check_screen():
    xml = ""
    for attempt in range(5):
        xml = adb("exec-out", "uiautomator", "dump", "/dev/tty")
        if 'text="Reload verified"' in xml:
            return
        if attempt < 4:
            time.sleep(0.3)
    raise AssertionError(f"Missing updated label: {xml[:400]}")


with tempfile.TemporaryDirectory() as tmp:
    root = Path(tmp)
    config = json.loads((HOST / "perigee.json").read_text())
    config["packs"] = ["lua"]
    config["plugins"] = [str((HOST / path).resolve()) for path in config["plugins"]]
    (root / "perigee.json").write_text(json.dumps(config))
    shutil.copytree(HOST / "lua", root / "lua")
    entry = root / "lua/main.luau"
    cli = ensure_perigee_cli()
    subprocess.run([cli, "generate", "--app", root], check=True)
    with subprocess.Popen([cli, "dev", "--port", "0", entry.parent],
                          stdout=subprocess.PIPE, stderr=subprocess.STDOUT, text=True) as server:
        try:
            address = server.stdout.readline().strip().split("ws://")[-1]
            port = int(address.split(":")[-1])
            first = server.stdout.readline()
            assert first.startswith("reload #"), first
            adb("reverse", "--no-rebind", PORT, f"tcp:{port}")
            try:
                adb("shell", "run-as", APP, "mkdir", "-p", MARKER)
                try:
                    pid = launch()
                    wait_status(pid, "Connected")
                    entry.write_text(entry.read_text().replace("External plugin", "Reload verified"))
                    wait_status(pid, "Fresh(")
                    check_screen()
                    subprocess.run(["pnpm", "exec", "node", "-e", """
const ws = new WebSocket("ws://" + process.argv[1])
const timer = setTimeout(() => process.exit(1), 10000)
ws.onopen = () => ws.send(JSON.stringify({kind: "inspect", id: "live"}))
ws.onmessage = ({data}) => {
    const message = JSON.parse(data)
    if (message.kind !== "inspect_result") return
    if (!message.payload?.tree?.length) throw Error("No live tree: " + data.slice(0, 600))
    clearTimeout(timer)
    ws.close()
}
""", address], check=True, timeout=20)
                    entry.write_text("return function(")
                    wait_status(pid, "Stale(")
                    check_screen()
                    print("PASS live reload, structural inspection and retained screen on rejection")
                finally:
                    run_cleanup("force-stop", lambda: adb("shell", "am", "force-stop", APP))
                    run_cleanup("remove marker", lambda: adb("shell", "run-as", APP, "rmdir", MARKER))
            finally:
                run_cleanup("adb reverse --remove", lambda: adb("reverse", "--remove", PORT))
        finally:
            def stop_server():
                server.terminate()
                try:
                    server.wait(timeout=5)
                except subprocess.TimeoutExpired:
                    server.kill()
                    server.wait(timeout=5)

            run_cleanup("stop dev server", stop_server)
