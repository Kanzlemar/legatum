## 2026-12-28: A 3D figure can be built from smooth surfaces in code, with better arms than a carved one

- **One surface, three copies.** `tools/art/tabletop/units/lofts.py` describes a sleeve or a coat as a place for every (round, along). Each copy of the
  figure takes fewer places on it and all share one chart of the sheet, so the paint is laid once and nothing jumps between copies. The packs
  of the three men with long guns went from 0.89-1.12 MB to 0.55-0.63 MB.
- **Skin weights from the same formula** bend an elbow cleanly: rings close to the joint, and shares that depend only on the distance along the arm.
- **Light baked between parts that move apart shows.** The shade of a resting arm stayed black on the coat when he aimed. Arms, hands and gun now
  each take shade only from their own group.
- **A coat over a thigh** needs three things: push the cloth out to where a ray from the middle leaves the leg, let it follow the thigh almost
  fully, and start the coarse copies of the breeches below the hem.
- **A forearm must roll a little with its hand.** Without that the elbow is a pure hinge, and `idle.py` cannot find the joint ("has no joint").
- **When a hand can't reach the gun, move the gun.** Pulling both hands and gun towards the shoulder by what the arm lacks keeps every grip.
