"""Add the waterworks building sites to the shared pack of wonders being built.

    python3 tools/art/waterworks/build.py            write assets/tabletop/landmark-site
    python3 tools/art/waterworks/build.py --verify   check the shipped files against a fresh build

Run from the repository root with Python and NumPy. The generator of the older sites is not in the repository, so
their part of the pack is read from Git at SOURCE and kept byte for byte. The new models follow it and take their
stone, timber and earth from the paint that is already there. No network is used.

A site is laid out along the channel: `t` runs along it from west-north-west to east-south-east, `n` across it,
away from the place where a unit stands, and `z` up. The hex's middle is at 0, 0.
"""

import hashlib
import json
from pathlib import Path
import subprocess
import sys

import numpy as np

SOURCE = "db42803e11116f4ed74a2ba2ae29102f2fbd2680"
PACK = Path("assets/tabletop/landmark-site")
CORNER = np.dtype([("p", "<f4", 3), ("n", "i1", 4), ("uv", "<u2", 2), ("extra", "u1", 4)])
SHEET = np.array([2048, 1024])
ANGLE = np.radians(20)
ALONG = np.array([np.cos(ANGLE), np.sin(ANGLE), 0])
ACROSS = np.array([np.sin(ANGLE), -np.cos(ANGLE), 0])
FRAME = np.array([ALONG, ACROSS, [0, 0, 1]])
REACH = 27.6  # as far from the middle as the other sites go
UNIT = np.array([0, 11.9])
CLEAR = 13.8  # nothing over 1.0 stands nearer to a unit than this
LOW = 0.12  # the lowest anything goes, just over the land
DENSITY = 7.6  # texels a unit, as on the older sites

# Clean patches of the sheet, in texels: left, top, right, bottom.
PLANKS = (642, 169, 790, 221)
WARM = (804, 184, 886, 292)
DARK = (1080, 50, 1300, 92)
STONE = (801, 308, 873, 504)
PALE = (1088, 162, 1142, 263)
SAND = (97, 379, 187, 437)
CLAY = (163, 174, 201, 196)
LOAM = (8, 123, 280, 127)


def span(a, b, k):
    return a + (b - a) * k


def heights(tris, at):
    """How high the ground lies under each point, over all its triangles. Nothing there is -1."""
    a, b, c = tris[:, None, 0], tris[:, None, 1], tris[:, None, 2]
    area = (b[..., 0] - a[..., 0]) * (c[..., 1] - a[..., 1]) - (b[..., 1] - a[..., 1]) * (c[..., 0] - a[..., 0])
    area = np.where(np.abs(area) < 1e-9, np.inf, area)
    x, y = at[None, :, 0] - a[..., 0], at[None, :, 1] - a[..., 1]
    v = (x * (c[..., 1] - a[..., 1]) - y * (c[..., 0] - a[..., 0])) / area
    w = ((b[..., 0] - a[..., 0]) * y - (b[..., 1] - a[..., 1]) * x) / area
    z = a[..., 2] + v * (b[..., 2] - a[..., 2]) + w * (c[..., 2] - a[..., 2])
    inside = (v >= -1e-6) & (w >= -1e-6) & (v + w <= 1 + 1e-6) & np.isfinite(area)
    return np.where(inside, z, -1).max(0)


def wave(x, size):
    """Back and forth over a patch, so that a long side never shows a join."""
    return size - np.abs(np.mod(x, 2 * size) - size)


