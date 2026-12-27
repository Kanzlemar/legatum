## 2026-12-27: Adding models to a 3D pack whose generator is missing

- **Add to the end and leave the paint alone.** A pack's sheet is lossy WebP, so saving it again changes every older model. New shapes can take clean, fully opaque patches of what is on the sheet. `tools/art/waterworks/build.py` reads the old pack from a pinned commit, checks that it stays byte for byte the same, and has a `--verify` mode.
- **Check a patch's alpha before using it.** A clear texel shows the land through the model on known land, and brown filler on a plain plot.
- **A plain plot is its land model with `extra` set to 0, then the same 30 corners and 16 triangles of base.** `extra` holds the share of the land's own paint, so leaving it in would let a plot show what lies under it.
- **Front faces are clockwise.** A preview with the wrong winding shows hollow boxes; draw a shipped model beside yours to tell a wrong preview from a wrong model.
- **Set a prop from the surface of the level it stands in, never from a typed-in height.** The coarse level cuts corners off a bank, so a stake that stood on the fine bank hung over the coarse one. `contacts` in the builder checks that every part reaches the ground, by itself or through others, at both levels and on land and plot. Try such a check on faults put in on purpose: the first version missed a rope that ended short of its crane.
