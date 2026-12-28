## 2026-12-27: Birds true to scale can't be seen on the 3D map

- The first birds were as wide as a real eagle beside the board's trees: 1.4 map units, 6 device pixels close up. They were dark
  brown over a dark wood. The code's own tests passed, the board counted them, and nobody could find one in a film.
- At 5 units wide they still did not work over a wood, and no colour helped: dark birds look like twigs, white ones like scratches
  and soft grey is lost, because the crowns are speckled and sway (art director, 2026-12-27).
- What works (2026-12-28): fly them where the ground is plain, 10 units from wing tip to wing tip, with a bent wing and a small soft
  shadow. Off-white gulls show over the water along a coast, and brown birds over open grass. In a film of the board alone, without
  the page's signs, at zoom 1.25 on a plain screen, both are found at a glance. The shadow does much of the work: it says that the
  marks are in the air.
- An empty staged meadow says nothing about how often an ornament finds room. In three real saves a wedge that crosses 250 map units
  found a free way in none of 11,872 searches. Birds that wheel in one place found one in 7% of searches at turn 20, 42% at turn 117 and
  50% at turn 203 (1000x600, zoom 1.25, looking at each hex in sight). Run the rule over the saves before filming it.
- When something small seems not to be drawn, draw it on a bare board where nothing else moves, and check that it lies inside the
  view. There `Board::ambient` says whether the board lists it. On a full board it does not: it is the highest rate anything asks for,
  water and trees too. A count of 0 pixels from a view that misses it proves nothing.
- Let one test decide both where an ornament may start and whether it may stay. The second draft had one rule for choosing a way and
  another for flying it, and birds could cross land the seat only remembers.
- Birds that leave by shrinking on the spot look switched off. Let them climb away along the wind, and turn their heading from the
  path itself, so that they never slide sideways.
