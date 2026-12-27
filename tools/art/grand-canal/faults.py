"""Put faults in the hall on purpose and see that `joins` in build.py stops on each, at both levels.

    python3 tools/art/grand-canal/faults.py

Run from the repository root. Writes nothing.
"""

import contextlib
import io
import sys

import numpy as np

import build


def move(names, kinds, up, where=lambda p: p[:, 2] > -np.inf):
    """Move the corners of some faces up or down, those that `where` picks."""

    def fault(tris, tags):
        for k, (name, kind) in enumerate(tags):
            if name in names and kind in kinds:
                tris[k, where(tris[k]), 2] += up
        return tris, tags

    return fault


def drop(name, kind):
    def fault(tris, tags):
        keep = [t != (name, kind) for t in tags]
        return tris[keep], [t for t, k in zip(tags, keep) if k]

    return fault


def floating(tris, tags):
    k = tags.index(("court wall", "wall"))
    return np.concatenate([tris, tris[k : k + 2] + [0, 1.5, 2]]), tags + [("court wall", "wall")] * 2


def high(p):
    return p[:, 2] > 5.9


def peak(p):
    return p[:, 2] > 8.3


BOTH, HALLS = (True, False), ("side hall", "rear hall")
# What is wrong, at which levels it can be, and part of what the check should say.
FAULTS = [
    ("side ridge tiles 0.178 too high", (True,), move(["side hall"], ["cap"], 0.208), "ridge tiles 0.178 above"),
    ("rear ridge tiles 0.158 too high", (True,), move(["rear hall"], ["cap"], 0.188), "ridge tiles 0.158 above"),
    ("side gables 0.25 low", BOTH, move(["side hall"], ["wall"], -0.25, peak), "short of the roof"),
    ("rear gable 0.25 low", BOTH, move(["rear hall"], ["wall"], -0.25, peak), "short of the roof"),
    ("side walls and gables 0.423 low", BOTH, move(["side hall"], ["wall"], -0.423, high), "0.423 short of the roof"),
    ("rear walls and gable 0.379 low", BOTH, move(["rear hall"], ["wall"], -0.379, high), "0.379 short of the roof"),
    ("roofs lifted 0.05", BOTH, move(HALLS, ["roof"], 0.05), "short of the roof"),
    ("walls through the roof", BOTH, move(["side hall"], ["wall"], 0.05, high), "-0.050 short of the roof"),
    ("walls off the footing", BOTH, move(["court wall"], ["wall"], 0.05), "0.050 off the footing"),
    ("a wall in the air", BOTH, floating, "off the footing"),
    ("soffits dropped", BOTH, move(HALLS, ["soffit"], -0.1), "an edge 0.100 from the roof"),
    ("no soffit", BOTH, drop("side hall", "soffit"), "the soffit stops short"),
    ("no roof", BOTH, drop("rear hall", "roof"), "has no roof"),
    ("rear roof through the side roof", BOTH, move(["rear hall"], ["roof", "wall", "soffit", "edge", "cap"], 0.6, high), "out of the side roof"),
]


def check(near, fault=None):
    model = build.hall(near)
    corners, faces = model.placed()
    tris = (corners["p"][faces].astype(float) - build.CORNER_OF_HALL) @ np.linalg.inv(build.FRAME)
    tags = list(model.tags)
    if fault:
        tris, tags = fault(tris, tags)
    try:
        with contextlib.redirect_stdout(io.StringIO()):
            build.joins(tris, tags, model.ridges, "fine" if near else "coarse")
    except AssertionError as stop:
        return str(stop)
    return ""


def main():
    missed = [check(near) for near in BOTH if check(near)]
    for name, levels, fault, words in FAULTS:
        for near in levels:
            said = check(near, fault)
            print(f"{'stopped' if words in said else 'MISSED'}: {name} -> {said or 'nothing'}")
            if words not in said:
                missed.append(name)
    sys.exit(f"Missed: {missed}" if missed else 0)


if __name__ == "__main__":
    main()
