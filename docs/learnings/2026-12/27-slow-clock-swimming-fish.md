## 2026-12-27: Movement that suits the 3D map's slow clock

- The shared ambient clock runs at 8 pictures a second. The fish (#3391) swim about 3.6 map units a second, so at normal zoom
  each picture moves them roughly half a CSS pixel, and a tail beat takes about nine pictures. At that rate they need no faster clock.
- Judge a new ambient effect by its step for each picture, not by the frame rate: well under a pixel or two, and at least
  eight pictures to a cycle. Something quick, such as a jump, gets too few pictures and should be left out or redesigned.