class Model:
    def __init__(self, near):
        self.near, self.corners, self.faces, self.count = near, [], [], 0
        self.ground = 0  # the first faces, which everything else stands on
        self.parts = []  # what `contacts` checks: a name, its corners, what must rest on something, what must touch

    def lies(self, t, n):
        """How high the ground of this level of detail lies at some points."""
        p, faces = np.concatenate(self.corners)["p"].astype(float) @ FRAME.T, np.concatenate(self.faces)[: self.ground]
        at = np.stack(np.broadcast_arrays(np.asarray(t, float), np.asarray(n, float)), -1).reshape(-1, 2)
        return heights(p[faces], at)

    def under(self, t, n, wide=0.5, sink=0.15):
        """A little below the lowest ground under something this wide."""
        k = np.array([-0.5, 0, 0.5]) * wide
        return self.lies(*[g.ravel() for g in np.meshgrid(t + k, n + k)]).min() - sink

    def part(self, name, start, rests, touches=()):
        self.parts.append((name, slice(start, self.count), rests, touches))

    def add(self, p, normal, uv, faces, open_=1.0, land=0.0):
        """`p` along, across and up. `faces` wind either way: they are turned to agree with `normal`."""
        p = np.asarray(p, float).reshape(-1, 3) @ FRAME
        normal = np.broadcast_to(np.asarray(normal, float), p.shape) @ FRAME
        faces = np.asarray(faces).reshape(-1, 3)
        side = np.cross(p[faces[:, 1]] - p[faces[:, 0]], p[faces[:, 2]] - p[faces[:, 0]])
        faces = faces[np.linalg.norm(side, axis=1) > 1e-6]
        side = np.cross(p[faces[:, 1]] - p[faces[:, 0]], p[faces[:, 2]] - p[faces[:, 0]])
        # The pack's front faces are clockwise.
        wrong = (side * normal[faces].sum(1)).sum(1) > 0
        faces[wrong] = faces[wrong][:, ::-1]
        c = np.zeros(len(p), CORNER)
        c["p"] = np.round(p, 3)
        unit = normal / np.linalg.norm(normal, axis=1, keepdims=True)
        c["n"][:, :3] = np.rint(127 * np.round(unit, 5))
        c["n"][:, 3] = np.rint(127 * np.broadcast_to(open_, len(p)))
        c["uv"] = np.rint(np.round(np.asarray(uv, float).reshape(-1, 2) / SHEET, 6) * 65535)
        # The land shows through where the paint is clear, and at the foot of a bank.
        c["extra"][:, 2] = np.rint(255 * np.broadcast_to(land, len(p)))
        c["extra"][:, 3] = 255
        self.corners.append(c)
        self.faces.append(faces + self.count)
        self.count += len(p)

    def quad(self, p, outward, patch, size, turn=False, open_=1.0, shift=0):
        """Four corners in order round the side. `size` is its width and height, which the paint keeps."""
        l, t, r, b = patch
        w, h = np.minimum(np.array(size[::-1] if turn else size) * DENSITY, (r - l, b - t))
        x = l + (shift * 13.7) % max(r - l - w, 1e-6)
        y = t + (shift * 7.3) % max(b - t - h, 1e-6)
        uv = [(x, y + h), (x + w, y + h), (x + w, y), (x, y)]
        self.add(p, outward, uv[1:] + uv[:1] if turn else uv, [(0, 1, 2), (0, 2, 3)], open_)

    def solid(self, low, high, patch, shift=0, foot=0.75, turn=False, bottom=False, by="low", name="block"):
        """Between two four-cornered faces, given in the same order: a block, a battered wall or a beam. `by` is what
        holds it up: all of its low end, "most" of it, both "ends", or "any" place on it. "tip" is "low", and its high
        end must also touch something. Both ends of a "rope" must."""
        start = self.count
        low, high = np.array(low, float), np.array(high, float)
        middle = (low.mean(0) + high.mean(0)) / 2
        far = lambda a, b: np.linalg.norm(a - b)
        sides = [([low[i], low[j], high[j], high[i]], [foot, foot, 1, 1]) for i, j in [(0, 1), (1, 2), (2, 3), (3, 0)]]
        sides.append((list(high), 1))
        if bottom:
            sides.append((list(low), foot))
        for k, (s, light) in enumerate(sides):
            s = np.array(s)
            normal = np.cross(s[2] - s[0], s[3] - s[1])
            if np.linalg.norm(normal) < 1e-6:
                continue
            normal *= np.sign(normal @ (s.mean(0) - middle))
            size = (max(far(s[0], s[1]), far(s[2], s[3])), max(far(s[1], s[2]), far(s[0], s[3])))
            self.quad(s, normal, patch, size, turn, light, shift + k)
        ends = [[start + 4 * i + j for i in range(4)] for j in (0, 3)]
        rests = {"low": [(ends[0], 1)], "tip": [(ends[0], 1)], "most": [(ends[0], 0.6)], "ends": [(e, 0) for e in ends]}
        self.part(name, start, rests.get(by, [(None, 0)]), {"tip": ends[1:], "rope": ends}.get(by, []))

    def block(self, t, n, z, patch, batter=(0, 0), shift=0, foot=0.75, by="low", bottom=False, name="block"):
        """A box over three ranges. Its two long sides may lean in by `batter`, near and far."""
        ring = lambda a, b, h: [(t[0], a, h), (t[1], a, h), (t[1], b, h), (t[0], b, h)]
        self.solid(ring(*n, z[0]), ring(n[0] + batter[0], n[1] - batter[1], z[1]), patch, shift, foot, bottom=bottom, by=by, name=name)

    def beam(self, a, b, wide, patch=DARK, high=None, shift=0, bottom=False, by="ends"):
        a, b = np.array(a, float), np.array(b, float)
        way = (b - a) / np.linalg.norm(b - a)
        side = np.cross(way, (0, 0, 1) if abs(way[2]) < 0.9 else (1, 0, 0))
        side *= wide / 2 / np.linalg.norm(side)
        up = np.cross(side, way)
        up *= (high or wide) / 2 / np.linalg.norm(up)
        ring = lambda c: [c - side - up, c + side - up, c + side + up, c - side + up]
        self.solid(ring(a), ring(b), patch, shift, 1, bottom=bottom, by=by, name="rope" if by == "rope" else "beam")

    def post(self, t, n, top, wide, patch=DARK):
        """Upright, its foot in the ground."""
        self.beam((t, n, self.under(t, n, wide)), (t, n, top), wide, patch, by="low")

    def plank_run(self, foot, toward, wide, earth=False):
        """A board from the floor of the cut to the lip of a bank, and a little past it. It lies on the ground at its
        foot and at the first place that stops it as it comes down. With `earth` it lies on a ramp of earth."""
        foot, toward = np.array(foot, float), np.array(toward, float)
        long = np.linalg.norm(toward - foot)
        way = (toward - foot) / long
        side = np.array([-way[1], way[0]]) * wide / 2
        far = np.linspace(0, long, 121)
        lies = np.max([self.lies(*(foot + far[:, None] * way + k * side).T) for k in (-1, -0.5, 0, 0.5, 1)], 0)
        start = lies[0]
        rise = (lies[12:] - start) / far[12:]
        lip = 12 + rise.argmax()
        end = min(far[lip] + 1.2, long)
        line = lambda d: (*(foot + d * way), start + rise.max() * d + 0.03)
        name = self.count
        self.beam(line(0), line(end), wide, WARM, 0.3, bottom=True)
        # Its foot rests, and so does its underside at the lip.
        self.parts.pop()
        self.part("plank run", name, [([name + 4 * i for i in range(4)], 0), ("lip", 0)])
        if earth:
            ring = [(d, k) for d, k in ((0.3, -1), (far[lip], -1), (far[lip], 1), (0.3, 1))]
            top = [np.array(line(d)) + (*(k * 0.96 * side), -0.1) for d, k in ring]
            self.solid([(p[0], p[1], LOW) for p in top], top, CLAY)

    def heap(self, foot, radius, high, patch, sides=8, land=0.8, seed=0):
        """Loose earth, tipped out. With no height given, its foot follows the ground."""
        a = np.arange(sides) * 2 * np.pi / sides
        lump = 1 + 0.16 * np.sin(3 * a + seed) + 0.08 * np.sin(5 * a + 2 * seed)
        rings = [(1, 0), (0.55, 0.62)] if land else [(1, 0)]
        x, y = foot[0] + radius * lump * np.cos(a), foot[1] + radius * lump * np.sin(a)
        if foot[2] is None:
            # Each corner lies as low as the ground along both edges that meet there, so no edge bridges a dip.
            k = np.linspace(0, 1, 25)[:, None]
            along = self.lies(span(x, np.roll(x, -1), k), span(y, np.roll(y, -1), k)).reshape(25, sides).min(0)
            base = np.maximum(np.minimum(along, np.roll(along, 1)) - 0.05, LOW)
        else:
            base = foot[2]
        top = foot[2] if foot[2] is not None else self.lies(*foot[:2])[0]
        p = [np.stack([span(foot[0], x, r), span(foot[1], y, r), span(0 * a + base, top + high, h)], 1) for r, h in rings]
        p = np.concatenate([*p, [[foot[0], foot[1], top + high]]])
        n = np.concatenate([*(np.stack([np.cos(a), np.sin(a), 0 * a + radius / max(high, 0.1) * 0.8], 1) for _ in rings), [[0, 0, 1]]])
        l, t, r, b = patch
        uv = np.clip(np.array([(l + r) / 2, (t + b) / 2]) + (p[:, :2] - foot[:2]) * DENSITY * 0.7, (l, t), (r, b))
        i = np.arange(sides)
        j = (i + 1) % sides
        faces = [np.stack([i + sides * (len(rings) - 1), j + sides * (len(rings) - 1), 0 * i + len(p) - 1], 1)]
        if len(rings) == 2:
            faces += [np.stack([i, j, j + sides], 1), np.stack([i, j + sides, i + sides], 1)]
        shade = np.zeros(len(p))
        shade[:sides] = land
        start = self.count
        self.add(p, n, uv, np.concatenate(faces), 1, shade)
        self.part("heap", start, [(list(range(start, start + sides)), 0 if not land else 1)])

    def wheel(self, middle, radius, wide, patch):
        """Upright, along the channel, with its foot on the ground."""
        sides = 12 if self.near and radius > 2 else 8 if self.near else 6
        # A corner points straight down, so that it touches.
        a = np.arange(sides) * 2 * np.pi / sides - np.pi / 2
        start = self.count
        l, t, r, b = patch
        reach = min((r - l) / 2, (b - t) / 2, radius * DENSITY)
        uv = np.stack([(l + r) / 2 + reach * np.cos(a), (t + b) / 2 + reach * np.sin(a)], 1)
        rim = np.array(middle, float) + np.stack([radius * np.cos(a), 0 * a, radius * np.sin(a)], 1)
        for out in (-wide / 2, wide / 2):
            self.add(rim + (0, out, 0), (0, out, 0), uv, [(0, i, i + 1) for i in range(1, sides - 1)])
        i = np.arange(sides)
        j = (i + 1) % sides
        p = np.concatenate([rim - (0, wide / 2, 0), rim + (0, wide / 2, 0)])
        n = np.tile(np.stack([np.cos(a), 0 * a, np.sin(a)], 1), (2, 1))
        self.add(p, n, np.tile(uv, (2, 1)), np.concatenate([np.stack([i, j, j + sides], 1), np.stack([i, j + sides, i + sides], 1)]))
        self.part("wheel", start, [([start, start + sides], 1)])

    def level(self):
        corners, faces = np.concatenate(self.corners), np.concatenate(self.faces)
        assert len(corners) < 65536
        return corners, faces.astype("<u2")


