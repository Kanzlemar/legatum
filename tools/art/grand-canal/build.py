"""Rework the finished Grand Canal: a walled courtyard hall on the south-east bank, slate on the pagoda's roofs, and a
clearer view of the water south of the bridge.

    python3 tools/art/grand-canal/build.py            write assets/tabletop/landmark-grandcanal
    python3 tools/art/grand-canal/build.py --verify   check the shipped files against a fresh build

Run from the repository root with Python and NumPy. The older model is read from Git at SOURCE, never from this
script's own output, and everything not named here keeps its exact corners. The paint is not saved again: new
parts take clean patches that are already on the sheet. No network is used.

The hall is laid out square to the end of the bridge: `s` runs along its long side to the south-south-west, `t` away
from the bridge, `z` up. Positions on the map are x east and y south from the middle of the hex.
"""

import hashlib
import json
from pathlib import Path
import subprocess
import sys

import numpy as np

SOURCE = "db42803e11116f4ed74a2ba2ae29102f2fbd2680"
PACK = Path("assets/tabletop/landmark-grandcanal")
PARTS = json.loads(Path(__file__).with_name("parts.json").read_text())
LIMITS = PARTS["limits"]
CORNER = np.dtype([("p", "<f4", 3), ("n", "i1", 4), ("uv", "<u2", 2), ("extra", "u1", 4)])
SHEET = np.array([2048, 1024])
DENSITY = 7.6  # texels a unit, as on the older parts

ANGLE = np.radians(120)
FRAME = np.array([[np.cos(ANGLE), np.sin(ANGLE), 0], [np.sin(ANGLE), -np.cos(ANGLE), 0], [0, 0, 1]])
CORNER_OF_HALL = np.array([18.2, 5.0, 0])  # where s, t = 0 lies
SIZE = PARTS["model"]["footprint_with_eaves"]
GROUND = 3.3
FOOT = 0.35  # the footing's top over the ground
RIDGE = 10
TOUCH = 0.01  # two faces this near are joined
UNIT = np.array([7.3, -13.4])  # `place` in the manifest: the middle of the open yard
# The end of the bridge: along its line, and across it. The way off it is kept clear up to 4 from its foot.
BRIDGE = np.array([[0.866, -0.5], [0.5, 0.866]])
WAY = ((7.6, 11.6), (7.6, 14.4))

# Clean, opaque patches of the sheet, in texels: left, top, right, bottom.
# The grey slab for the roofs lies turned on the sheet: a patch of its own, turned about its middle so that its joints run
# along the eaves. It is lighter than the slate of the painting, as the game's light darkens it.
SLATE = (0, 0, 44, 32)
SLATE_MIDDLE, SLATE_TURN = np.array([44, 383]), np.radians(-30)
PLASTER = (84, 358, 138, 520)
FOOTING = (20, 350, 72, 414)
PAVING = (84, 440, 138, 545)
TIMBER = (735, 681, 780, 706)
SHADE = (735, 681, 746, 700)

# The willows of this bank: where each stood, how far it moves or None if it goes, and its triangles at each level as
# (trunk, leaves), each from the first up to the last.
WILLOWS = [
    ((16.9, -1.7), (5.6, 4.7), [((2063, 2070), (3493, 3645)), ((753, 760), (929, 956))]),
    ((17.8, 3.4), None, [((2055, 2062), (3292, 3492)), ((745, 752), (901, 928))]),
    ((14.3, 13.6), None, [((2047, 2054), (2995, 3291)), ((737, 744), (873, 900))]),
]
# The four willows that stay exactly as they were, on the west and south, as triangles: trunks, then leaves.
STAYING = [[(2015, 2046), (2071, 2994)], [(705, 736), (761, 872)]]
# The timber barrier at the south end of the canal, as its corners, and how its heights change: down to the bank behind it,
# which it closes, and no further. Its posts and top rail end up just over that.
BARRIER = [(2793, 3036), (858, 997)]
BARRIER_CUT = [(0, 4.4, 5.8), (0, 3.4, 3.75)]  # points to go between, not the highest corners
# The boat that hid the water south of the bridge, as triangles. The two on the open water stay.
BOAT = [[(1607, 1644), (1903, 1916)], [(535, 556), (667, 672)]]
PAGODA = (-19.7, 4.1)
# The corners of its roof tiles and the caps over them, at each level.
PAGODA_ROOFS = [[(3429, 3629)], [(1190, 1250)]]


