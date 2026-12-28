"""What biplane.py and fighter.py share: a real aircraft's inches on the map, its hull, a sheet of 1024 by 1024, its attack and its
loss, and the check of the model against the real type's measurements. The rest comes from propellers.py.

Inches count `aft` from the tip of the nose, `side` from the middle and `up` from the thrust line."""
import argparse
import hashlib
import json
import subprocess
from io import BytesIO
from pathlib import Path

import numpy as np
from PIL import Image

import propellers
from propellers import CORNER, PI, ROOT, STONE, Craft, curve

AXIS = 22.775
SIZE = 1024
STONE_AT = 768  # The stone's picture, 256 by 256, stands in the top right corner.


class Scale:
    """Map units to an inch, and which inch behind the nose stands over the middle of the stone."""

    def __init__(self, unit, middle):
        self.unit, self.middle = unit, middle

    def y(self, aft):
        return (self.middle - np.asarray(aft, float)) * self.unit

    def z(self, up):
        return AXIS + np.asarray(up, float) * self.unit

    def at(self, aft, side, up):
        return np.stack(np.broadcast_arrays(np.asarray(side, float) * self.unit, self.y(aft), self.z(up)), -1)

    def inches(self, p):
        """aft, side and up of places on the map."""
        return self.middle - p[..., 1] / self.unit, p[..., 0] / self.unit, (p[..., 2] - AXIS) / self.unit

    def hull(self, table):
        """Rows of aft, half its width, the height of its widest line, how far it goes up and down from there, and how square it
        is above and below: 2 is round, 7 a box. `t` runs from -1 to 1 round it with 0 on top."""
        rows = np.asarray(sorted(table), float)
        first, last = rows[0, 0], rows[-1, 0]

        def place(s, t):
            s, t = np.broadcast_arrays(np.asarray(s, float), np.asarray(t, float))
            aft = first + s * (last - first)
            half, mid, up, down, above, below = np.moveaxis(curve(aft, table), -1, 0)
            c, d = np.cos(PI * t), np.sin(PI * t)
            bend = lambda v: np.sign(v) * np.maximum(np.abs(v), 1e-9) ** (2 / np.where(c > 0, above, below))
            return self.at(aft, half * bend(d), mid + np.where(c > 0, up, down) * bend(c))

        place.share = lambda aft: (np.asarray(aft, float) - first) / (last - first)
        return place

    def edges(self, front, back):
        """The outline of a wing or a fin, from {inches along it: aft}."""
        (fa, fy), (ba, by) = (np.array(sorted(v.items()), float).T for v in (front, back))
        return lambda a: (self.y(np.interp(np.asarray(a) / self.unit, ba, by)), self.y(np.interp(np.asarray(a) / self.unit, fa, fy)))


class Sheet(propellers.Sheet):
    """Shelves round the stone's picture. Each texel is the middle of nine tries, so that thin lines stay clean."""

    def lay(self):
        x, y, high, pad = 0, 0, 0, 2 * self.BLEED
        for name, (w, h, _) in sorted(self.jobs.items(), key=lambda j: (-j[1][1], j[0])):
            right = STONE_AT if y < 256 else SIZE
            if x + w + pad > right:
                x, y, high = 0, y + high, 0
                right = STONE_AT if y < 256 else SIZE
            assert x + w + pad <= right and y + h + pad <= SIZE, f"no room for {name}: {w} by {h} at {y}"
            self.at[name] = (x + self.BLEED, y + self.BLEED, w, h)
            x, high = x + w + pad, max(high, h + pad)
        return y + high

    def uv(self, name, s, t):
        # `level` divides by the size of its own sheet.
        return super().uv(name, s, t) * propellers.SHEET / SIZE

    def paint(self, old):
        out = np.full((SIZE, SIZE, 3), [70, 66, 52.0])
        out[:256, STONE_AT:] = np.asarray(old.convert("RGB"))[:256, 512:768]
        b, tries = self.BLEED, (np.arange(3) + 0.5) / 3
        for name, (x, y, w, h) in self.at.items():
            rows, cols = (np.arange(-b, n + b)[:, None] + tries for n in (h, w))
            t, s = np.meshgrid(rows.ravel(), cols.ravel(), indexing="ij")
            c = self.jobs[name][2](np.clip(s / w, 0, 1), np.clip(t / h, 0, 1))
            c = np.clip(np.broadcast_to(c, s.shape + (3,)), 0, 255)
            out[y - b:y + h + b, x - b:x + w + b] = c.reshape(h + 2 * b, 3, w + 2 * b, 3, 3).mean((1, 3))
        return Image.fromarray(np.rint(out).astype("u1"))


