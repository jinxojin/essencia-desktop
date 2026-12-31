#!/usr/bin/env python3
"""Generate Dot Matrix (11x11) SVGs and import Classic SVGs for Essencia Desktop.

35 icons per pack (31 logical icons + 4 inactive `_outline` dock variants for
For You, Library, Search, and Settings) = 70 SVGs total.

Every Dot Matrix SVG shares one geometry spec with Mobile (`../essencia-mobile`):
24x24 viewBox, live box 2.0..22.0, cell pitch 20/11, dot radius 0.73,
`fill="currentColor"`.

Usage:
    python3 scripts/gen_icons.py                                # write 35 dot SVGs
    python3 scripts/gen_icons.py --import-classic ../essencia-mobile
                                                                # convert 33 Mobile Classic XMLs + edit + collections
    python3 scripts/gen_icons.py --check                        # verify dot SVGs are current and all 35 classic SVGs are valid
    python3 scripts/gen_icons.py --preview                      # print the dot grids as ASCII
"""

from __future__ import annotations

import argparse
import sys
import xml.etree.ElementTree as ET
from pathlib import Path

REPO_ROOT = Path(__file__).resolve().parents[1]
DOT_DIR = REPO_ROOT / "assets/icons/dot"
CLASSIC_DIR = REPO_ROOT / "assets/icons/classic"
LEGACY_PENCIL_SVG = REPO_ROOT / "assets/icons/pencil.svg"

ANDROID_NS = "{http://schemas.android.com/apk/res/android}"
SVG_NS = "http://www.w3.org/2000/svg"

# Dot geometry: live box 2..22, 11 cells, pitch 20/11 (parity with Mobile).
SPAN = 20.0
CELLS = 11
STEP = SPAN / CELLS
RADIUS = 0.73
INSET = 2.0

# Mobile-origin 33 icons (29 glyphs + 4 _outline dock twins).
MOBILE_NAMES = (
    "about",
    "api",
    "appearance",
    "arrow_back",
    "arrow_forward",
    "engine",
    "calendar",
    "capture",
    "check",
    "chevron_down",
    "chevron_right",
    "close",
    "copy",
    "delete",
    "exposure",
    "floppy",
    "foryou",
    "foryou_outline",
    "keyboard",
    "library",
    "library_outline",
    "microphone",
    "pause",
    "play",
    "search",
    "search_outline",
    "settings",
    "settings_outline",
    "share_image",
    "share_markdown",
    "share_pdf",
    "share_upload",
    "sync",
)