def yard(m, sides):
    """The trodden ground of the older sites, with its path to where a unit stands. Its edge fades into the land."""
    a = np.arange(sides) * 2 * np.pi / sides
    p = np.stack([24.9 * np.cos(a), 24.9 * np.sin(a), 0 * a + 0.4], 1)
    uv = p @ YARD_PAINT + YARD_MIDDLE
    m.add(p @ FRAME.T, (0, 0, 1), uv, [(0, i, i + 1) for i in range(1, sides - 1)])
    # Its rim slopes to the land and takes the land's own paint.
    rim = np.concatenate([p, p * (1.05, 1.05, 0) + (0, 0, LOW)])
    i = np.arange(sides)
    j = (i + 1) % sides
    faces = np.concatenate([np.stack([i, j, j + sides], 1), np.stack([i, j + sides, i + sides], 1)])
    m.add(rim @ FRAME.T, (0, 0, 1), np.tile(uv, (2, 1)), faces, 1, np.repeat([0, 1], sides))
    m.ground = sum(map(len, m.faces))


def yard_paint(corners):
    """How the first site lays the yard's paint on its ground, as a matrix and the texel at the middle."""
    p, uv = corners["p"], corners["uv"] / 65535 * SHEET
    at = np.flatnonzero((np.abs(p[:, 2] - 0.432) < 1e-3) & (corners["n"][:, 2] == 127) & (np.hypot(p[:, 0], p[:, 1]) > 24))
    fit = np.linalg.lstsq(np.c_[p[at, :2], np.ones(len(at))], uv[at], rcond=None)[0]
    assert np.abs(np.c_[p[at, :2], np.ones(len(at))] @ fit - uv[at]).max() < 1
    return np.round(np.vstack([fit[:2], [0, 0]]), 4), np.round(fit[2], 3)


