## 2026-12-27: Adding models to a 3D pack whose generator is missing

- **Add to the end and leave the paint alone.** A pack's sheet is lossy WebP, so saving it again changes every older model. New shapes can take clean, fully opaque patches of what is on the sheet. `tools/art/waterworks/build.py` reads the old pack from a pinned commit, checks that it stays byte for byte the same, and has a `--verify` mode.
- **Check a patch's alpha before using it.** A clear texel shows the land through the model on known land, and brown filler on a plain plot.
- **A plain plot is its land model with `extra` set to 0, then the same 30 corners and 16 triangles of base.** `extra` holds the share of the land's own paint, so leaving it in would let a plot show what lies under it.
- **Front faces are clockwise.** A preview with the wrong winding shows hollow boxes; draw a shipped model beside yours to tell a wrong preview from a wrong model.
- **Set a prop from the surface of the level it stands in, never from a typed-in height.** The coarse level cuts corners off a bank, so a stake that stood on the fine bank hung over the coarse one. `contacts` in the builder checks that every part reaches the ground, by itself or through others, at both levels and on land and plot. Try such a check on faults put in on purpose: the first version missed a rope that ended short of its crane.

### At normal zoom a building site is about 60 pixels wide

The first waterworks sites looked right enlarged and failed a blind test on live 1.25x pictures. Someone who had not built them saw an abandoned dugout, a damaged timber shed and a ruined colonnade.

- **A bank in front hides what it encloses.** The camera looks down from the front, so a near bank 3.7 high covered the floor of the cut. Keep the near side low and put the height at the back.
- **Buttresses paler than their wall read as columns.** Give them the wall's own stone and keep them well below its top.
- **Few large shapes beat many small ones.** A post 0.5 wide is under a pixel. Stakes, baskets and props turned into the clutter that read as a ruin.
- **A gap in the middle of a wall reads as a ruin.** Put it off centre, step the courses down to it, and hang a block over it from a crane.
- **A row of pale heaps reads as tents or columns**, and a leaning ramp or jib as something collapsed. The second blind test failed on these. Keep spoil brown, broad and lower than 2.
- **Paving and pale walls round a channel read as a villa or fort.** Keep the floor dark and open at both ends, so that the channel is the first thing seen at every stage. Put buttresses behind the wall.
- **Judge a preview shrunk to the live size**, not the enlarged model.
- **Check an edge all along, not only at its corners.** Spoil heaps whose corners each touched an uneven bank still left gaps of up to 0.79 between them. Lower each corner to the lowest ground along its two edges.
- **Give a hanging load an underside,** and check that it touches nothing but its rope. The camera can go low enough to look up at it.
