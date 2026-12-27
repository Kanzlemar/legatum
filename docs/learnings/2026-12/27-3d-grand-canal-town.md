## 2026-12-27: Adding a building to a finished 3D wonder

- **The `place` in a pack's manifest is where a unit stands, and its map position is easy to misread.** The Grand Canal's `[7.3, -13.4]` is its open yard, not its bridge. The emptiest part of a wonder is often empty on purpose: check it against the largest stone (elephant and tank, radius 20), not only the mounted one (15.6).
- **Search for the spot on the mesh of both levels.** The coarse level cuts the bank's corners, so a footing that was level on the fine mesh hung over the rim of the coarse one. `tools/art/grand-canal/build.py` stops if the footing, the willow, the clearance or the way off the bridge is wrong at either level.
- **Blue roofs were a paint choice, not a lighting fault.** Every face of the pagoda's roofs has four corners of its own, so they could take slate that is already on the sheet without saving the lossy paint again.
