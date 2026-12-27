"""Open up the finished Venetian Arsenal: a wide basin, a boat clear of the gate and a second hull being built.

Run from the repository root with Python and NumPy; `--verify` compares the pack with a fresh build and writes nothing.
The model comes from the pinned commit in Git, so a second run can't apply the changes twice, and the paint is never
saved again. x is east, y south and z up, from the middle of the hex.
"""

import hashlib
import json
from pathlib import Path
import subprocess
import sys

import numpy as np

SOURCE = "db42803e11116f4ed74a2ba2ae29102f2fbd2680"
PACK = Path("assets/tabletop/landmark-venetianarsenal")
CORNER = np.dtype([("p", "<f4", 3), ("n", "i1", 4), ("uv", "<u2", 2), ("extra", "u1", 4)])
SHEET = np.array([2048, 1024])

SIDE = 12.3  # the basin's side walls, 8.6 before
BACK, FRONT = -17.3, -6.3
WATER, PAVING = 0.1, 1.0
CHANNEL = 3.6
ARCH = 8.6  # the top of the gate's arch: nothing lower hangs over the channel
PLACE = np.array([0, 8.6])
# Sizes and limits from the design review of #3542.
CLEAR = 18.2
BUDGET = {True: 4400, False: 1000}
GROWTH = 30_000

BOAT = np.array([-7.75, -12.1])  # the finished one, west of the channel
FRAME = np.array([7.75, -12.5])  # the unfinished one, east of it
# Where each crane's post stands, and how far the crane turns from where it was.
CRANES = {"east": ((13.7, -10.4), 34), "west": ((-13.7, -11.8), 16)}

# Clean patches on the sheet, as (left, right, top, bottom). The water takes the pale part of a clock face's blue: a
# reader who didn't know the place saw no water in the old grey-green, which also held the old boat's shadow.
WATERS = (655, 664, 740, 745)
STONE = (140, 240, 502, 518)
PLANKS = (1130, 1306, 299, 313)
DARK = (717, 780, 474, 489)
CLOTH = (840, 902, 6, 54)
FRESH = (681, 768, 607, 625)  # pale timber


def source(name):
    return subprocess.check_output(["git", "show", f"{SOURCE}:{PACK}/{name}"])


def turned(xy, degrees):
    a = np.radians(degrees)
    return xy @ np.array([[np.cos(a), np.sin(a)], [-np.sin(a), np.cos(a)]])


class Mesh:
    """Loose triangles: every one has its own three corners until they are packed."""

    def __init__(self, corners, faces):
        self.t = corners[faces]
        self.keep = np.ones(len(self.t), bool)
        self.touched = np.zeros(len(self.t), bool)
        self.new = {}
        self.behind = {}

    def part(self, *ranges):
        rows = np.concatenate([np.arange(*r) for r in ranges])
        self.touched[rows] = True
        return rows

    def drop(self, *ranges):
        self.keep[self.part(*ranges)] = False

    def add(self, name, points, patch, behind, across=None, light=127):
        """A flat piece with its corners anticlockwise from outside, on a patch of the sheet. `across` gives each corner's
        place on the patch, from 0 to 1. `behind` is a place that the piece must face away from: `facing` checks it."""
        if across is None:
            across = [(0, 0), (1, 0), (1, 1), (0, 1)][: len(points)]
        # The pack uses clockwise front faces.
        p, across = np.array(points, float)[::-1], across[::-1]
        left, right, top, bottom = patch
        uv = np.array(across, float) * [right - left, bottom - top] + [left, top]
        n = np.cross(p[2] - p[0], p[1] - p[0])
        c = np.zeros(len(p), CORNER)
        c["p"] = p
        c["n"][:, :3] = np.rint(127 * n / np.linalg.norm(n))
        c["n"][:, 3] = light
        c["uv"] = np.rint(uv * 65535 / SHEET)
        fan = [[0, j, j + 1] for j in range(1, len(p) - 1)]
        self.put(name, c[fan], behind)

    def put(self, name, triangles, behind):
        self.new.setdefault(name, []).append(triangles)
        self.behind.setdefault(name, []).append(np.tile(np.array(behind, float), (len(triangles), 1)))

    def all(self):
        """What is left of the old triangles, then the new ones in the order of `backs`."""
        added = [np.concatenate(v) for v in self.new.values()]
        return np.concatenate([self.t[self.keep], *added])

    def backs(self):
        return np.concatenate([np.concatenate(v) for v in self.behind.values()])


