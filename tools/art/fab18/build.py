"""Give the finished Fab 18 its two stepped production buildings. Needs Python and NumPy.

    python3 tools/art/fab18/build.py            write the pack
    python3 tools/art/fab18/build.py --verify   build it again and compare it with the pack on disk

Run from the repository root. The shipped model is read from Git at a fixed commit, never from this script's own output, so
a second run cannot apply the change twice. The paint stays as it is, byte for byte: every new face points at paint already
on the sheet. Positions are x east, y south and z up from the middle of the hex, in map units.
"""

import argparse
import hashlib
import json
from pathlib import Path
import subprocess

import numpy as np

SOURCE = "db42803e11116f4ed74a2ba2ae29102f2fbd2680"
PACK = Path("assets/tabletop/landmark-fab18")
CORNER = np.dtype([("p", "<f4", 3), ("n", "i1", 4), ("uv", "<u2", 2), ("extra", "u1", 4)])
SHEET = [2048, 1024]
UNIT = np.array([0, -8.8])  # where a unit stands: `place` in the manifest
CLEAR, UPPER_CLEAR = 20.0, 22.6
MOST = (3300, 970)  # triangles on land, near and far
MOST_BYTES = 40_000

# The front wall comes forward from 14.02, and the outer side stops short so its corner stays on the pad.
WALL, FRONT, OUTER, INNER = 14.02, 16.5, 21.4, 9.22
FORWARD = FRONT - WALL
ROOF, UPPER = 9.44, 12.45
STEP = 13.4  # the upper storey's inner side, clear of the tails and pikes of units that strike from the yard
# Its footprint, clockwise seen from above. The corner behind the wing is cut off for the same reason.
STOREY = np.array([(STEP, 11.0), (19.6, 11.0), (OUTER, 13.7), (OUTER, FRONT), (STEP, FRONT)])

# Paint already on the sheet, in its pixels, as (left, top, right, bottom): near model, then far.
PAINT = {
    "front": ((857, 513, 941, 577), (1365, 280, 1425, 310)),  # the old front wall, all 14.11 of it
    "wall": ((608, 515, 717, 575), (1185, 282, 1263, 308)),
    "foot": ((2, 713, 87, 732), (1372, 393, 1434, 402)),
    "ledge": ((95, 445, 170, 500), (1264, 218, 1316, 240)),
    # Darker than the yard, so the two roofs stand off it. Both models use the one clean piece there is.
    "roof": ((1138, 218, 1172, 238), (1138, 218, 1172, 238)),
    # Darker again, for all that lies on top of the two upper storeys: at normal zoom they read as a pair of dark roofs.
    "cap": ((8, 370, 112, 428), (1196, 172, 1274, 197)),
    "rim": ((957, 937, 961, 941), (1290, 484, 1310, 487)),
    "side": ((450, 715, 464, 729), (1190, 405, 1200, 411)),
    "top": ((847, 760, 863, 771), (1251, 363, 1286, 372)),
    "pipe": ((54, 956, 99, 959), (1089, 467, 1099, 469)),
    "fan": ((307, 814, 313, 821), None),
}

# The corners of parts taken away or moved, by (first, last) in each source level: near, then far.
GONE = (
    [(268, 292), (726, 1062), (1526, 1606), (1822, 1846), (2280, 2616), (3084, 3164)],
    [(196, 216), (336, 436), (675, 695), (815, 915)]
    # The bridges' ends, hidden in the walls, make room for the cut corners.
    + [(k + a, k + a + 4) for k in (1030, 1050, 1070, 1110, 1130, 1150) for a in (0, 16)],
)
MOVED = (  # doors, their canopies, the sign and the wall's joints, which go with the front wall
    [(292, 304), (1606, 1634), (1846, 1858), (3164, 3192)],
    [(519, 535), (1002, 1018)],
)
TRUCK = ([(5004, 5076)], [(1616, 1656)])  # parked against the west block's corner
ROOFS = ([(184, 188), (1738, 1742)], [(152, 156), (631, 635)])  # the front blocks' roofs

# The two front blocks stay pale. The halls behind them and the link between them go darker, so the blocks read as a pair.
# Corners in fours, one face each: (near, far) for each patch.
DARKER = {
    "roof": (  # the halls' walls, the rims round their roofs and their stair towers
        [(112, 120), (124, 136), (188, 212), (216, 232), (236, 240), (380, 404), (652, 656), (1666, 1674), (1678, 1690)]
        + [(1742, 1766), (1770, 1786), (1790, 1794), (1934, 1958), (2126, 2130)],
        [(88, 108), (156, 188), (192, 196), (256, 276), (567, 587), (635, 667), (671, 675), (735, 755)],
    ),
    "cap": (  # the halls' roofs, then both bridges and their posts
        [(136, 140), (1690, 1694), (328, 332), (1882, 1886), (3204, 3500)],
        [(108, 112), (587, 591), (1034, 1046), (1054, 1066), (1074, 1086), (1090, 1110)]
        + [(1114, 1126), (1134, 1146), (1154, 1166), (1170, 1190)],
    ),
}


