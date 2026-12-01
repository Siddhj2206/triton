#!/usr/bin/env python3
"""Build Triton's font assets into crates/triton-design/fonts/.

Run with `mise run fonts` (inside the dev/fonts container, which has fonttools).

Why static instances: cosmic-text (the engine's text stack) renders a variable font's
`wght` axis, but fontdb registers a variable font as one face at its default weight,
and cosmic-text only picks a family's face when the weight matches exactly. A request
for 600 against a variable font falls back to another family. So every family ships
as static files at the weights the design uses (WEIGHTS), each with the right OS/2
weight class.

- Text: Jost, Google Sans Flex and JetBrains Mono (OFL 1.1, no Reserved Font Names,
  so instances keep their family names) are instanced at WEIGHTS, other axes at their
  defaults.
- Icons: Phosphor (MIT) Regular, Bold and Fill are cut down to the glyphs icons.txt
  asks for and written as "Triton Symbols", "Triton Symbols Bold" and "Triton
  Symbols Filled". Each Triton name gets a codepoint of its own, as two may share a
  glyph. All three carry weight 500, which is what the engine asks for. Phosphor's
  Fill puts line glyphs (check, plus, chevrons) in a box, so the ones icons.txt
  marks `line` are drawn bold in the Filled font.
- The lock screen's clock is drawn as paths, so that digits can overlap: the ten
  digits of Google Sans Flex at wght 1000, ROND 20, opsz 18 go to clock_digits.txt.
- symbols.codepoints lists name and codepoint per icon; build.rs makes the `Icon` enum.
"""

import glob
import os
import re
import shutil
import sys
import urllib.request

from fontTools import subset
from fontTools.pens.boundsPen import BoundsPen
from fontTools.pens.svgPathPen import SVGPathPen
from fontTools.pens.transformPen import TransformPen
from fontTools.ttLib import TTFont
from fontTools.varLib import instancer

ROOT = os.path.dirname(os.path.dirname(os.path.dirname(os.path.abspath(__file__))))
OUT = os.path.join(ROOT, "crates", "triton-design", "fonts")
# Downloads are cached; the mise task mounts target/fonts-src here.
CACHE = os.environ.get("FONTS_CACHE", os.path.join(ROOT, "target", "fonts-src"))

FONTS = "https://raw.githubusercontent.com/google/fonts/main/ofl"
PHOSPHOR = "https://unpkg.com/@phosphor-icons/web@2.1.1"
SOURCES = {
    "Jost[wght].ttf": f"{FONTS}/jost/Jost%5Bwght%5D.ttf",
    "Jost-OFL.txt": f"{FONTS}/jost/OFL.txt",
    "GoogleSansFlex[ROND,opsz,slnt,wdth,wght].ttf": f"{FONTS}/googlesansflex/GoogleSansFlex%5BROND,opsz,slnt,wdth,wght%5D.ttf",
    "GoogleSansFlex-OFL.txt": f"{FONTS}/googlesansflex/OFL.txt",
    "JetBrainsMono[wght].ttf": f"{FONTS}/jetbrainsmono/JetBrainsMono%5Bwght%5D.ttf",
    "JetBrainsMono-OFL.txt": f"{FONTS}/jetbrainsmono/OFL.txt",
    "Phosphor-Regular.ttf": f"{PHOSPHOR}/src/regular/Phosphor.ttf",
    "Phosphor-Regular.css": f"{PHOSPHOR}/src/regular/style.css",
    "Phosphor-Bold.ttf": f"{PHOSPHOR}/src/bold/Phosphor-Bold.ttf",
    "Phosphor-Bold.css": f"{PHOSPHOR}/src/bold/style.css",
    "Phosphor-Fill.ttf": f"{PHOSPHOR}/src/fill/Phosphor-Fill.ttf",
    "Phosphor-Fill.css": f"{PHOSPHOR}/src/fill/style.css",
    "Phosphor-LICENSE.txt": f"{PHOSPHOR}/LICENSE",
}

