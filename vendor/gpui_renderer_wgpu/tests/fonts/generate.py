"""Generate original rectangle-only font fixtures; no third-party artwork.

Regenerate with: uv run --with fonttools python tests/fonts/generate.py
Only the resulting tiny TTF files are needed to run Rust tests.
"""
from pathlib import Path
from tempfile import TemporaryDirectory

from fontTools.colorLib.builder import buildCOLR, buildCPAL
from fontTools.designspaceLib import AxisDescriptor, DesignSpaceDocument, SourceDescriptor
from fontTools.fontBuilder import FontBuilder
from fontTools.pens.ttGlyphPen import TTGlyphPen
from fontTools.ttLib import TTFont
from fontTools.ttLib.tables import otTables
from fontTools.varLib import build

OUT = Path(__file__).parent


def master(path, family, weight, extra=None, latin=True):
    width = 400 if weight == 400 else 700
    chars = {32: "space", 109: "m"} if latin else {}
    if extra:
        chars[extra] = "extra"
    glyphs = [".notdef", *chars.values()]
    builder = FontBuilder(1000, isTTF=True)
    builder.setupGlyphOrder(glyphs)
    builder.setupCharacterMap(chars)
    outlines = {}
    for name in glyphs:
        pen = TTGlyphPen(None)
        if name != "space":
            pen.moveTo((0, 0))
            pen.lineTo((width, 0))
            pen.lineTo((width, 700))
            pen.lineTo((0, 700))
            pen.closePath()
        outlines[name] = pen.glyph()
    builder.setupGlyf(outlines)
    builder.setupHorizontalMetrics({name: (width + 100, 0) for name in glyphs})
    builder.setupHorizontalHeader(ascent=800, descent=-200)
    builder.setupNameTable({"familyName": family, "styleName": "Regular" if weight == 400 else "Bold",
                           "uniqueFontIdentifier": f"{family}-{weight}", "fullName": family,
                           "psName": family.replace(" ", "")})
    builder.setupOS2(sTypoAscender=800, sTypoDescender=-200, usWinAscent=800,
                     usWinDescent=200, usWeightClass=weight)
    builder.setupPost()
    builder.setupMaxp()
    builder.font["head"].created = builder.font["head"].modified = 3406620153
    builder.save(path)


def variable(name, extra=None):
    with TemporaryDirectory() as tmp:
        document = DesignSpaceDocument()
        axis = AxisDescriptor()
        axis.name, axis.tag = "Weight", "wght"
        axis.minimum, axis.default, axis.maximum = 400, 400, 700
        document.addAxis(axis)
        for weight in (400, 700):
            path = Path(tmp) / f"{weight}.ttf"
            master(path, name, weight, extra)
            source = SourceDescriptor()
            source.path = str(path)
            source.name = str(weight)
            source.location = {"Weight": weight}
            source.copyInfo = source.copyLib = source.copyFeatures = weight == 400
            document.addSource(source)
        font, _, _ = build(document)
        font.recalcTimestamp = False
        font.save(OUT / ("fallback.ttf" if extra else "variable.ttf"))


variable("Splitty Variable Test")
variable("Splitty Fallback Test", ord("Ω"))
master(OUT / "static.ttf", "Splitty Static Test", 400)


def color(path):
    """`m` in COLR version 1: its lower 350 units are blue, and a layer above
    fades from red to transparent only where a glyph half as wide covers it."""
    master(path, "Splitty Color Test", 400, ord("✔"))
    font = TTFont(path)
    paint = otTables.PaintFormat
    solid = lambda index: {"Format": paint.PaintSolid, "PaletteIndex": index, "Alpha": 1.0}
    box = lambda fill: {"Format": paint.PaintGlyph, "Glyph": "extra", "Paint": fill}
    scaled = lambda x, y, inner: {"Format": paint.PaintTransform, "Paint": inner,
                                  "Transform": (x, 0, 0, y, 0, 0)}
    fade = {
        "Format": paint.PaintLinearGradient,
        "ColorLine": {"ColorStop": [(0.0, 0), (1.0, 0, 0.0)], "Extend": "pad"},
        "x0": 0, "y0": 0, "x1": 0, "y1": 700, "x2": 400, "y2": 0,
    }
    layered = {"Format": paint.PaintComposite, "CompositeMode": "src_in",
               "SourcePaint": box(fade), "BackdropPaint": scaled(0.5, 1, box(solid(1)))}
    layers = [scaled(1, 0.5, box(solid(1))), layered]
    glyphs = {"m": {"Format": paint.PaintColrLayers, "Layers": layers}}
    font["COLR"] = buildCOLR(glyphs, version=1, glyphMap=font.getReverseGlyphMap(),
                             clipBoxes={"m": (0, 0, 400, 700)})
    font["CPAL"] = buildCPAL([[(1.0, 0, 0, 1.0), (0, 0, 1.0, 1.0)]])
    font.recalcTimestamp = False
    font.save(path)


color(OUT / "color.ttf")
master(OUT / "symbols.ttf", "Splitty Symbols Test", 400, ord("✔"), latin=False)
