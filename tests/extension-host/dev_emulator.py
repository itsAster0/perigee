"""Exercise an installed debug chip host against a disposable copy of its pack."""
import json
from pathlib import Path
import shutil
import subprocess
import tempfile
import time

HOST = Path(__file__).resolve().parent
APP = "dev.example.chiphost"
PORT = "tcp:8089"
MARKER = "cache/perigee-dev"


def adb(*args):
    return subprocess.check_output(["adb", "-s", "emulator-5554", *args], text=True)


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
    xml = adb("exec-out", "uiautomator", "dump", "/dev/tty")
    assert 'text="Reload verified"' in xml, "Missing updated label"


with tempfile.TemporaryDirectory() as tmp:
    root = Path(tmp)
    config = json.loads((HOST / "perigee.json").read_text())
    config["packs"] = ["lua"]
    config["plugins"] = [str((HOST / path).resolve()) for path in config["plugins"]]
    (root / "perigee.json").write_text(json.dumps(config))
    shutil.copytree(HOST / "lua", root / "lua")
    entry = root / "lua/main.luau"
    cli = HOST.parents[1] / "target/debug/perigee"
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
                adb("shell", "run-as", APP, "mkdir", MARKER)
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
                    adb("shell", "am", "force-stop", APP)
                    adb("shell", "run-as", APP, "rmdir", MARKER)
            finally:
                adb("reverse", "--remove", PORT)
        finally:
            server.terminate()
