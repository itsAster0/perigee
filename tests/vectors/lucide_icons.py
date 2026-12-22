"""Writes the built-in icon tables from an unpacked `lucide-static` package.

    curl -L https://registry.npmjs.org/lucide-static/-/lucide-static-0.577.0.tgz | tar xz -C <dir>
    uv run --no-project tests/vectors/lucide_icons.py <dir>/package

Path data is copied verbatim, one string per SVG element. Circles, rectangles and lines become the same
outline as a path, with two half arcs per circle, so no arc starts and ends at one point. Lucide draws
outlines only: FILLS adds the areas that `filled = true` paints under the stroke.
"""

import json
import pathlib
import sys
import xml.etree.ElementTree as ET

VERSION = "0.577.0"
ROOT = pathlib.Path(__file__).resolve().parents[2]

NAMES = """
alert-circle arrow-left arrow-right at-sign award bar-chart bed bell bell-off bell-ring book-open
book-open-check book-open-text bookmark briefcase bug calculator calendar calendar-check
calendar-clock calendar-days calendar-minus calendar-off calendar-range calendar-sync camera
chart-column check chevron-down chevron-left chevron-right chevron-up circle-check circle-user clock
cloud-off coffee columns-3 copy door-open download edit ellipsis ellipsis-vertical external-link eye
eye-off file-plus file-spreadsheet file-text files filter fingerprint fingerprint-pattern flag flame
flask-conical folder github globe graduation-cap hash heart history home inbox info instagram
layout-grid leaf list list-todo lock log-out mail map-pin menu message-square minus moon palette
party-popper pen-line pencil phone plug plus radio refresh-ccw refresh-cw rotate-ccw rotate-cw search
send settings share share-2 shield sliders sliders-horizontal snowflake sparkles square-activity star
sun sun-medium sun-moon trash triangle-alert undo-2 unplug upload user user-check users utensils
vibrate wrench x zoom-in
""".split()

SOLID = 1.0
TINT = 0.24


def num(value):
    value = round(float(value), 4)
    return str(int(value)) if value == int(value) else repr(value)


def ellipse(cx, cy, rx, ry):
    left = f"a{num(rx)} {num(ry)} 0 1 1-{num(2 * rx)} 0"
    right = f"a{num(rx)} {num(ry)} 0 1 1 {num(2 * rx)} 0"
    return f"M{num(cx + rx)} {num(cy)}{left}{right}z"


def rect(x, y, w, h, r=0.0):
    if not r:
        return f"M{num(x)} {num(y)}h{num(w)}v{num(h)}h-{num(w)}z"
    a = f"a{num(r)} {num(r)} 0 0 1 "
    n, across, down = num(r), num(w - 2 * r), num(h - 2 * r)
    return (
        f"M{num(x + r)} {num(y)}h{across}{a}{n} {n}v{down}{a}-{n} {n}"
        f"h-{across}{a}-{n}-{n}v-{down}{a}{n}-{n}z"
    )


def element(node):
    tag = node.tag.rsplit("}", 1)[-1]

    def at(key, default="0"):
        return float(node.get(key, default))

    if tag == "path":
        return node.get("d")
    if tag == "circle":
        return ellipse(at("cx"), at("cy"), at("r"), at("r"))
    if tag == "ellipse":
        return ellipse(at("cx"), at("cy"), at("rx"), at("ry"))
    if tag == "rect":
        radius = node.get("rx", node.get("ry", "0"))
        return rect(at("x"), at("y"), at("width"), at("height"), float(radius))
    if tag == "line":
        return f"M{node.get('x1')} {node.get('y1')}L{node.get('x2')} {node.get('y2')}"
    if tag in ("polyline", "polygon"):
        points = node.get("points").replace(",", " ").split()
        close = "z" if tag == "polygon" else ""
        return f"M{' '.join(points[:2])}L{' '.join(points[2:])}{close}"
    raise SystemExit(f"unsupported element <{tag}>")


def bar(center, top, bottom):
    return rect(center - 1.5, top, 3, bottom - top, 0.9)


def header(bottom):
    """The top of a calendar sheet, down to `bottom`."""
    return f"M3 {bottom}V6a2 2 0 0 1 2-2h14a2 2 0 0 1 2 2v{bottom - 6}z"