def source(name):
    return subprocess.check_output(["git", "show", f"{SOURCE}:{PACK}/{name}"])


def wave(x, size):
    """Back and forth over a patch, so that a long side never shows a join."""
    return size - np.abs(np.mod(x, 2 * size) - size)


def texels(patch, uv):
    """A place in a patch, as a place on the sheet."""
    if patch != SLATE:
        return uv
    c, s = np.cos(SLATE_TURN), np.sin(SLATE_TURN)
    return (uv - np.array(SLATE[2:]) / 2) @ np.array([[c, s], [-s, c]]) + SLATE_MIDDLE


class Model:
    """Flat faces, each with corners of its own."""

    def __init__(self):
        # `tags` says of every triangle which part it belongs to and what it is there. `ridges` has the way each roof runs.
        self.corners, self.faces, self.tags, self.ridges = [], [], [], {}

    def part(self, name):
        self.name, self.kind = name, "wall"

    def face(self, points, patch, out, shift=0):
        """One flat triangle or four-cornered face. `out` is a direction it must look in; corners go in any one order round."""
        p = np.array(points, float)
        n = np.cross(p[1] - p[0], p[2] - p[0])
        n /= np.linalg.norm(n)
        if n @ np.array(out, float) < 0:
            p, n = np.roll(p[::-1], 1, 0), -n
        # Along the face, level, and up its slope.
        along = np.cross([0, 0, 1], n)
        along = along / np.linalg.norm(along) if np.linalg.norm(along) > 0.05 else np.array([1.0, 0, 0])
        up = np.cross(n, along)
        a, b, c, d = patch
        u, v = p @ along, p @ up
        tall = min(DENSITY, (d - b) / max(np.ptp(v), 0.01))
        uv = np.stack([a + wave((u - u.min()) * DENSITY + shift, c - a), b + (v.max() - v) * tall], 1)
        uv = texels(patch, uv)
        k = len(self.corners)
        for q, t in zip(p, uv):
            self.corners.append((q, n, t))
        # Front faces are clockwise. The frame mirrors, so it turns these about.
        for j in range(1, len(p) - 1):
            self.faces.append((k, k + j, k + j + 1))
            self.tags.append((self.name, self.kind))

    def box(self, s, t, z, sides, top=None, open_=""):
        """An upright box. `sides` is its patch, or one for each of the four sides in `open_` order w, e, n, s."""
        (s0, s1), (t0, t1), (z0, z1) = s, t, z
        walls = {
            "w": ([(s0, t0), (s1, t0)], (0, -1, 0)),
            "e": ([(s0, t1), (s1, t1)], (0, 1, 0)),
            "n": ([(s0, t0), (s0, t1)], (-1, 0, 0)),
            "s": ([(s1, t0), (s1, t1)], (1, 0, 0)),
        }
        for key, ((a, b), out) in walls.items():
            if key not in open_:
                patch = sides[key] if isinstance(sides, dict) else sides
                self.face([(*a, z0), (*b, z0), (*b, z1), (*a, z1)], patch, out, shift=7 * len(self.faces))
        if top:
            self.kind = "top"
            self.face([(s0, t0, z1), (s1, t0, z1), (s1, t1, z1), (s0, t1, z1)], top, (0, 0, 1))
            self.kind = "wall"

    def roofed(self, along, across, walls, eave, ridge, line, near, sides, shift=0, stop=None, cap=False):
        """Walls and the gabled roof on them, over `along` and `across`. `line` is 0 if the ridge runs with s. `walls` is how
        far the walls stand in from the edges of the roof: at its ends, and at its eaves. They rise as far as the roof's
        own surface. With `stop` the far end has no gable: its walls stop there, at a neighbour's, and its roof runs on in."""

        def at(x, y, z):
            return (x, y, z) if line == 0 else (y, x, z)

        self.ridges[self.name] = line
        a, b = along
        middle, half = sum(across) / 2, (across[1] - across[0]) / 2
        # Across the roof, from the eave to the ridge, each as shares of its half width and of its rise.
        rows = [(1, 0), (0.55, 0.33), (0, 1)] if near else [(1, 0), (0, 1)]

        def surface(y):
            """The height of the roof this far from its middle."""
            w, h = zip(*rows[::-1])
            return eave + (ridge - eave) * np.interp(y / half, w, h)

        ends = (True, stop is None)
        inset, reach = walls
        floor = GROUND + FOOT
        x0, x1 = a + inset, b - inset if ends[1] else b
        y0, y1 = across[0] + reach, across[1] - reach
        out, top = half - reach, surface(half - reach)
        gables, eaves = ("ns", "we") if line == 0 else ("we", "ns")
        box = ((x0, x1), (y0, y1)) if line == 0 else ((y0, y1), (x0, stop or x1))
        self.box(*box, (floor, top), sides, open_="" if ends[1] else gables[1])
        # A gable follows the roof up from the wall under it.
        knees = [half * w for w, _ in rows if 0 < w * half < out]
        for x, way, shown in zip((x0, x1), (-1, 1), ends):
            if shown:
                edge = [-out, *(-k for k in knees), 0, *knees[::-1], out]
                ring = [at(x, middle + y, surface(abs(y))) for y in edge]
                self.face([at(x, middle, top), *ring] if near else ring, sides[gables[way > 0]], at(way, 0, 0))

        # The corners sweep up, outside the walls only.
        cuts = [a, x0, x1, b] if near and ends[1] else [a, x0, b] if near else [a, b]
        swept = [x for x, shown in zip(along, ends) if near and shown]

        def height(x, w):
            return surface(w * half) + (0.3 if w == 1 and x in swept else 0)

        for side in (-1, 1):
            self.kind = "roof"
            for (w0, _), (w1, _) in zip(rows, rows[1:]):
                y0, y1 = middle + side * half * w0, middle + side * half * w1
                for x0, x1 in zip(cuts, cuts[1:]):
                    # Two triangles, as the swept corners are not flat.
                    q = [at(x, y, height(x, w)) for x, y, w in [(x0, y0, w0), (x1, y0, w0), (x1, y1, w1), (x0, y1, w1)]]
                    self.face(q[:3], SLATE, (0, 0, 1), shift + (x0 - a) * DENSITY)
                    self.face([q[0], q[2], q[3]], SLATE, (0, 0, 1), shift + (x0 - a) * DENSITY)
                for x, way in zip(along, (-1, 1)):
                    # The edge of the tiles over each gable.
                    if x in swept:
                        self.kind = "edge"
                        z0, z1 = height(x, w0), height(x, w1)
                        self.face([at(x, y0, z0 - 0.28), at(x, y1, z1 - 0.28), at(x, y1, z1), at(x, y0, z0)], SHADE, at(way, 0, 0))
                        self.kind = "roof"
            # The soffit, dark, from the edge of the eave back past the wall.
            self.kind = "soffit"
            edge, back = middle + side * half, middle + side * (out - 0.1)
            for x0, x1 in zip(cuts, cuts[1:]):
                q = [at(x0, edge, height(x0, 1)), at(x1, edge, height(x1, 1)), at(x1, back, eave), at(x0, back, eave)]
                if height(x0, 1) == height(x1, 1):
                    self.face(q, SHADE, (0, 0, -1))
                else:
                    self.face(q[:3], SHADE, (0, 0, -1))
                    self.face([q[0], q[2], q[3]], SHADE, (0, 0, -1))
            if cap:
                # A ridge of darker tiles, set a little into the roof.
                self.kind = "cap"
                foot, low = middle + side * 0.2, surface(0.2) - 0.03
                self.face([at(a, foot, low), at(b, foot, low), at(b, middle, ridge + 0.4), at(a, middle, ridge + 0.4)],
                          SLATE, at(0, side, 0.2), 90)  # fmt: skip
        self.kind = "wall"

    def placed(self):
        out = np.zeros(len(self.corners), CORNER)
        p, n, uv = (np.array(x) for x in zip(*self.corners))
        out["p"] = p @ FRAME + CORNER_OF_HALL
        out["n"][:, :3] = np.rint(127 * n @ FRAME)
        out["n"][:, 3] = 127
        out["uv"] = np.rint(uv / SHEET * 65535)
        return out, np.array(self.faces)


