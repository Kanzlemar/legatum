# Fog that tells nothing is painted by the line of sight (2026-12-27)

On the 3D map (#3396) three surfaces lie under the fog of war: known land's own edge, a skirt that hangs from it, and a floor.
Their heights come from known land, so shading any of them by its own position, slope or shadow would draw that shape through
the fog. `fog` in `crates/render/src/board/ground.wgsl` follows the line of sight on to two fixed flat sheets and reads its cloud
there, so all three show one unbroken picture and the seams vanish at every lean.

- The size of a pixel comes from the distance, not from `dpdx`: a derivative jumps where one surface ends and the next begins,
  and draws the outline again.
- The contact shade in `finish.wgsl` works from depth, so it darkened the hidden skirt. The fog marks itself with a low alpha,
  which weakens that shade.
- Which sides of a hex face the unknown is one set of bits in the hex texture. The ground and the trees both read it. Fading
  only the ground left woods ending in the outline of their hexes.
- The 2D map's own fog marks (the parchment veil that lifts off new land, the thin lines at the edge of sight and of known land,
  the vignette) are drawn by the page over the 3D picture. Each had to be switched off there, or it put hex shapes back on the fog.