GRIDS: dict[str, list[str]] = {
    # Dock active (selected) — filled / bold variants.
    "foryou": [
        "...........",
        ".....#.....",
        ".....#.....",
        "....###....",
        "...#####...",
        ".#########.",
        "...#####...",
        "....###....",
        ".....#.....",
        ".....#.....",
        "...........",
    ],
    "library": [
        ".....#.....",
        "...#####...",
        ".#########.",
        "...#####...",
        ".....#.....",
        ".##.....##.",
        "...##.##...",
        ".....#.....",
        ".##.....##.",
        "...##.##...",
        ".....#.....",
    ],
    "search": [
        "...........",
        "..#####....",
        ".#######...",
        ".##...##...",
        ".##...##...",
        ".#######...",
        "..#####....",
        "......##...",
        ".......##..",
        "........##.",
        "...........",
    ],
    "settings": [
        "..###......",
        ".#########.",
        "..###......",
        "...........",
        "......###..",
        ".#########.",
        "......###..",
        "...........",
        "...###.....",
        ".#########.",
        "...###.....",
    ],
    # Dock inactive (unselected) — hollow / lighter variants on the exact
    # same footprint (2026-12-24 dock-pair handout): zero positional jump
    # when the tab selection flips.
    "foryou_outline": [
        "...........",
        ".....#.....",
        ".....#.....",
        "....#.#....",
        "...#...#...",
        ".##.....##.",
        "...#...#...",
        "....#.#....",
        ".....#.....",
        ".....#.....",
        "...........",
    ],
    "library_outline": [
        ".....#.....",
        "...##.##...",
        ".##.....##.",
        "...##.##...",
        ".....#.....",
        ".#.......#.",
        "..##...##..",
        ".....#.....",
        ".#.......#.",
        "..##...##..",
        ".....#.....",
    ],
    "search_outline": [
        "...........",
        "..#####....",
        ".#.....#...",
        ".#.....#...",
        ".#.....#...",
        ".#.....#...",
        "..#####....",
        ".......#...",
        "........#..",
        ".........#.",
        "...........",
    ],
    "settings_outline": [
        "...#.......",
        ".#########.",
        "...#.......",
        "...........",
        ".......#...",
        ".#########.",
        ".......#...",
        "...........",
        "....#......",
        ".#########.",
        "....#......",
    ],
    # Settings (7).
    "appearance": [
        "...#####...",
        "..#..####..",
        ".#...#####.",
        "#....######",
        "#....######",
        "#....######",
        "#....######",
        "#....######",
        ".#...#####.",
        "..#..####..",
        "...#####...",
    ],
    "engine": [
        "..#..#..#..",
        ".#########.",
        "##.......##",
        ".#.......#.",
        ".#..###..#.",
        "##..###..##",
        ".#..###..#.",
        ".#.......#.",
        "##.......##",
        ".#########.",
        "..#..#..#..",
    ],
    "capture": [
        "...#####...",
        "..#.....#..",
        ".#.......#.",
        "#...###...#",
        "#..#####..#",
        "#..#####..#",
        "#..#####..#",
        "#...###...#",
        ".#.......#.",
        "..#.....#..",
        "...#####...",
    ],
    "floppy": [
        ".########..",
        ".#.#..#..#.",
        ".#.#..#..#.",
        ".#.####..#.",
        ".#.......#.",
        ".#.#####.#.",
        ".#.#...#.#.",
        ".#.#...#.#.",
        ".#.#...#.#.",
        ".#########.",
        "...........",
    ],
    "sync": [
        "...#####...",
        "..#.....#.#",
        ".#.......##",
        "#.......###",
        "#..........",
        "...........",
        "..........#",
        "###.......#",
        "##.......#.",
        "#.#.....#..",
        "...#####...",
    ],
    "api": [
        ".....#.....",
        "....###....",
        ".....#.....",
        ".....#.....",
        ".#..###..#.",
        "#####.#####",
        ".#..###..#.",
        ".....#.....",
        ".....#.....",
        "....###....",
        ".....#.....",
    ],
    "about": [
        "...#####...",
        "..#.....#..",
        ".#.......#.",
        "#....#....#",
        "#.........#",
        "#....#....#",
        "#....#....#",
        "#....#....#",
        ".#.......#.",
        "..#.....#..",
        "...#####...",
    ],
    # Navigation, actions and media (18).
    "arrow_back": [
        "...........",
        "...........",
        "....#......",
        "...#.......",
        "..#........",
        ".#########.",
        "..#........",
        "...#.......",
        "....#......",
        "...........",
        "...........",
    ],
    "arrow_forward": [
        "...........",
        "...........",
        "......#....",
        ".......#...",
        "........#..",
        ".#########.",
        "........#..",
        ".......#...",
        "......#....",
        "...........",
        "...........",
    ],
    "chevron_right": [
        "...........",
        "...........",
        "....#......",
        ".....#.....",
        "......#....",
        ".......#...",
        "......#....",
        ".....#.....",
        "....#......",
        "...........",
        "...........",
    ],
    "chevron_down": [
        "...........",
        "...........",
        "...........",
        "..#.....#..",
        "...#...#...",
        "....#.#....",
        ".....#.....",
        "...........",
        "...........",
        "...........",
        "...........",
    ],
    "close": [
        "...........",
        "...........",
        "..#.....#..",
        "...#...#...",
        "....#.#....",
        ".....#.....",
        "....#.#....",
        "...#...#...",
        "..#.....#..",
        "...........",
        "...........",
    ],
    "check": [
        "...........",
        "...........",
        "...........",
        ".........#.",
        "........#..",
        ".......#...",
        ".#....#....",
        "..#..#.....",
        "...##......",
        "...........",
        "...........",
    ],
    "copy": [
        "...........",
        ".######....",
        ".#.........",
        ".#.#######.",
        ".#.#.....#.",
        ".#.#.....#.",
        ".#.#.....#.",
        "...#.....#.",
        "...#.....#.",
        "...#######.",
        "...........",
    ],
    "delete": [
        "...........",
        "....###....",
        ".#########.",
        "..#.....#..",
        "..#.#.#.#..",
        "..#.#.#.#..",
        "..#.#.#.#..",
        "..#.#.#.#..",
        "..#.....#..",
        "..#######..",
        "...........",
    ],
    "calendar": [
        "...........",
        "...#...#...",
        ".#########.",
        ".#.......#.",
        ".#########.",
        ".#.......#.",
        ".#.#.#.#.#.",
        ".#.......#.",
        ".#.#.#...#.",
        ".#########.",
        "...........",
    ],
    "microphone": [
        "...........",
        "....###....",
        "....###....",
        "....###....",
        "....###....",
        "..#.###.#..",
        "..#.....#..",
        "...#####...",
        ".....#.....",
        "...#####...",
        "...........",
    ],
    "keyboard": [
        "...........",
        "...........",
        ".#########.",
        ".#.......#.",
        ".#.#####.#.",
        ".#.......#.",
        ".#..###..#.",
        ".#.......#.",
        ".#########.",
        "...........",
        "...........",
    ],
    "play": [
        "...........",
        "...........",
        "..#........",
        "..###......",
        "..#####....",
        "..#######..",
        "..#####....",
        "..###......",
        "..#........",
        "...........",
        "...........",
    ],
    "pause": [
        "...........",
        "...........",
        "..##...##..",
        "..##...##..",
        "..##...##..",
        "..##...##..",
        "..##...##..",
        "..##...##..",
        "..##...##..",
        "...........",
        "...........",
    ],
    "exposure": [
        "...#####...",
        "..#..####..",
        ".#...#####.",
        "#....######",
        "#....######",
        "#....######",
        "#....######",
        "#....######",
        ".#...#####.",
        "..#..####..",
        "...#####...",
    ],
    "share_markdown": [
        "...........",
        "...........",
        ".#####.....",
        "...#.......",
        "...#..####.",
        "...#...#...",
        "...#...#...",
        "...#...#...",
        "...#...#...",
        "...........",
        "...........",
    ],
    "share_pdf": [
        "...........",
        "..#####....",
        "..#...##...",
        "..#...###..",
        "..#.....#..",
        "..#.###.#..",
        "..#.....#..",
        "..#.###.#..",
        "..#.....#..",
        "..#######..",
        "...........",
    ],
    "share_image": [
        "...........",
        ".#########.",
        ".#.......#.",
        ".#.#.....#.",
        ".#.......#.",
        ".#.....#.#.",
        ".#..#.##.#.",
        ".#.#####.#.",
        ".#########.",
        "...........",
        "...........",
    ],
    "share_upload": [
        "...........",
        ".....#.....",
        "....#.#....",
        "...#.#.#...",
        ".....#.....",
        ".....#.....",
        ".....#.....",
        ".#.......#.",
        ".#########.",
        "...........",
        "...........",
    ],

    # Desktop-specific (2).
    "edit": [
        "...........",
        ".......#...",
        "......#.#..",
        ".....#.#.#.",
        "....#...#..",
        "...#...#...",
        "..#...#....",
        ".#...#.....",
        ".#..#......",
        ".###.......",
        "...........",
    ],
    "collections": [
        "...........",
        "...........",
        ".####......",
        ".#...#####.",
        ".#.......#.",
        ".#.......#.",
        ".#.......#.",
        ".#.......#.",
        ".#########.",
        "...........",
        "...........",
    ],
}


