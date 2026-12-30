"""Turns the icons that take the place of Roblox's into outlines a TrueType font can hold.

    pip install picosvg fonttools skia-pathops
    python tools/icons/pack.py <packs> [solar] [pixel] [sticker]

<packs> holds the npm packages @iconify-json/solar, @iconify-json/pixelarticons and
@iconify-json/withicons-sticker, unpacked into the folders solar, pixelarticons and
withicons-sticker, each with its icons.json.
Writes assets/icons/<set>.bin. Which icon stands for which is in names.txt.
"""
import json
import re
import struct
import sys
from pathlib import Path

import pathops
from fontTools.pens.cu2quPen import Cu2QuPen
from fontTools.pens.transformPen import TransformPen
from fontTools.pens.ttGlyphPen import TTGlyphPen
from fontTools.svgLib.path import parse_path
from picosvg.svg import SVG

HERE = Path(__file__).parent
OUT = HERE.parent.parent / "assets/icons"
FILES = {"solar": "solar", "pixel": "pixelarticons", "sticker": "withicons-sticker"}
GRID = 2048 / 24
INK = "#010203"


def body(pack, name):
    icons, aliases = pack["icons"], pack.get("aliases", {})
    while name in aliases and name not in icons:
        name = aliases[name]["parent"]
    return icons[name]["body"] if name in icons else None


def solve(svg):
    """(color, opacity, path) of every shape, with strokes turned into shapes."""
    svg = svg.replace(' href="', ' xlink:href="').replace("currentColor", INK)
    svg = re.sub(r' (class|stroke-dasharray)="[^"]*"', "", svg)
    head = '<svg xmlns="http://www.w3.org/2000/svg" xmlns:xlink="http://www.w3.org/1999/xlink" viewBox="0 0 24 24">'
    out = []
    for shape in SVG.fromstring(head + svg + "</svg>").topicosvg().shapes():
        path = pathops.Path()
        parse_path(shape.as_path().d, path.getPen())
        if shape.fill_rule == "evenodd":
            path.fillType = pathops.FillType.EVEN_ODD
        path.simplify(fix_winding=True, keep_starting_points=False)
        out.append((shape.fill, round(shape.opacity * shape.fill_opacity, 3), path))
    return out


def glyph(paths, scale=1.0):
    whole = pathops.Path()
    for path in paths:
        path.draw(whole.getPen())
    if len(paths) > 1:
        whole.simplify(fix_winding=True)
    pen, k, edge = TTGlyphPen(None), GRID * scale, (2048 - 2048 * scale) / 2
    whole.draw(TransformPen(Cu2QuPen(pen, 3, reverse_direction=True), (k, 0, 0, -k, edge, 1664 - edge)))
    return pen.glyph()


def solar(pack, name, filled):
    kind = "-bold" if filled and not re.search("arrow|chevron", name) else "-outline"
    plain = [p for *_, p in solve(body(pack, name + kind))]
    two = []
    duotone = body(pack, name + "-bold-duotone")
    # A lens is empty, and arrows are only lines.
    if duotone and not filled and not re.search("magnifier|alt-arrow|chevrons", name):
        shapes = solve(duotone)
        pale, strong = [p for _, a, p in shapes if a < 1], [p for _, a, p in shapes if a == 1]
        size = lambda paths: sum(abs(p.area) for p in paths)
        if name == "play":
            # Half a triangle is no sign for play.
            two = [("main", glyph([p for *_, p in solve(body(pack, name + "-bold"))]))]
        elif strong and size(strong) >= 0.13 * size(pale):
            two = ([("pale", glyph(pale))] if pale else []) + [("main", glyph(strong))]
        else:
            two = [("pale", glyph([p for *_, p in solve(body(pack, name + "-bold"))])), ("main", glyph(plain))]
    return [("main", glyph(plain))], two


def pixel(pack, name, filled):
    solid = filled and body(pack, name + "-solid")
    return [("main", glyph([p for *_, p in solve(body(pack, name + "-solid" if solid else name))]))], []


def sticker(pack, name, _):
    drawn = solve(body(pack, name))
    edge = max((p for c, _, p in drawn if c in ("#fff", "white")), key=lambda p: abs(p.area))

    def stray(part):
        """The confetti around a sticker is only dirt at the size of an icon."""
        left, top, right, bottom = part.bounds
        if max(right - left, bottom - top) >= 4.6:
            return False
        path = pathops.Path()
        part.draw(path.getPen())
        return abs(pathops.op(path, edge, pathops.PathOp.INTERSECTION).area) < 0.5 * abs(path.area)

    layers = []
    for color, opacity, path in drawn:
        kept = pathops.Path()
        for part in path.contours:
            if not stray(part):
                part.draw(kept.getPen())
        if not list(kept.contours):
            continue
        digits = color.lstrip("#")
        digits = "".join(d * 2 for d in digits) if len(digits) == 3 else digits
        color = (*bytes.fromhex(digits), round(opacity * 255))
        if layers and layers[-1][0] == color:
            layers[-1][1].append(kept)
        else:
            layers.append((color, [kept]))
    return [(color, glyph(paths, 1.16)) for color, paths in layers], []


def packed(layers):
    """How many, then for each its role, for some a color, and the outline with its length."""
    out = bytes([len(layers)])
    for role, shape in layers:
        shape.recalcBounds(None)
        data = shape.compile(None, recalcBBoxes=False)
        head = {"main": bytes([0]), "pale": bytes([1])}.get(role) or bytes([2, *role])
        out += head + struct.pack(">H", len(data)) + data
    return out


def main():
    packs, wanted = Path(sys.argv[1]), sys.argv[2:] or list(FILES)
    rows = [line.split() for line in (HERE / "names.txt").read_text().splitlines() if line and line[0] != "#"]
    for i, (which, folder) in enumerate(FILES.items(), 1):
        if which not in wanted:
            continue
        pack = json.loads((packs / folder / "icons.json").read_text(encoding="utf-8"))
        draw = {"solar": solar, "pixel": pixel, "sticker": sticker}[which]
        chosen = sorted((row[0], row[i]) for row in rows if row[i] != "-")
        out = struct.pack(">H", len(chosen))
        for name, theirs in chosen:
            (plain, two), (filled, _) = draw(pack, theirs, False), draw(pack, theirs, True)
            plain, filled = packed(plain), packed(filled)
            out += bytes([len(name)]) + name.encode() + plain + packed(two) + (b"\xff" if plain == filled else filled)
        (OUT / f"{which}.bin").write_bytes(out)
        print(which, len(chosen), "icons,", len(out), "bytes")


main()
