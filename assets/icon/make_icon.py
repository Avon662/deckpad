"""Draws the Deckpad icon as SVG: the Deck from the window's render (same
millimetre geometry, from Valve's CAD), cut down to what reads at icon size
and drawn as Steam-blue outlines on a dark tile, turned 45 degrees so it
runs corner to corner and fills more of the tile.

Usage: python3 make_icon.py OUT_DIR   (writes deckpad.svg)

`deck()` and `tile()` are also used by assets/steam/make_art.py.
"""
import math
import sys

SIZE = 512
TILE_R = 112
MARGIN = 26  # px kept clear between the Deck's outline and the tile's edge
ANGLE = -45  # degrees, counter-clockwise on screen: rising to the right
BLUE = "#1a9fff"
TILE_TOP, TILE_BOTTOM = "#2a2d34", "#0d0e11"
BODY_W = 12  # outline widths at icon scale, px
DETAIL_W = 8

# The silhouette: 298.26 x 116.51 mm, top at 58.86, corner radii (mm).
HALF_W, TOP, BOTTOM = 149.13, 58.86, 58.86 - 116.51
CY = (TOP + BOTTOM) / 2
R_TOP, R_BOTTOM = 16.0, 30.0


def silhouette_points(n=24):
    """The outline as points (mm, centred), for fitting."""
    pts = []
    for cx, cy, r, a0 in [
        (HALF_W - R_TOP, TOP - CY - R_TOP, R_TOP, 0),
        (-HALF_W + R_TOP, TOP - CY - R_TOP, R_TOP, 90),
        (-HALF_W + R_BOTTOM, BOTTOM - CY + R_BOTTOM, R_BOTTOM, 180),
        (HALF_W - R_BOTTOM, BOTTOM - CY + R_BOTTOM, R_BOTTOM, 270),
    ]:
        for i in range(n + 1):
            a = math.radians(a0 + 90 * i / n)
            pts.append((cx + r * math.cos(a), cy + r * math.sin(a)))
    return pts


def turned(angle, s):
    """The outline's points turned by `angle` and scaled to px, centred."""
    a = math.radians(angle)
    return [((x * math.cos(a) + y * math.sin(a)) * s, (x * math.sin(a) - y * math.cos(a)) * s)
            for x, y in silhouette_points()]


def fit(inside, angle=ANGLE):
    """The largest px-per-mm for which every turned outline point passes
    `inside(px, py)` (px from the centre)."""
    lo, hi = 0.1, 20.0
    for _ in range(50):
        s = (lo + hi) / 2
        lo, hi = (s, hi) if all(inside(x, y) for x, y in turned(angle, s)) else (lo, s)
    return lo


def inside_tile(px, py, inset, size=SIZE, radius=TILE_R):
    """Whether a point (px from the tile centre) is inside the rounded tile
    shrunk by `inset`."""
    half = size / 2 - inset
    r = max(radius - inset, 0)
    qx, qy = abs(px) - (half - r), abs(py) - (half - r)
    if qx <= 0 or qy <= 0:
        return abs(px) <= half and abs(py) <= half
    return qx * qx + qy * qy <= r * r


