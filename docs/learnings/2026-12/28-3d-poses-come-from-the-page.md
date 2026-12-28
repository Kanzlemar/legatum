# 3D pieces: a hand-made scene misses what the page adds to a place (2026-12-28)

The page added 10.8 units to the place of every unit in a city, for the 2D map's name plate, and the board added its own step to
the square on top. The room cleared in the houses was counted from the middle, so in the game a tank stood a third of a hex
away from it. Every drawing test and picture passed, because their poses were written by hand at the middle of the hex.

- On the 3D map the page gives a unit's plain place (`unitPoses.ts`) and only `Board::stand` moves it. Badge, ring and body all ask
  `stand`.
- Look at a unit's place in the running game too (`live.sh`), not only in a scene.
- The page also spreads units that share a hex, by a step in screen points, so far out the pair stood further apart in the land
  than up close. A place among houses needs a step fixed in the land (`grid.ts::tableStack`, `Garrison::apart`).
