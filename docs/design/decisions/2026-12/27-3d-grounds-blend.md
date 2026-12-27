## 2026-12-27: Kinds of ground on the 3D map run into each other

- **Decision:** where grassland, plains, desert and tundra meet on the 3D map, one runs into the other on a narrow, uneven line
  that takes no notice of hex edges. The middle of every hex still shows its own ground, a lone hex of one kind included.
  Desert dunes crowd in some places, spread in others and leave stretches of bare sand. Close up, the brush strokes are finer.
- **Why:** the change of ground was a stepped line along the hexes, every desert hex had about the same three dune lines, and up
  close the strokes were bigger than houses (#3480). Land must not look like tiles.
- **Kept:** woods, hills and mountains keep their own edges, so which hex is which stays plain. The 2D map does not change.
