# 2026-12-28: 3D riders that ride: arms, gait and falls on finished packs

From the second pass over the Horseman, Cataphract and Knight (#3745, #3579). Builder: `tools/art/tabletop/units/riders-early.py`; movement: `riding.py` beside it, for any rider pack.

- **A march clip isn't played as written.** For riders with 32 bones and no `gait`, `march::prepare` blends each leg from its standing pose with `.85 sin²` over half the clip, in windows that begin at .68, 0, .47 and .64. A gait written plainly comes out as shuffling. `riding.stepped` writes the inverse, so what shows is the canter that was meant. Judge gaits through the bench, never by the rows.
- **Old arms can't be mended with paint or weights.** They had too few rings at the elbow. New sleeves from shoulder to wrist with three or more rings round the joint, and fingers built round the shaft's own line, cost about 700 triangles and hold in every pose.
- **Set hands and hooves, and work out the joints.** Rows that name where the hand or hoof is can't slide or stretch. Rows that name angles do.
- **A new patch may land on another copy's paint.** The far copy's part of the sheet looks free when you look at the near copy. Our arm paint covered the far copy of the horse's head, which turned skin-coloured from afar. `padded` now refuses a patch on any place that any copy uses. Always look at all three copies.
- **Fill what nothing shows.** Dropped parts leave their paint behind in the sheet. Filling unused places smoothly (`tidy`) made the WebP files 15 to 21% smaller at the same quality, and paid for the longer standing clip.
- **A head toss wants twice the rows** (48 in 7 seconds). At 24 the fast upward throw is cut off.
- **A shared bone doesn't mean contact.** Both shields hung a full unit off the arm in every pose, and it only shows from behind. `carry` now turns the shield to lie along the forearm, finds its back with a ray, and runs a strap (and the Knight's grip) into it, or stops the build. Look at every carried thing from behind and inside.
- **Moving a shield moves its trouble to the falls.** Laid on the arm, it cut through the horse's neck and the man's own chest once he lay down. Turning it face up and trying 36 hand places against the skinned body found one that touches nothing.
