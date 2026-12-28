# 3D riders: a trot from planted feet, a bow that bends, a fall that parts man and horse (2026-12-28)

The second pass on the Cuirassier, the Cavalry and the Keshig (#3745). What another rider can take from it:

- **A trot is written from the feet.** With a `gait` in the manifest (#3750), a foot that bears weight is held as in pose zero, so only the swing is worth writing: back and up as it pushes off, out ahead before it lands, legs worked out from the foot (`riders_late.py::strides`). Two diagonal pairs with a swing just under half a round satisfy the check that half the feet bear weight. A horse whose rest pose is a gallop can't do this, because none of its feet is on the stone: the Keshig's horse now stands.
- **The rider moves against the horse.** He rises once in a round, on one of its two beats, and his arm follows a little later. Moving him with the horse's back looked like one piece of tin.
- **A bow bends without bones of its own.** All 32 bones were taken. The limbs share the string's bone, more towards the tips, and that bone's pose also stretches across the draw, so the string keeps its length: tips part as it goes forward (`build.py::GIVE`, `rider`). A bone's pose may hold a scale, but code that reads turns out of it must not expect a pure turn.
- **What hangs on the wrong bone shows only in the fall.** The stirrups hung on the man's feet and flew off with him. Look at every strap and buckle once the rider leaves the saddle.
- **Specks come from texels that no rule claims.** A repaint by colour leaves the odd dark one, and a triangle thinner than a texel covers no texel's middle at all. Paint a part whole by the bones that hold it, and give slivers the paint of the nearest place on the figure (`Pack.bled`).
- **A new hand needs a filled fist.** Fingers round a thin grip leave a hole that one can see through close up. A blob of the hand's own paint inside closes it for a few triangles, and only on the close copy.
