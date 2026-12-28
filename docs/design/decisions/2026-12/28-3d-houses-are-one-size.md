# On the 3D map houses are one size, and large cities grow past their hex (2026-12-28)

**Decision (user).** A city of 10 with Walls looked smaller than a small Ancient town, because its houses were drawn at about half
the size. "Keep scale consistent across all cities", and "it's ok if the bigger cities grow beyond the border of the single hex
that they're in". The largest may reach about 40% into the hexes round it, smaller ones in proportion, and Walls go with them.

**What it means (lead).**

- **One house.** An ordinary house has the same bulk in every town, whatever its age, people or size. A larger city shows more
  houses, never smaller ones (only the two smallest Ancient towns tie, since the hamlet has sheds among its buildings). Walls and
  their towers are one size too.
- **Four sizes.** A town's room grows at the sizes where its look already changed. A small town keeps well inside its hex; the
  largest open one is about one and a half hexes across at its widest. Walled towns get a little more room, but Walls run
  straight between their corners: the largest are about 1.6 hexes from corner to corner, and 1.23 on average.
- **What it gives way to.** A city stays out of land the player has not seen, water, mountains, wonders, landmarks, camps, ruins and
  other cities. On such a side it stops at its own hex. Roads and units in the next hexes keep their places.
- **Next door.** Trees, fields and works in the neighbouring hexes make room. A mine or a camp turns to its far side.
- **The garrison** of a city well past its hex stands in the middle, on an open place among the houses. Two units stand there side
  by side. What needs more than the open place (a rider, a gun, a tank, two units, siege gear) has the houses under it make way
  until it leaves. A smaller town's garrison stands outside, before the houses, as before, also when the corners of its Walls pass
  the hex; two units stand beside each other there, and siege gear on its owner's right.
- **Caravans** come out at the gate of such a city, not among its houses.
- **What it costs.** The houses of a town came to 15,926 triangles near and 6677 far at the most, over 60 dry hexes, the 12 looks
  and four sets of roads. That is a sample, not a budget the game enforces; the test fails above 16,500 and 7000.
- **Only the picture.** A city is still one hex for every rule and every click. The 2D map does not change.

**Replaces in part** `27-3d-towns-stand-in-the-land.md` (a town keeps to its hex) and `27-3d-walls-follow-the-town.md` (the Walls
leave room before the next hex, and the counts of houses).

**Changed the same day.** That one house is 25% smaller in every city, so that a city holds more (`28-3d-late-cities-have-a-skyline.md`).