def hall(near):
    """An L of two halls: the rear one along t at low s, the side one along s at high t. Low walls close the court."""
    m = Model()
    floor = GROUND + FOOT
    m.part("footing")
    m.box((0.5, 9.5), (0.45, 5.55), (GROUND - 0.05, floor), FOOTING, PAVING)

    m.part("side hall")
    sides = {"w": TIMBER, "e": PLASTER, "n": PLASTER, "s": PLASTER}
    m.roofed((0, 10), (2.65, 6), (0.6, 0.55), 7.45, 9.5, 0, near, sides, cap=near)
    m.part("rear hall")
    sides = {"w": PLASTER, "n": PLASTER, "s": TIMBER}
    m.roofed((0.05, 4.3), (0.05, 3.55), (0.5, 0.55), 7.05, 9.05, 1, near, sides, 40, stop=3.2, cap=near)

    m.part("court wall")
    top = 5.1
    m.box((2.9, 5.2), (0.5, 0.9), (floor, top), PLASTER, SLATE, open_="n")
    m.box((6.9, 9.45), (0.5, 0.9), (floor, top), PLASTER, SLATE)
    m.box((9.05, 9.45), (0.9, 3.3), (floor, top), PLASTER, SLATE, open_="we")
    m.part("gate")
    if near:
        m.roofed((4.8, 7.3), (0.1, 1.3), (0.3, 0.45), 5.5, 6.25, 0, False, dict.fromkeys("wens", TIMBER), 20)
        # Pale piers between the doors of the two fronts.
        m.part("piers")
        for x in (4.0, 5.4, 6.8, 8.2):
            m.box((x, x + 0.28), (3.05, 3.25), (floor, 7.5), PLASTER, open_="e")
        for y in (1.15, 2.2):
            m.box((2.95, 3.15), (y, y + 0.28), (floor, 7.1), PLASTER, open_="n")
    else:
        m.box((5.2, 6.9), (0.5, 0.9), (floor, top), TIMBER, SLATE, open_="ns")
    return m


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
    return np.where(inside, z, -1).max(0, initial=-1)