def source(name):
    return subprocess.check_output(["git", "show", f"{SOURCE}:{PACK}/{name}"])


def texels(u, v):
    return np.rint(np.stack([u, v], -1) * [65535 / SHEET[0], 65535 / SHEET[1]])


class Parts:
    """New pieces of the east block. The west one is their mirror image."""

    def __init__(self, far):
        self.far, self.corners, self.faces, self.boxes = far, [], [], []

    def patch(self, name):
        return PAINT[name][self.far]

    def add(self, p, n, uv, faces):
        p = np.asarray(p, float)
        n = np.broadcast_to(np.asarray(n, float), p.shape)
        c = np.zeros(len(p), CORNER)
        c["p"], c["uv"], c["n"][:, 3] = p, uv, 127
        c["n"][:, :3] = np.rint(127 * n / np.linalg.norm(n, axis=1, keepdims=True))
        # The pack's front faces are clockwise.
        f = np.asarray(faces)
        g = np.cross(p[f[:, 1]] - p[f[:, 0]], p[f[:, 2]] - p[f[:, 0]])
        wrong = (g * n[f[:, 0]]).sum(1) > 0
        f = np.where(wrong[:, None], f[:, ::-1], f)
        self.faces.append(f + sum(map(len, self.corners)))
        self.corners.append(c)

    def quad(self, p, n, rect):
        """Four corners from the paint's top left, clockwise round the patch."""
        a, b, c, d = rect
        self.add(p, n, texels(np.array([a, c, c, a]), np.array([b, b, d, d])), [[0, 1, 2], [0, 2, 3]])

    def box(self, name, lo, hi, faces, paint, top=None):
        """`faces` are of n, s, e, w and t. What is left out is hidden inside its neighbours."""
        (x, y, z), (X, Y, Z) = lo, hi
        self.boxes.append((name, lo, hi))
        side = self.patch(paint)
        for f in faces:
            p, n = {
                "s": ([(x, Y, Z), (X, Y, Z), (X, Y, z), (x, Y, z)], (0, 1, 0)),
                "n": ([(X, y, Z), (x, y, Z), (x, y, z), (X, y, z)], (0, -1, 0)),
                "e": ([(X, Y, Z), (X, y, Z), (X, y, z), (X, Y, z)], (1, 0, 0)),
                "w": ([(x, y, Z), (x, Y, Z), (x, Y, z), (x, y, z)], (-1, 0, 0)),
                "t": ([(x, y, Z), (X, y, Z), (X, Y, Z), (x, Y, Z)], (0, 0, 1)),
            }[f]
            self.quad(p, n, self.patch(top) if f == "t" and top else side)

    def pipe(self, name, path, r, cap=False, paint="pipe"):
        """A round pipe near by and a square one far off, along straight runs with mitred bends."""
        path = np.asarray(path, float)
        way = np.diff(path, axis=0)
        way /= np.linalg.norm(way, axis=1, keepdims=True)
        before, after = np.vstack([way[:1], way]), np.vstack([way, way[-1:]])
        across = np.stack([-(before + after)[:, 1], (before + after)[:, 0], 0 * before[:, 0]], 1)
        # Lengthen a bend's cut so that the runs keep their width.
        across /= (across * np.stack([-before[:, 1], before[:, 0], 0 * before[:, 0]], 1)).sum(1)[:, None]
        n = 4 if self.far else 8
        a = (np.arange(n) + 0.5) * 2 * np.pi / n
        wide = r / np.cos(np.pi / n)
        u0, v0, u1, v1 = self.patch(paint)
        for k in range(len(way)):
            for j in range(n):
                b = (j + 1) % n
                if self.far and np.sin((a[j] + a[b] + 2 * np.pi * (b == 0)) / 2) < -0.9:
                    continue  # its underside lies on the roof
                ring = lambda i, t: path[i] + across[i] * wide * np.cos(t) + [0, 0, wide * np.sin(t)]
                p = [ring(k, a[j]), ring(k + 1, a[j]), ring(k + 1, a[b]), ring(k, a[b])]
                side = np.array([-way[k][1], way[k][0], 0])
                m = (a[j] + a[b] + 2 * np.pi * (b == 0)) / 2
                t = np.array([m, m, m, m]) if self.far else np.array([a[j], a[j], m + np.pi / n, m + np.pi / n])
                normal = side * np.cos(t)[:, None] + np.array([0, 0, 1]) * np.sin(t)[:, None]
                self.add(p, normal, texels(np.array([u0, u1, u1, u0]), np.array([v0, v0, v1, v1])), [[0, 1, 2], [0, 2, 3]])
            self.boxes.append((name, path[k : k + 2].min(0) - r, path[k : k + 2].max(0) + r))
        if cap:  # close the start, which is wider than the pipe it takes over from
            t = np.cos(a)[:, None], np.sin(a)[:, None]
            p = path[0] + wide * (across[0] * t[0] + np.array([0, 0, 1]) * t[1])
            uv = texels((u0 + u1) / 2 + np.cos(a), (v0 + v1) / 2 + np.sin(a))
            self.add(p, -way[0], uv, [[0, j, j + 1] for j in range(1, n - 1)])

    def storey(self, plan, z, rim, thick):
        """Walls on any convex plan, a rim on top of them and a roof sunk inside it."""
        after = np.roll(plan, -1, 0)
        way = (after - plan) / np.linalg.norm(after - plan, axis=1, keepdims=True)
        out = np.stack([way[:, 1], -way[:, 0]], 1)
        # Each corner moves in along both walls that meet there.
        before = np.roll(out, 1, 0)
        inner = plan - thick * (out + before) / (1 + (out * before).sum(1))[:, None]
        for k in range(len(plan)):
            j = (k + 1) % len(plan)
            a, b, c, d = plan[k], plan[j], inner[j], inner[k]
            n = np.array([*out[k], 0])
            self.quad([(*a, rim), (*b, rim), (*b, z), (*a, z)], n, self.patch("wall"))
            self.quad([(*a, rim), (*b, rim), (*c, rim), (*d, rim)], (0, 0, 1), self.patch("rim"))
            self.quad([(*d, rim), (*c, rim), (*c, UPPER), (*d, UPPER)], -n, self.patch("wall"))
        u, v, U, V = self.patch("cap")
        share = (inner - inner.min(0)) / np.ptp(inner, axis=0)
        self.add(
            np.c_[inner, np.full(len(inner), UPPER)],
            (0, 0, 1),
            texels(u + (U - u) * share[:, 0], v + (V - v) * share[:, 1]),
            [[0, j, j + 1] for j in range(1, len(inner) - 1)],
        )
        self.boxes.append(("upper storey", (*plan.min(0), z), (*plan.max(0), rim)))
        self.boxes.append(("upper roof", (*inner.min(0), UPPER - 0.2), (*inner.max(0), UPPER)))

    def unit(self, name, x, y, X, Y, z, high, side="side", top="top"):
        """A large roof unit, with two fans in its top near by."""
        self.box(name, (x, y, z), (X, Y, z + high), "nsewt", side, top)
        if self.far:
            return
        long = X - x > Y - y
        for k in (0.25, 0.75):
            c = [x + (X - x) * (k if long else 0.5), y + (Y - y) * (0.5 if long else k), z + high + 0.03]
            a = np.arange(8) * np.pi / 4
            r = 0.21 * max(X - x, Y - y)
            u, v, U, V = self.patch("fan")
            self.add(
                np.array(c) + r * np.stack([np.cos(a), np.sin(a), 0 * a], 1),
                (0, 0, 1),
                texels((u + U) / 2 + (U - u) / 2 * np.cos(a), (v + V) / 2 + (V - v) / 2 * np.sin(a)),
                [[0, j, j + 1] for j in range(1, 7)],
            )

    def done(self, mirror):
        c, f = np.concatenate(self.corners), np.vstack(self.faces)
        if mirror:
            c = c.copy()
            c["p"][:, 0] *= -1
            c["n"][:, 0] *= -1
            f = f[:, ::-1]
        return c, f


