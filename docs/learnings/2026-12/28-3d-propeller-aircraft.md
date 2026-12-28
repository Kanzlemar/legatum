## 2026-12-28: Aircraft on the 3D map, built from curves (#3707)

- **A corner buried in another part drags black out along its face.** Soft shade is stored per corner, so a nacelle that starts inside a cowling was dark for its whole first panel. `propellers.py` gives a buried corner the light of its visible neighbours.
- **Round a wing's tip with stations that crowd toward the end** (1, 0.68, 0.42, 0.21, 0.07 of the round part), and give the last one no thickness, or the tip shows a slit.
- **An aircraft can't grow on its base: its badge is in the way.** The badge hangs at a fixed height (41, `pieceHeight`), and at a steep lean what counts is how far out a wing or tail reaches. The first version reached 2 units farther and went up to 5 px into the cloth at 2.4x. Fuller bodies inside the old reach read just as large. Check every 10 degrees of turn, at 1.25x, 2.4x and 4.8x, and at a steep lean.
- **Look for parts that don't touch in the far copy too.** With fewer rings, a boss or a spinner narrows sooner, and blades that touched it in the near copy hang in the air.