# (cached source, output stem). Instanced at every weight in WEIGHTS.
TEXT = [
    ("Jost[wght].ttf", "Jost"),
    ("GoogleSansFlex[ROND,opsz,slnt,wdth,wght].ttf", "GoogleSansFlex"),
    ("JetBrainsMono[wght].ttf", "JetBrainsMono"),
]
# The weights the type scale and components.css use. Adding one here needs the
# matching entry in crates/triton-design/src/fonts.rs.
WEIGHTS = {400: "Regular", 500: "Medium", 600: "SemiBold"}
# One family needs one more: the bar clock's time.
EXTRA_WEIGHTS = {"GoogleSansFlex": {650: "Emphatic"}}
ICON_WEIGHT = 500
# (Phosphor style, family, output file).
SYMBOLS = [
    ("Regular", "Triton Symbols", "TritonSymbols.ttf"),
    ("Bold", "Triton Symbols Bold", "TritonSymbols-Bold.ttf"),
    ("Fill", "Triton Symbols Filled", "TritonSymbols-Filled.ttf"),
]
# Where Triton's own codepoints start, in the private use area.
FIRST_CODEPOINT = 0xE000
LICENSES = ["Jost-OFL.txt", "GoogleSansFlex-OFL.txt", "JetBrainsMono-OFL.txt", "Phosphor-LICENSE.txt"]


def fetch():
    os.makedirs(CACHE, exist_ok=True)
    for name, url in SOURCES.items():
        path = os.path.join(CACHE, name)
        if not os.path.exists(path):
            print("fetch", name)
            urllib.request.urlretrieve(url, path)
    return lambda name: os.path.join(CACHE, name)


def pin_all(font, **overrides):
    """Every axis at its default, except the overrides: a static instance."""
    axes = {a.axisTag: a.defaultValue for a in font["fvar"].axes}
    axes.update(overrides)
    return instancer.instantiateVariableFont(font, axes)


def set_names(font, family, style, weight):
    font["OS/2"].usWeightClass = weight
    names = font["name"]
    for rec in list(names.names):
        if rec.nameID in (16, 17, 21, 22, 25):
            names.removeNames(nameID=rec.nameID)
    for rec in list(names.names):
        args = (rec.platformID, rec.platEncID, rec.langID)
        if rec.nameID == 1:
            names.setName(family if style == "Regular" else f"{family} {style}", 1, *args)
        elif rec.nameID == 2:
            names.setName("Regular", 2, *args)
        elif rec.nameID == 4:
            names.setName(f"{family} {style}", 4, *args)
        elif rec.nameID == 6:
            names.setName(f"{family.replace(' ', '')}-{style}", 6, *args)
    # Typographic family/subfamily: what fontdb uses to group the weights as one family.
    names.setName(family, 16, 3, 1, 0x409)
    names.setName(style, 17, 3, 1, 0x409)


def family_name(font):
    names = font["name"]
    return (names.getDebugName(16) or names.getDebugName(1)).strip()


def build_text(src, stem):
    for weight, style in (WEIGHTS | EXTRA_WEIGHTS.get(stem, {})).items():
        font = pin_all(TTFont(src), wght=weight)
        family = family_name(font)
        set_names(font, family, style, weight)
        out = os.path.join(OUT, f"{stem}-{style}.ttf")
        font.save(out)
        print(f"wrote {os.path.relpath(out, ROOT)} ({os.path.getsize(out)} bytes)")


def build_clock_digits(src):
    """`height H` (font units), then `digit advance path` per digit, y down from
    the digits' top."""
    font = pin_all(TTFont(src), wght=1000, ROND=20, opsz=18)
    glyphs, cmap = font.getGlyphSet(), font.getBestCmap()
    names = [cmap[ord(digit)] for digit in "0123456789"]
    top = bottom = 0
    for name in names:
        bounds = BoundsPen(glyphs)
        glyphs[name].draw(bounds)
        bottom, top = min(bottom, bounds.bounds[1]), max(top, bounds.bounds[3])
    out = os.path.join(OUT, "clock_digits.txt")
    with open(out, "w") as f:
        f.write("# Generated by dev/fonts/build.py from Google Sans Flex. Do not edit.\n")
        f.write(f"em {font['head'].unitsPerEm}\nheight {round(top - bottom)}\n")
        for digit, name in enumerate(names):
            pen = SVGPathPen(glyphs, ntos=lambda v: str(round(v)))
            glyphs[name].draw(TransformPen(pen, (1, 0, 0, -1, 0, top)))
            f.write(f"{digit} {glyphs[name].width} {pen.getCommands()}\n")
    print(f"wrote {os.path.relpath(out, ROOT)} ({os.path.getsize(out)} bytes)")


