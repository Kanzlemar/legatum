"""Rework the finished Grand Canal: a walled courtyard hall on the south-east bank, and slate on the pagoda's roofs.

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
LIMITS = json.loads(Path(__file__).with_name("parts.json").read_text())["limits"]
CORNER = np.dtype([("p", "<f4", 3), ("n", "i1", 4), ("uv", "<u2", 2), ("extra", "u1", 4)])
SHEET = np.array([2048, 1024])
DENSITY = 7.6  # texels a unit, as on the older parts

ANGLE = np.radians(120)
FRAME = np.array([[np.cos(ANGLE), np.sin(ANGLE), 0], [np.sin(ANGLE), -np.cos(ANGLE), 0], [0, 0, 1]])
CORNER_OF_HALL = np.array([18.2, 5.0, 0])  # where s, t = 0 lies
SIZE = (10, 6)  # with the eaves
GROUND = 3.3
RIDGE = 10
UNIT = np.array([7.3, -13.4])  # `place` in the manifest: the middle of the open yard
# The end of the bridge: along its line, and across it. The way off it is kept clear up to 4 from its foot.
BRIDGE = np.array([[0.866, -0.5], [0.5, 0.866]])
WAY = ((7.6, 11.6), (7.6, 14.4))

# Clean, opaque patches of the sheet, in texels: left, top, right, bottom.
SLATE = (505, 741, 625, 759)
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
PAGODA = (-19.7, 4.1)
# The corners of its roof tiles and the caps over them, at each level.
PAGODA_ROOFS = [[(3429, 3629)], [(1190, 1250)]]


def source(name):
    return subprocess.check_output(["git", "show", f"{SOURCE}:{PACK}/{name}"])


def wave(x, size):
    """Back and forth over a patch, so that a long side never shows a join."""
    return size - np.abs(np.mod(x, 2 * size) - size)


class Model:
    """Flat faces, each with corners of its own."""

    def __init__(self):
        self.corners, self.faces, self.parts = [], [], []

    def part(self, name):
        self.parts.append((name, len(self.corners)))

    def face(self, points, patch, out, shift=0):
        """One flat triangle or four-cornered face. `out` is a direction it must look in; corners go in any one order round."""
        p = np.array(points, float)
        n = np.cross(p[1] - p[0], p[2] - p[0])
        n /= np.linalg.norm(n)
        if n @ np.array(out, float) < 0:
            p, n = p[::-1], -n
        # Along the face, level, and up its slope.
        along = np.cross([0, 0, 1], n)
        along = along / np.linalg.norm(along) if np.linalg.norm(along) > 0.05 else np.array([1.0, 0, 0])
        up = np.cross(n, along)
        a, b, c, d = patch
        u, v = p @ along, p @ up
        tall = min(DENSITY, (d - b) / max(np.ptp(v), 0.01))
        uv = np.stack([a + wave((u - u.min()) * DENSITY + shift, c - a), b + (v.max() - v) * tall], 1)
        k = len(self.corners)
        for q, t in zip(p, uv):
            self.corners.append((q, n, t))
        # Front faces are clockwise. The frame mirrors, so it turns these about.
        for j in range(1, len(p) - 1):
            self.faces.append((k, k + j, k + j + 1))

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
            self.face([(s0, t0, z1), (s1, t0, z1), (s1, t1, z1), (s0, t1, z1)], top, (0, 0, 1))

    def roof(self, along, across, eave, ridge, line, near, shift=0, ends=(True, True)):
        """A gabled roof over `along` and `across`, swept up at its corners. `line` is 0 if its ridge runs with s."""

        def at(x, y, z):
            return (x, y, z) if line == 0 else (y, x, z)

        a, b = along
        middle, half = sum(across) / 2, (across[1] - across[0]) / 2
        rise = ridge - eave
        cuts = [a, a + 1.3, b - 1.3, b] if near else [a, b]
        rows = [(1, 0), (0.55, 0.33), (0, 1)] if near else [(1, 0), (0, 1)]

        def height(x, w, h):
            return eave + rise * h + (0.3 if near and w == 1 and x in along else 0)

        for side in (-1, 1):
            edge = middle + side * half
            for (w0, h0), (w1, h1) in zip(rows, rows[1:]):
                y0, y1 = middle + side * half * w0, middle + side * half * w1
                for x0, x1 in zip(cuts, cuts[1:]):
                    # Two triangles, as the swept corners are not flat.
                    q = [(x0, y0, w0, h0), (x1, y0, w0, h0), (x1, y1, w1, h1), (x0, y1, w1, h1)]
                    q = [at(x, y, height(x, w, h)) for x, y, w, h in q]
                    self.face(q[:3], SLATE, (0, 0, 1), shift + (x0 - a) * DENSITY)
                    self.face([q[0], q[2], q[3]], SLATE, (0, 0, 1), shift + (x0 - a) * DENSITY)
                if near:
                    # The edge of the tiles over each gable.
                    for x, out, shown in zip(along, (-1, 1), ends):
                        if shown:
                            z0, z1 = height(x, w0, h0), height(x, w1, h1)
                            self.face([at(x, y0, z0 - 0.28), at(x, y1, z1 - 0.28), at(x, y1, z1), at(x, y0, z0)], SHADE, at(out, 0, 0))
            # The soffit, dark, from the eave back past the wall.
            back = middle + side * (half - 0.7)
            self.face([at(a, edge, eave), at(b, edge, eave), at(b, back, eave), at(a, back, eave)], SHADE, (0, 0, -1))
            if near:
                # A ridge of darker tiles.
                foot = middle + side * 0.2
                self.face([at(a, foot, ridge - 0.12), at(b, foot, ridge - 0.12), at(b, middle, ridge + 0.4),
                           at(a, middle, ridge + 0.4)], SLATE, at(0, side, 0.2), 90)  # fmt: skip

    def gable(self, x, across, eave, ridge, line, out):
        middle = sum(across) / 2
        tri = [(x, across[0], eave), (x, across[1], eave), (x, middle, ridge)]
        self.face(tri if line == 0 else [(b, a, z) for a, b, z in tri], PLASTER, out)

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
    floor = GROUND + 0.35
    m.part("footing")
    m.box((0.5, 9.5), (0.45, 5.55), (GROUND - 0.05, floor), FOOTING, PAVING)

    m.part("side hall")
    eave, wall = 6.75, 7.0
    m.box((0.6, 9.4), (3.2, 5.45), (floor, wall), {"w": TIMBER, "e": PLASTER, "n": PLASTER, "s": PLASTER})
    m.gable(0.6, (3.2, 5.45), wall, 8.55, 0, (-1, 0, 0))
    m.gable(9.4, (3.2, 5.45), wall, 8.55, 0, (1, 0, 0))
    m.roof((0, 10), (2.65, 6), eave, 8.8, 0, near)

    m.part("rear hall")
    eave, wall = 6.35, 6.6
    m.box((0.6, 3.0), (0.55, 3.3), (floor, wall), {"w": PLASTER, "n": PLASTER, "s": TIMBER}, open_="e")
    m.gable(0.55, (0.6, 3.0), wall, 8.1, 1, (0, -1, 0))
    m.roof((0, 4.3), (0.05, 3.55), eave, 8.35, 1, near, 40, ends=(True, False))

    m.part("court wall")
    top = 5.1
    m.box((2.9, 5.2), (0.5, 0.9), (floor, top), PLASTER, SLATE, open_="n")
    m.box((6.9, 9.45), (0.5, 0.9), (floor, top), PLASTER, SLATE)
    m.box((9.05, 9.45), (0.9, 3.3), (floor, top), PLASTER, SLATE, open_="we")
    if near:
        m.part("gate")
        m.box((5.1, 7.0), (0.55, 0.85), (floor, 5.6), TIMBER)
        m.roof((4.8, 7.3), (0.1, 1.3), 5.5, 6.25, 0, False, 20)
        # Pale piers between the doors of the two fronts.
        m.part("piers")
        for x in (4.0, 5.4, 6.8, 8.2):
            m.box((x, x + 0.28), (3.05, 3.25), (floor, 6.8), PLASTER, open_="e")
        for y in (1.15, 2.2):
            m.box((2.95, 3.15), (y, y + 0.28), (floor, 6.4), PLASTER, open_="n")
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
    return np.where(inside, z, -1).max(0)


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
            # One brightness to a face, so the folds of the strip never cross one.
            u = a + 6 + (across - across.min()) * min(DENSITY, (c - a - 12) / np.ptp(across)) + 9 * (k // 4 % 3)
            w = b + down * min(DENSITY, (d - b) / np.ptp(down))
            v["uv"][k : k + 4] = np.rint(np.stack([np.minimum(u, c), w], 1) / SHEET * 65535)


def shapes(v, f):
    """Each triangle as the bytes of its three corners, in an order of their own, for comparing."""
    return sorted(v[f].tobytes()[k : k + 72] for k in range(0, 72 * len(f), 72))


def land(v, f, near):
    old_v, old_f, v = v, f, v.copy()
    slate(v, near)
    which = willow_of(v, f, near)
    moved = np.zeros(len(v), bool)
    keep = which < 0
    for k, (_, shift, _) in enumerate(WILLOWS):
        if shift:
            own = np.unique(f[which == k])
            assert not np.intersect1d(own, f[which != k]).size, "a willow shares corners"
            v["p"][own, :2] += np.array(shift, "<f4")
            moved[own] = True
            keep |= which == k
    m = hall(near)
    new_v, new_f = m.placed()
    f = f[keep]
    used = np.unique(f)
    order = np.full(len(v), -1)
    order[used] = np.arange(len(used))
    whole = np.concatenate([v[used], new_v]), np.vstack([order[f], new_f + len(used)])

    # Everything else must be as it was.
    tiles = np.zeros(len(v), bool)
    for a, b in PAGODA_ROOFS[0 if near else 1]:
        tiles[a:b] = True
    old = (which < 0) & ~tiles[old_f].any(1)
    count = len(f)
    same = ~(moved | tiles)[used][whole[1][:count]].any(1)
    assert shapes(old_v, old_f[old]) == shapes(whole[0], whole[1][:count][same]), "an old part changed"
    tree = v["p"][old_f[[bool(k >= 0 and WILLOWS[k][1]) for k in which]]].astype(float)
    check(whole, m, which, old_v, old_f, tree, near)
    return whole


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
    # Every part of the hall touches the ground or another part that does.
    local = [np.array([p for p, _, _ in m.corners[a:b]]) for (_, a), (_, b) in zip(m.parts, m.parts[1:] + [("", len(m.corners))])]
    boxes = [(p.min(0) - 0.02, p.max(0) + 0.02) for p in local]
    held = {k for k, (a, _) in enumerate(boxes) if a[2] <= GROUND}
    while more := {
        k for k in range(len(boxes)) if k not in held
        and any((boxes[k][0] <= boxes[j][1]).all() and (boxes[k][1] >= boxes[j][0]).all() for j in held)
    }:  # fmt: skip
        held |= more
    assert len(held) == len(boxes), f"{level}: part of the hall hangs in the air"
    assert all(p[:, 2].min() <= GROUND + 0.36 for p in local), f"{level}: a wall stops short of the footing"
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