def reach(tris, at):
    """How near triangles come to a point, seen from above."""
    a, b = tris[:, :, :2], np.roll(tris, -1, 1)[:, :, :2]
    along = b - a
    k = ((at - a) * along).sum(2) / np.maximum((along**2).sum(2), 1e-12)
    edges = np.linalg.norm(a + np.clip(k, 0, 1)[..., None] * along - at, axis=2).min()
    return 0.0 if (heights(tris, at[None, :2]) > -1).any() else edges


def rectangle(s, t, step=0.25):
    """Points over a part of the hall's plan, on the map."""
    s, t = (np.linspace(a, b, int((b - a) / step) + 1) for a, b in (s, t))
    s, t = (x.ravel() for x in np.meshgrid(s, t))
    return np.stack([s, t, 0 * s], 1) @ FRAME + CORNER_OF_HALL


def willow_of(v, f, near):
    """The willow of this bank each triangle belongs to, or -1."""
    which = np.full(len(f), -1)
    for k, (at, _, spans) in enumerate(WILLOWS):
        for first, last in spans[0 if near else 1]:
            which[first : last + 1] = k
            middle = v["p"][f[first : last + 1]].mean((0, 1))[:2]
            assert np.linalg.norm(middle - at) < 1.5, "these are not that willow's triangles"
        assert (np.linalg.norm(v["p"][f[which == k]][..., :2] - at, axis=2) < 6).all(), "a willow reaches too far"
    return which