def icons():
    """(Triton name, Phosphor glyph, whether it is a line glyph) per line of icons.txt."""
    with open(os.path.join(OUT, "icons.txt")) as f:
        rows = [line.split() for line in f if line.strip() and not line.startswith("#")]
    if any(len(row) not in (2, 3) or row[2:] not in ([], ["line"]) for row in rows):
        sys.exit("icons.txt needs a name, a Phosphor glyph and at most `line` per line")
    if len({row[0] for row in rows}) != len(rows):
        sys.exit("icons.txt has duplicates")
    return [(row[0], row[1], len(row) == 3) for row in rows]


def glyph_codepoints(stylesheet):
    """Phosphor's glyph names and codepoints, as its stylesheet lists them."""
    with open(stylesheet) as f:
        found = re.findall(r'\.ph-([a-z0-9-]+):before\s*\{\s*content:\s*"\\([0-9a-f]+)"', f.read())
    return {name: int(cp, 16) for name, cp in found}


def draw_lines_bold(font, rows, bold):
    """Put the Bold drawing in place of each line glyph's boxed one."""
    names, boxed = bold.getBestCmap(), font.getBestCmap()
    for at, (_, _, line) in enumerate(rows):
        if not line:
            continue
        ours, theirs = boxed[FIRST_CODEPOINT + at], names[FIRST_CODEPOINT + at]
        glyph = bold["glyf"][theirs]
        if glyph.isComposite():
            sys.exit(f"composite glyph: {theirs}")
        font["glyf"][ours] = glyph
        font["hmtx"][ours] = bold["hmtx"][theirs]


def true_bearings(font):
    """Phosphor's fonts record a left side bearing of 0 for every glyph;
    rasterisers place the ink by it, so icons drew left of their box."""
    glyf = font["glyf"]
    for name, (advance, _) in font["hmtx"].metrics.items():
        glyph = glyf[name]
        if glyph.numberOfContours:
            glyph.recalcBounds(glyf)
            font["hmtx"][name] = (advance, glyph.xMin)


def build_symbols(source, stylesheet, rows, family, filename, bold=None):
    table = glyph_codepoints(stylesheet)
    missing = [glyph for _, glyph, _ in rows if glyph not in table]
    if missing:
        sys.exit(f"not in {family}'s Phosphor style: {' '.join(missing)}")
    font = TTFont(source)
    options = subset.Options()
    options.layout_features = []  # icons are addressed by codepoint, not ligature
    options.name_IDs = ["*"]
    options.notdef_outline = True
    options.drop_tables += ["DSIG"]
    sub = subset.Subsetter(options)
    sub.populate(unicodes=sorted({table[glyph] for _, glyph, _ in rows}))
    sub.subset(font)
    cmap = font.getBestCmap()
    ours = {FIRST_CODEPOINT + at: cmap[table[glyph]] for at, (_, glyph, _) in enumerate(rows)}
    for held in font["cmap"].tables:
        held.cmap = dict(ours)
    if bold:
        draw_lines_bold(font, rows, bold)
    true_bearings(font)
    set_names(font, family, "Medium", ICON_WEIGHT)
    out = os.path.join(OUT, filename)
    font.save(out)
    print(f"wrote {os.path.relpath(out, ROOT)} ({os.path.getsize(out)} bytes)")


def main():
    src = fetch()
    for old in glob.glob(os.path.join(OUT, "*.ttf")):
        os.remove(old)
    os.makedirs(os.path.join(OUT, "licenses"), exist_ok=True)
    for lic in LICENSES:
        shutil.copyfile(src(lic), os.path.join(OUT, "licenses", lic))
    for cached, stem in TEXT:
        build_text(src(cached), stem)
    build_clock_digits(src("GoogleSansFlex[ROND,opsz,slnt,wdth,wght].ttf"))

    rows = icons()
    with open(os.path.join(OUT, "symbols.codepoints"), "w") as f:
        f.write("# Generated by dev/fonts/build.py from icons.txt. Do not edit.\n")
        for at, (name, _, _) in enumerate(rows):
            f.write(f"{name} {FIRST_CODEPOINT + at:04x}\n")
    # Bold comes before Fill, which borrows from it.
    bold = None
    for style, family, filename in SYMBOLS:
        build_symbols(src(f"Phosphor-{style}.ttf"), src(f"Phosphor-{style}.css"), rows, family, filename,
                      bold if style == "Fill" else None)
        if style == "Bold":
            bold = TTFont(os.path.join(OUT, filename))


if __name__ == "__main__":
    main()