def wires(m, name, lines, wide=0.045):
    """Rigging, a little thicker than life. Each line has its twin on the other side."""
    for a, b in lines:
        m.bar(name, a, b, (wide, wide), along=(0.3, 1, 0.2), sides=3, spot=((0.3, 0.1), (0.7, 0.9)), mirror=True, gloss=60)


def airscrew(m, name, hub, count, first, rows, root):
    """Blades from rows of radius, leading and trailing edge. Parts of their own, no thicker than the renderer takes for a blade
    (`THIN` in crates/render/src/board/flight.rs)."""
    for k in range(count):
        b = first + 2 * PI * k / count
        u, v = np.array([np.sin(b), 0, np.cos(b)]), np.array([np.cos(b), 0, -np.sin(b)])
        p, st, mid = [], [], []
        for r, lead, trail in rows:
            thick = 0.05 + 0.06 * (1 - r / rows[-1][0])
            for x, y, s in ((lead, 0.07, 0), (lead * 0.4 + trail * 0.6, 0.02 + thick, 0.5), (trail, -0.09, 1), (lead * 0.4 + trail * 0.6, -0.02 - thick, 0.5)):
                p.append(hub + r * u + x * v + np.array([0, y, 0]))
                st.append((s, r / rows[-1][0]))
                mid.append(hub + (r - 0.02) * u + (lead + trail) / 2 * v)
        n = len(rows)
        f = [t for i in range(n - 1) for j in range(4) for t in
             ((4 * i + j, 4 * i + (j + 1) % 4, 4 * i + 4 + (j + 1) % 4), (4 * i + j, 4 * i + 4 + (j + 1) % 4, 4 * i + 4 + j))]
        f += [(4 * n - 4, 4 * n - 3, 4 * n - 2), (4 * n - 4, 4 * n - 2, 4 * n - 1)]
        m.add(p, f, name, st, mid, 60, 60)
    assert rows[0][0] >= root


# ---------------------------------------------------------------- movement

def moved(nose, bank, turn, x, y, z):
    """Nose down, the +x wing down and a turn toward it, in degrees about the middle of the aircraft, then a shift."""
    a, b, c = np.radians([nose, bank, turn])
    pitch = np.array([[1, 0, 0], [0, np.cos(a), np.sin(a)], [0, -np.sin(a), np.cos(a)]])
    roll = np.array([[np.cos(b), 0, np.sin(b)], [0, 1, 0], [-np.sin(b), 0, np.cos(b)]])
    yaw = np.array([[np.cos(c), np.sin(c), 0], [-np.sin(c), np.cos(c), 0], [0, 0, 1]])
    r, pivot = yaw @ pitch @ roll, np.array([0, 0, AXIS])
    return np.c_[r, pivot + [x, y, z] - r @ pivot]


def poses(places, strike, fall):
    """The rows of the pack: at rest, 36 of the attack and 30 of the loss. A wreck never goes into the stone or the ground: from
    where it would, it lies on it."""
    out = np.tile(np.eye(3, 4), (67, 2, 1, 1))
    for i in range(36):
        out[1 + i, 1] = moved(*curve(i / 35, strike))
    p = np.unique(np.round(places, 2), axis=0)
    for i in range(30):
        m = moved(*curve(i / 29, fall))
        q = p @ m[:, :3].T + m[:, 3]
        floor = np.where(np.hypot(q[:, 0], q[:, 1]) < 13.1, STONE, 0.1)
        m[2, 3] += max((floor - q[:, 2]).max(), 0)
        out[37 + i, 1] = m
    out[[0, 1, 36, 37]] = np.eye(3, 4)
    return out.astype("<f4")


# ---------------------------------------------------------------- the check, and the pack

def measure(name, craft, scale):
    """Hold the near copy against the real type. A size may be 5% off, a place 1.5% of the length."""
    listed = json.loads((Path(__file__).parent / f"{name}-parts.json").read_text())
    length, wrong = listed["length"], []
    for part, row in listed["parts"].items():
        p = np.concatenate([c.reshape(-1, 3) for c, (patch, _) in zip(craft.p, craft.uv) if patch in row["patches"]])
        aft, side, up = scale.inches(p)
        got = {"front": aft.min(), "back": aft.max(), "half": np.abs(side).max(), "low": up.min(), "high": up.max()}
        got |= {"long": got["back"] - got["front"], "tall": got["high"] - got["low"]}
        for what, want in row.items():
            if what == "patches":
                continue
            room = 0.05 * want if what in ("half", "long", "tall") else 0.015 * length
            if abs(got[what] - want) > room:
                wrong.append(f"{part}: {what} {got[what]:.1f} in, should be {want}")
    if wrong:
        raise SystemExit(f"{name} is not true to its type:\n  " + "\n  ".join(wrong))


