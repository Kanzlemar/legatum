## 2026-12-28: The rocket truck and the infantry carrier (issue 3745)

- **Test the way round of a new shape by casting rays, not by eye.** `slab` in `tools/art/tabletop/units/bake.py` made every face look inward. Backs are not drawn, so a closed box showed its far side and looked hollow, which passed for odd shading in the first pictures.
- **A trimmer that drops faces by the area they show also drops slivers of a visible roof.** `hidden` keeps a face now if it shows at least a fifth of itself, however small it is. Black slits in a smooth panel are the sign.
- **What faces the ground only at rest needs light of its own.** The outside of the open ramp lies in shade, and with that shade in its paint and corners the shut ramp drove about as a black hole. Such faces carry `LID` in `bake.py`: painted as if in the open.
- **Hidden parts can be used again.** A muzzle flash or a rocket's flame waits, very small, inside its gun. In the fall the same bones stand upright over the engine as fire, so a burning wreck costs no triangle and no draw call. One cone looks like a traffic cone; several that lean, overlap and change height read as fire.
- **Men can ride inside.** With an `idle` clip the standing pose may differ from the driving one: the squad shrinks to 0.4 and moves into the hull for `march`, and the ramp shuts.
- **Judge a pack only in a renderer that you know has loaded it.** `LEGATUM_PACKS` belongs to a private build of the board test; a board built from another branch ignores it without a word and draws the packs of its own checkout.
