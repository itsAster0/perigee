"""Exercise the separately linked chip using Android accessibility bounds."""
from pathlib import Path
import re
import struct
import subprocess
import xml.etree.ElementTree as ET

ROOT = Path(__file__).resolve().parents[2]
APP = "dev.example.chiphost"


def adb(*args):
    return subprocess.check_output(["adb", "-s", "emulator-5554", *args], text=True)


def tree():
    for _ in range(3):
        xml = adb("exec-out", "uiautomator", "dump", "/dev/tty")
        if "<hierarchy" in xml and "</hierarchy>" in xml:
            return ET.fromstring(xml[xml.index("<hierarchy"):xml.index("</hierarchy>") + 12])
    raise AssertionError("Android did not return a complete accessibility tree")


def bounds(node):
    return tuple(map(int, re.findall(r"\d+", node.get("bounds"))))


def locate(label):
    root = tree()
    for parent in root.iter("node"):
        if parent.get("package") != APP or parent.get("clickable") != "true":
            continue
        if any(n.get("text") == label for n in parent.iter("node")):
            assert any(n.get("class") == "android.widget.Button" for n in parent.iter("node"))
            return bounds(parent)
    raise AssertionError(f"Missing clickable button {label}")


def tap(label):
    x, y, right, bottom = locate(label)
    adb("shell", "input", "tap", str((x + right) // 2), str((y + bottom) // 2))


def paint(label):
    left, top, right, bottom = locate(label)
    raw = subprocess.check_output(["adb", "-s", "emulator-5554", "exec-out", "screencap"])
    width, height, fmt = struct.unpack_from("<III", raw)
    assert fmt == 1 and len(raw) == 16 + 4 * width * height
    density = int(re.findall(r"\d+", adb("shell", "wm", "density"))[-1]) / 160
    assert abs(left - 12 * density) <= 1 and abs(width - right - left) <= 1
    assert abs(bottom - top - 48 * density) <= 1
    pos = 16 + 4 * (width * ((top + bottom) // 2) + left + round(10 * density))
    return raw[pos:pos + 3].hex()


apk, = (ROOT / "build/tasks/_chip-host_buildAndroidDebug").glob("*-debug.apk")
adb("shell", "am", "force-stop", APP)
adb("install", "--no-incremental", "-r", str(apk))
adb("shell", "am", "start", "-S", "-W", "-f", "0x10008000", "-n", APP + "/.MainActivity", "--ez", "failFirst", "true")
tap("Retry attachment")
initial = paint("Count 0")
tap("Count 0")
tap("Theme")
assert paint("Count 1") == "0b57d0" != initial
tap("Rebind")
tap("New 1")
tap("Toggle")
assert all(n.get("text") != "New 2" for n in tree().iter("node"))
tap("Toggle")
tap("Theme")
assert paint("New 2") == initial
tap("New 2")
locate("New 3")
tap("Toggle")
pid = adb("shell", "pidof", APP).strip()
logs = adb("logcat", "-d", "--pid", pid, "-s", "ChipChecks:I")
assert "baseline matched New 3" in logs, logs
assert "connected=2 reset=1 disconnected=2 stale=2" in logs, logs
print("PASS recovery, geometry, colours, baseline, rebinding, stale actions and cleanup")
