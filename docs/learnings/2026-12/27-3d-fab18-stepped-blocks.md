## 2026-12-27: Fab 18 on the 3D board: a wonder grows at the front, and a blow must be tested as the game plays it

- **Units stand in the yard of a wonder, so bulk goes where they don't.** Fab 18's side wings already touch mounted stones. Its two front
  blocks came forward and got an upper storey instead (#3543).
- **Figures face +y (south) in their packs.** A pack is turned by `heading` in `unitPoses.ts`: 0 is south, southeast is -30°. An early check
  had this backwards and took horses' tails for lances.
- **Test whole edges, not corners.** A pike is a few corners metres apart, so its shaft went through a wall that no corner touched.
- **A blow travels.** A mounted unit lunges half a hex toward its target and back in about 370 ms, a unit on foot 0.4 of one. Toward the
  southeast and southwest that takes it through Fab 18's front blocks, before this change and after it. A posed unit standing in the
  yard doesn't show this.
- **What was tuned:** the upper storey's inner side stands at x 13.4 and its back outer corner is cut off. In the blows away from it
  (northwest and northeast) nothing goes through it now.
- **A pack can be reworked without its first scripts** by reading the shipped files from a fixed commit and pointing new faces at paint
  already on the sheet. The paint file then doesn't change, so nothing is lost to encoding it again.
- **A moved part leaves its shade behind.** The soft shadows are in the paint, so a roof that loses pipes needs a clean patch.
- **Look at what lies on a roof before darkening it.** At 1.25x a fresh reader still saw one U-shaped building. The new roofs were dark, but
  a pale roof unit covered most of each. With the units dark too, both roofs come out at about 70 to 95 of 255 in a preview, against about
  155 for the yard and the link (before: 95 to 120). That changes paint coordinates only, so the shape and its clearances stand.
- **Two things of one tone, joined by a third, read as one.** With dark roofs a second fresh reader still saw a U: the halls behind and the
  link were as pale as the front blocks. Now only the front blocks are pale. In the preview the link falls from 130 to 66 and the sunlit hall
  walls from 193 to 114, against about 150 to 170 for the blocks. The price is the painting's teal strips on the link.