def center(row: int, col: int) -> tuple[float, float]:
    cx = INSET + (col + 0.5) * STEP
    cy = INSET + (row + 0.5) * STEP
    return cx, cy


def dot_path_data(grid: list[str]) -> str:
    parts: list[str] = []
    diameter = 2 * RADIUS
    for row_index, row in enumerate(grid):
        for col_index, cell in enumerate(row):
            if cell != "#":
                continue
            cx, cy = center(row_index, col_index)
            parts.append(
                f"M{cx - RADIUS:.2f},{cy:.2f}"
                f"a{RADIUS:.2f},{RADIUS:.2f} 0 1,0 {diameter:.2f},0"
                f"a{RADIUS:.2f},{RADIUS:.2f} 0 1,0 -{diameter:.2f},0z"
            )
    return " ".join(parts)


def render_dot_svg(name: str) -> str:
    grid = GRIDS[name]
    return (
        '<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" width="24" height="24" fill="currentColor">\n'
        f'  <path fill="currentColor" d="{dot_path_data(grid)}"/>\n'
        "</svg>\n"
    )


def _is_transparent(color: str | None) -> bool:
    if color is None:
        return True
    normalized = color.strip().upper()
    return normalized in ("#00000000", "NONE", "TRANSPARENT")


def _xml_escape_attr(value: str) -> str:
    return (
        value.replace("&", "&amp;")
        .replace('"', "&quot;")
        .replace("<", "&lt;")
        .replace(">", "&gt;")
    )