def slate(v, near):
    """Repaint the pagoda's roofs. Every face there has four corners of its own, kept in order."""
    for first, end in PAGODA_ROOFS[0 if near else 1]:
        for k in range(first, end, 4):
            p = v["p"][k : k + 4].astype(float)
            n = np.cross(p[2] - p[0], p[1] - p[0])
            n /= np.linalg.norm(n)
            along = np.cross([0, 0, 1], n)
            along = along / np.linalg.norm(along) if np.linalg.norm(along) > 0.05 else np.array([1.0, 0, 0])
            up = np.cross(n, along)
            a, b, c, d = SLATE
            down = (p @ up).max() - p @ up
            across = (p - [*PAGODA, 0]) @ along
            u = a + (across - across.min()) * min(DENSITY, (c - a) / np.ptp(across))
            w = b + down * min(DENSITY, (d - b) / np.ptp(down))
            v["uv"][k : k + 4] = np.rint(texels(SLATE, np.stack([u, w], 1)) / SHEET * 65535)


def shapes(v, f):
    """Each triangle as the bytes of its three corners, in an order of their own, for comparing."""
    return sorted(v[f].tobytes()[k : k + 72] for k in range(0, 72 * len(f), 72))


def spans(ranges, size):
    """The members of ranges from the first up to the last, as a mask."""
    out = np.zeros(size, bool)
    for first, last in ranges:
        out[first : last + 1] = True
    return out


def land(v, f, near):
    k = 0 if near else 1
    old_v, old_f, v = v, f, v.copy()
    tiles = spans([(a, b - 1) for a, b in PAGODA_ROOFS[k]], len(v))
    at = v["p"][tiles]
    on = (np.linalg.norm(at[:, :2] - PAGODA, axis=1) < 8.5) & (at[:, 2] > 6.9) & (at[:, 2] < 17.2)
    assert on.all() and (np.ptp(at.reshape(-1, 4, 3)[..., 2], axis=1) < 3).all(), "these are not the pagoda's roofs"
    barrier = spans([BARRIER[k]], len(v))
    boat = spans(BOAT[k], len(f))
    which = willow_of(v, f, near)
    slate(v, near)
    v["p"][barrier, 2] = np.interp(v["p"][barrier, 2], *BARRIER_CUT)
    moved = np.zeros(len(v), bool)
    keep = (which < 0) & ~boat
    for j, (_, shift, _) in enumerate(WILLOWS):
        if shift:
            own = np.unique(f[which == j])
            assert not np.intersect1d(own, f[which != j]).size, "a willow shares corners"
            v["p"][own, :2] += np.array(shift, "<f4")
            moved[own] = True
            keep |= which == j

    # What changes is what parts.json lists, and only in the way it says. Nothing shares a corner with a changed part.
    for corners, same in ((tiles, ("p", "n", "extra")), (barrier, ("n", "uv", "extra")), (moved, ("n", "uv", "extra"))):
        mixed = corners[old_f]
        assert (mixed.all(1) == mixed.any(1)).all(), "a changed part shares corners"
        assert all((v[x][corners] == old_v[x][corners]).all() for x in same), "a part changed in another way"
    assert (v["p"][barrier, :2] == old_v["p"][barrier, :2]).all() and (v["p"][moved, 2] == old_v["p"][moved, 2]).all()
    changed = tiles | barrier | moved
    assert (v[~changed] == old_v[~changed]).all(), "an old part changed"

    m = hall(near)
    new_v, new_f = m.placed()
    f = f[keep]
    used = np.unique(f)
    order = np.full(len(v), -1)
    order[used] = np.arange(len(used))
    whole = np.concatenate([v[used], new_v]), np.vstack([order[f], new_f + len(used)])

    # Everything else is still there, corner for corner, in the finished mesh: the other willows, bridge, yard and water.
    gone = boat | (which >= 0)
    rest = ~gone & ~changed[old_f].any(1)
    count = len(f)
    same = ~changed[used][whole[1][:count]].any(1)
    assert shapes(old_v, old_f[rest]) == shapes(whole[0], whole[1][:count][same]), "an old part changed"
    assert rest[spans(STAYING[k], len(old_f))].all(), "a willow that stays was changed"
    tree = v["p"][old_f[[bool(j >= 0 and WILLOWS[j][1]) for j in which]]].astype(float)
    south_end(old_v, old_f, v, barrier, boat, near)
    check(whole, m, which, old_v, old_f, tree, near)
    print(f"{'fine' if near else 'coarse'}: {rest.sum()} old triangles unchanged, {boat.sum()} of the boat out")
    return whole