def block(far):
    """The east block's new front, its upper storey and its roof services."""
    b = Parts(far)
    # The lower hall comes forward at today's height. Its front keeps the old wall's own paint.
    b.box("hall", (INNER, WALL, 1.8), (OUTER, FRONT, ROOF), "ew", "wall")
    u, v, U, V = b.patch("front")
    b.quad(
        [(INNER, FRONT, ROOF), (OUTER, FRONT, ROOF), (OUTER, FRONT, 1.8), (INNER, FRONT, 1.8)],
        (0, 1, 0),
        (u, v, u + (U - u) * (OUTER - INNER) / 14.11, V),
    )
    b.box("hall roof", (INNER, WALL, 9), (STEP, FRONT, ROOF), "t", "roof")
    b.box("foot", (9.07, 14.16, -0.4), (21.55, 16.64, 1.8), "sewt", "foot", "ledge")
    # The rim round the lower roof runs on as a band across the front.
    # Far off, the side rims run to the corners and close its ends.
    end = 16.74 if far else 16.26
    b.box("front rim", (8.98, 16.26, 9.4), (21.64, 16.74, 10.15), "st" if far else "nsewt", "rim")
    b.box("inner rim", (8.98, 14.02, 9.4), (9.46, end, 10.15), "ewt", "rim")
    b.box("outer rim", (21.16, 13.78, 9.4), (21.64, end, 10.15), "et" if far else "ent", "rim")
    b.box("old rim", (21.64, 13.78, 9.4), (23.33, 14.26, 10.15), "st" if far else "nst", "rim")
    # The upper storey, with a rim of its own round a sunk roof.
    b.storey(STOREY, 9.4, 12.95, 0.45)
    # One trunk pipe from the wing's own pipe, along the roof and into the upper storey.
    b.pipe("trunk", [(19.2, 0.36, 10.08), (19.2, 3.42, 10.08), (17.1, 3.42, 10.08), (17.1, 11.2, 10.08)], 0.65, cap=True)
    b.unit("roof unit", 20.1, 0.8, 22.5, 3.4, ROOF, 1.1)
    if far:
        b.unit("upper unit", 14.3, 13.2, 20.2, 15.6, UPPER, 1.35, "cap", "cap")
    else:
        b.unit("upper unit", 14.3, 13.2, 16.7, 15.6, UPPER, 1.35, "cap", "cap")
        b.unit("upper unit", 17.8, 13.2, 20.2, 15.6, UPPER, 1.35, "cap", "cap")
        b.pipe("upper pipe", [(16.5, 14.4, 12.98), (18.0, 14.4, 12.98)], 0.5)
    return b