def convert_vector_xml_to_svg(xml_path: Path) -> str:
    root = ET.fromstring(xml_path.read_text(encoding="utf-8"))
    if root.tag != "vector":
        raise SystemExit(f"gen_icons: {xml_path} root tag is {root.tag!r}, expected 'vector'")

    vw = root.attrib.get(f"{ANDROID_NS}viewportWidth", "24")
    vh = root.attrib.get(f"{ANDROID_NS}viewportHeight", "24")
    width = root.attrib.get(f"{ANDROID_NS}width", "24").removesuffix("dp")
    height = root.attrib.get(f"{ANDROID_NS}height", "24").removesuffix("dp")

    lines = [
        f'<svg xmlns="{SVG_NS}" viewBox="0 0 {vw} {vh}" width="{width}" height="{height}">'
    ]

    for elem in root:
        if elem.tag != "path":
            raise SystemExit(f"gen_icons: unsupported tag <{elem.tag}> in {xml_path.name}")
        path_data = elem.attrib.get(f"{ANDROID_NS}pathData")
        if not path_data:
            raise SystemExit(f"gen_icons: missing pathData in {xml_path.name}")

        fill_color = elem.attrib.get(f"{ANDROID_NS}fillColor")
        fill_type = elem.attrib.get(f"{ANDROID_NS}fillType")
        stroke_color = elem.attrib.get(f"{ANDROID_NS}strokeColor")
        stroke_width = elem.attrib.get(f"{ANDROID_NS}strokeWidth")
        stroke_cap = elem.attrib.get(f"{ANDROID_NS}strokeLineCap")
        stroke_join = elem.attrib.get(f"{ANDROID_NS}strokeLineJoin")

        attrs: list[str] = []
        if _is_transparent(fill_color):
            attrs.append('fill="none"')
        else:
            attrs.append('fill="currentColor"')

        if fill_type:
            ft = fill_type.strip()
            if ft == "evenOdd":
                attrs.append('fill-rule="evenodd"')
            elif ft != "nonZero":
                raise SystemExit(f"gen_icons: unsupported fillType {ft!r} in {xml_path.name}")

        if not _is_transparent(stroke_color):
            attrs.append('stroke="currentColor"')
            if stroke_width:
                attrs.append(f'stroke-width="{_xml_escape_attr(stroke_width)}"')
            if stroke_cap:
                attrs.append(f'stroke-linecap="{_xml_escape_attr(stroke_cap)}"')
            if stroke_join:
                attrs.append(f'stroke-linejoin="{_xml_escape_attr(stroke_join)}"')

        attrs.append(f'd="{_xml_escape_attr(" ".join(path_data.split()))}"')
        lines.append(f'  <path {" ".join(attrs)}/>')

    lines.append("</svg>")
    return "\n".join(lines) + "\n"


def render_classic_edit_svg() -> str:
    if not LEGACY_PENCIL_SVG.is_file():
        raise SystemExit(f"gen_icons: missing source {LEGACY_PENCIL_SVG}")
    root = ET.fromstring(LEGACY_PENCIL_SVG.read_text(encoding="utf-8"))
    view_box = root.attrib.get("viewBox", "0 0 24 24")
    width = root.attrib.get("width", "24")
    height = root.attrib.get("height", "24")
    stroke_width = root.attrib.get("stroke-width", "1.75")
    stroke_cap = root.attrib.get("stroke-linecap", "round")
    stroke_join = root.attrib.get("stroke-linejoin", "round")

    lines = [
        f'<svg xmlns="{SVG_NS}" viewBox="{view_box}" width="{width}" height="{height}">'
    ]
    for elem in root:
        tag = elem.tag.split("}")[-1]
        if tag != "path":
            raise SystemExit(f"gen_icons: unexpected tag <{tag}> in {LEGACY_PENCIL_SVG.name}")
        d = elem.attrib["d"]
        lines.append(
            f'  <path fill="none" stroke="currentColor" stroke-width="{stroke_width}" '
            f'stroke-linecap="{stroke_cap}" stroke-linejoin="{stroke_join}" '
            f'd="{_xml_escape_attr(d)}"/>'
        )
    lines.append("</svg>")
    return "\n".join(lines) + "\n"


def render_classic_collections_svg() -> str:
    return (
        f'<svg xmlns="{SVG_NS}" viewBox="0 0 24 24" width="24" height="24">\n'
        '  <path fill="none" stroke="currentColor" stroke-width="2" '
        'stroke-linejoin="round" d="M3,6 L9.5,6 L11.5,8.5 L21,8.5 L21,19 L3,19 Z"/>\n'
        "</svg>\n"
    )


