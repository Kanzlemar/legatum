## 2026-12-28: 3D soldiers built from lofts and key poses (#3745)

`tools/art/tabletop/units/figure.py` makes a soldier's clothes, armour, hands and weapon as smooth tubes and shells round the old joints,
and his strike and fall from key poses. `pikes.py` uses it for four units. Faces, stone and walk stay from the old packs.

- **New shapes were smaller than repairs.** Torn plate and sleeves came from thinned-out sculpts, and paint could not hide them. Each part
  now has its own patch of paint, shared by all three copies. The packs went from 0.85 to 1.08 MB each down to 0.57 to 0.68 MB.
- **An arm that can't reach spoils more than its own row.** `idle.py` finds each joint by fitting it over all the rows. One row with a hand
  0.1 short makes it fail with "has no joint". `figure.py` lists every miss by clip and time, and refuses to save a final pack with one.
- **A model must not shoot its own arrow.** The map draws the shot. The Crossbowman's own bolt flew 157 units as well, so two were seen.
  Now it leaves the groove by shrinking to nothing just after 0.35, and the next one comes from the case at his belt.
- **A bolt that waits in a belt case is not held.** In `idle.py` it goes with the parts that follow the body, not with the hand's.
- **Polished plate needs a painted reflection.** Shaded grey reads as clay under the map's light. A light sky, a dark band at the horizon
  and a glint, chosen by the way the metal faces, make it steel.