def earth(m, rows, columns, rough=0.35):
    """Banks and floor in one piece. Each row is `(n, z, patch, light)`, near to far: the patch and the light are for
    the strip from that row to the next. The cut is straight and open at both ends."""
    s = np.linspace(-1, 1, columns)
    if not m.near:
        s = np.sign(s) * (1 - (1 - np.abs(s)) ** 1.5)  # fewer columns, so more of them where the ends come down
    strips = []
    n0 = np.array([r[0] for r in rows], float)
    z0 = np.array([r[1] for r in rows], float)
    long = np.sqrt(REACH**2 - n0**2)
    t = s[None] * long[:, None]
    n = np.repeat(n0[:, None], columns, 1)
    z = np.repeat(z0[:, None], columns, 1)
    # Loose earth is uneven, more so where it is high. Its ends run down to the land.
    lump = np.sin(t * 0.61 + n * 0.9) + 0.7 * np.sin(t * 1.27 - n * 0.55 + 1.3)
    z += rough * lump * np.clip((z - 0.8) / 2, 0, 1)
    edge = np.clip((REACH - np.hypot(t, n)) / 5.5, 0, 1)
    n += rough * 0.9 * np.sin(t * 0.8 + n) * np.clip((z - 0.8) / 2, 0, 1) * edge
    # The foot of a bank wanders over the ground.
    n[0] += 0.9 * np.sin(t[0] * 0.47 + 1) + 0.4 * np.sin(t[0] * 1.13)
    n[-1] -= 0.7 * (1 + np.sin(t[-1] * 0.6)) * edge[-1]
    # The floor runs on to the edge of the site, where the banks have already come down.
    z = LOW + (z - LOW) * span(np.clip(edge * 4, 0, 1), edge, np.clip((z - 0.8) / 1.2, 0, 1))
    p = np.stack([t, n, z], 2)
    for i, (_, _, patch, light) in enumerate(rows[:-1]):
        strips.append((p[i : i + 2], patch, light, edge[i : i + 2], (i == 0, i == len(rows) - 2)))
    for q, patch, light, ends, (first, last) in strips:
        run = np.gradient(q, axis=1)
        normal = np.cross(run, q[1] - q[0])
        normal *= np.sign(normal[:, :, 2:3] + 1e-9)
        l, top, r, b = patch
        tall = np.linalg.norm(q[1] - q[0], axis=1).mean()
        u = l + wave(q[:, :, 0] * DENSITY + 400, r - l)
        v = np.broadcast_to([[b], [max(top, b - tall * DENSITY)]], u.shape)
        land = np.clip(1 - ends * 3, 0, 1)
        if first:
            land = np.maximum(land, [[1], [0]])
        if last:
            land = np.maximum(land, [[0], [1]])
        k = np.arange(columns - 1)
        faces = np.concatenate([np.stack([k, k + 1, k + 1 + columns], 1), np.stack([k, k + 1 + columns, k + columns], 1)])
        shade = np.repeat(np.array(light, float)[:, None], columns, 1).ravel()
        m.add(q, normal.reshape(-1, 3), np.stack([u, v], 2), faces, shade, land.ravel())
    m.ground = sum(map(len, m.faces))


