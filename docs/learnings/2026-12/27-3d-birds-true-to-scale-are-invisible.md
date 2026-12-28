## 2026-12-27: Birds true to scale can't be seen on the 3D map

- The first birds were as wide as a real eagle beside the board's trees: 1.4 map units, 6 device pixels close up. They were dark
  brown over a dark wood. The code's own tests passed, the board counted them, and nobody could find one in a film.
- At 5 units wide they still did not work over a wood, and no colour helped: dark birds look like twigs, white ones like scratches
  and soft grey is lost, because the crowns are speckled and sway (art director, 2026-12-27).
- What works (2026-12-28): fly them where the ground is plain, 10 units from wing tip to wing tip, with a bent wing and a small soft
  shadow. Off-white gulls show over the water along a coast, and a wedge of brown birds over open grass. In a film at zoom 1.25 on a
  plain screen both are found at a glance. The shadow does much of the work: it says that the marks are in the air.
- When something small seems not to be drawn, first ask the board whether it lists it (`Board::ambient` says so), then draw it on a
  bare board where nothing else moves, and check that it lies inside the view. A count of 0 pixels from a view that misses it
  proves nothing.
- Birds that leave by shrinking on the spot look switched off. Let them climb away along the wind, and turn their heading from the
  path itself, so that they never slide sideways.