def move(t, about, to, degrees, size=1.0):
    t["p"][..., :2] = turned((t["p"][..., :2] - about) * size, degrees) + to
    n = turned(t["n"][..., :2].astype(float), degrees)
    t["n"][..., :2] = np.clip(np.rint(n), -127, 127)
    return t


def widen(t):
    """Carry the ends of the old basin out to the new one."""
    x = t["p"][..., 0]
    x[np.abs(x) > 8] = (np.sign(x) * SIDE)[np.abs(x) > 8]


def basin(m, near):
    """Cut the paving back, and carry the walls, the coping and the water out sideways."""
    # The paving behind and beside the basin, on the paint it had. Its map is flat, so any new corner has its place.
    for name, rows in (("east", (18, 21) if near else (2, 5)), ("west", (47, 50) if near else (9, 12))):
        old = m.t[m.part(rows)].reshape(-1)
        at = np.c_[old["p"][:, :2], np.ones(len(old))]
        fit = np.linalg.lstsq(at, old["uv"].astype(float), rcond=None)[0]
        s = 1 if name == "east" else -1
        n, extra = old["n"][0], old["extra"][0]
        m.drop(rows)
        for ring in (
            [(8.64, BACK), (14.4, BACK), (14.4, -19.12), (13.2, -19.968), (8.64, -21.408)],
            [(SIDE, FRONT), (14.4, FRONT), (14.4, BACK), (SIDE, BACK)],
        ):
            c = np.zeros(len(ring), CORNER)
            c["p"] = [(s * x, y, PAVING) for x, y in ring]
            c["n"], c["extra"] = n, extra
            c["uv"] = np.rint(np.c_[c["p"][:, :2], np.ones(len(c))] @ fit)
            c = c[::-1] if s < 0 else c
            m.put("paving", c[[[0, j, j + 1] for j in range(1, len(c) - 1)]], (s * 11, -15, -9))

    if near:
        # Faces inside the ground, which the wider basin leaves with nothing to close.
        m.drop((16, 18), (23, 25), (45, 47), (64, 66))
        for rows in ((21, 23), (43, 45)):  # the side walls
            t = m.t[m.part(rows)]
            widen(t)
            t["p"][..., 1] = np.maximum(t["p"][..., 1], BACK)
            m.t[m.part(rows)] = t
        backs = m.part((27, 29), (58, 60), (101, 113), (132, 144), (144, 156))
        sides = m.part((89, 101), (120, 132))
        m.drop((156, 158))
        gate = m.part((158, 160))
    else:
        # The far copy had no walls under its coping. Take off the buried ends and carry the inner sides down to the water.
        m.drop((21, 23), (25, 27), (29, 31), (42, 44), (46, 48), (58, 60), (60, 62), (68, 70))
        backs = m.part((31, 39), (50, 58), (62, 68))
        sides = m.part((19, 21), (23, 25), (27, 29), (40, 42), (44, 46), (48, 50))
        for rows in ((27, 29), (31, 33), (40, 42), (52, 54), (66, 68)):
            t = m.t[m.part(rows)]
            t["p"][..., 2][t["p"][..., 2] < 1] = WATER - 0.05
            m.t[m.part(rows)] = t
        m.drop((70, 72))
        gate = m.part((72, 74))
        for s in (1, -1):
            wall = [(s * 3.5, y, z) for y, z in ((BACK, 1), (-23, 1), (-23, 0.05), (BACK, 0.05))]
            m.add("walls", wall[:: -s], STONE, (s * 9, -20, 0.5))
    t = m.t[backs]
    widen(t)
    m.t[backs] = t
    t = m.t[sides]
    t["p"][..., 0] += np.sign(t["p"][..., 0]) * (SIDE - 8.64)
    m.t[sides] = t

    # The water under the arch stays where it was, in the basin's paint.
    left, right, top, bottom = WATERS
    t = m.t[gate]
    at = np.stack([(t["p"][..., 0] + 3.52) / 7.04, (t["p"][..., 1] + 23) / 5.7], -1).clip(0, 1)
    t["uv"] = np.rint((at * [right - left, bottom - top] + [left, top]) * 65535 / SHEET)
    m.t[gate] = t

    # The patch runs there and back again, so its edges meet.
    count = 3 if near else 1
    edge = np.linspace(-SIDE, SIDE, count + 1)
    for j in range(count):
        a, b = edge[j], edge[j + 1]
        u, v = (0, 1) if j % 2 == 0 else (1, 0)
        m.add(
            "water",
            [(a, FRONT, WATER), (a, BACK, WATER), (b, BACK, WATER), (b, FRONT, WATER)],
            WATERS,
            (0, -12, -9),
            [(u, 1), (u, 0), (v, 0), (v, 1)],
        )


