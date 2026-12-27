## 2026-12-27: Fab 18 on the 3D board: a wonder grows at the front, and lances decide how far

- **Units stand in the yard of a wonder, so bulk goes where they don't.** Fab 18's side wings already touch mounted stones. Its two front
  blocks came forward and got an upper storey instead (#3543).
- **Checking units at rest is not enough.** Every resting unit cleared the new storey, but at the two facings toward it (southeast and
  southwest) charging cavalry put their lances through its inner corner. Starting the storey 1.2 further out, with a rim 0.1 lower,
  cleared all of them. Swiss mercenaries' long pikes still pass through it for a moment, as they did through the old roof.
- **Figures face -y in their packs,** so a unit's six facings are 30° + 60°k when you turn a pack to test contact.
- **A pack can be reworked without its first scripts** by reading the shipped files from a fixed commit and pointing new faces at paint
  already on the sheet. The paint file then doesn't change, so nothing is lost to encoding it again.
- **A moved part leaves its shade behind.** The soft shadows are in the paint, so a roof that loses pipes needs a clean patch.