def import_classic(mobile_repo: Path) -> int:
    drawable_dir = mobile_repo / "android/app/src/main/res/drawable"
    if not drawable_dir.is_dir():
        raise SystemExit(f"gen_icons: drawable dir not found: {drawable_dir}")

    CLASSIC_DIR.mkdir(parents=True, exist_ok=True)
    for name in MOBILE_NAMES:
        src = drawable_dir / f"ic_{name}.xml"
        if not src.is_file():
            raise SystemExit(f"gen_icons: missing mobile classic drawable: {src}")
        target = CLASSIC_DIR / f"{name}.svg"
        target.write_text(convert_vector_xml_to_svg(src), encoding="utf-8")

    (CLASSIC_DIR / "edit.svg").write_text(render_classic_edit_svg(), encoding="utf-8")
    (CLASSIC_DIR / "collections.svg").write_text(
        render_classic_collections_svg(), encoding="utf-8"
    )
    print(f"gen_icons: wrote {len(GRIDS)} classic icons to {CLASSIC_DIR}")
    return 0


def validate_grids() -> None:
    expected_desktop = set(MOBILE_NAMES) | {"edit", "collections"}
    actual = set(GRIDS.keys())
    if actual != expected_desktop:
        missing = sorted(expected_desktop - actual)
        extra = sorted(actual - expected_desktop)
        raise SystemExit(f"gen_icons: grid keys mismatch missing={missing} extra={extra}")
    for name, grid in GRIDS.items():
        if len(grid) != CELLS:
            raise SystemExit(f"gen_icons: {name} has {len(grid)} rows, want {CELLS}")
        for index, row in enumerate(grid):
            if len(row) != CELLS:
                raise SystemExit(f"gen_icons: {name} row {index} width {len(row)}, want {CELLS}")
            if any(char not in ".#" for char in row):
                raise SystemExit(f"gen_icons: {name} row {index} has a non-grid character")


def is_valid_svg(path: Path) -> bool:
    try:
        root = ET.fromstring(path.read_text(encoding="utf-8"))
    except ET.ParseError:
        return False
    return root.tag in ("svg", f"{{{SVG_NS}}}svg")


def preview() -> None:
    for name in sorted(GRIDS):
        print(name)
        for row in GRIDS[name]:
            print(f"  {row}")
        print()


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(
        description="Generate Dot Matrix 11x11 SVGs and import Classic SVGs."
    )
    parser.add_argument("--check", action="store_true", help="verify dot SVGs are current and classic SVGs are valid")
    parser.add_argument(
        "--import-classic",
        type=Path,
        metavar="MOBILE_REPO",
        help="convert Mobile ic_<name>.xml drawables + Desktop edit/collections into assets/icons/classic/",
    )
    parser.add_argument("--preview", action="store_true", help="print the dot grids as ASCII")
    args = parser.parse_args(argv)

    validate_grids()
    if args.preview:
        preview()
        return 0

    if args.import_classic is not None:
        return import_classic(args.import_classic)

    stale: list[str] = []
    if not args.check:
        DOT_DIR.mkdir(parents=True, exist_ok=True)

    for name in sorted(GRIDS):
        target = DOT_DIR / f"{name}.svg"
        rendered = render_dot_svg(name)
        if args.check:
            if not target.is_file():
                stale.append(f"dot/{target.name}: missing")
                continue
            if target.read_text(encoding="utf-8") != rendered:
                stale.append(f"dot/{target.name}: drift")
        else:
            target.write_text(rendered, encoding="utf-8")

    if args.check:
        for name in sorted(GRIDS):
            classic = CLASSIC_DIR / f"{name}.svg"
            if not classic.is_file():
                stale.append(f"classic/{classic.name}: missing")
            elif not is_valid_svg(classic):
                stale.append(f"classic/{classic.name}: invalid svg xml")

        if stale:
            for entry in stale:
                print(f"gen_icons: {entry}", file=sys.stderr)
            print(
                "gen_icons: run python3 scripts/gen_icons.py (and --import-classic ../essencia-mobile for classic SVGs)",
                file=sys.stderr,
            )
            return 1
        print(f"gen_icons: {len(GRIDS)} dot + {len(GRIDS)} classic icons are up to date")
        return 0

    print(f"gen_icons: wrote {len(GRIDS)} dot icons to {DOT_DIR}")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
