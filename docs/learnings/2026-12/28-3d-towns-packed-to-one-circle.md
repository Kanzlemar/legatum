# 3D towns: packs made to fill one circle had houses of different sizes (2026-12-28)

Every town pack was modelled to fill the same circle. A pack with more houses therefore had smaller ones: about 4.1 high in the
Ancient town and 2.3 in the Classical city. Growing the whole pack with the population (0.9 to 1.32) hid little of that.

- Scale a town by its ordinary house, not by its outline. `board/plan.rs::scale` measures the median house of each look, and
  `houses_are_one_size_in_every_town_and_a_larger_town_has_more_of_them` holds it.
- Room for a wider town comes from what stands next door. A road through a neighbouring hex and a unit's base there come no nearer
  than about 52 units to the city's middle, which caps the reach at 51.
- Judge towns of different sizes in one picture. Each looked right alone.