def beam(m, name, a, b, wide, patch, point=False):
    """A three-sided bar that stands in something at a. Its other end is closed, or comes to a point."""
    a, b = np.array(a, float), np.array(b, float)
    along = (b - a) / np.linalg.norm(b - a)
    out = np.cross(along, (1, 0, 0) if abs(along[0]) < 0.8 else (0, 1, 0))
    out /= np.linalg.norm(out)
    up = np.cross(out, along)
    angle = (np.arange(3) + 0.5) * 2 * np.pi / 3
    ring = (np.outer(np.cos(angle), out) + np.outer(np.sin(angle), up)) * wide
    middle = (a + b) / 2
    for p, q in zip(ring, np.roll(ring, -1, 0)):
        side = [a + p, b, a + q] if point else [a + p, b + p, b + q, a + q]
        m.add(name, side, patch, middle)
    if not point:
        m.add(name, (b + ring)[::-1], patch, middle)


def hull(m, name, middle, degrees, long, wide, stations, outer, inner, light):
    """A double-ended hull that sits in the water, open above. Returns where a place on it lies on the map."""
    s = np.linspace(-1, 1, stations)
    half = wide / 2 * (1 - np.abs(s) ** 2.3)
    top = 1.3 + 0.75 * s**2

    def at(along, side, z):
        return np.r_[turned(np.array([along * long / 2, side]), degrees) + middle, z]

    for side in (1, -1):
        for j in range(stations - 1):
            k = j + 1
            u, v = j / (stations - 1), k / (stations - 1)
            foot = [at(s[i] * 0.93, side * half[i] * 0.72, -0.4) for i in (j, k)]
            rail = [at(s[i], side * half[i], top[i]) for i in (j, k)]
            inside = [at(s[i] * 0.94, side * half[i] * 0.8, top[i] - 0.02) for i in (j, k)]
            floor = [at(s[i] * 0.86, 0, 0.35 + 0.5 * s[i] ** 2) for i in (j, k)]
            # Each strip: its two lower corners, its two upper ones, and its paint.
            for low, high, patch, lit in (
                (foot, rail, outer, 127),
                (rail, inside, FRESH, 127),
                (inside, floor, inner, light),
            ):
                ring = [low[0], high[0], high[1], low[1]]
                where = [(u, 1), (u, 0), (v, 0), (v, 1)]
                back = [*middle, 0.4] if low is foot else [*middle, -30]
                m.add(name, ring[::side], patch, back, where[::side], lit)
    return at


