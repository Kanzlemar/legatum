## 2026-12-27: Birds true to scale can't be seen on the 3D map

- The first birds were as wide as a real eagle beside the board's trees: 1.4 map units, 6 device pixels close up. They were dark
  brown over a dark wood. The code's own tests passed, the board counted them, and nobody could find one in a film. They are now
  5 units wide, about a house, and white with dark wing tips, which shows over woods and pale water alike.
- When something small seems not to be drawn, first ask the board whether it lists it (`Board::ambient` says so), then draw it on a
  bare board where nothing else moves, and check that it lies inside the view. A count of 0 pixels from a view that misses it
  proves nothing.
- Birds that leave by shrinking on the spot look switched off. Let them climb away along the wind, and turn their heading from the
  path itself, so that they never slide sideways.
