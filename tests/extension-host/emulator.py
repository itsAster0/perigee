"""Exercise the separately linked chip using Android accessibility bounds."""
from pathlib import Path
import re
import struct
import subprocess
import time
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

editor, = [n for n in tree().iter("node") if n.get("package") == APP
           and n.get("class") == "android.widget.EditText"]
left, top, right, bottom = bounds(editor)
adb("shell", "input", "tap", str((left + right) // 2), str((top + bottom) // 2))
adb("shell", "input", "text", "fixture42")
adb("shell", "input", "keyevent", "KEYCODE_DEL")
assert any(n.get("text") == "Echo fixture4" for n in tree().iter("node")), "Edit did not reach Luau"
adb("shell", "input", "keyevent", "KEYCODE_BACK")
print("PASS native editor insertion and deletion reached Luau")

NATIVE_LINE = re.compile(
    r"startups=(\d+) fg=(\d+) bg=(\d+) attached=(\d+) detached=(\d+) events=(\d+)"
    r" active=(\d+) listeners=(\d+) phase=(\S+)"
)


def native_logs(app_pid):
    raw = adb("logcat", "-d", "--pid", app_pid, "-s", "ChipNative:I")
    entries = []
    for match in NATIVE_LINE.finditer(raw):
        entries.append({
            "startups": int(match.group(1)),
            "fg": int(match.group(2)),
            "bg": int(match.group(3)),
            "attached": int(match.group(4)),
            "detached": int(match.group(5)),
            "events": int(match.group(6)),
            "active": int(match.group(7)),
            "listeners": int(match.group(8)),
            "phase": match.group(9),
        })
    return raw, entries


def wait_for_native(app_pid, predicate, description, timeout=15.0):
    deadline = time.monotonic() + timeout
    raw = ""
    while True:
        raw, entries = native_logs(app_pid)
        if entries and predicate(entries[-1], entries):
            return entries[-1]
        if time.monotonic() >= deadline:
            raise AssertionError(f"Timed out waiting for {description}:\n{raw}")
        time.sleep(0.2)


def send_intent(*extra_args):
    adb("shell", "am", "start", "-f", "0x20000000", "-n", f"{APP}/.MainActivity", *extra_args)


def get_setting(key):
    return adb("shell", "settings", "get", "system", key).strip()


def restore_setting(key, value):
    if value in ("", "null"):
        adb("shell", "settings", "delete", "system", key)
    else:
        adb("shell", "settings", "put", "system", key, value)


send_intent("--es", "chipEvent", "untrusted")
rejected = adb("shell", "am", "broadcast", "-n", APP + "/.ChipReceiver", "--es", "chipEvent", "untrusted")
assert "Permission Denial" in rejected or "Broadcast completed" in rejected, rejected
last = wait_for_native(
    pid,
    lambda cur, all_entries: cur["events"] >= 1 and any(e["phase"] == "event:ping-1" for e in all_entries),
    "ping-1 app-private event",
)

for round_idx in range(1, 3):
    prev_bg = last["bg"]
    adb("shell", "input", "keyevent", "KEYCODE_HOME")
    last = wait_for_native(
        pid,
        lambda cur, _, target=prev_bg + 1: cur["bg"] >= target,
        f"background transition round {round_idx}",
    )
    prev_fg = last["fg"]
    send_intent()
    last = wait_for_native(
        pid,
        lambda cur, _, target=prev_fg + 1: cur["fg"] >= target,
        f"foreground transition round {round_idx}",
    )

orig_accel = get_setting("accelerometer_rotation")
orig_rotation = get_setting("user_rotation")
first_rotation = "0" if orig_rotation == "1" else "1"
second_rotation = "1" if first_rotation == "0" else "0"
try:
    adb("shell", "settings", "put", "system", "accelerometer_rotation", "0")

    prev_detached = last["detached"]
    adb("shell", "settings", "put", "system", "user_rotation", first_rotation)
    last = wait_for_native(
        pid,
        lambda cur, all_entries, target=prev_detached + 1: (
            cur["detached"] >= target
            and cur["attached"] == cur["detached"] + 1
            and cur["active"] == 1
            and cur["listeners"] == 1
            and any(
                e["detached"] >= target
                and e["attached"] == e["detached"] + 1
                and e["phase"] == "foreground"
                for e in all_entries
            )
        ),
        "first activity recreation",
    )
    last = wait_for_native(
        pid,
        lambda cur, all_entries: cur["events"] >= 2 and any(e["phase"] == "event:ping-2" for e in all_entries),
        "ping-2 event after first recreation",
    )

    prev_detached = last["detached"]
    adb("shell", "settings", "put", "system", "user_rotation", second_rotation)
    last = wait_for_native(
        pid,
        lambda cur, all_entries, target=prev_detached + 1: (
            cur["detached"] >= target
            and cur["attached"] == cur["detached"] + 1
            and cur["active"] == 1
            and cur["listeners"] == 1
            and any(
                e["detached"] >= target
                and e["attached"] == e["detached"] + 1
                and e["phase"] == "foreground"
                for e in all_entries
            )
        ),
        "second activity recreation",
    )
    wait_for_native(
        pid,
        lambda cur, all_entries: cur["events"] >= 3 and any(e["phase"] == "event:ping-3" for e in all_entries),
        "ping-3 event after second recreation",
    )

    assert adb("shell", "pidof", APP).strip() == pid, "App process restarted during lifecycle checks"
    raw_native, entries = native_logs(pid)
    assert entries, f"Missing ChipNative logs:\n{raw_native}"
    final = entries[-1]
    assert final["startups"] == 1, raw_native
    assert final["fg"] >= 3, raw_native
    assert final["bg"] >= 2, raw_native
    assert final["detached"] >= 2, raw_native
    assert final["attached"] == final["detached"] + 1, raw_native
    assert "event:untrusted" not in raw_native, raw_native
    assert final["events"] == 3, raw_native
    assert final["active"] == 1, raw_native
    assert final["listeners"] == 1, raw_native
    for label in ("ping-1", "ping-2", "ping-3"):
        deliveries = [e for e in entries if e["phase"] == f"event:{label}"]
        assert len(deliveries) == 1, f"Expected single delivery for {label}:\n{raw_native}"
        assert deliveries[0]["listeners"] == 1, raw_native
finally:
    restore_setting("user_rotation", orig_rotation)
    restore_setting("accelerometer_rotation", orig_accel)

print("PASS native lifecycle, foreground/background, activity recreation and single event delivery")

# The chip and Todo packs use the same host, renderer and native library.
adb("shell", "am", "start", "-S", "-W", "-n", APP + "/.MainActivity", "--ez", "todo", "true")


def todo_window(timeout=10.0):
    deadline = time.monotonic() + timeout
    while True:
        root = tree()
        rows = {}
        mounted = None
        labels = []
        for node in root.iter("node"):
            if node.get("package") != APP:
                continue
            label = node.get("text", "")
            if label:
                labels.append(label)
            task = re.fullmatch(r"Task #(\d+)", label)
            if task:
                rows[int(task[1])] = bounds(node)
            summary = re.match(r"count=10000;mounted=(\d+);", label)
            if summary:
                mounted = int(summary[1])
        if rows and mounted is not None:
            assert len(rows) <= mounted <= 24, (rows, mounted)
            return rows
        if time.monotonic() >= deadline:
            raise AssertionError(
                f"Todo screen did not settle: rows={rows}, mounted={mounted}, labels={labels}"
            )
        time.sleep(0.25)


before = todo_window()
assert min(before) == 1, before
left, top, right, _ = before[1]
bottom = before[max(before)][3]
x = str((left + right) // 2)
distance = bottom - top
adb("shell", "input", "swipe", x, str(bottom - distance // 6), x, str(top + distance // 6), "110")
after = todo_window()
assert min(after) > 1 and max(after) > max(before), (before, after)
print(f"PASS 10,000-row native fling reached row {max(after)} within the 24-row mount limit")
