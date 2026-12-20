"""Exercise the separately linked chip using Android accessibility bounds."""
from pathlib import Path
import re
import subprocess
import xml.etree.ElementTree as ET

ROOT = Path(__file__).resolve().parents[2]
APP = "dev.example.chiphost"


def adb(*args):
    return subprocess.check_output(["adb", "-s", "emulator-5554", *args], text=True)


def tree():
    xml = adb("exec-out", "uiautomator", "dump", "/dev/tty")
    return ET.fromstring(xml.split("</hierarchy>")[0] + "</hierarchy>")


def tap(label):
    root = tree()
    node = next(n for n in root.iter("node") if n.get("text") == label and n.get("package") == APP)
    x, y, right, bottom = map(int, re.findall(r"\d+", node.get("bounds")))
    if label.startswith("Count"):
        assert any(n.get("class") == "android.widget.Button" and n.get("package") == APP
                   and n.get("bounds") == node.get("bounds") for n in root.iter("node")) or any(
            node in list(parent.iter()) and parent.get("clickable") == "true" and
            parent.find(".//node[@class='android.widget.Button']") is not None
            for parent in root.iter("node"))
    adb("shell", "input", "tap", str((x + right) // 2), str((y + bottom) // 2))


apk, = (ROOT / "build/tasks/_chip-host_buildAndroidDebug").glob("*-debug.apk")
adb("install", "--no-incremental", "-r", str(apk))
adb("shell", "am", "start", "-S", "-W", "-f", "0x10008000", "-n", APP + "/.MainActivity", "--ez", "failFirst", "true")
tap("Retry attachment")
tap("Count 0")
tap("Theme")
tap("Count 1")
tap("Toggle")
assert all(n.get("text") != "Count 2" for n in tree().iter("node"))
tap("Toggle")
tap("Theme")
tap("Count 2")
assert any(n.get("text") == "Count 3" for n in tree().iter("node"))
print("PASS chip semantics, presses, scope changes, removal and recreation")
