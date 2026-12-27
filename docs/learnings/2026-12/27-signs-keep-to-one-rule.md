## 2026-12-27: A sign on the 3D map that leaves its place needs a reason to come back

- `placePlates` kept a city's sign wherever it last had to go, as long as nothing lay under it. A panel or a unit that sent it below its town
  was long gone, and the sign stayed below while its neighbours' stood above. The first frame of rest after a move now puts it back over its
  town if there is room. Nothing changes side while the view moves or lies still, so no sign leaves from under the pointer.
- A line to a mark starts at the edge of what it names. From the middle of a town it lay across the houses.
- What stands on a hex can be taller than the hex: a badge "over" Mount Fuji's hex lay on its face. `WONDER_HIGH` holds each wonder's height,
  and a test reads the wonders' own shapes to keep it true. The app's hex is 36 units, so heights in the pack are shares of 36.
- Zoomed out, the names were placed clear of each other and not of the units' flags, which are drawn over them.