def south_end(old_v, old_f, v, barrier, boat, near):
    """The barrier still hides the open end of the canal, and what went was the boat south of the bridge."""
    level = "fine" if near else "coarse"
    wall = v["p"][old_f[barrier[old_f].all(1)]].astype(float)
    assert wall[..., 2].max() < 3.8 and wall[..., 2].min() == 0, f"{level}: the barrier has the wrong height"
    # Its boards keep their plan and still stand from the ground up to the top of the bank.
    boards = wall[(np.ptp(wall[..., 2], axis=1) > 3) & (wall[..., 2].max(1) < 3.5)]
    assert len(boards) >= 8, f"{level}: the barrier has lost its boards"
    assert boards[..., 2].max(1).min() > GROUND, f"{level}: a gap over the barrier's boards"
    p = old_v["p"][old_f[boat]]
    assert p[..., 2].min() > 0.8 and p[..., 2].max() < 3.8 and p[..., 1].min() > 11, f"{level}: that is not the south boat"


def columns(tris, axis, at):
    """The heights upright triangles cover at each place `at` along one axis, as joined spans from the lowest up."""
    out = []
    for x in at:
        spans = []
        for t in tris:
            zs = []
            for p, q in zip(t, np.roll(t, -1, 0)):
                if min(p[axis], q[axis]) <= x <= max(p[axis], q[axis]) and abs(p[axis] - q[axis]) > 1e-4:
                    zs.append(p[2] + (x - p[axis]) / (q[axis] - p[axis]) * (q[2] - p[2]))
            if len(zs) > 1:
                spans.append((min(zs), max(zs)))
        whole = []
        for low, high in sorted(spans):
            if whole and low <= whole[-1][1] + TOUCH:
                whole[-1][1] = max(whole[-1][1], high)
            else:
                whole.append([low, high])
        out.append(whole)
    return out


