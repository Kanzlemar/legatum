# 3D towns: packs made to fill one circle had houses of different sizes (2026-12-28)

Every town pack was modelled to fill the same circle. A pack with more houses therefore had smaller ones: about 4.1 high in the
Ancient town and 2.3 in the Classical city. Growing the whole pack with the population (0.9 to 1.32) hid little of that.

- Scale a town by its ordinary house, not by its outline. `board/plan.rs::scale` measures the median house of each look, and
  `houses_are_one_size_in_every_town_and_a_larger_town_has_more_of_them` holds it.
- Room for a wider town comes from what stands next door. A road through a neighbouring hex keeps about 52 units from the city's
  middle, which caps the reach at 51. A unit there stands 62.4 away, and the base of a tank is 20, so its edge is 42.4 from the
  city's middle: only the straight sides of the Walls keep clear of it, and only just. Over 30 hexes and 4 ages the Walls of the
  largest cities stand 24 from the next hex's middle on most sides and 18.5 at the nearest, so a tank next door touches them on 2
  to 3 sides in 100. With Walls 14% wider it would on 63 in 100. No foot soldier's base (10.8) is reached in either case.
- Judge towns of different sizes in one picture. Each looked right alone.
