//! Gentle rises of open country, wider than any hex, so that land between the hills is not a tabletop. They come down
//! to every river and shore, and to where the known land ends, so that no slope tells of land nobody has seen.
use super::land::Rect;
use super::packets::Sight;
use super::peaks::{Edge, off};
use super::relief::{smooth, swell};
use crate::{geom, noise};
use legatum_core::types::Terrain;
use std::f32::consts::FRAC_PI_3;

/// The highest rise. A hill stands on it, and is far steeper.
const HIGH: f32 = 15.;
/// From one rise to the next, and to the lesser ones between.
const LONG: [f32; 2] = [105., 58.];
/// How much of a slope is taken out where a piece stands.
const EASED: f32 = 0.7;
/// A rise starts this far from the low edges, and is whole this far from them.
const CLEAR: [f32; 2] = [7., 28.];
/// A hex changes the rises this far from its middle, and nothing else of the land farther off: a river asks for its
/// source's neighbours (`springs`), 54 units away.
pub const REACH: f32 = geom::HEX_SIZE + CLEAR[1] + 1.;

/// The known dry land near a part of the map, and those of its edges that lie low.
#[derive(Default)]
pub struct Rises {
    dry: Vec<(i32, i32)>,
    low: Vec<Edge>,
}

impl Rises {
    pub fn new(sight: &Sight, [x0, y0, x1, y1]: Rect) -> Self {
        let [w, h] = sight.size;
        let dry = |i: usize| {
            let known = sight.tile(i as u32);
            known.filter(|t| !matches!(t.0, Terrain::Ocean | Terrain::Coast))
        };
        let mut out = Self::default();
        let row = |y: f32| (y / geom::ROW_H).floor() as i32;
        let col = |x: f32| (x / geom::HEX_W).floor() as i32;
        for r in row(y0 - REACH).max(0)..=(row(y1 + REACH) + 1).min(h - 1) {
            for c in (col(x0 - REACH) - 1).max(0)..=(col(x1 + REACH) + 1).min(w - 1) {
                let tile = (r * w + c) as usize;
                let Some((.., river)) = dry(tile) else {
                    continue;
                };
                out.dry.push((c, r));
                let [x, y] = geom::center(c, r);
                for e in 0..6 {
                    let next = noise::neighbor_index(tile, e, w, h).and_then(dry);
                    let wet = river >> e & 1 == 1;
                    if !wet && next.is_some_and(|n| n.2 >> ((e + 3) % 6) & 1 == 0) {
                        continue;
                    }
                    let corner = |k: f32| {
                        let a = (e as f32 + k) * FRAC_PI_3;
                        [x + geom::HEX_SIZE * a.cos(), y + geom::HEX_SIZE * a.sin()]
                    };
                    let edge = [corner(-0.5), corner(0.5)];
                    let near = |k: usize, from: f32, to: f32| {
                        edge[0][k].min(edge[1][k]) < to + CLEAR[1]
                            && edge[0][k].max(edge[1][k]) > from - CLEAR[1]
                    };
                    if near(0, x0, x1) && near(1, y0, y1) {
                        out.low.push(edge);
                    }
                }
            }
        }
        out
    }

    /// How much higher the ground is here.
    pub fn at(&self, x: f32, y: f32) -> f32 {
        let here = geom::tile_at(x, y);
        if !self.dry.contains(&here) {
            return 0.;
        }
        // Slopes ease round the middle of a hex, where pieces stand.
        let [mx, my] = geom::center(here.0, here.1);
        let (dx, dy) = (x - mx, y - my);
        let pull = EASED * (1. - smooth(8., 30., dx.hypot(dy)));
        let (u, v) = (x - pull * dx, y - pull * dy);
        let long = swell(u / LONG[0], v / LONG[0], 8) + 0.35 * swell(u / LONG[1], v / LONG[1], 9);
        let high = HIGH * smooth(-0.5, 0.7, long);
        let far = self.low.iter().map(|&edge| off(edge, [x, y]).0);
        high * smooth(CLEAR[0], CLEAR[1], far.fold(CLEAR[1], f32::min))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use Terrain::*;

    const SIZE: [i32; 2] = [9, 8];

    fn sight(land: impl Fn(i32, i32) -> Option<(Terrain, u8)>) -> Sight {
        let tiles = (0..SIZE[0] * SIZE[1]).map(|i| {
            let known = land(i % SIZE[0], i / SIZE[0]);
            known.map(|(terrain, river)| (terrain, true, river))
        });
        Sight {
            format: 1,
            seat: legatum_core::types::PlayerId(0),
            size: SIZE,
            tiles: tiles.collect(),
            wonders: vec![],
        }
    }

    /// Every place on the map, two units apart.
    fn places() -> impl Iterator<Item = (f32, f32)> {
        (0..220 * 300).map(|k| ((k % 300) as f32 * 2., (k / 300) as f32 * 2.))
    }

    fn all(sight: &Sight) -> Vec<f32> {
        let rises = Rises::new(sight, [0., 0., 600., 440.]);
        places().map(|(x, y)| rises.at(x, y)).collect()
    }

    #[test]
    fn open_land_rises_and_comes_down_to_water_and_to_where_it_ends() {
        let plain = all(&sight(|_, _| Some((Plains, 0))));
        assert!(plain.iter().copied().fold(0., f32::max) > 0.8 * HIGH);
        assert!(plain.iter().all(|z| (0. ..=HIGH).contains(z)));
        // A river along the east side of a column, a sea, and unknown land.
        let lands = [Some((Plains, 1)), Some((Coast, 0)), None];
        for odd in lands {
            let land = all(&sight(|c, _| if c == 4 { odd } else { Some((Plains, 0)) }));
            for ((x, y), z) in places().zip(land) {
                let (c, r) = geom::tile_at(x, y);
                let [mx, _] = geom::center(c, r);
                let river = odd.is_some_and(|t| t.1 == 1);
                assert!(c != 4 || river || z == 0., "{z} at {x} {y}");
                let beside = c == 4 && x > mx + geom::HEX_W / 2. - CLEAR[0];
                assert!(!beside || z == 0., "{z} at {x} {y}");
            }
        }
    }

    #[test]
    fn a_hex_changes_no_rise_beyond_its_reach() {
        let plain = |_, _| Some((Plains, 0));
        let before = all(&sight(plain));
        let [mx, my] = geom::center(4, 4);
        for odd in [Some((Grassland, 0b101)), Some((Ocean, 0)), None] {
            let after = all(&sight(
                |c, r| if (c, r) == (4, 4) { odd } else { plain(c, r) },
            ));
            for (((x, y), a), b) in places().zip(&before).zip(&after) {
                let away = (x - mx).abs().max((y - my).abs());
                assert!(away < REACH || a.to_bits() == b.to_bits(), "{x} {y}");
            }
        }
    }
}
