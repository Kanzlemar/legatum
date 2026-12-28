## 2026-12-28: a track that runs, one bone to a shoe (#3745)

- `tools/art/tabletop/units/armour_modern.py` gives every track shoe its own bone, shared by the left and the right side. In one round of
  `march` each shoe moves on by a few places, to where the next shoe that looks the same lay, so the clip repeats without a jump.
  `stride` is those places times the pitch.
- **Fit the round to the wheels.** A road wheel turns once in a round, and the drive wheel by
  whole teeth, so neither jumps as the clip repeats.
- **Leave out what no one sees.** Shoes that stay behind the skirts all through the round, and the inner sides of those on the ground, are
  not built. The real shoe is small, so the poses are the largest part that can be cut: a row of 76 bones costs 3.6 KB.
- Put the gun's shield on the turret's bone. On the gun's own it slid back with the barrel and left a hole.
- **A hull that nods pushes its front guards into the belt**, because the belt stays on the ground. The dip is 0.4 of the rise, and the
  wreck settles on its tail with its nose up.
- A renderer that takes 20 or more bones for a person will not do: `march.rs` and `idle.rs` name the 20 to 25 of the foot figures.
- Without a `gait`, a pack with a looped `march` stands wherever its belt stopped. As a strike or a loss begins, the belt goes back to pose
  zero, a move of less than the round. A share of the clip kept for belts would cure it; that is asked for in #3745.