def earlier(name, stand):
    """What stays of the first packs, from Git: the list, each copy's stone and swept stand, and the paint they share. The stand's
    foot stays on the stone and its tip follows the aircraft."""
    def source(pack, file):
        return subprocess.check_output(["git", "-C", str(ROOT), "show", f"{propellers.SOURCE}:assets/tabletop/unit-{pack}/{file}"])

    v, i = np.frombuffer(source(stand, "mesh.v"), CORNER), np.frombuffer(source(stand, "mesh.i"), "<u2")
    skin, stands = np.frombuffer(source(stand, "skin.v"), "u1").reshape(-1, 8), []
    for row in json.loads(source(stand, "manifest.json"))["models"][stand]["levels"]:
        (a, n), (b, c) = row["corners"], row["indices"]
        own, hold, f = v[a:a + n], skin[a:a + n], i[b:b + c].reshape(-1, 3)
        flies = (hold[:, 0] == 1) & (hold[:, 4] == 255)
        keep = np.cumsum(~flies) - 1
        stands.append((own[~flies], keep[f[~flies[f].any(1)]], hold[~flies]))
    return json.loads(source(name, "manifest.json")), stands, Image.open(BytesIO(source(stand, "paint.webp")))


def build(name, draw, scale, stand, strike, fall, doc):
    """`stand` is the earlier pack whose stand it takes, from Git as propellers.py has it."""
    ask = argparse.ArgumentParser(description=doc, formatter_class=argparse.RawDescriptionHelpFormatter)
    ask.add_argument("--out", type=Path, default=ROOT / "assets/tabletop")
    ask.add_argument("--rough", action="store_true", help="a quick look, with coarse soft shadows")
    ask = ask.parse_args()
    manifest, stands, old = earlier(name, stand)
    sheet = Sheet()
    crafts = [Craft(sheet, near) for near in (True, False)]
    for craft in crafts:
        draw(craft)
    measure(name, crafts[0], scale)
    used = sheet.lay()
    light = np.concatenate(crafts[0].p)
    files, rows, every = {"mesh.v": bytearray(), "mesh.i": bytearray(), "skin.v": bytearray()}, [], []
    held = np.array([1, 0, 0, 0, 255, 0, 0, 0], "u1")
    for craft, (stone, faces, hold) in zip(crafts, stands):
        v, f = propellers.level(craft, light, 8 if ask.rough else 48)
        stone = stone.copy()
        at = stone["uv"] / 65535 * propellers.SHEET + [STONE_AT - 512, 0]
        stone["uv"] = np.rint(at / SIZE * 65535)
        rows.append({"corners": [len(files["mesh.v"]) // 24, len(v) + len(stone)], "indices": [len(files["mesh.i"]) // 2, f.size + faces.size]})
        files["mesh.v"] += v.tobytes() + stone.tobytes()
        files["mesh.i"] += np.concatenate([f.ravel(), faces.ravel() + len(v)]).astype("<u2").tobytes()
        files["skin.v"] += np.tile(held, (len(v), 1)).tobytes() + hold.tobytes()
        every += [v["p"], stone["p"]]
    places = np.concatenate(every).astype(float)
    manifest["models"] = {name: {"high": round(float(places[:, 2].max()), 3), "levels": rows,
                                 "radius": round(float(np.hypot(places[:, 0], places[:, 1]).max()), 3)}}
    picture = BytesIO()
    sheet.paint(old).save(picture, "WEBP", quality=manifest["paint"]["quality"], method=6)
    manifest["paint"]["size"] = [SIZE, SIZE]
    files |= {"paint.webp": picture.getvalue(), "poses.f32": poses(light.reshape(-1, 3), strike, fall).tobytes()}
    out = ask.out / f"unit-{name}"
    out.mkdir(parents=True, exist_ok=True)
    for file, data in files.items():
        (out / file).write_bytes(data)
        manifest["sha256"][file] = hashlib.sha256(data).hexdigest()
    (out / "manifest.json").write_text(json.dumps(manifest, sort_keys=True) + "\n")
    print(name, "triangles", [r["indices"][1] // 3 for r in rows], "corners", [r["corners"][1] for r in rows], "bytes",
          sum(map(len, files.values())), "radius", manifest["models"][name]["radius"], "high", manifest["models"][name]["high"], "sheet", used)