def boats(m, near):
    turn = -61
    if near:
        # The boat that was there, turned. Its yard would foul a crane, and the painting's boat has none.
        rows = m.part((3232, 3512))
        m.drop((3512, 3524))
        t = move(m.t[rows], (-1.15, -11.78), BOAT, turn, 0.88)
        # Draw the oars in, so that they stay inside the basin.
        oars = t[3440 - 3232 : 3500 - 3232]["p"].reshape(5, -1, 3)
        for oar in oars:
            inner = oar[oar[:, 2].argmax()].copy()
            oar[:] = inner + (oar - inner) * [0.55, 0.55, 1]
        m.t[rows] = t
    else:
        m.drop((924, 940))

        def at(along, side, z):
            return (*(turned(np.array([along, side]), -51.6) + BOAT), z)

        ring = [(-5.7, 0, 2.1), (-2.2, -1.96, 1.4), (2.2, -1.96, 1.4), (5.7, 0, 1.9), (2.2, 1.96, 1.4), (-2.2, 1.96, 1.4)]
        for j, (a, b) in enumerate(zip(ring, ring[1:] + ring[:1])):
            feet = [at(p[0] * 0.93, p[1] * 0.7, -0.3) for p in (a, b)]
            m.add("boat", [feet[1], at(*b), at(*a), feet[0]], PLANKS, (*BOAT, 0.5))
            keel = [at(np.clip(p[0], -2.2, 2.2), 0, 0.5) for p in (a, b)]
            bowl = [at(*a), at(*b), keel[1], keel[0]]
            if j in (1, 4):
                m.add("boat", bowl, PLANKS, (*BOAT, -30), light=100)
            else:
                m.add("boat", bowl[:3], PLANKS, (*BOAT, -30), light=100)
        foot = (*(BOAT + turned(np.array([-0.2, 0]), turn)), 0.4)
        beam(m, "boat", foot, (foot[0], foot[1], 10.5), 0.6, PLANKS, point=True)

    sail(m, near)

    # The other: pale planking with its ribs still bare above it, afloat as the Arsenal fitted hulls out.
    if near:
        at = hull(m, "frame", FRAME, 47, 10.8, 4.1, 7, FRESH, DARK, 80)
        for s in (-0.66, -0.33, 0, 0.33, 0.66):
            half = 2.05 * (1 - abs(s) ** 2.3)
            for side in (1, -1):
                beam(m, "frame", at(s, side * half * 0.5, 0.4), at(s, side * half * 0.93, 2.5 + 0.5 * s * s), 0.34, FRESH)
        for end in (1, -1):
            beam(m, "frame", at(end * 0.93, 0, -0.3), at(end * 1.02, 0, 3.0), 0.42, FRESH)
    else:
        def at(along, side, z):
            return (*(turned(np.array([along, side]), 47) + FRAME), z)

        ring = [(-5.5, 0, 2.2), (-2.3, -2, 1.6), (2.3, -2, 1.6), (5.5, 0, 2.2), (2.3, 2, 1.6), (-2.3, 2, 1.6)]
        for j, (a, b) in enumerate(zip(ring, ring[1:] + ring[:1])):
            feet = [at(p[0] * 0.93, p[1] * 0.7, -0.3) for p in (a, b)]
            m.add("frame", [feet[1], at(*b), at(*a), feet[0]], FRESH, (*FRAME, 0.5))
            rail = [at(p[0] * 0.83, p[1] * 0.72, p[2] - 0.05) for p in (a, b)]
            m.add("frame", [at(*a), at(*b), rail[1], rail[0]], FRESH, (*FRAME, -30))
        rail = [at(p[0] * 0.83, p[1] * 0.72, p[2] - 0.05) for p in ring]
        for quad in ((0, 1, 4, 5), (1, 2, 3, 4)):
            m.add("frame", [rail[j] for j in quad], DARK, (*FRAME, -30), light=80)


