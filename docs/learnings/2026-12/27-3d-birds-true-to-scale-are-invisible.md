## 2026-12-27: Birds true to scale can't be seen on the 3D map

- The first birds were as wide as a real eagle beside the board's trees: 1.4 map units, 6 device pixels close up. They were dark
  brown over a dark wood. The code's own tests passed, the board counted them, and nobody could find one in a film. They are now
  5 units wide, about a house, and beat their wings half of the time.
- Even so they did not ship (art director, 2026-12-27). Over a wood no colour works: dark birds look like twigs, white ones like
  scratches and soft grey is lost, because the crowns are speckled and sway. Fly them where the ground is plain: gulls over the water
  along a coast, a flock over open grass or fields. Give them a wider, slightly bent wing and a small soft shadow on the ground.
- When something small seems not to be drawn, first ask the board whether it lists it (`Board::ambient` says so), then draw it on a
  bare board where nothing else moves, and check that it lies inside the view. A count of 0 pixels from a view that misses it
  proves nothing.
- Birds that leave by shrinking on the spot look switched off. Let them climb away along the wind, and turn their heading from the
  path itself, so that they never slide sideways.
