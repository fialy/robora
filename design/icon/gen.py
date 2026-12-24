#!/usr/bin/env python3
"""The heartwood icon, H3c v2 (chosen 2026-12-20): layered SVGs, back to front.

Writes, next to this file, svg/H3c.svg and svg/H3c-dark.svg (all layers
stacked) and layers/H3c[-dark]-<n>-<name>.svg (one layer each, full 1024
canvas, transparent). It overwrites only those 12 files and deletes nothing.
Colours come from wood, never from the app's accent.

    python3 -I design/icon/gen.py
"""
import math, os

OUT = os.path.dirname(os.path.abspath(__file__))
os.makedirs(f"{OUT}/svg", exist_ok=True)
os.makedirs(f"{OUT}/layers", exist_ok=True)

W = 1024

LIGHT = dict(BARK="#3d2313", SAP="#f2d8ab", SAP2="#d49a5e", HEART="#6a2e16", WARM_BG=("#f3e2c4", "#e9d2ac"))
# Dark: the same wood, subdued (iOS dark icons are quieter), contrast kept
DARK = dict(BARK="#1a0e07", SAP="#a3744a", SAP2="#6e4526", HEART="#2a1209", WARM_BG=("#2a1a12", "#1b100b"))

globals().update(LIGHT)

HX, HY = 452, 566   # the heart, off-centre (lower left)
RADII = [300, 228, 160]
# The ring bands are fixed here, in the light sapwood tones, for both icons:
# that's how the chosen dark icon was drawn.
BANDS = [SAP2, SAP, SAP2]


def blob(cx, cy, r, wob=(0.025, 0.015), phase=(0.0, 1.3), n=180, squash=1.0, lean=0.0):
    """A closed, slightly irregular ring path (organic, not a perfect circle).
    `lean` widens the shape on the +x side (eccentric growth)."""
    pts = []
    for i in range(n):
        t = 2 * math.pi * i / n
        k = 1 + wob[0] * math.sin(3 * t + phase[0]) + wob[1] * math.sin(5 * t + phase[1])
        k *= 1 + lean * math.cos(t - 0.6)
        x = cx + r * k * math.cos(t)
        y = cy + r * k * squash * math.sin(t)
        pts.append((x, y))
    # smooth with Catmull-Rom -> cubic beziers
    d = f"M{pts[0][0]:.1f},{pts[0][1]:.1f}"
    for i in range(n):
        p0, p1, p2, p3 = pts[i - 1], pts[i], pts[(i + 1) % n], pts[(i + 2) % n]
        c1 = (p1[0] + (p2[0] - p0[0]) / 6, p1[1] + (p2[1] - p0[1]) / 6)
        c2 = (p2[0] - (p3[0] - p1[0]) / 6, p2[1] - (p3[1] - p1[1]) / 6)
        d += f" C{c1[0]:.1f},{c1[1]:.1f} {c2[0]:.1f},{c2[1]:.1f} {p2[0]:.1f},{p2[1]:.1f}"
    return d + " Z"


def svg(body, defs=""):
    return (f'<svg xmlns="http://www.w3.org/2000/svg" width="{W}" height="{W}" viewBox="0 0 {W} {W}">'
            f'<defs>{defs}</defs>{body}</svg>')


def bg(colors, name="bg"):
    a, b = colors
    defs = (f'<linearGradient id="{name}" x1="0" y1="0" x2="0" y2="1">'
            f'<stop offset="0" stop-color="{a}"/><stop offset="1" stop-color="{b}"/></linearGradient>')
    return f'<rect width="{W}" height="{W}" fill="url(#{name})"/>', defs


def write(cid, layers):
    """layers: list of (name, body, defs)."""
    allbody, alldefs = "", ""
    for i, (name, body, defs) in enumerate(layers):
        with open(f"{OUT}/layers/{cid}-{i}-{name}.svg", "w") as f:
            f.write(svg(body, defs))
        allbody += f'<g id="{name}">{body}</g>'
        alldefs += defs
    with open(f"{OUT}/svg/{cid}.svg", "w") as f:
        f.write(svg(allbody, alldefs))


def ecc_rings(hx, hy, radii, colors, drift=(26, -20)):
    """Rings around an off-centre heart, each centre drifting toward the
    light, so the bands are wider on one side (real growth)."""
    out = ""
    n = len(radii)
    for j, (r, c) in enumerate(zip(radii, colors)):
        s = n - j
        out += f'<path d="{blob(hx + drift[0]*s, hy + drift[1]*s, r, phase=(0.4*j, 1.3+0.7*j))}" fill="{c}"/>'
    return out


def knot(hx, hy, angle, r0, r_out, w0=10, w1=60, bend=0.08, color=None):
    """A knot as in end grain: from the heart's edge out past the rim,
    widening, with a slight bend (so it isn't a clock hand)."""
    color = color or HEART
    n = 24
    left, right = [], []
    for i in range(n + 1):
        t = i / n
        r = r0 + (r_out - r0) * t
        a = math.radians(angle) + bend * math.sin(math.pi * t)
        a += bend * 0.6 * t
        cx_, cy_ = hx + r * math.cos(a), hy + r * math.sin(a)
        w = w0 + (w1 - w0) * t ** 0.8
        px, py = -math.sin(a), math.cos(a)
        left.append((cx_ + px * w / 2, cy_ + py * w / 2))
        right.append((cx_ - px * w / 2, cy_ - py * w / 2))
    pts = left + right[::-1]
    d = "M" + " L".join(f"{x:.1f},{y:.1f}" for x, y in pts) + " Z"
    return f'<path d="{d}" fill="{color}"/>'


def h3c(cid):
    """The field, the log's face with a 40-unit bark rim, three rings, a
    small heart, and the knot in the bark's colour."""
    b, d = bg(WARM_BG)
    disc = (f'<path d="{blob(512, 512, 392, wob=(0.018, 0.012))}" fill="{BARK}"/>'
            f'<path d="{blob(512, 512, 392 - 40, wob=(0.018, 0.012))}" fill="{SAP}"/>')
    rings = ecc_rings(HX, HY, RADII, BANDS)
    heart = f'<path d="{blob(HX, HY, 78, wob=(0.015, 0.008))}" fill="{HEART}"/>'
    branch = knot(HX, HY, -42, 100, 450, w0=26, w1=91, bend=0.035, color=BARK)
    write(cid, [("background", b, d), ("disc", disc, ""), ("rings", rings, ""), ("heart", heart, ""), ("branch", branch, "")])


if __name__ == "__main__":
    for pal, suf in [(LIGHT, ""), (DARK, "-dark")]:
        globals().update(pal)
        h3c("H3c" + suf)
    print("ok")