def sail(m, near):
    """A lateen sail set to dry, athwart the boat. A unit in the yard hides whatever lies low, but not this."""
    across, ahead = np.array([0.78, 0.62]), np.array([-0.62, 0.78])

    def at(along, z, out=0.35):
        return np.array([*(BOAT + across * along + ahead * out), z])

    tack, peak, clew = at(-5.4, 4.8), at(-2.4, 15.6), at(3.4, 4.4)
    if near:
        # Its middle fills a little.
        a, b, c = at(-4, 10, 0.75), at(0.6, 9.8, 0.75), at(-1, 4.6, 0.75)
        cloth = [(tack, a, c), (a, peak, b), (c, b, clew), (a, b, c)]
        beam(m, "boat", at(-5.7, 3.7, 0.2), at(-2.1, 16.6, 0.2), 0.3, PLANKS)
    else:
        cloth = [(tack, peak, clew)]
    for piece in cloth:
        for side in (1, -1):
            middle = np.mean(piece, 0)
            place = [((q - tack) @ [*across, 0] / 8.8, (15.6 - q[2]) / 11.2) for q in piece]
            m.add("boat", piece[::-side], CLOTH, middle + side * np.array([*ahead, 0]), place[::-side])


def quays(m, near):
    """The cranes, on what is left of the quays, and the timber beside the western one."""
    posts = {"east": (12.7, -12.0), "west": (-12.5, -14.0)}
    parts = {"east": (3524, 3608), "west": (3658, 3746)} if near else {"east": (940, 954), "west": (954, 970)}
    if not near:
        # Quads that lay twice in the same place, and the arms' small ends.
        m.drop((940, 942), (946, 948), (952, 958), (966, 970))
    for name, (to, degrees) in CRANES.items():
        rows = m.part(parts[name])
        t = move(m.t[rows], posts[name], to, degrees)
        if near:
            # The base lies along the quay.
            base = m.t[rows[:12]]
            long = {"east": -19, "west": 17}[name]
            t[:12] = move(base, base["p"][..., :2].reshape(-1, 2).mean(0), to, 90 - long)
        else:
            beam(m, name, (*to, PAVING), (*to, 6.0), 0.5, PLANKS)
        m.t[rows] = t
    if near:
        rows = m.part((3796, 3889))
        t = m.t[rows]
        x = t["p"][..., 0]
        t["p"][..., 0] = x.min() + (x - x.min()) * 0.84
        m.t[rows] = t


def spots(t, step=0.3):
    """Points all over some triangles, no further apart than `step`."""
    out = []
    for p in t["p"].astype(float):
        # The two shorter sides meet in the first corner.
        sides = np.linalg.norm(np.roll(p, -1, 0) - np.roll(p, 1, 0), axis=1)
        p = np.roll(p, -int(sides.argmax()), 0)
        i, j = (int(np.ceil(np.linalg.norm(p[k] - p[0]) / step)) + 1 for k in (1, 2))
        u, v = np.meshgrid(np.linspace(0, 1, i), np.linspace(0, 1, j))
        # Fold a square over the triangle's two sides.
        a, b = (u * (1 - v / 2)).ravel(), (v * (1 - u / 2)).ravel()
        out.append(p[0] + np.outer(a, p[1] - p[0]) + np.outer(b, p[2] - p[0]))
    points = np.concatenate(out)
    return points[np.unique(np.rint(points * 10).astype(int), axis=0, return_index=True)[1]]


def gap(a, b, far=2.0):
    """How near two sets of points come to each other, or `far` if that is more. Compares only neighbouring cells."""
    cells = {}
    for p, key in zip(b, map(tuple, np.floor(b / far).astype(int))):
        cells.setdefault(key, []).append(p)
    cells = {key: np.array(ps) for key, ps in cells.items()}
    keys, where = np.unique(np.floor(a / far).astype(int), axis=0, return_inverse=True)
    best = far**2
    for j, key in enumerate(keys):
        mine = a[where.ravel() == j]
        for step in np.ndindex(3, 3, 3):
            near = cells.get(tuple(key + np.array(step) - 1))
            if near is not None:
                for k in range(0, len(mine), 500):
                    best = min(best, ((mine[k : k + 500, None] - near[None]) ** 2).sum(2).min())
    return best**0.5


