## 2026-12-27: Siege gear has to read in its far copy

- **Design the far copy first.** The board draws the near copy above 3.4 device pixels a map unit, so at 1.25x every screen shows the far
  one, and a plain screen shows it at 2.4x too. A part that tells a piece apart needs about 0.8 units there. Thinner rope vanishes.
- **A stripe finer than a pixel turns a cord into beads.** Wound rope suits the Catapult's thick springs. The slings need a plain pale cord.
- **Compare outlines, not boxes.** The gear stands about 16 to 24 degrees askew in its own pack, so a straight box that fits its extents still
  sticks out at the corners. `tools/art/siege-gear/build.py` compares how far the new and old outlines reach in 360 directions, one
  a degree, and allows less than 0.01 units over. It does so for the whole piece and again for the part under 3.2 units, which is what
  meets a unit's base. That is a sampled check with a tolerance, not proof that nothing sticks out.
- **An outline check says nothing about gaps.** A closed bed fills ground that open timbers left free, so a town's Walls can meet the new
  shape where they passed through a gap in the old one. Check contact with the parts themselves, in towns of several sizes and ages.
  The foot of the Walls is up to 3.4 units high here: a bed raised above that, with the wheels standing clear below, lets it pass.
- **Passing a contrast number is not being recognised.** The first version met the contrast aim in most views and was named 0 times in 15.
  What it lacked was one light shape against one dark one, with open ground around it. Texture inside a 20 pixel shape is noise.
- **Test the size before the shapes.** The second version raised contrast to 1.16 to 1.70 of the paintings' and still got no clear name in 15.
  At 1.25x the old outline is about 21 pixels wide at most, where the painted Catapult and Bombard are 36, and the tester could not name every
  painting even at that size. Shrink the painting to the room there is and test that first. It costs nothing and shows whether art can pass.
- The pack's triangles run counter-clockwise from outside in left-handed axes. A preview with the usual rule draws the inside of every
  piece, and it looks plausible: dark, with the wheels cut off.