def courses(m, spans, n, foot, patch, batter=(0, 0), shift=0):
    """Masonry in panels `(from, to, top)` along the channel. Unequal tops leave steps, as it is laid. From afar, equal neighbours are one."""
    last = spans[-1][1]
    if not m.near:
        spans = [s for i, s in enumerate(spans) if i == 0 or spans[i - 1][2] != s[2]]
        ends = [s[0] for s in spans[1:]] + [last]
        spans = [(s[0], end, s[2]) for s, end in zip(spans, ends)]
    for i, (a, b, top) in enumerate(spans):
        m.block((a, b), n, (foot, top), patch, batter, shift + i)


def cart(m, t, n, size=1.0):
    z = m.under(t, n, 3 * size, 0.05)
    ring = lambda a, b, h: [(t - a * size, n - b * size, z + h * size), (t + a * size, n - b * size, z + h * size),
                            (t + a * size, n + b * size, z + h * size), (t - a * size, n + b * size, z + h * size)]  # fmt: skip
    m.solid(ring(1.5, 0.9, 1), ring(1.9, 1.2, 2.2), WARM, by="any")
    m.heap((t, n, z + 2.1 * size), 1.4 * size, 1.1 * size, SAND, 6, 0)
    m.beam((t + 1.4 * size, n, z + 1.2 * size), (t + 4.2 * size, n, m.under(t + 4.2 * size, n, 0.4, -0.15)), 0.5, DARK)
    for side in (-1.35, 1.35):
        m.wheel((t, n + side * size, z + 1.15 * size), 1.15 * size, 0.3, DARK)
    m.beam((t, n - 1.35 * size, z + 1.15 * size), (t, n + 1.35 * size, z + 1.15 * size), 0.4)


def crane(m, t, n, top, reach, load, wheel=0):
    """A timber crane on the bank: two legs along the channel, a jib that leans out to `reach` along it and across it,
    a stay, and a block of stone on its rope. `wheel` is the radius of the wheel that men walk in to lift the load."""
    for side in (-3.2, 3.2):
        m.beam((t + side, n, m.under(t + side, n, 1.6, 0.6)), (t, n, top - 1.6), 1.3, PLANKS, by="tip")
    out = np.array([t + reach[0], n + reach[1], top])
    root = np.array([t, n, top - 1.9])
    m.beam(root - (out - root) * 0.45, out, 1.2, WARM, by="any")
    m.beam(out - (0, 0, 0.2), (out[0], out[1], load + 1), 0.4, PALE, by="rope")
    m.block((out[0] - 1.6, out[0] + 1.6), (out[1] - 1.1, out[1] + 1.1), (load - 1.2, load + 1.2), PALE, by="any", bottom=True, name="load")
    if wheel:
        at = t - 5.2, n - 0.4
        foot = m.lies(*at)[0]
        m.wheel((*at, foot + wheel - 0.1), wheel, 1.3, WARM)
        for turn in (0.4, 0.4 + np.pi / 2):
            way = np.array([np.cos(turn), 0, np.sin(turn)]) * wheel * 0.92
            hub = np.array([at[0], at[1] - 0.7, foot + wheel - 0.1])
            m.beam(hub - way, hub + way, 0.5, DARK, by="any")


def cut(near):
    """A wide open cut, dug from the west: stepped sides, a working face at the east end and pale spoil in heaps."""
    m = Model(near)
    yard(m, 24 if near else 12)
    rows = [
        (0.6, 0.34, SAND, (1, 1)),
        (2.5, 0.8, SAND, (1, 1)),
        (4.6, 1.9, CLAY, (1, 0.8)),
        (6.0, 0.6, LOAM, (0.4, 0.4)),
        (14.0, 0.6, CLAY, (0.55, 0.8)),
        (14.7, 2.4, CLAY, (0.8, 0.8)),
        (16.7, 2.5, CLAY, (0.7, 0.95)),
        (17.4, 4.6, SAND, (1, 1)),
        (20.0, 4.8, SAND, (1, 1)),
        (24.4, 0.34, SAND, (1, 1)),
    ]
    earth(m, rows, 21 if near else 9, 0.2)
    # The part still to be dug, in the steps the diggers leave.
    for k, (a, high) in enumerate([(9.5, 1.5), (13.0, 2.7), (16.5, 3.9)]):
        m.block((a, 21.0 - k * 0.6), (4.8, 16.6), (LOW, high), CLAY, (0.5, 0.2), k, 0.6)
    # Barrow runs up to the heaps, and what has come out of the cut.
    m.plank_run((1.6, 6.8), (-1.6, 21.5), 2.6)
    for t, n, wide, high, seed in [(-13.4, 18.4, 4.0, 4.4, 1), (-5.6, 19.8, 3.8, 4.2, 2), (3.2, 19.8, 4.4, 5.0, 3), (11.4, 19.2, 3.6, 3.8, 4)]:
        m.heap((t, n, None), wide, high, SAND, 9 if near else 6, seed=seed)
    m.heap((-19.0, -3.2, None), 5.0, 4.4, SAND, 10 if near else 7, seed=1)
    m.heap((-11.6, -1.4, None), 3.4, 2.6, CLAY, 8 if near else 6, seed=2)
    m.heap((20.6, -3.0, None), 3.8, 3.2, SAND, 8 if near else 6, seed=4)
    cart(m, -12.0, 10.0, 1.5)
    # Stakes mark the line that is still to be dug.
    for t, n in [(12, 5.6), (18.5, 5.6), (12, 15.4), (18.5, 15.4)]:
        m.post(t, n, 5.6, 0.7, PLANKS)
    return m