def joins(tris, tags, ridges, level):
    """Every join of the hall, measured on the finished mesh turned back to s and t: feet on the footing, walls and
    gables up to the roof over them, ridge tiles in the roof, edges and soffits closed, and the rear roof run in under
    the side roof. Nothing here uses the numbers the parts were built from."""

    def of(name, *kinds):
        return tris[[n == name and k in kinds for n, k in tags]]

    def along_edges(t, count=9):
        k = np.linspace(0, 1, count)[:, None, None, None]
        return t[None] * (1 - k) + np.roll(t, -1, 1)[None] * k

    footing = of("footing", "top")
    names = dict.fromkeys(n for n, _ in tags)
    assert [n for n in names if n in ("side hall", "rear hall")] == ["side hall", "rear hall"], f"{level}: a roof is missing"
    worst = {"foot": 0.0, "roof": 0.0, "cap": 0.0}
    for name in names:
        if name == "footing":
            continue
        walls, roof = of(name, "wall"), of(name, "roof")
        assert len(roof) or name not in ridges, f"{level}: {name} has no roof"
        planes = {}
        for t in walls:
            axis = int(np.ptp(t[:, 0]) < np.ptp(t[:, 1]))
            assert np.ptp(t[:, 1 - axis]) < 1e-3, f"{level}: {name} has a wall that leans"
            planes.setdefault((axis, round(t[0, 1 - axis], 2)), []).append(t)
        for (axis, plane), group in planes.items():
            ends = np.unique(np.round([(t[:, axis].min(), t[:, axis].max()) for t in group], 3))
            at = np.unique(np.concatenate([np.linspace(a + 0.002, b - 0.002, 13) for a, b in zip(ends, ends[1:])]))
            for x, spans in zip(at, columns(group, axis, at)):
                if not spans:
                    continue  # between two walls in one line
                where = f"{level}: {name}, wall at {'ts'[axis]} {plane}, {'st'[axis]} {x:.2f}"
                assert len(spans) == 1, f"{where}: a gap of {spans[1][0] - spans[0][1]:.3f} in it"
                point = np.array([[x, plane] if axis == 0 else [plane, x]])
                foot = spans[0][0] - heights(footing, point)[0]
                assert abs(foot) <= TOUCH, f"{where}: {foot:.3f} off the footing"
                worst["foot"] = max(worst["foot"], abs(foot))
                if len(roof):
                    gap = heights(roof, point)[0] - spans[0][1]
                    assert abs(gap) <= TOUCH, f"{where}: {gap:.3f} short of the roof"
                    worst["roof"] = max(worst["roof"], abs(gap))
                    if axis == ridges[name]:
                        under = heights(of(name, "soffit"), point)[0]
                        assert spans[0][0] < under < spans[0][1], f"{where}: the soffit stops short of it"
        feet = walls.reshape(-1, 3)
        for p in of(name, "top").reshape(-1, 3):
            assert np.linalg.norm(feet - p, axis=1).min() <= TOUCH, f"{level}: the top of {name} is off its walls"
        for t in of(name, "soffit", "edge"):
            over = np.linalg.norm(roof.reshape(-1, 1, 3) - t, axis=2).min()
            assert over <= TOUCH, f"{level}: {name}, an edge {over:.3f} from the roof"
        cap = of(name, "cap")
        for side in (-1, 1) if len(cap) else ():
            across = 1 - ridges[name]
            middle = cap[:, :, across].mean()
            half = cap[side * (cap[:, :, across].mean(1) - middle) > 0]
            points = along_edges(half).reshape(-1, 3)
            points = points[points[:, 2] < points[:, 2].min() + 1e-3]
            # Just inside the ends, where the roof stops too.
            points[:, :2] += 1e-3 * (cap.reshape(-1, 3).mean(0) - points)[:, :2]
            gap = points[:, 2] - heights(roof, points)
            assert gap.max() <= 0, f"{level}: {name}, ridge tiles {gap.max():.3f} above the roof"
            assert gap.min() > -0.1, f"{level}: {name}, ridge tiles {-gap.min():.3f} deep in the roof"
            worst["cap"] = max(worst["cap"], -gap.min())
    # The rear roof ends inside the side hall.
    inner = of("rear hall", "roof", "cap", "soffit").reshape(-1, 3)
    inner = inner[inner[:, 1] > inner[:, 1].max() - 1e-3]
    over = (inner[:, 2] - heights(of("side hall", "roof"), inner)).max()
    assert over <= TOUCH, f"{level}: the end of the rear roof stands {over:.3f} out of the side roof"
    print(f"{level}: joins open by at most {worst['foot']:.4f} at the feet and {worst['roof']:.4f} at the roofs; "
          f"ridge tiles sunk {worst['cap']:.3f}")  # fmt: skip


def check(whole, m, which, old_v, old_f, tree, near):
    level = "fine" if near else "coarse"
    v, f = whole
    new = v["p"][f[-len(m.faces) :]].astype(float)
    old = old_v["p"][old_f[which < 0]].astype(float)
    # The footing stands in level ground, with nothing older over it, and nothing hangs over the water.
    under = heights(old, rectangle((0.5, 9.5), (0.45, 5.55)))
    assert under.min() > GROUND - 0.03 and under.max() < GROUND + 0.03, f"{level}: the footing leaves the level bank"
    over = heights(old, rectangle((0, SIZE[0]), (0, SIZE[1])))
    assert over.min() > 2 and over.max() < 3.6, f"{level}: something older stands under the eaves"
    joins((new - CORNER_OF_HALL) @ np.linalg.inv(FRAME), m.tags, m.ridges, level)
    # Clear of a unit in the yard and of the way off the bridge.
    clear = reach(new, UNIT)
    clear_tree = reach(tree, UNIT)
    # The willow that came back stands in level ground and clear of the eaves.
    foot = tree[tree.min((1, 2)) < GROUND + 0.1].reshape(-1, 3)
    foot = foot[foot[:, 2] < GROUND + 0.1]
    assert len(foot) and np.abs(heights(old, foot) - foot[:, 2]).max() < 0.05, f"{level}: the willow is off the ground"
    plan = np.linalg.inv(FRAME)
    leaves = (tree.reshape(-1, 3) - CORNER_OF_HALL) @ plan
    inside = (leaves[:, 0] > 0) & (leaves[:, 0] < SIZE[0]) & (leaves[:, 1] > 0) & (leaves[:, 1] < SIZE[1])
    assert not inside.any(), f"{level}: the willow grows through the hall"
    assert min(clear, clear_tree) >= LIMITS["clear_of_a_unit"], f"{level}: only {clear:.1f} from a unit"
    along, across = (rectangle((0, SIZE[0]), (0, SIZE[1]))[:, :2] @ BRIDGE.T).T
    (a, b), (c, d) = WAY
    assert not ((along < b) & (across > c) & (across < d)).any(), f"{level}: the hall stands before the bridge"
    assert new[..., 2].max() < RIDGE, f"{level}: the ridge is too high"
    limit = LIMITS["land_triangles"][0 if near else 1]
    assert len(f) <= limit, f"{level}: {len(f)} triangles, over {limit}"
    print(f"{level}: {len(f)} triangles, {len(v)} corners; hall {len(m.faces)}, {clear:.2f} from a unit, willow {clear_tree:.2f}")