def check(m, near, original):
    """Stop on anything that the design review ruled out."""
    level = "near" if near else "far"
    out = m.all()
    assert len(out) <= BUDGET[near], f"{level}: {len(out)} triangles"
    # Everything that wasn't meant to change is still there, to the byte.
    assert (m.t[~m.touched] == original[~m.touched]).all() and m.keep[~m.touched].all()
    rows = lambda *r: m.t[np.concatenate([np.arange(*x) for x in r])]
    if near:
        groups = {
            "boat": np.concatenate([rows((3232, 3512)), *m.new["boat"]]),
            "frame": np.concatenate(m.new["frame"]),
            "east": rows((3524, 3608)),
            "west": rows((3658, 3746)),
            "timber": rows((3796, 3889)),
        }
        still = rows((160, 3232), (3608, 3658), (3746, 3796), (3889, len(m.t)))
    else:
        alive = lambda a, b: m.t[a:b][m.keep[a:b]]
        groups = {name: np.concatenate(m.new[name]) for name in ("boat", "frame")}
        groups |= {
            "east": np.concatenate([alive(940, 954), *m.new["east"]]),
            "west": np.concatenate([alive(954, 970), *m.new["west"]]),
        }
        still = rows((74, 924))
    points = {name: spots(t) for name, t in groups.items()}
    report = {"triangles": len(out)}
    for name, p in points.items():
        clear = np.linalg.norm(p[:, :2] - PLACE, axis=1).min()
        report[f"{name} from the unit"] = round(clear, 2)
        assert clear >= CLEAR, f"{level}: {name} stands {clear:.2f} from the unit"
        low = p[p[:, 2] < ARCH]
        assert np.abs(low[:, 0]).min() > CHANNEL, f"{level}: {name} blocks the channel"
    for name in ("boat", "frame"):
        p = points[name]
        assert p[:, 2].min() < WATER - 0.2 < 1 < p[:, 2].max(), f"{level}: {name} doesn't sit in the water"
        wet = p[p[:, 2] < 1.3]
        inside = (np.abs(wet[:, 0]).max() < SIDE - 0.3) and BACK + 0.4 < wet[:, 1].min() and wet[:, 1].max() < -6.7
        assert inside, f"{level}: {name} runs into the quay"
    for name in ("east", "west"):
        p = groups[name]["p"].reshape(-1, 3)
        foot = p[p[:, 2] < PAVING + 0.05]
        assert len(foot) and abs(foot[:, 2].min() - PAVING) < 1e-3, f"{level}: the {name} crane floats"
        assert np.abs(foot[:, 0]).min() > SIDE + 0.35, f"{level}: the {name} crane hangs over the water"
    names = list(points)
    for j, a in enumerate(names):
        for b in names[j + 1 :]:
            d = gap(points[a], points[b])
            report[f"{a} to {b}"] = round(d, 2)
            assert d > 0.3, f"{level}: {a} is {d:.2f} from {b}"
        # The paving and the coping aren't in this: a crane and the timber rest on them.
        walls = spots(still[(still["p"][..., 2].max(1) > 1.3) & (still["p"][..., 1].min(1) < 0)])
        d = gap(points[a], walls)
        report[f"{a} to what stood there"] = round(d, 2)
        assert a == "timber" or d > 0.15, f"{level}: {a} is {d:.2f} from what stood there"
    return report


