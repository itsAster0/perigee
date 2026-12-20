"""Check the packaged View sample after shrinkage and manifest merging."""
from pathlib import Path
import os
import re
import subprocess
import sys
import zipfile


def check(files, manifest, code):
    expected = {"assets/cards.json", "assets/cards.bundle", "lib/arm64-v8a/libperigee_bridge.so"}
    actual = {name for name in files if name.startswith(("assets/", "lib/")) and not name.endswith("/")}
    if expected != actual:
        raise ValueError(f"unexpected or missing payloads {actual ^ expected}")
    for tag in re.findall(r"E: ([\w-]+)", manifest):
        if tag.startswith("uses-permission") or tag in {"permission", "receiver", "service", "provider"}:
            raise ValueError(f"unexpected manifest entry {tag}")
    for binary in code:
        for marker in (b"dev/example/chips/", b"dev/example/chiphost/", b"androidx/compose/", b"@tracker/repo"):
            if marker in binary:
                raise ValueError(f"unexpected code {marker!r}")


def verify_detector(files, manifest):
    for extra, tag, marker in [
        (["assets/chip.bundle"], "", b""),
        ([], "E: uses-permission", b""),
        ([], "E: provider", b""),
        ([], "", b"Ldev/example/chips/ChipNativePlugin;"),
    ]:
        try:
            check(files + extra, manifest + tag, [marker])
        except ValueError:
            continue
        raise AssertionError("seeded leak went undetected")


if __name__ == "__main__":
    apk = Path(sys.argv[1])
    sdk = Path(os.getenv("ANDROID_HOME", Path.home() / "Library/Android/sdk"))
    aapt = max((sdk / "build-tools").glob("*/aapt"))
    manifest = subprocess.check_output([aapt, "dump", "xmltree", apk, "AndroidManifest.xml"], text=True)
    with zipfile.ZipFile(apk) as archive:
        files = archive.namelist()
        binaries = [name for name in files if name.endswith((".dex", ".so"))]
        if "classes.dex" not in binaries or "E: application" not in manifest:
            raise ValueError("missing application or classes")
        check(files, manifest, (archive.read(name) for name in binaries))
        verify_detector(files, manifest)
    print(f"Verified View release payload, manifest and code in {apk}")