def build():
    manifest = json.loads(source("manifest.json"))
    raw = {name: source(name) for name in manifest["sha256"]}
    for name, data in raw.items():
        assert hashlib.sha256(data).hexdigest() == manifest["sha256"][name], f"{name} is not the pinned source"
    corners, indices = np.frombuffer(raw["mesh.v"], CORNER), np.frombuffer(raw["mesh.i"], "<u2")

    def level(model, k):
        x = manifest["models"][model]["levels"][k]
        (a, n), (b, c) = x["corners"], x["indices"]
        return corners[a : a + n], indices[b : b + c].reshape(-1, 3).astype(int)

    lands, plots = [], []
    for k in (0, 1):
        v, f = level("land", k)
        pv, pf = level("plot", k)
        plain = v.copy()
        plain["extra"] = 0
        assert (pv[: len(v)] == plain).all() and (pf[: len(f)] == f).all(), "the old plot is not the old land"
        base = pv[len(v) :], pf[len(f) :] - len(v)
        assert base[1].min() >= 0
        v, f = land(v, f, k == 0)
        lands.append((v, f))
        plain = v.copy()
        plain["extra"] = 0
        plots.append((np.concatenate([plain, base[0]]), np.vstack([f, base[1] + len(v)])))

    out = {"mesh.v": bytearray(), "mesh.i": bytearray()}
    for name, levels in (("land", lands), ("plot", plots)):
        for x, (v, f) in zip(manifest["models"][name]["levels"], levels):
            x["corners"] = [len(out["mesh.v"]) // CORNER.itemsize, len(v)]
            x["indices"] = [len(out["mesh.i"]) // 2, f.size]
            out["mesh.v"] += v.tobytes()
            out["mesh.i"] += f.astype("<u2").tobytes()
        # The outline and the height are the old ones.
        p = np.concatenate([v["p"] for v, _ in levels])
        assert np.linalg.norm(p[:, :2], axis=1).max() <= manifest["models"][name]["radius"] + 1e-3
        assert p[:, 2].max() == manifest["models"][name]["high"]
    added = sum(map(len, out.values())) - len(raw["mesh.v"]) - len(raw["mesh.i"])
    assert added <= LIMITS["bytes_added"], f"{added} bytes added"
    print(f"{added:+} bytes")
    for name, data in out.items():
        manifest["sha256"][name] = hashlib.sha256(data).hexdigest()
    files = {name: bytes(data) for name, data in out.items()}
    return files | {"manifest.json": (json.dumps(manifest, sort_keys=True) + "\n").encode(), "paint.webp": raw["paint.webp"]}


def main():
    files = build()
    if "--verify" in sys.argv[1:]:
        wrong = [name for name, data in files.items() if (PACK / name).read_bytes() != data]
        sys.exit(f"Not what the script builds: {', '.join(wrong)}" if wrong else 0)
    for name, data in files.items():
        if name != "paint.webp":
            (PACK / name).write_bytes(data)


if __name__ == "__main__":
    main()