def facing(t, backs, level):
    """The game draws a triangle from one side only. Every one must wind the way its corners' light says, and every new
    one must face away from what it covers."""
    p = t["p"].astype(float)
    out = np.cross(p[:, 2] - p[:, 0], p[:, 1] - p[:, 0])
    light = t["n"][..., :3].astype(float)
    wrong = ((out[:, None] * light).sum(2) <= 0).any(1)
    assert not wrong.any(), f"{level}: {wrong.sum()} triangles wind against their light"
    p, out = p[-len(backs) :], out[-len(backs) :]
    wrong = ((p.mean(1) - backs) * out).sum(1) <= 0
    assert not wrong.any(), f"{level}: {wrong.sum()} new triangles face inward"


def packed(t):
    """Give corners that are the same one place, in the order they first come."""
    flat = t.reshape(-1)
    _, first, where = np.unique(flat.view(f"V{CORNER.itemsize}"), return_index=True, return_inverse=True)
    order = np.argsort(first)
    place = np.empty_like(order)
    place[order] = np.arange(len(order))
    return flat[first[order]], place[where.ravel()].astype("<u2")


def build():
    manifest = json.loads(source("manifest.json"))
    raw = {name: source(name) for name in ("mesh.v", "mesh.i")}
    paint = source("paint.webp")
    for name, data in {**raw, "paint.webp": paint}.items():
        assert hashlib.sha256(data).hexdigest() == manifest["sha256"][name], name
    corners = np.frombuffer(raw["mesh.v"], CORNER)
    indices = np.frombuffer(raw["mesh.i"], "<u2")

    def read(level):
        (a, n), (b, k) = level["corners"], level["indices"]
        return corners[a : a + n].copy(), indices[b : b + k].reshape(-1, 3)

    land, plot = (manifest["models"][k] for k in ("land", "plot"))
    made = {"land": [], "plot": []}
    for depth, near in enumerate((True, False)):
        v, f = read(land["levels"][depth])
        m = Mesh(v, f)
        original = m.t.copy()
        basin(m, near)
        boats(m, near)
        quays(m, near)
        for key, value in check(m, near, original).items():
            print("near" if near else "far", key, value)
        known = m.all()
        # A plain plot is the same model on a base of its own, and takes nothing from the land.
        v, f = read(plot["levels"][depth])
        plain = known.copy()
        plain["extra"] = 0
        for kind, whole in (("land", known), ("plot", plain)):
            c, i = packed(whole)
            facing(c[i].reshape(-1, 3), m.backs(), f"{'near' if near else 'far'} {kind}")
        made["land"].append(known)
        made["plot"].append(np.concatenate([plain, v[f[-16:]]]))

    out = {"mesh.v": bytearray(), "mesh.i": bytearray()}
    for kind in ("land", "plot"):
        model = manifest["models"][kind]
        for level, t in zip(model["levels"], made[kind], strict=True):
            assert np.linalg.norm(t["p"][..., :2], axis=2).max() <= model["radius"] + 1e-2
            assert t["p"][..., 2].max() <= model["high"] + 1e-2
            v, i = packed(t)
            assert len(v) < 65536
            level["corners"] = [len(out["mesh.v"]) // CORNER.itemsize, len(v)]
            level["indices"] = [len(out["mesh.i"]) // 2, i.size]
            out["mesh.v"] += v.tobytes()
            out["mesh.i"] += i.tobytes()
    grown = sum(len(out[k]) - len(raw[k]) for k in out)
    print("bytes added", grown)
    assert grown <= GROWTH
    for name, data in out.items():
        manifest["sha256"][name] = hashlib.sha256(data).hexdigest()
    text = (json.dumps(manifest, sort_keys=True) + "\n").encode()
    return {**{k: bytes(d) for k, d in out.items()}, "paint.webp": paint, "manifest.json": text}


def main():
    files = build()
    if "--verify" in sys.argv[1:]:
        wrong = [name for name, data in files.items() if (PACK / name).read_bytes() != data]
        sys.exit(f"Not what this script builds: {', '.join(wrong)}" if wrong else print("The pack matches."))
    for name in ("mesh.v", "mesh.i", "manifest.json"):
        (PACK / name).write_bytes(files[name])


if __name__ == "__main__":
    main()
