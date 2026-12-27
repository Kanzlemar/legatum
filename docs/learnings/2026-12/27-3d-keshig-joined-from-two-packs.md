## 2026-12-27 — A new 3D figure can be joined from the shipped packs

- The lost source scripts don't block new units. A pack stores its figure at rest (pose zero is the identity), and joining the triangles at shared corners splits it into the same named parts on all three levels. `tools/art/keshig/build.py` takes the Cavalry's horse and the Composite Archer's body that way, reading both from Git at a pinned commit.
- Each level of a unit pack has its own part of the paint sheet, and most of the sheet is empty, so a second figure's paint fits beside the first. Flat trim (the rings of the base) samples a single point of the sheet: keep the texel under every corner, not only the area of the triangles, or the rings lose their colour.
- A mounted pack must keep 32 bones in the fixed order that `march.rs` and `idle.rs` know. A bow needs only four of the rider's: the string's tips hang on the bow hand, its middle on a bone of its own, so it bends while the limbs stay stiff.
- The map launches a shot at 0.35 of the strike. The Composite Archer's own arrow leaves at about 0.06, so its clip can't be reused for a unit whose arrow should be seen to leave.
- Sides: a piece faces +y (south) and `rest` turns it clockwise. At -1.4 the horse heads right with the rider's right side to the camera.
