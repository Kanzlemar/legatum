"""Rebuild the siege gear pack. Run from the repository root with Python, NumPy and Pillow.

The first builder of this pack is not in the repository. The Bombard keeps its first shape, so the pack is read from a
pinned commit and a second run changes nothing. The other four models and all the paint are made here.
parts.json beside this file holds the measured brief and the limits this script checks.
"""

import hashlib
import io
import json
from pathlib import Path
import subprocess

import numpy as np
from PIL import Image

SOURCE = "c48ef4dd781d994966224625a1587a833bff102e"
PACK = Path("assets/tabletop/siege-gear")
LIMITS = json.loads(Path(__file__).with_name("parts.json").read_text())["limits"]
CORNER = np.dtype([("p", "<f4", 3), ("n", "i1", 4), ("uv", "<u2", 2), ("extra", "u1", 4)])
SHEET = 512
# Swatches in the corner of the sheet that the Siege Tower's old panels leave free: left, top, width, height.
SWATCH = {
    "oak": (2, 330, 26, 84),
    "pale": (32, 330, 26, 84),
    "dark": (62, 330, 26, 84),
    "iron": (92, 330, 28, 40),
    "rope": (92, 374, 12, 40),
    "cord": (108, 374, 12, 40),
    "rust": (2, 420, 38, 88),
    "ochre": (44, 420, 38, 88),
    "wheel": (86, 420, 36, 36),
    "wicker": (86, 460, 36, 48),
}


def source(name):
    return subprocess.check_output(["git", "show", f"{SOURCE}:{PACK}/{name}"])


# ---- paint ----