def deck(cx, cy, s, angle=ANGLE, body_w=BODY_W, detail_w=DETAIL_W, color=BLUE):
    """The outlined Deck as an SVG group, centred on (cx, cy) px at `s` px
    per mm, turned by `angle` degrees."""

    def X(x):
        return cx + x * s

    def Y(y):
        return cy - (y - CY) * s

    def stroke(w):
        return f'fill="none" stroke="{color}" stroke-width="{w:.2f}" stroke-linejoin="round"'

    def box(bx, by, w, h, r, sw=detail_w):
        return (f'<rect x="{X(bx) - w * s / 2:.2f}" y="{Y(by) - h * s / 2:.2f}" '
                f'width="{w * s:.2f}" height="{h * s:.2f}" rx="{r * s:.2f}" {stroke(sw)}/>')

    def circle(ox, oy, d, sw=detail_w):
        return f'<circle cx="{X(ox):.2f}" cy="{Y(oy):.2f}" r="{d * s / 2:.2f}" {stroke(sw)}/>'

    def rounded_path(pts, radii):
        n = len(pts)
        out = []
        for i in range(n):
            p0, p1, p2 = pts[i - 1], pts[i], pts[(i + 1) % n]
            r = radii[i]

            def toward(a, b, d):
                dx, dy = b[0] - a[0], b[1] - a[1]
                length = math.hypot(dx, dy)
                return (a[0] + dx / length * d, a[1] + dy / length * d)

            a, b = toward(p1, p0, r), toward(p1, p2, r)
            out.append(("L" if out else "M") + f"{X(a[0]):.2f},{Y(a[1]):.2f}")
            if r > 0:
                k = 0.5523  # quarter circle as a cubic
                c1, c2 = toward(a, p1, r * k), toward(b, p1, r * k)
                out.append(f"C{X(c1[0]):.2f},{Y(c1[1]):.2f} {X(c2[0]):.2f},{Y(c2[1]):.2f} "
                           f"{X(b[0]):.2f},{Y(b[1]):.2f}")
        return " ".join(out) + " Z"

    body = rounded_path(
        [(-HALF_W, TOP), (HALF_W, TOP), (HALF_W, BOTTOM), (-HALF_W, BOTTOM)],
        [R_TOP, R_TOP, R_BOTTOM, R_BOTTOM],
    )
    parts = [
        f'<path d="{body}" {stroke(body_w)}/>',
        box(0, 1.73, 151.7, 95.2, 4),  # the display
    ]
    for side in (-1, 1):
        parts += [
            circle(side * 102.83, 34.5, 25),  # stick
            box(side * 105.78, 1.34, 33.1, 33.1, 5),  # trackpad
        ]
    # D-pad: a plus, 22 mm across, 7.8 mm arms.
    dx, dy, a, h = -131.71, 39.59, 3.9, 11
    plus = [(dx - a, dy + h), (dx + a, dy + h), (dx + a, dy + a), (dx + h, dy + a),
            (dx + h, dy - a), (dx + a, dy - a), (dx + a, dy - h), (dx - a, dy - h),
            (dx - a, dy - a), (dx - h, dy - a), (dx - h, dy + a), (dx - a, dy + a)]
    parts.append(f'<path d="{rounded_path(plus, [1.2, 1.2, 0, 1.2, 1.2, 0, 1.2, 1.2, 0, 1.2, 1.2, 0])}" '
                 f'{stroke(detail_w)}/>')
    # A B X Y.
    for x, y in [(131.71, 48.33), (131.71, 30.84), (122.95, 39.59), (140.44, 39.59)]:
        parts.append(circle(x, y, 8.5, detail_w * 0.8))
    inner = "\n    ".join(parts)
    return f'<g transform="rotate({angle} {cx:.2f} {cy:.2f})">\n    {inner}\n  </g>'


def tile_gradient(gid="tile"):
    return (f'<linearGradient id="{gid}" x1="0" y1="0" x2="0" y2="1">'
            f'<stop offset="0" stop-color="{TILE_TOP}"/><stop offset="1" stop-color="{TILE_BOTTOM}"/>'
            f'</linearGradient>')


def tile(x=0, y=0, size=SIZE):
    """The whole icon, `size` px square at (x, y), as SVG elements (needs
    `tile_gradient()` in <defs>)."""
    k = size / SIZE
    s = fit(lambda px, py: inside_tile(px, py, MARGIN + BODY_W / 2))
    return (f'<rect x="{x}" y="{y}" width="{size}" height="{size}" rx="{TILE_R * k:.2f}" fill="url(#tile)"/>\n  '
            + deck(x + size / 2, y + size / 2, s * k, body_w=BODY_W * k, detail_w=DETAIL_W * k))


if __name__ == "__main__":
    svg = f'''<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 {SIZE} {SIZE}" width="{SIZE}" height="{SIZE}">
  <defs>{tile_gradient()}</defs>
  {tile()}
</svg>
'''
    open(f"{sys.argv[1]}/deckpad.svg", "w").write(svg)
    print("ok")