def link(far):
    """The trunk pipe on top of the front bridge, into both blocks."""
    b = Parts(far)
    b.pipe("link pipe", [(-9.4, 11.9, 8.5), (9.4, 11.9, 8.5)], 0.6, paint="cap")
    return b


def span(ranges):
    return np.concatenate([np.arange(a, b) for a, b in ranges])


def rebuild(v, faces, far):
    old = v.copy()
    keep = np.ones(len(v), bool)
    keep[span(GONE[far])] = False
    moved, truck, roofs = span(MOVED[far]), span(TRUCK[far]), span(ROOFS[far])
    v["p"][moved, 1] += FORWARD
    v["p"][truck, 0] += 0.3
    # The old roof has the shade of the pipes that left painted on it.
    u0, v0, u1, v1 = PAINT["roof"][far]
    x, y = np.abs(v["p"][roofs, 0]), v["p"][roofs, 1]
    v["uv"][roofs] = texels(np.where(x < 16, u0, u1), np.where(y < 10, v0, v1))
    same = keep.copy()
    same[np.concatenate([moved, truck, roofs])] = False
    for name, ranges in DARKER.items():
        part, (u0, v0, u1, v1) = span(ranges[far]), PAINT[name][far]
        assert same[part].all(), "a part is painted twice, or is gone"
        uv = v["uv"][part].astype(float).reshape(-1, 4, 2)
        share = ((uv - uv.min(1, keepdims=True)) / np.ptp(uv, axis=1, keepdims=True)).reshape(-1, 2)
        v["uv"][part] = texels(u0 + (u1 - u0) * share[:, 0], v0 + (v1 - v0) * share[:, 1])
        assert all((v[k][part] == old[k][part]).all() for k in ("p", "n", "extra"))
        same[part] = False
    # Nothing else may change, to the last bit.
    assert (v[same] == old[same]).all()
    whole = keep[faces]
    assert (whole.all(1) | ~whole.any(1)).all(), "a part was cut in two"
    faces = np.cumsum(keep)[faces[whole.all(1)]] - 1
    v = v[keep]
    b, l = block(far), link(far)
    check_parts(b, l)
    for part, tris in (b.done(False), b.done(True), l.done(False)):
        faces = np.vstack([faces, tris + len(v)])
        v = np.concatenate([v, part])
    return v, faces


