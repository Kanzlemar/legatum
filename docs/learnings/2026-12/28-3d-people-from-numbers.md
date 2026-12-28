## 2026-12-28: People for the 3D map, made wholly from numbers (Refs #3745)

`tools/art/tabletop/units/figure.py` makes a man on foot for any stance, and `spears.py` dresses five of them. What we learned:

- **Model the trunk standing straight, and the arms in the stance itself.** Trunk, legs, head and armour bend little, so skinning carries them. An elbow
  bent 100 degrees from a straight arm loses its girth, and row zero is what players see most.
- **Close the hand on the shaft first, then find the elbow.** Written that way, no clip can pull a hand off its weapon. Let the shaft lie at a slant in
  the palm (up to 40 degrees) before the wrist bends further, and give the forearm half of the hand's roll.
- **Measure elbows against the shield in every row of every clip.** Pictures from a few sides missed an elbow through the board. Most cures were
  the side the elbow points to, not the hand's place.
- **Two hands on a pike belong far apart.** 34 cm between them folded the left arm through its own shield. At 51 cm it clears it, and looks right too.
- **Coarser copies: drop columns before the last row.** Taking every second ring lost the lowest one, and a dark lining showed under each
  skirt. A far arm whose first ring starts below the sleeve leaves a gap.
- **A closed cap needs its middle point.** The top ring of hair and hood was drawn outwards along with the rest and left a black hole at the crown.
- **Fur and hair patterns repeat in step** unless their phase comes from noise at two sizes.
- **Drawn from numbers, a pack shrinks**: 485 to 560 KB against 690 to 1,020, on a sheet no larger.
