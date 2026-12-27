## 2026-12-27: The 3D map's stored paint outlived the player it was painted for

- Another seat's board forgot which pages were painted, but the store they lay in kept their paint. Where a slope is seen
  nearly edge on, one reading of the store reaches a texel or two past its own page, into a place that may not be painted yet.
  On one pixel the new player then saw a little of the last one's ground. The fault was there before; the steeper mountains
  showed it. Another seat now gets an empty store (`Ground::resize`).
- `another_player_never_sees_the_ground_of_the_last` finds this, but only where there is a graphics chip. The hosted checks have
  none and pass it unread, so run it on the software chip before a push that changes the ground.
- When one pixel differs, compare its place, both colours and every other pixel before calling it rounding. All the rest
  were the same to the bit, which rounding would not leave.