def check_parts(b, l):
    boxes = b.boxes + l.boxes
    for name, lo, hi in boxes:
        near = np.clip(UNIT, lo[:2], hi[:2])
        gap = np.hypot(*(near - UNIT))
        assert gap >= (UPPER_CLEAR if name.startswith("upper") else CLEAR), f"{name} is {gap:.2f} from the unit"
        assert hi[2] < 14.2, f"{name} is too high"
    # Every part stands in, on or against what holds it.
    hall = ((9.22, 6.62, 1.8), (23.33, 14.02, ROOF))
    wing = ((15.46, -12.67, 1.8), (23.33, 6.62, ROOF))
    at = {}
    for name, lo, hi in boxes:
        at.setdefault(name, []).append((np.array(lo), np.array(hi)))
    holds = {
        "hall": [hall], "hall roof": at["hall"], "foot": at["hall"], "front rim": at["hall"], "inner rim": at["hall"],
        "outer rim": at["hall"], "old rim": [hall], "upper storey": [hall], "upper roof": at["upper storey"],
        "upper unit": at["upper roof"], "upper pipe": at["upper unit"], "roof unit": [wing], "link pipe": [hall],
    }  # fmt: skip
    for name, hosts in holds.items():
        for lo, hi in at.get(name, []):
            assert any((lo <= np.array(H) + 0.011).all() and (hi >= np.array(h) - 0.011).all() for h, H in hosts), f"{name} floats"
    assert at["trunk"][-1][1][1] > at["upper storey"][0][0][1], "the trunk stops short of the upper storey"
    assert at["trunk"][0][0][2] <= wing[1][2], "the trunk floats"
    assert at["link pipe"][0][0][2] <= 8.0, "the pipe floats over the bridge"


def build():
    manifest = json.loads(source("manifest.json"))
    for name in ("mesh.v", "mesh.i", "paint.webp"):
        assert hashlib.sha256(source(name)).hexdigest() == manifest["sha256"][name], name
    corners = np.frombuffer(source("mesh.v"), CORNER)
    indices = np.frombuffer(source("mesh.i"), "<u2")
    land, plot = manifest["models"]["land"], manifest["models"]["plot"]
    made = {"land": [], "plot": []}
    for far, (here, plain) in enumerate(zip(land["levels"], plot["levels"], strict=True)):
        (a, n), (b, m) = here["corners"], here["indices"]
        v, f = rebuild(corners[a : a + n].copy(), indices[b : b + m].reshape(-1, 3), far)
        assert len(f) <= MOST[far], f"{len(f)} triangles"
        assert np.hypot(*v["p"][:, :2].T).max() <= land["radius"] and v["p"][:, 2].max() <= land["high"] + 1e-5
        g = np.cross(v["p"][f[:, 1]] - v["p"][f[:, 0]], v["p"][f[:, 2]] - v["p"][f[:, 0]])
        assert ((g * v["n"][f[:, 0], :3]).sum(1) < 0).all(), "a face is inside out"
        made["land"].append((v, f))
        # The plain plot is the same model, all of it in its own paint, on 16 triangles of base.
        (c, q), (d, r) = plain["corners"], plain["indices"]
        base, tris = corners[c + n : c + q], indices[d + m : d + r].reshape(-1, 3).astype(int)
        w = v.copy()
        w["extra"] = 0
        made["plot"].append((np.concatenate([w, base]), np.vstack([f, tris - n + len(w)])))
    out, first, start = {"mesh.v": b"", "mesh.i": b""}, 0, 0
    for name in ("land", "plot"):
        for level, (v, f) in zip(manifest["models"][name]["levels"], made[name], strict=True):
            level["corners"], level["indices"] = [first, len(v)], [start, f.size]
            first, start = first + len(v), start + f.size
            out["mesh.v"] += v.tobytes()
            out["mesh.i"] += f.astype("<u2").tobytes()
    for name, data in out.items():
        manifest["sha256"][name] = hashlib.sha256(data).hexdigest()
    out["manifest.json"] = (json.dumps(manifest, sort_keys=True) + "\n").encode()
    grown = sum(len(data) - len(source(name)) for name, data in out.items())
    assert grown <= MOST_BYTES, f"{grown} bytes more"
    print(json.dumps({"triangles": {k: [len(f) for _, f in made[k]] for k in made}, "bytes_added": grown}))
    out["paint.webp"] = source("paint.webp")
    return out


def main():
    ask = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    ask.add_argument("--verify", action="store_true", help="compare with the pack on disk and write nothing")
    verify = ask.parse_args().verify
    for name, data in build().items():
        if verify:
            assert (PACK / name).read_bytes() == data, f"{name} differs"
        elif name != "paint.webp":
            (PACK / name).write_bytes(data)
        print(hashlib.sha256(data).hexdigest(), name)


if __name__ == "__main__":
    main()
