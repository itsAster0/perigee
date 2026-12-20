"""Check the packaged assets even when Kotlin reuses an earlier Android build."""
import os
from pathlib import Path
import re
import subprocess
import tempfile
import zipfile

ROOT = Path(__file__).resolve().parents[2]
HOST = ROOT / "tests/extension-host/chip-host"
TASK = ROOT / "build/tasks/_chip-host_buildAndroidDebug"
SDK = Path(os.environ.get("ANDROID_HOME", Path.home() / "Library/Android/sdk"))
READELF, = (SDK / "ndk/28.2.13676358/toolchains/llvm/prebuilt").glob("*/bin/llvm-readelf")


def build_id(path):
    notes = subprocess.check_output([READELF, "-n", path], text=True)
    return re.search(r"Build ID: (\w+)", notes)[1]


def build():
    subprocess.run(["kotlin", "build", "-m", "chip-host", "-v", "debug"], cwd=ROOT, check=True)
    apk, = TASK.glob("*-debug.apk")
    with zipfile.ZipFile(apk) as archive, tempfile.TemporaryDirectory() as temp:
        names = set(archive.namelist())
        if "lib/arm64-v8a/libperigee_bridge.so" not in names or not {"assets/chip.bundle", "assets/todo.bundle"} <= names:
            return False
        library = archive.extract("lib/arm64-v8a/libperigee_bridge.so", temp)
        return (all(archive.read(name) == (HOST / name).read_bytes()
                    for name in ("assets/chip.bundle", "assets/todo.bundle"))
                and build_id(library) == build_id(HOST / "jniLibs/arm64-v8a/libperigee_bridge.so"))


if not build():
    # Replacing just the APK leaves the merged assets cached. Isolate only this task.
    with tempfile.TemporaryDirectory(dir=TASK.parent) as old:
        TASK.rename(Path(old) / TASK.name)
        if not build():
            raise SystemExit("Chip host APK still has stale assets or native code")