def paint(barrel):
    """The old sheet with the Bombard's own texels recoloured, and new swatches. `barrel` marks the Bombard's texels."""
    old = np.asarray(Image.open(io.BytesIO(source("paint.webp"))).convert("RGB")).astype(float)
    # Everything no model uses any more is one plain brown, which also packs small.
    sheet = np.full_like(old, (96, 68, 44))
    sheet[barrel] = old[barrel]
    r, g, b = sheet.transpose(2, 0, 1)
    light = sheet.mean(2)
    # The first paint is khaki with yellow bands. Bronze has nearly as much green as red. Gilt has far less blue.
    metal = barrel & (g > 0.8 * r) & (r > 1.2 * b) & (light > 45)
    gilt = metal & (r > 1.95 * b)
    bronze = metal & ~gilt
    tone = np.clip((light - 60) / 90, 0, 1)[..., None]
    sheet[bronze] = ((1 - tone) * (34, 34, 25) + tone * (138, 130, 90))[bronze]
    sheet[gilt] = ((1 - tone) * (140, 102, 48) + tone * (222, 182, 106))[gilt]
    wood = barrel & ~metal & (r > 1.25 * b)
    sheet[wood] = np.clip((sheet[wood] - 88) * 1.35 + (80, 75, 72), 12, 235)

    dice = np.random.Generator(np.random.PCG64(3519))

    def grain(name, colour, rough, lines):
        x, y, w, h = SWATCH[name]
        along = dice.normal(0, 1, (1, w)) * lines + dice.normal(0, 1, (h, w)) * rough
        sheet[y - 2 : y + h + 2, x - 2 : x + w + 2] = colour
        sheet[y : y + h, x : x + w] = np.array(colour) * (1 + along[..., None])

    grain("oak", (118, 82, 52), 0.03, 0.11)
    grain("pale", (176, 136, 92), 0.03, 0.09)
    grain("dark", (50, 35, 26), 0.04, 0.12)
    grain("iron", (50, 48, 48), 0.06, 0.02)
    grain("rope", (214, 198, 164), 0.02, 0.0)
    grain("cord", (190, 174, 142), 0.03, 0.02)
    grain("rust", (110, 58, 42), 0.05, 0.05)
    grain("ochre", (146, 108, 66), 0.05, 0.05)
    grain("wicker", (112, 82, 50), 0.05, 0.0)

    def part(name):
        x, y, w, h = SWATCH[name]
        return sheet[y : y + h, x : x + w], *np.mgrid[:h, :w]

    s, y, x = part("rope")
    s *= np.where((y + x // 2) % 8 < 2, 0.55, 1)[..., None]
    s, y, x = part("wicker")
    s *= (0.72 + 0.42 * (((y // 4) + (x // 6)) % 2))[..., None]
    s[x % 12 == 0] *= 0.6
    for name in ("rust", "ochre"):
        s, y, x = part(name)
        # Lapped hides: a dark lower edge with a worn one over it.
        edge = (y + 3 * np.sin(x / 5)) % 22
        s *= np.where(edge < 2, 0.68, np.where(edge < 4.5, 1.12, 1))[..., None]
    s, y, x = part("wheel")
    far = np.hypot(x - 17.5, y - 17.5)
    planks = 1 + 0.1 * np.sin(x * 1.1)
    s[:] = np.array((122, 86, 56)) * planks[..., None]
    s[far > 12.5] = (54, 48, 46)
    s[far < 4.5] = (44, 40, 40)
    return np.clip(np.rint(sheet), 0, 255).astype("u1")


# ---- shapes ----


class Model:
    """Convex parts in the piece's own frame, turned to stand as the first pack did."""

    def __init__(self, turn):
        a = np.radians(turn)
        self.turn = np.array([[np.cos(a), -np.sin(a), 0], [np.sin(a), np.cos(a), 0], [0, 0, 1]])
        self.solids, self.corners, self.faces, self.count = [], [], [], 0

    def polygon(self, points, swatch, middle, open_=1.0, planar=False):
        p = np.array(points, float)
        n = np.cross(p[1] - p[0], p[2] - p[0])
        n /= np.linalg.norm(n)
        if n @ (p.mean(0) - middle) < 0:
            p, n = p[::-1], -n
        x, y, w, h = SWATCH[swatch]
        if planar:
            # A disc's picture, whole.
            q = p - p.mean(0)
            a = q[0] / np.linalg.norm(q[0])
            q = np.stack([q @ a, q @ np.cross(n, a)], 1)
            uv = (q / np.abs(q).max() + 1) / 2 * (w - 2) + 1
        else:
            # The longest side runs with the grain, at the same number of texels to a unit.
            sides = np.roll(p, -1, 0) - p
            a = sides[np.argmax(np.linalg.norm(sides, axis=1))]
            a /= np.linalg.norm(a)
            q = np.stack([p @ np.cross(n, a), p @ a], 1)
            q -= q.min(0)
            uv = q * min(5.5, (w - 4) / q[:, 0].max(), (h - 4) / q[:, 1].max()) + 2
        c = np.zeros(len(p), CORNER)
        c["p"] = p @ self.turn.T
        c["n"][:, :3] = np.rint(127 * (self.turn @ n))
        c["n"][:, 3] = np.rint(127 * open_ * np.clip(0.62 + 0.09 * p[:, 2], 0, 1))
        c["uv"] = np.rint((uv + (x, y)) / SHEET * 65535)
        k = np.arange(1, len(p) - 1)
        # Counter-clockwise from outside in left-handed axes: the cross product points inward.
        self.faces.append(np.stack([k * 0, k + 1, k], 1) + self.count)
        self.corners.append(c)
        self.count += len(p)

    def solid(self, rings, swatch, ends=None, open_=1.0, skip=()):
        """A convex shape between two rings of as many points."""
        a, b = (np.array(r, float) for r in rings)
        middle = np.concatenate([a, b]).mean(0)
        self.solids.append(np.concatenate([a, b]))
        for k in range(len(a)):
            if k not in skip:
                j = (k + 1) % len(a)
                self.polygon([a[k], a[j], b[j], b[k]], swatch, middle, open_)
        for name, ring in (("foot", a), ("head", b)):
            if name not in skip:
                self.polygon(ring, ends or swatch, middle, open_, planar=ends == "wheel")

    def beam(self, a, b, wide, deep, swatch="oak", side=(0, 1, 0), **kw):
        """A squared timber from `a` to `b`, `wide` along `side`. A pair gives the size at each end."""
        a, b, side = (np.array(v, float) for v in (a, b, side))
        way = (b - a) / np.linalg.norm(b - a)
        side = side - way * (side @ way)
        side /= np.linalg.norm(side)
        up = np.cross(way, side)
        wide, deep = (np.broadcast_to(v, 2) / 2 for v in (wide, deep))
        ring = lambda at, w, d: [at + side * w * i + up * d * j for i, j in ((-1, -1), (1, -1), (1, 1), (-1, 1))]
        self.solid([ring(a, wide[0], deep[0]), ring(b, wide[1], deep[1])], swatch, **kw)

    def rod(self, a, b, r, sides, swatch, ends=None, **kw):
        a, b = np.array(a, float), np.array(b, float)
        way = (b - a) / np.linalg.norm(b - a)
        u = np.cross(way, (0, 0, 1) if abs(way[2]) < 0.9 else (1, 0, 0))
        u /= np.linalg.norm(u)
        t = (np.arange(sides) + 0.5) * 2 * np.pi / sides
        r = np.broadcast_to(r, 2)
        ring = [at + s * (np.cos(t)[:, None] * u + np.sin(t)[:, None] * np.cross(way, u)) for at, s in zip((a, b), r)]
        self.solid(ring, swatch, ends, **kw)

    def wheels(self, xs, y, r, near, middle=0.0):
        for x in xs:
            for s in (-1, 1):
                # The inner side is hidden by the frame.
                self.rod((x, middle + s * (y - 1), r), (x, middle + s * y, r), r, 10 if near else 6, "iron", "wheel")
                if near:
                    self.rod((x, middle + s * (y - 0.2), r), (x, middle + s * (y + 0.2), r), 0.5, 6, "iron", skip=("foot",))

    def level(self):
        return np.concatenate(self.corners), np.concatenate(self.faces).astype("<u2"), self


def ladders(near):
    m = Model(24)
    # Two ladders lean back on their props. The left one stands higher.
    for x0, x1, foot, high, rungs in ((-4.5, -0.7, 2.6, 17.6, 6), (0.7, 4.0, 2.6, 15.2, 5)):
        top = -3.9 if x0 < 0 else -2.6
        at = lambda x, t: np.array((x, foot + t * (top - foot), 0.2 + t * (high - 0.2)))
        for x in (x0, x1):
            m.beam(at(x, 0), at(x, 1), 0.85, 0.85, "oak", side=(1, 0, 0))
        for k in range(rungs):
            t = (k + 1.0) / (rungs + 0.25)
            m.beam(at(x0, t), at(x1, t), 0.8 if not near else 0.62, 0.8 if not near else 0.62, "pale", skip=("foot", "head"))
        x = (x0 + x1) / 2 + (0.6 if x0 < 0 else 0)
        m.beam(at(x, 5 / 6.25 if x0 < 0 else 4 / 5.25), (x, -4.0, 0.2), 0.85, 0.85, "dark", side=(1, 0, 0))
        if near:
            for x in (x0, x1):
                for t in (0.3, 0.72, 0.95):
                    m.beam(at(x, t - 0.02), at(x, t + 0.02), 1.15, 1.15, "cord", side=(1, 0, 0))
    # A bar ties the two, and carries the wicker screen.
    m.beam((-4.9, 0.8, 5.2), (4.5, 0.8, 5.2), 0.8, 0.8, "oak")
    m.beam((-1.75, 3.3, 0.1), (-1.75, 2.7, 6.8), 4.6, 0.7, "wicker", side=(1, 0, 0))
    if near:
        for x in (-3.65, -1.75, 0.15):
            m.beam((x, 3.3, 0.05), (x, 2.7, 7.3), 0.5, 0.9, "oak", side=(1, 0, 0))
    return m.level()


# Which hides are ochre: the course, the side and its half. The rest are rust.
OCHRE = {(0, 0, 1), (0, 2, 0), (0, 3, 1), (1, 1, 0), (1, 2, 1), (1, 0, 0), (2, 3, 0), (2, 2, 0)}


def siege_tower(near):
    m = Model(20)
    foot, head, low, high = (-5.2, 4.2, 3.9), (-4.2, 3.0, 3.1), 2.2, 19.2
    ring = lambda t: [
        (a + t * (b - a), s * (foot[2] + t * (head[2] - foot[2])), low + t * (high - low))
        for a, b, s in ((foot[0], head[0], -1), (foot[1], head[1], -1), (foot[1], head[1], 1), (foot[0], head[0], 1))
    ]
    # Three courses of hides that change colour round every corner and up every side.
    steps = (0, 0.4, 0.7, 1)
    for k in range(3):
        a, b = np.array(ring(steps[k])), np.array(ring(steps[k + 1]))
        middle = np.concatenate([a, b]).mean(0)
        m.solids.append(np.concatenate([a, b]))
        for e in range(4):
            j, dark = (e + 1) % 4, e == 1 and k == 2
            cut = (0.36, 0.62, 0.45)[(k + e) % 3]
            ends = [[p[e], p[e] + cut * (p[j] - p[e]), p[j]] for p in (a, b)]
            for half in range(2):
                (p, q), (r, s) = ends[0][half : half + 2], ends[1][half : half + 2]
                skin = "dark" if dark else "ochre" if (k, e, half) in OCHRE else "rust"
                m.polygon([p, q, s, r], skin, middle, 0.55 if dark else 1)
    # The fighting deck and its breastwork.
    top = ring(1)
    m.polygon(top, "oak", np.array((0, 0, 0)))
    for s in (-1, 1):
        for x in ((-3.6, -0.6, 2.4) if near else (-3.4, 2.2)):
            m.beam((x, s * 2.9, 18.6), (x, s * 2.9, 22.4), 1.6 if near else 2.2, 0.7, "pale", side=(1, 0, 0))
        m.beam((-4.4, s * 3.0, 19.4), (3.3, s * 3.0, 19.4), 0.9, 1.1, "oak")
    m.beam((-4.0, -3.2, 20.2), (-4.0, 3.2, 20.2), 0.8, 2.6, "pale", side=(1, 0, 0))
    # The bridge, half raised, hinged under the dark door.
    m.beam((2.9, 0, 14.6), (7.2, 0, 20.6), 4.2, 0.8, "pale")
    m.beam((3.0, 0, 14.4), (4.0, 0, 14.4), 5.2, 1.0, "dark")
    for s in (-1, 1):
        m.beam((2.6, s * 2.4, 22.6), (7.0, s * 1.7, 20.5), 0.5, 0.5, "dark")
        m.beam((2.6, s * 2.6, 18.8), (2.6, s * 2.6, 23.86), 0.9, 0.9, "oak", side=(1, 0, 0))
    # The bed and its wheels.
    m.beam((-6.0, 0, 2.4), (5.2, 0, 2.4), 7.0, 1.2, "oak")
    m.wheels((-4.3, 3.5), 4.3, 2.1, near)
    if near:
        for x0, x1 in ((foot[0], head[0]), (foot[1], head[1])):
            for s in (-1, 1):
                m.beam((x0, s * foot[2], low), (x1, s * head[2], high + 0.4), 0.55, 0.55, "oak", side=(1, 0, 0))
        for k in range(3):
            p = np.array((3.6 + 1.2 * k, 0, 15.1 + 1.68 * k))
            m.beam(p - (0, 2.0, 0), p + (0, 2.0, 0), 0.5, 0.5, "dark", side=(1, 0, 0))
    return m.level()


def catapult(near):
    m = Model(16)
    # A low bed on broad wheels.
    for s in (-1, 1):
        m.beam((-6.4, s * 2.6, 2.9), (6.0, s * 2.6, 2.9), 1.3, 1.5, "oak")
        for x in (-1.9, 4.4):
            m.beam((x, s * 2.6, 3.3), (x, s * 2.6, 9.2), 1.2, 1.3, "oak", skip=("foot",))
        m.beam((-2.7, s * 2.6, 9.4), (5.2, s * 2.6, 9.4), 1.1, 1.2, "oak")
        m.beam((-5.8, s * 2.6, 3.2), (-2.0, s * 2.6, 8.2), 0.9, 0.9, "oak", skip=("foot", "head"))
    for x in (-5.6, 5.0):
        m.beam((x, -3.0, 2.9), (x, 3.0, 2.9), 1.2, 1.2, "oak", side=(1, 0, 0), skip=("foot", "head"))
    for x in (-1.9, 4.4):
        m.beam((x, -2.6, 9.4), (x, 2.6, 9.4), 1.1, 1.2, "oak", side=(1, 0, 0), skip=("foot", "head"))
    # Two springs of twisted rope, clear of each other from the side and from the end.
    for x, y in ((-0.1, 1.35), (2.7, -1.35)):
        m.rod((x, y, 3.6), (x, y, 10.6), 1.05, 8 if near else 5, "rope", "dark", skip=("foot",))
    m.beam((1.35, -3.0, 3.6), (1.35, 3.0, 3.6), 4.2, 0.9, "dark", side=(1, 0, 0), skip=("foot", "head"))
    # The arm, thrown up, and the pouch on its two cords.
    tip = np.array((-7.3, 0, 17.3))
    m.beam((1.9, 0, 6.4), tip, (1.7, 1.15), (1.7, 1.15), "pale")
    for s in (-1, 1):
        m.beam(tip, (-7.3 + 0.95 * s, 0, 11.9), 0.55 if near else 0.82, 0.45 if near else 0.82, "cord", skip=("foot", "head"))
    pouch = lambda r, d, z: [(-7.3 + i * r, j * d, z) for i, j in ((-1, -1), (1, -1), (1, 1), (-1, 1))]
    m.solid([pouch(0.65, 0.5, 10.1), pouch(1.3, 0.62, 12.1)], "dark")
    m.wheels((-4.7, 3.9), 3.85, 2.2, near, 0.1)
    if near:
        # Iron at the joints, a windlass behind and its spokes.
        for x in (-1.9, 4.4):
            for s in (-1, 1):
                m.beam((x - 0.8, s * 2.6, 9.4), (x + 0.8, s * 2.6, 9.4), 1.6, 1.7, "iron")
        m.rod((5.7, -2.6, 4.6), (5.7, 2.6, 4.6), 0.55, 6, "dark")
        for s in (-1, 1):
            m.beam((5.6, s * 2.7, 3.2), (5.6, s * 2.7, 5.2), 0.8, 0.5, "oak", side=(1, 0, 0))
        way = (tip - (1.9, 0, 6.4)) / np.linalg.norm(tip - (1.9, 0, 6.4))
        for t in (4.4, 9.6):
            p = np.array((1.9, 0, 6.4)) + way * t
            m.beam(p - way * 0.35, p + way * 0.35, 1.75, 1.75, "iron")
    return m.level()


def trebuchet(near):
    m = Model(16)
    axle = 13.6
    for s in (-1, 1):
        m.beam((-5.3, s * 2.9, 1.7), (6.6, s * 2.9, 1.7), 1.0, 1.1, "oak")
        for x in (-4.2, 3.0):
            m.beam((x, s * 2.9, 1.9), (-0.5 + 0.06 * x, s * 1.6, axle + 0.7), 1.0, 1.05, "oak", skip=("foot",))
        m.beam((-2.7, s * 2.5, 6.0), (1.6, s * 2.5, 6.0), 0.8, 0.8, "oak", skip=("foot", "head"))
    for x in (-4.6, 5.9):
        m.beam((x, -3.0, 1.7), (x, 3.0, 1.7), 1.0, 1.0, "oak", side=(1, 0, 0), skip=("foot", "head"))
    m.beam((-0.5, -2.4, axle), (-0.5, 2.4, axle), 1.1, 1.1, "iron", side=(1, 0, 0))
    # One long thin arm. The dark weight hangs from its short end, beyond the frame.
    tip, butt = np.array((-7.3, 0, 23.5)), np.array((5.6, 0, 8.4))
    m.beam(butt, (-0.5, 0, axle), 1.4, (1.5, 1.35), "pale", skip=("head",))
    m.beam((-0.5, 0, axle), tip, (1.35, 0.95), (1.35, 0.95), "pale", skip=("foot",))
    box = lambda x, y, z: [(5.6 + i * x, j * y, z) for i, j in ((-1, -1), (1, -1), (1, 1), (-1, 1))]
    m.solid([box(1.45, 1.7, 4.2), box(1.65, 1.9, 8.6)], "dark")
    # The sling hangs long and narrow, and ends in its own small pouch.
    for s in (-1, 1):
        m.beam(tip, (-7.45 + 0.72 * s, 0, 11.2), 0.5 if near else 0.82, 0.4 if near else 0.82, "cord", skip=("foot", "head"))
    m.beam((-8.35, 0, 10.6), (-6.55, 0, 10.6), 0.8, 1.4, "dark")
    m.wheels((-4.0, 5.3), 3.8, 1.55, near, -0.1)
    if near:
        for z in (5.4, 7.4):
            m.solid([box(1.68, 1.95, z), box(1.72, 1.98, z + 0.5)], "iron")
        way = (tip - (-0.5, 0, axle)) / np.linalg.norm(tip - (-0.5, 0, axle))
        for t in (2.2, 5.0, 7.8):
            p = np.array((-0.5, 0, axle)) + way * t
            m.beam(p - way * 0.3, p + way * 0.3, 1.45, 1.45, "iron")
        for s in (-1, 1):
            m.beam((-4.0, s * 2.9, 2.1), (1.0, s * 2.3, 7.6), 0.5, 0.5, "oak", skip=("foot", "head"))
        m.rod((-3.6, -2.7, 3.0), (-3.6, 2.7, 3.0), 0.6, 6, "dark")
    return m.level()


# ---- checks ----


def outline(points):
    """The convex outline, as unit directions and how far it reaches in each."""
    a = np.radians(np.arange(0, 360, 1.0))
    ways = np.stack([np.cos(a), np.sin(a)], 1)
    return (points[:, :2] @ ways.T).max(0)


def apart(a, b):
    """Whether a gap parts two convex sets of corners, by the directions of their edges."""
    if (a.min(0) > b.max(0) + 1e-3).any() or (b.min(0) > a.max(0) + 1e-3).any():
        return True

    def ways(p):
        d = p[:, None] - p[None]
        d = d.reshape(-1, 3)
        d = d[np.linalg.norm(d, axis=1) > 1e-6]
        d /= np.linalg.norm(d, axis=1, keepdims=True)
        return np.unique(np.round(np.where(d[:, :1] < 0, -d, d), 5), axis=0)

    u, v = ways(a), ways(b)
    n = np.concatenate([np.cross(u[:, None], v[None]).reshape(-1, 3), u, v, a[None].mean(1) - b[None].mean(1)])
    n = n[np.linalg.norm(n, axis=1) > 1e-6]
    n = np.unique(np.round(n / np.linalg.norm(n, axis=1, keepdims=True), 4), axis=0)
    p, q = a @ n.T, b @ n.T
    return bool(((p.min(0) > q.max(0) + 1e-3) | (q.min(0) > p.max(0) + 1e-3)).any())


def whole(solids, name):
    """Every part touches another, and all hang together."""
    joined, rest = [solids[0]], list(solids[1:])
    while rest:
        k = next((k for k, s in enumerate(rest) if not all(apart(s, j) for j in joined)), None)
        assert k is not None, f"{name}: {len(rest)} parts hang loose, one at {rest[0].mean(0)}"
        joined.append(rest.pop(k))


def main():
    manifest = json.loads(source("manifest.json"))
    corners = np.frombuffer(source("mesh.v"), CORNER)
    indices = np.frombuffer(source("mesh.i"), "<u2")
    models = manifest["models"]

    def old(name, k):
        level = models[name]["levels"][k]
        a, n = level["corners"]
        b, m = level["indices"]
        return corners[a : a + n], indices[b : b + m].reshape(-1, 3)

    # The Bombard's own texels, with a texel round them.
    barrel = np.zeros((SHEET, SHEET), bool)
    for v, f in (old("bombard", 0), old("bombard", 1)):
        uv = v["uv"][f] / 65535 * SHEET
        low, high = np.floor(uv.min(1) - 1).astype(int), np.ceil(uv.max(1) + 1).astype(int)
        for (x, y), (z, w) in zip(low.clip(0), high):
            barrel[y:w, x:z] = True
    sheet = paint(barrel)
    for x, y, w, h in SWATCH.values():
        assert not barrel[y - 2 : y + h + 2, x - 2 : x + w + 2].any(), "a swatch lies on the Bombard's paint"

    out = {"mesh.v": bytearray(), "mesh.i": bytearray()}
    build = {"ladders": ladders, "siege-tower": siege_tower, "catapult": catapult, "trebuchet": trebuchet}
    for name, model in models.items():
        kept = [old(name, k)[0]["p"].copy() for k in (0, 1)]
        reach = np.min([outline(p) for p in kept], 0)
        low = np.min([outline(p[p[:, 2] < 3.2]) for p in kept], 0)
        points = []
        for k, level in enumerate(model["levels"]):
            v, f = old(name, k)
            if name in build:
                v, f, made = build[name](k == 0)
                p = v["p"].astype(float)
                over, under = (outline(p) - reach).max(), (outline(p[p[:, 2] < 3.2]) - low).max()
                assert over < 0.01, f"{name} {k} grows {over:.2f} in plan, at {(outline(p) - reach).argmax()} degrees"
                assert under < 0.01, f"{name} {k} grows {under:.2f} near the ground, at {(outline(p[p[:, 2] < 3.2]) - low).argmax()} degrees"
                assert p[:, 2].min() >= -1e-6 and p[:, 2].max() <= LIMITS["high"][name], f"{name}: {p[:, 2].max()} high"
                whole(made.solids, name)
            p = v["p"]
            side = np.cross(p[f[:, 1]] - p[f[:, 0]], p[f[:, 2]] - p[f[:, 0]])
            assert (np.einsum("ij,ij->i", side, v["n"][f[:, 0], :3].astype(float)) < 0).all(), f"{name}: winding"
            assert len(f) <= LIMITS["triangles"][k], f"{name} {k}: {len(f)} triangles"
            print(f"{name} {'near' if k == 0 else 'far'}: {len(f)} triangles, {p[:, 2].max():.1f} high")
            level["corners"] = [len(out["mesh.v"]) // CORNER.itemsize, len(v)]
            level["indices"] = [len(out["mesh.i"]) // 2, f.size]
            out["mesh.v"] += v.tobytes()
            out["mesh.i"] += f.astype("<u2").tobytes()
            points.append(p)
        points = np.concatenate(points)
        model["radius"] = round(float(np.hypot(points[:, 0], points[:, 1]).max()) + 5e-4, 3)
        model["high"] = round(float(points[:, 2].max()) + 5e-4, 3)
    picture = io.BytesIO()
    Image.fromarray(sheet).save(picture, "WEBP", lossless=True, quality=100, method=6)
    out["paint.webp"] = picture.getvalue()
    for name, data in out.items():
        (PACK / name).write_bytes(data)
        manifest["sha256"][name] = hashlib.sha256(data).hexdigest()
    (PACK / "manifest.json").write_text(json.dumps(manifest, sort_keys=True) + "\n")
    size = sum(f.stat().st_size for f in PACK.iterdir())
    assert size <= LIMITS["bytes"], size
    print(f"{size} bytes")


if __name__ == "__main__":
    main()
