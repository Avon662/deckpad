"""Steam library art for the Deckpad shortcut, from the icon's drawing.

Usage: python3 make_art.py OUT_DIR   (needs ImageMagick with librsvg)

Writes, ready to copy into userdata/<user>/config/grid/ under the
shortcut's app id:
  poster.png   600 x 900    <appid>p.png      the turned Deck, as on the icon
  hero.png     3840 x 1240  <appid>_hero.png  a plain grey checkerboard
  logo.png     wide, clear  <appid>_logo.png  "Deckpad" then the icon
  capsule.png  920 x 430    <appid>.png       the logo on the checkerboard
"""
import os
import subprocess
import sys
import tempfile

HERE = os.path.dirname(os.path.abspath(__file__))
sys.path.insert(0, os.path.join(HERE, "..", "icon"))
import make_icon as icon  # noqa: E402

FONTS = os.path.join(HERE, "..", "fonts")
GREY, DARK = "#3b3e45", "#25272c"
OUT = sys.argv[1]
TMP = tempfile.mkdtemp()

# Inter's own fonts directory only, so the wordmark never falls back.
FC = os.path.join(TMP, "fonts.conf")
open(FC, "w").write(f'<?xml version="1.0"?><fontconfig><dir>{FONTS}</dir>'
                    f'<cachedir>{TMP}/fc</cachedir></fontconfig>')
ENV = dict(os.environ, FONTCONFIG_FILE=FC)


def render(svg, png, *extra):
    path = os.path.join(TMP, "art.svg")
    open(path, "w").write(svg)
    subprocess.run(["magick", "-background", "none", path, *extra, png], check=True, env=ENV)


def doc(w, h, body):
    return (f'<svg xmlns="http://www.w3.org/2000/svg" width="{w}" height="{h}" viewBox="0 0 {w} {h}">'
            f'<defs>{icon.tile_gradient()}</defs>{body}</svg>')


def checker(w, h, cell):
    squares = [f'<rect width="{w}" height="{h}" fill="{GREY}"/>']
    for row in range(-(-h // cell)):
        for col in range(-(-w // cell)):
            if (row + col) % 2:
                squares.append(f'<rect x="{col * cell}" y="{row * cell}" width="{cell}" height="{cell}" fill="{DARK}"/>')
    return "".join(squares)


# Poster: the icon's tile colours full bleed, the Deck as big as fits.
W, H, M = 600, 900, 54
s = icon.fit(lambda x, y: abs(x) <= W / 2 - M and abs(y) <= H / 2 - M)
k = s / 1.6  # outline widths as on the icon at its own scale
render(doc(W, H, f'<rect width="{W}" height="{H}" fill="url(#tile)"/>'
           + icon.deck(W / 2, H / 2, s, body_w=icon.BODY_W * k, detail_w=icon.DETAIL_W * k)),
       f"{OUT}/poster.png")

# Hero: just the checkerboard; Steam lays the logo over it.
render(doc(3840, 1240, checker(3840, 1240, 124)), f"{OUT}/hero.png")

# Logo: "Deckpad" in the window's wordmark weight, then the icon, its
# height a little over the capitals', centred on them.
FONT_SIZE = 240
CAP = 0.727 * FONT_SIZE  # Inter's cap height
text_png = os.path.join(TMP, "text.png")
render(doc(2000, 400, f'<text x="0" y="300" font-family="Inter" font-weight="800" '
                      f'font-size="{FONT_SIZE}" fill="#ffffff">Deckpad</text>'),
       text_png, "-trim", "+repage")
text_w = int(subprocess.run(["magick", "identify", "-format", "%w", text_png],
                            capture_output=True, text=True, check=True).stdout)
side = round(CAP * 1.3)
gap = round(FONT_SIZE * 0.22)
pad = 12
base = pad + (side + CAP) / 2  # baseline, so the capitals centre on the icon
w = pad + text_w + gap + side + pad
h = max(side + 2 * pad, base + 0.25 * FONT_SIZE + pad)  # room for the p's tail
render(doc(w, round(h), f'<text x="{pad}" y="{base:.1f}" font-family="Inter" font-weight="800" '
                        f'font-size="{FONT_SIZE}" fill="#ffffff">Deckpad</text>'
           + icon.tile(pad + text_w + gap, pad, side)),
       f"{OUT}/logo.png")

# Capsule: the logo on the checkerboard, for Steam's wide tiles.
render(doc(920, 430, checker(920, 430, 43)), f"{OUT}/capsule.png")
subprocess.run(["magick", f"{OUT}/capsule.png", "(", f"{OUT}/logo.png", "-resize", "700x", ")",
                "-gravity", "center", "-composite", f"{OUT}/capsule.png"], check=True)
print("ok")
