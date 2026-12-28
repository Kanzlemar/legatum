# Film captions were in the page but hidden, and every film ends in black (2026-12-28)

- `Cinematic.tsx` always rendered a kicker and title, but `eraTakeover.css` hid them except on tall upright screens, and a tour test asserted they were hidden. On a computer no film had words. A test that asserts something is hidden should say why.
- All 97 films have a fade to black baked into about their last second (measured from the files). Anything that holds a film's final picture must stop before it: `FILM_HOLD_S` is 1.1 s before the end. `timeupdate` fires only about four times a second, so the stop is watched per frame, and a film that ended in a background tab is sent back to that point.