# The areas under a filled icon, as (alpha, elements). An element is its position in the SVG or path
# data. One entry fills with the even-odd rule, so a shape inside another one stays open.
FILLS = {
    "bar-chart": [(SOLID, bar(5, 14, 22), bar(12, 8, 22), bar(19, 2, 22))],
    "bell": [(SOLID, 0, 1)],
    "book-open": [(TINT, 1)],
    "book-open-text": [(TINT, 3)],
    "bookmark": [(SOLID, 0)],
    "briefcase": [(TINT, 1)],
    "calendar": [(TINT, 2), (SOLID, header(10))],
    "calendar-clock": [(TINT, 5), (SOLID, header(8))],
    "calendar-days": [(TINT, 2), (SOLID, header(10))],
    "camera": [(TINT, 0)],
    "chart-column": [(SOLID, bar(8, 13, 18), bar(13, 4, 18), bar(18, 8, 18))],
    "clock": [(TINT, 0)],
    "coffee": [(TINT, 2)],
    "columns-3": [(TINT, 0)],
    "eye": [(SOLID, 0, 1)],
    "file-text": [(TINT, 0)],
    "files": [(SOLID, 0)],
    "filter": [(SOLID, 0)],
    "flag": [(SOLID, 0)],
    "flame": [(SOLID, 0)],
    "folder": [(SOLID, 0)],
    "graduation-cap": [(SOLID, 0)],
    "heart": [(SOLID, 0)],
    "home": [(SOLID, 0, 1)],
    "layout-grid": [(SOLID, 0, 1, 2, 3)],
    "lock": [(SOLID, 0)],
    "mail": [(TINT, 1)],
    "message-square": [(SOLID, 0)],
    "moon": [(SOLID, 0)],
    "phone": [(SOLID, 0)],
    "settings": [(SOLID, 0, 1)],
    "shield": [(SOLID, 0)],
    "sparkles": [(SOLID, 0, 3)],
    "star": [(SOLID, 0)],
    "sun": [(SOLID, 0)],
    "sun-medium": [(SOLID, 0)],
    "user": [(SOLID, 0, 1)],
    "user-check": [(SOLID, 1, 2)],
    "users": [(SOLID, 0, 3)],
}


def load(package):
    version = json.loads((package / "package.json").read_text())["version"]
    if version != VERSION:
        raise SystemExit(f"expected lucide-static {VERSION}, found {version}")
    icons = []
    for name in NAMES:
        svg = ET.parse(package / "icons" / f"{name}.svg").getroot()
        if svg.get("viewBox") != "0 0 24 24":
            raise SystemExit(f"{name} has another viewBox")
        paths = [element(node) for node in svg]
        fills = [
            {"alpha": alpha, "paths": [paths[p] if isinstance(p, int) else p for p in parts]}
            for alpha, *parts in FILLS.get(name, [])
        ]
        icons.append({"name": name, "paths": paths, "fills": fills})
    return icons


HEADER = f"""// Written by tests/vectors/lucide_icons.py from lucide-static {VERSION}. Do not edit.
// Lucide is under the ISC license, and parts of it under the MIT license: see THIRD_PARTY_NOTICES.md.
"""


def quoted(items):
    return ", ".join(f'"{item}"' for item in items)


def kotlin(icons):
    out = [HEADER, "package dev.perigee.view\n"]
    out.append("/** One area painted under a filled icon, with the even-odd rule. */")
    out.append("internal class LucideFill(val alpha: Float, vararg val paths: String)\n")
    out.append("/** The built-in icons: verbatim Lucide path data in a 24x24 box, one string per element. */")
    out.append("internal object LucideIcons {")
    out.append(f'    const val VERSION: String = "{VERSION}"\n')
    out.append("    val paths: Map<String, List<String>> = mapOf(")
    for icon in icons:
        out.append(f'        "{icon["name"]}" to listOf({quoted(icon["paths"])}),')
    out.append("    )\n")
    out.append("    /** Lucide has outlines only. These areas are Perigee's own. */")
    out.append("    val fills: Map<String, List<LucideFill>> = mapOf(")
    for icon in icons:
        if icon["fills"]:
            fills = ", ".join(f'LucideFill({f["alpha"]}f, {quoted(f["paths"])})' for f in icon["fills"])
            out.append(f'        "{icon["name"]}" to listOf({fills}),')
    out.append("    )\n}\n")
    return "\n".join(out)


def swift(icons):
    out = [HEADER]
    out.append("/// One area painted under a filled icon, with the even-odd rule.")
    out.append("struct LucideFill: Sendable {\n    let alpha: Double\n    let paths: [String]\n}\n")
    out.append("/// The built-in icons: verbatim Lucide path data in a 24x24 box, one string per element.")
    out.append("enum LucideIcons {")
    out.append(f'    static let version = "{VERSION}"\n')
    out.append("    static let paths: [String: [String]] = [")
    for icon in icons:
        out.append(f'        "{icon["name"]}": [{quoted(icon["paths"])}],')
    out.append("    ]\n")
    out.append("    /// Lucide has outlines only. These areas are Perigee's own.")
    out.append("    static let fills: [String: [LucideFill]] = [")
    for icon in icons:
        if icon["fills"]:
            fills = ", ".join(
                f'LucideFill(alpha: {f["alpha"]}, paths: [{quoted(f["paths"])}])' for f in icon["fills"]
            )
            out.append(f'        "{icon["name"]}": [{fills}],')
    out.append("    ]\n}\n")
    return "\n".join(out)


def main():
    icons = load(pathlib.Path(sys.argv[1]))
    lines = ",\n".join("  " + json.dumps(icon) for icon in icons)
    (ROOT / "tests/vectors/icons.json").write_text(f"[\n{lines}\n]\n")
    (ROOT / "android/perigee-view/src/ViewLucideIcons.kt").write_text(kotlin(icons))
    (ROOT / "ios/Sources/PerigeeUIKit/LucideIcons.swift").write_text(swift(icons))


main()
