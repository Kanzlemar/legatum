"""Rebuild the siege gear pack. Run from the repository root with Python, NumPy and Pillow.

The first builder of this pack is not in the repository. All five models and the paint are made here. The first pack is
read from a pinned commit for its outlines, which no model may outgrow, and for the rest of its manifest.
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
# Swatches on the sheet: left, top, width, height.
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
    "bronze": (132, 330, 38, 84),
    "gilt": (176, 330, 38, 40),
    "bore": (176, 376, 38, 38),
    "stone": (132, 420, 38, 38),
}


def source(name):
    return subprocess.check_output(["git", "show", f"{SOURCE}:{PACK}/{name}"])


# ---- paint ----


def paint():
    """One plain brown sheet with the swatches on it."""
    sheet = np.full((SHEET, SHEET, 3), (96, 68, 44), float)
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
    grain("bronze", (98, 96, 66), 0.05, 0.03)
    grain("gilt", (232, 188, 104), 0.03, 0.03)
    grain("bore", (14, 13, 12), 0.05, 0.0)
    grain("stone", (196, 190, 176), 0.05, 0.0)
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
    thick = 0.7 if near else 0.95

    def ladder(foot, head, across, wide, rungs):
        """Two rails from `foot` to `head`, `wide` apart along `across`, and rungs with open ground between."""
        foot, head, half = np.array(foot, float), np.array(head, float), np.array(across, float) * wide / 2
        for s in (-1, 1):
            m.beam(foot + s * half, head + s * half, thick, thick, "pale", side=across)
        for k in range(rungs):
            at = foot + (k + 0.8) / (rungs + 0.1) * (head - foot)
            m.beam(at - half, at + half, thick * 0.9, thick * 0.9, "pale", side=(0, 0, 1), skip=("foot", "head"))

    # Two ladders lashed at right angles, so that one shows its face from any side.
    ladder((-1.6, 3.05, 0.5), (-1.6, -3.3, 17.4), (1, 0, 0), 4.6, 5)
    ladder((3.85, -1.4, 0.5), (0.2, -1.4, 13.6), (0, 1, 0), 4.2, 4)
    # The low wicker screen.
    m.beam((-1.6, 3.15, 0.1), (-1.6, 2.65, 3.4), 5.3, 0.8, "wicker", side=(1, 0, 0))
    return m.level()


def siege_tower(near):
    m = Model(20)
    box = lambda x0, x1, y, z: [(x0, -y, z), (x1, -y, z), (x1, y, z), (x0, y, z)]
    # A slender body of rust hides, with one broad ochre course.
    m.solid([box(-4.25, 3.25, 3.25, 3.9), box(-3.9, 2.9, 2.9, 8.6)], "rust", skip=("head",))
    m.solid([box(-3.9, 2.9, 2.9, 8.6), box(-3.6, 2.6, 2.6, 13.4)], "ochre", skip=("foot", "head"))
    m.solid([box(-3.6, 2.6, 2.6, 13.4), box(-3.4, 2.4, 2.4, 18.4)], "rust", skip=("foot", "head"))
    # A pale fighting deck, wider than the body, with a merlon on every corner and dark between.
    m.solid([box(-4.5, 3.5, 3.6, 18.2), box(-4.6, 3.6, 3.7, 20.2)], "pale", "dark")
    for x in (-3.75, 2.75):
        for y in (-2.85, 2.85):
            m.solid([[(x + i * 0.85, y + j * 0.85, z) for i, j in ((-1, -1), (1, -1), (1, 1), (-1, 1))] for z in (20.0, 23.0)], "pale")
    # Dark arrow slits on the long sides and the door over the bridge.
    for s in (-1, 1):
        m.solid([[(x, s * y, z) for x, y in ((-1.2, 2.2), (0.2, 2.2), (0.2, 2.95), (-1.2, 2.95))] for z in (13.8, 17.2)], "dark")
    m.solid([box(2.0, 2.85, 1.6, 13.4), box(2.0, 2.75, 1.6, 17.9)], "dark")
    # The bridge, half raised.
    m.beam((2.7, 0, 12.6), (7.15, 0, 17.6), 4.0, 0.9, "pale")
    # A dark bed on the wheels, high enough for the foot of a town's Walls to pass below it.
    m.beam((-5.4, 0, 3.9), (4.6, 0, 3.9), 6.4, 0.9, "dark")
    m.wheels((-3.9, 3.0), 4.1, 2.0, near)
    if near:
        for s in (-1, 1):
            m.beam((2.3, s * 2.3, 20.4), (6.9, s * 1.6, 17.5), 0.45, 0.45, "cord")
            for x0, x1 in ((-4.2, -3.4), (3.2, 2.4)):
                m.beam((x0, s * 3.2, 4.0), (x1, s * 2.4, 18.4), 0.5, 0.5, "oak", side=(1, 0, 0))
        for k in range(3):
            p = np.array((3.6 + 1.2 * k, 0, 13.2 + 1.33 * k))
            m.beam(p - (0, 1.9, 0), p + (0, 1.9, 0), 0.5, 0.5, "dark", side=(1, 0, 0))
    return m.level()


def catapult(near):
    m = Model(16)
    # A low dark bed, open in the middle.
    for s in (-1, 1):
        m.beam((-5.6, s * 2.7, 3.7), (5.8, s * 2.7, 3.7), 1.2, 1.1, "dark")
        m.beam((2.6, s * 2.7, 3.7), (2.6, s * 2.7, 9.4), 1.3, 1.5, "oak", skip=("foot",))
        m.beam((5.4, s * 2.7, 3.8), (3.0, s * 2.7, 8.0), 1.0, 1.0, "oak", skip=("foot", "head"))
        # A fat spring of pale rope on each side of the arm.
        m.rod((1.7, s * 1.45, 3.7), (1.7, s * 1.45, 8.8), 0.95, 8 if near else 6, "rope", "dark", skip=("foot",))
    for x in (-5.0, 5.2):
        m.beam((x, -2.8, 3.7), (x, 2.8, 3.7), 1.2, 1.1, "dark", side=(1, 0, 0), skip=("foot", "head"))
    m.beam((2.0, -2.8, 3.8), (2.0, 2.8, 3.8), 2.6, 1.0, "dark", side=(1, 0, 0), skip=("foot", "head"))
    # The padded bar that stops the arm.
    m.beam((2.6, -3.4, 9.6), (2.6, 3.4, 9.6), 1.7, 1.7, "pale", side=(1, 0, 0))
    # A short thick arm and, hanging from it, a pouch that holds a pale round stone.
    tip = np.array((-6.6, 0, 16.4))
    m.beam((2.0, 0, 5.2), tip, (1.9, 1.5), (1.9, 1.5), "pale")
    for s in (-1, 1):
        m.beam(tip, (-6.75 + 1.15 * s, 0, 12.2), 0.6 if near else 0.82, 0.6 if near else 0.82, "cord", skip=("foot", "head"))
    cup = lambda r, d, z: [(-6.75 + i * r, j * d, z) for i, j in ((-1, -1), (1, -1), (1, 1), (-1, 1))]
    m.solid([cup(0.8, 0.5, 9.8), cup(1.55, 0.8, 12.0)], "dark")
    m.rod((-6.75, 0, 11.4), (-6.75, 0, 13.2), (1.15, 0.7), 6, "stone")
    m.wheels((-4.3, 4.3), 3.9, 1.9, near, 0.1)
    if near:
        for s in (-1, 1):
            m.beam((2.6, s * 2.7, 8.2), (2.6, s * 2.7, 8.9), 1.6, 1.8, "iron", side=(1, 0, 0))
        way = (tip - (2.0, 0, 5.2)) / np.linalg.norm(tip - (2.0, 0, 5.2))
        for t in (6.6, 12.0):
            p = np.array((2.0, 0, 5.2)) + way * t
            m.beam(p - way * 0.35, p + way * 0.35, 2.0, 2.0, "iron")
    return m.level()


def trebuchet(near):
    m = Model(16)
    axle = 14.6
    # Two dark trestles, wide open below.
    for s in (-1, 1):
        m.beam((-5.2, s * 2.8, 1.5), (5.6, s * 2.8, 1.5), 1.0, 1.1, "dark")
        for x in (-4.4, 3.2):
            m.beam((x, s * 2.8, 1.7), (-0.6 + 0.08 * x, s * 1.5, axle + 0.6), 1.05, 1.1, "oak", skip=("foot",))
    for x in (-4.7, 5.0):
        m.beam((x, -2.9, 1.5), (x, 2.9, 1.5), 1.0, 1.0, "dark", side=(1, 0, 0), skip=("foot", "head"))
    m.beam((-0.6, -2.3, axle), (-0.6, 2.3, axle), 1.2, 1.2, "iron", side=(1, 0, 0))
    # One long pale arm and the great dark box on its short end.
    tip, butt = np.array((-7.4, 0, 23.3)), np.array((4.9, 0, 8.6))
    m.beam(butt, (-0.6, 0, axle), 1.7, 1.7, "pale", skip=("head",))
    m.beam((-0.6, 0, axle), tip, (1.7, 1.15), (1.7, 1.15), "pale", skip=("foot",))
    box = lambda x, y, z: [(5.3 + i * x, j * y, z) for i, j in ((-1, -1), (1, -1), (1, 1), (-1, 1))]
    m.solid([box(1.7, 2.1, 4.0), box(1.9, 2.3, 9.0)], "iron")
    # The long sling, with its own stone.
    for s in (-1, 1):
        m.beam(tip, (-7.4 + 0.65 * s, 0, 10.6), 0.5 if near else 0.82, 0.5 if near else 0.82, "cord", skip=("foot", "head"))
    m.rod((-7.4, 0, 9.2), (-7.4, 0, 11.2), (0.9, 1.15), 6, "stone")
    m.wheels((-3.9, 4.4), 3.7, 1.3, near, -0.1)
    if near:
        for s in (-1, 1):
            m.beam((-2.9, s * 2.45, 6.0), (1.9, s * 2.45, 6.0), 0.6, 0.6, "oak", skip=("foot", "head"))
        for z in (5.2, 7.4):
            m.solid([box(1.86, 2.26, z), box(1.94, 2.32, z + 0.5)], "dark")
        way = (tip - (-0.6, 0, axle)) / np.linalg.norm(tip - (-0.6, 0, axle))
        for t in (2.4, 5.4, 8.4):
            p = np.array((-0.6, 0, axle)) + way * t
            m.beam(p - way * 0.3, p + way * 0.3, 1.7, 1.7, "iron")
    return m.level()


def bombard(near):
    # Turned further than the first one, so that the mouth shows from the player's side.
    m = Model(28)
    sides = 12 if near else 8
    way = np.array((13.0, 0, 3.2)) / np.linalg.norm((13.0, 0, 3.2))
    along = lambda t: np.array((-6.2, 0, 5.4)) + way * t
    # A narrow chamber, a wide barrel and a flared mouth, all bronze, with gilt at each step.
    m.rod(along(-1.0), along(0.4), 0.9, 6, "gilt")
    m.rod(along(0), along(5.0), 2.2, sides, "bronze")
    m.rod(along(4.4), along(12.4), (2.9, 2.7), sides, "bronze")
    m.rod(along(4.4), along(5.4), 3.15, sides, "gilt")
    m.rod(along(11.6), along(13.1), (2.85, 3.3), sides, "gilt")
    m.rod(along(12.7), along(13.2), 2.35, sides, "bore", skip=("foot",))
    # A low dark bed that leaves the barrel clear.
    for s in (-1, 1):
        m.beam((-5.6, s * 1.9, 2.4), (3.4, s * 1.9, 2.9), 1.3, 2.0, "dark")
    m.beam((-4.4, 0, 3.0), (-2.8, 0, 3.0), 4.6, 2.4, "dark")
    m.beam((1.0, 0, 3.3), (2.8, 0, 3.3), 4.6, 3.2, "dark")
    m.wheels((-4.0, 2.2), 3.3, 1.6, near)
    if near:
        m.rod(along(8.0), along(8.6), 2.8, sides, "gilt")
        for s in (-1, 1):
            m.rod(along(6.6), along(6.6) + (0, s * 3.4, 0), 0.6, 6, "bronze", skip=("foot",))
            m.beam((-1.2, s * 1.9, 2.7), (-0.6, s * 1.9, 2.7), 1.5, 2.2, "iron")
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

    sheet = paint()
    out = {"mesh.v": bytearray(), "mesh.i": bytearray()}
    build = {"ladders": ladders, "siege-tower": siege_tower, "catapult": catapult, "trebuchet": trebuchet, "bombard": bombard}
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