def lining(near):
    """The cut lined with stone from the west, still bare earth in the east, with a broad ramp and a crane between."""
    m = Model(near)
    yard(m, 24 if near else 12)
    rows = [
        (0.6, 0.34, SAND, (1, 1)),
        (2.5, 0.8, SAND, (1, 1)),
        (4.8, 1.9, CLAY, (1, 0.8)),
        (6.0, 0.6, LOAM, (0.4, 0.45)),
        (15.4, 0.6, CLAY, (0.55, 0.8)),
        (16.6, 4.6, SAND, (1, 1)),
        (20.4, 4.8, SAND, (1, 1)),
        (24.6, 0.34, SAND, (1, 1)),
    ]
    earth(m, rows, 19 if near else 9, 0.2)
    # Stone on both sides and on the floor, stepping down where the masons have got to.
    courses(m, [(-21, -14, 5.8), (-14, -7, 5.8), (-7, -1, 5.8), (-1, 1.6, 4.2), (1.6, 4.2, 2.4)], (14.0, 16.8), LOW, PALE)
    courses(m, [(-23, -15.5, 2.5), (-15.5, -8, 2.5), (-8, -1, 2.5), (-1, 3, 1.5)], (4.6, 6.8), LOW, PALE, shift=9)
    courses(m, [(-21, -14, 0.85), (-14, -7, 0.85), (-7, 0, 0.85)], (6.8, 14.0), LOW, STONE, shift=4)
    # Boards hold the bare bank, and the ramp climbs over it.
    for t in (6.0, 10.6):
        m.post(t, 15.0, 6.4, 1.0, WARM)
    m.block((5.0, 11.6), (15.3, 15.9), (LOW, 4.6), WARM, foot=0.8)
    m.plank_run((7.4, 7.6), (18.4, 17.6), 4.2, earth=True)
    crane(m, -4.6, 18.8, 12.6, (9.4, -4.4), 8.2, 3.2)
    # Stone waiting to be laid, and earth still to go.
    for t in (-22.4, -18.8):
        m.block((t, t + 3.2), (-5.0, -2.4), (0.38, 2.2), PALE, shift=t)
    m.block((-20.6, -17.4), (-4.8, -2.6), (2.15, 3.9), PALE, by="most")
    m.heap((20.0, -3.0, None), 3.8, 3.2, SAND, 9 if near else 6, seed=4)
    m.heap((9.8, 19.6, None), 3.4, 3.6, SAND, 8 if near else 6, seed=3)
    return m


def walls(near):
    """A long wall at the back with one gap, east of the middle, under a crane; a finished wall in front; and a plug
    across the dry bed."""
    m = Model(near)
    yard(m, 24 if near else 12)
    rows = [
        (0.8, 0.34, SAND, (1, 1)),
        (2.5, 0.8, SAND, (1, 1)),
        (5.8, 1.6, CLAY, (1, 1)),
        (6.8, 0.55, LOAM, (0.6, 0.7)),
        (17.4, 0.55, CLAY, (0.5, 0.5)),
        (18.4, 4.4, CLAY, (1, 1)),
        (21.4, 4.4, SAND, (1, 1)),
        (25.2, 0.34, SAND, (1, 1)),
    ]
    earth(m, rows, 19 if near else 9, 0.2)
    for i, t in enumerate(np.arange(-21, 6, 7)):
        m.block((t, t + 7), (7.4, 15), (LOW, 0.72), STONE, shift=i)
    # The wall comes down to the gap in steps and starts again lower beyond it.
    back = [(-20, -14, 9.4), (-14, -8, 9.4), (-8, -2, 9.4), (-2, 1.4, 9.4), (1.4, 3.4, 7.4), (3.4, 5.4, 5.2),
            (5.4, 11.8, 1.8), (11.8, 13.6, 4.6), (13.6, 20, 7.2)]  # fmt: skip
    courses(m, back, (15, 18.8), LOW, PALE, (0.6, 0.2))
    m.block((-20.2, 1.1), (15.3, 19.0), (9.35, 10.2), STONE, foot=0.9, by="most")
    for i, t in enumerate((-16.4, -8.6, -0.8)):
        ring = lambda n, z, w: [(t - w, n, z), (t + w, n, z), (t + w, 16.2, z), (t - w, 16.2, z)]
        m.solid(ring(11.6, LOW, 1.7), ring(15.4, 6.4, 1.7), PALE, i, 0.8)
    courses(m, [(-23 + 7.7 * i, -15.3 + 7.7 * i, 2.3) for i in range(6)], (5.4, 7.4), LOW, PALE, (0.2, 0.1), 5)
    # Earth and timber hold the channel shut.
    m.solid([(12.8, 7.4, LOW), (20.8, 7.4, LOW), (20.8, 15.2, LOW), (12.8, 15.2, LOW)],
            [(12.8, 7.4, 3.0), (16.6, 7.4, 3.0), (16.6, 15.2, 3.0), (12.8, 15.2, 3.0)], CLAY)  # fmt: skip
    m.block((12.0, 12.9), (7.4, 15.0), (LOW, 3.7), PLANKS, foot=0.7)
    # Staging in front of the steps, and the crane behind the gap.
    for t in (-3.4, 1.8):
        m.post(t, 13.2, 8.4, 0.9, WARM)
    for z in (3.4, 6.8) if near else (6.8,):
        m.block((-4.4, 2.8), (12.6, 15.9), (z, z + 0.7), PLANKS, by="any")
    crane(m, 1.0, 20.2, 13.4, (8.0, -3.0), 6.6)
    for t in (-22.4, -18.8):
        m.block((t, t + 3.2), (-5.0, -2.4), (0.38, 2.2), PALE, shift=t)
    m.heap((20.0, -3.0, None), 3.8, 2.8, SAND, 9 if near else 6, seed=4)
    return m


