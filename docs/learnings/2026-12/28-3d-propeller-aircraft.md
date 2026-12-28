## 2026-12-28: Aircraft on the 3D map, built from curves (#3707)

- **A corner buried in another part drags black out along its face.** Soft shade is stored per corner, so a nacelle that starts inside a cowling was dark for its whole first panel. `propellers.py` gives a buried corner the light of its visible neighbours.
- **Round a wing's tip with stations that crowd toward the end** (1, 0.68, 0.42, 0.21, 0.07 of the round part), and give the last one no thickness, or the tip shows a slit.
