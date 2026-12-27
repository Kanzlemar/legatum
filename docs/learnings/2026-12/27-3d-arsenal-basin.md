## 2026-12-27: Opening the Venetian Arsenal's basin on the 3D map

- **Judge the far copy first.** On an ordinary screen at 1.25x the map draws the far copy (970 triangles), where the boat was a flat brown diamond. Two hulls beside an open channel read there only because the far copy has them too: a dark boat and a pale rim round a dark hold.
- **Shadows are painted into the sheet.** The old boat's shadow lay in the basin's own patch of paint, in both copies. A moved part leaves its shadow behind unless the surface under it takes its paint from a clean patch.
- **The far copy had no walls under its coping, and crane arms without posts.** A wider basin would have shown both. Buried ends of the coping and quads that lay twice in the same place paid for the walls, the posts and the hulls.
- **Lay a cut surface's paint out from its old corners.** The paving's map is flat, so a least-squares fit gives any new corner its place, and what is left of the paving doesn't change.
- The original scripts aren't in this checkout, and a rebuild from them would lose this work. `python3 tools/art/venetian-arsenal/build.py` starts from the pinned pack in Git, checks distances, the channel and both budgets, and `--verify` compares the result with the shipped files.