def source(name):
    return subprocess.check_output(["git", "show", f"{SOURCE}:{PACK.as_posix()}/{name}"])


def hull(p):
    """The planes round a convex part, as normals and distances."""
    p = np.unique(np.round(p, 3), axis=0)
    i, j, k = np.array([(a, b, c) for a in range(len(p)) for b in range(a) for c in range(b)]).T
    normal = np.cross(p[j] - p[i], p[k] - p[i])
    size = np.linalg.norm(normal, axis=1)
    normal, i = normal[size > 1e-3] / size[size > 1e-3, None], i[size > 1e-3]
    off = (normal * p[i]).sum(1)
    side = normal @ p.T - off[:, None]
    # Written corners are rounded, so a face is flat to within a few hundredths.
    one, other = (side < 0.02).all(1), (side > -0.02).all(1)
    return np.concatenate([normal[one], -normal[other]]), np.concatenate([off[one], -off[other]])


def contacts(name, corners, faces, model, slack=0.03):
    """Every part must reach the ground, by itself or through others that do, on the corners that are written. A part
    rests on a share of some of its corners' face, or on any place of it where the share is 0."""
    p = corners["p"].astype(float) @ FRAME.T
    ground = p[faces.reshape(-1, 3)[: model.ground].astype(int)]
    hulls = [hull(p[where]) for _, where, _, _ in model.parts]
    k = np.linspace(0, 1, 7)

    def face(ring):
        q = p[ring]
        if len(ring) != 4:  # all along the edge, not only its corners
            return np.concatenate([span(q, np.roll(q, -1, 0), u) for u in np.linspace(0, 1, 26)[:-1]])
        return np.array([span(span(q[0], q[1], u), span(q[3], q[2], u), v) for u in k for v in k])

    def within(at, i):
        normal, off = hulls[i]
        return (at @ normal.T - off <= slack).all(1)

    seats = []
    for i, (what, where, rests, touches) in enumerate(model.parts):
        # A part without named ends rests anywhere: on points all along it.
        ring = lambda j: [where.start + 4 * a + j for a in range(4)]
        whole = lambda: np.concatenate([span(face(ring(0)), face(ring(3)), u) for u in np.linspace(0, 1, 41)])
        for at, share in rests:
            at = whole() if at is None else whole()[49 * 14 :] if at == "lip" else face(at)
            seats.append((i, at, share))
        if what == "load":  # it hangs free of everything but its rope
            hit = [o for o in range(len(hulls)) if o != i and "rope" not in model.parts[o][0] and within(whole(), o).any()]
            hit += ["ground"] * bool((whole()[:, 2] <= heights(ground, whole())).any())
            assert not hit, f"{name}: the load cuts into {hit}"
        for tip in touches:
            assert any(within(face(tip), o).any() for o in range(len(hulls)) if o != i), f"{name}: {what} {i} ends in the air"
    held = {o: [(i, at, share, at[:, 2] <= heights(ground, at) + slack) for i, at, share in seats if i == o] for o in range(len(hulls))}
    firm, grew = set(), True
    while grew:
        grew = False
        for o in set(held) - firm:
            fine = True
            for _, at, share, on in held[o]:
                on = on.copy()
                for other in firm:
                    on |= within(at, other)
                fine &= on.any() and on.mean() >= share - 1e-9
            if fine:
                firm.add(o)
                grew = True
    loose = [f"{model.parts[o][0]} {o} at {p[model.parts[o][1]].mean(0).round(1).tolist()}" for o in sorted(set(held) - firm)]
    assert not loose, f"{name}, {'near' if model.near else 'far'}: nothing holds {'; '.join(loose)}"


def check(name, corners, faces, near, plot):
    """The limits the design review set, on the corners that are written."""
    p = corners["p"].astype(float)
    faces = faces.reshape(-1, 3)
    assert len(faces) <= (1300 if near else 550), f"{name}: {len(faces)} triangles"
    assert np.hypot(*p[:, :2].T).max() < (36.1 if plot else 27.91), name
    if plot:
        return
    assert p[:, 2].min() >= 0.1, name
    # Points all over each triangle, not only its corners.
    k = np.linspace(0, 1, 9)
    share = np.array([(a, b, 1 - a - b) for a in k for b in k if a + b <= 1 + 1e-9])
    at = np.einsum("sk,fkd->fsd", share, p[faces]).reshape(-1, 3)
    far = np.hypot(at[:, 0] - UNIT[0], at[:, 1] - UNIT[1])
    assert at[far < CLEAR, 2].max() <= 1.0, f"{name}: too high beside a unit"
    assert at[far < 8, 2].max() <= 0.45, f"{name}: uneven under a unit"


def build():
    global YARD_PAINT, YARD_MIDDLE
    old = {name: source(name) for name in ("manifest.json", "mesh.v", "mesh.i", "paint.webp")}
    manifest = json.loads(old["manifest.json"])
    for name, digest in manifest["sha256"].items():
        assert hashlib.sha256(old[name]).hexdigest() == digest, name
    corners, indices = np.frombuffer(old["mesh.v"], CORNER), np.frombuffer(old["mesh.i"], "<u2")

    def shipped(model, level):
        level = manifest["models"][model]["levels"][level]
        (a, n), (b, k) = level["corners"], level["indices"]
        return corners[a : a + n], indices[b : b + k].reshape(-1, 3)

    YARD_PAINT, YARD_MIDDLE = yard_paint(shipped("early-1-land", 0)[0])
    # Every plot is its land model on one plain base: the last 30 corners and 16 triangles.
    plot, plot_faces = shipped("early-1-plot", 0)
    base, base_faces = plot[-30:], plot_faces[-16:].astype(int) - (len(plot) - 30)
    out = {"mesh.v": bytearray(old["mesh.v"]), "mesh.i": bytearray(old["mesh.i"])}
    for stage, make in enumerate((cut, lining, walls), 1):
        levels = [make(near) for near in (True, False)]
        for on in ("land", "plot"):
            name, listed, reach, high = f"waterworks-{stage}-{on}", [], 0, 0
            for model in levels:
                near, (v, f) = model.near, model.level()
                if on == "plot":
                    v = v.copy()
                    v["extra"] = 0  # nothing of the land shows on a plot
                    f = np.concatenate([f, (base_faces + len(v)).astype("<u2")])
                    v = np.concatenate([v, base])
                check(name, v, f, near, on == "plot")
                contacts(name, v, f, model)
                listed.append({"corners": [len(out["mesh.v"]) // CORNER.itemsize, len(v)], "indices": [len(out["mesh.i"]) // 2, f.size]})
                out["mesh.v"] += v.tobytes()
                out["mesh.i"] += f.astype("<u2").tobytes()
                reach = max(reach, float(np.hypot(*v["p"][:, :2].astype(float).T).max()))
                high = max(high, float(v["p"][:, 2].max()))
            manifest["models"][name] = {"high": round(high, 3), "levels": listed, "radius": round(reach, 3)}
    new = {name: bytes(data) for name, data in out.items()}
    before = json.loads(old["manifest.json"])
    assert new["mesh.v"].startswith(old["mesh.v"]) and new["mesh.i"].startswith(old["mesh.i"])
    assert all(manifest["models"][k] == m for k, m in before["models"].items())
    assert manifest["place"] == before["place"] and manifest["paint"] == before["paint"]
    assert sum(map(len, new.values())) - len(old["mesh.v"]) - len(old["mesh.i"]) <= 600_000
    for name, data in new.items():
        manifest["sha256"][name] = hashlib.sha256(data).hexdigest()
    new["manifest.json"] = (json.dumps(manifest, sort_keys=True) + "\n").encode()
    return new, old["paint.webp"]


def main():
    new, paint = build()
    if (PACK / "paint.webp").read_bytes() != paint:
        sys.exit("paint.webp is not the one from SOURCE")
    if "--verify" in sys.argv[1:]:
        wrong = [name for name, data in new.items() if (PACK / name).read_bytes() != data]
        if wrong:
            sys.exit(f"Not what this script builds: {', '.join(wrong)}")
    else:
        for name, data in new.items():
            (PACK / name).write_bytes(data)
    for name, m in json.loads(new["manifest.json"])["models"].items():
        if name.startswith("waterworks"):
            print(name, m["high"], [level["indices"][1] // 3 for level in m["levels"]])
    for name, data in new.items():
        print(hashlib.sha256(data).hexdigest(), len(data), name)


if __name__ == "__main__":
    main()
