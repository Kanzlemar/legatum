//! Now and then a few birds soar over a wood or a coast in sight (birds.wgsl). They sail slowly, at about the true speed for
//! their size, so that the page's slow clock carries them without a jump.
use super::gpu::{self, Draw, Into, Rows};
use super::packets::Sight;
use super::relief::smooth;
use crate::{geom, noise::hash3};
use legatum_core::types::Terrain;
use std::collections::BTreeMap;
use std::f32::consts::TAU;
use wgpu::{
    BindGroupLayout, Device, Queue, RenderPass, RenderPipeline, VertexStepMode, vertex_attr_array,
};

/// Each part of the map this many hexes across and down has at most one flock, and a chance of one in every round.
const PART: [i32; 2] = [9, 8];
const CHANCE: f32 = 0.45;
/// Seconds from one chance to the next, and how long a flock stays.
const ROUND: f32 = 55.;
const STAY: f32 = 36.;
/// It comes in from upwind and climbs away downwind, in so many seconds and over so many map units. It grows from nothing
/// and shrinks to it in the outer `FADE` of them.
const COMES: f32 = 8.;
const AWAY: f32 = 24.;
const FADE: f32 = 3.;
/// Seconds in which one makes off that has to.
const FLEES: f32 = 5.;
/// Map units a second.
const SPEED: f32 = 3.4;
/// How high over its land it sails.
const HIGH: f32 = 20.;
/// From wing tip to wing tip.
const WIDE: f32 = 1.4;
/// No flock comes this near to a town or a unit, whose signs stand over them.
const CLEAR: f32 = 125.;
/// A frame rate that moves no bird by more than two device pixels, close up.
const RATE: u8 = 8;

/// `Bird` in birds.wgsl.
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, bytemuck::Pod, bytemuck::Zeroable)]
struct Bird {
    at: [f32; 3],
    turn: f32,
    wide: f32,
    beat: f32,
    bank: f32,
    pale: f32,
}

pub struct Birds {
    pipe: RenderPipeline,
    rows: Rows,
    sky: Sky,
}

/// How much of each part's flock is still there, from 1 down to 0 as it makes off.
#[derive(Default)]
struct Sky(BTreeMap<[i32; 2], f32>);

/// What a flock looks about for.
pub struct Air<'a> {
    pub sight: &'a Sight,
    pub ground: &'a dyn Fn([f32; 2]) -> f32,
    /// Every town and unit.
    pub signs: &'a [[f32; 2]],
}

/// A flock on its round: its home hex, the seconds since it came, and its own dice.
struct Flock {
    home: [i32; 2],
    since: f32,
    round: i32,
}

/// The flock of a part of the map at this moment, whether or not it may show itself.
fn flock([col, row]: [i32; 2], seconds: f32) -> Option<Flock> {
    let own = col * 4096 + row;
    let dice = |salt| hash3(own, 0, salt) as f32;
    let clock = seconds / ROUND + dice(1);
    let (round, since) = (clock.floor() as i32, clock.fract() * ROUND);
    let luck = |salt| hash3(own, round, salt) as f32;
    let home = [
        col * PART[0] + (luck(3) * PART[0] as f32) as i32,
        row * PART[1] + (luck(4) * PART[1] as f32) as i32,
    ];
    (luck(2) < CHANCE && since < STAY).then_some(Flock { home, since, round })
}

impl Flock {
    /// Whether this is a wood or a coast with nothing about but land in sight, and no sign near.
    fn free(&self, air: &Air) -> bool {
        let [w, h] = air.sight.size;
        let [col, row] = self.home;
        if col >= w || row >= h {
            return false;
        }
        let tile = row * w + col;
        let at = geom::center(col, row);
        let live = |t: usize| air.sight.tile(t as u32).filter(|k| k.1).map(|k| k.0);
        let home = matches!(live(tile as usize), Some(Terrain::Forest | Terrain::Coast));
        let about = |e| {
            let next = crate::noise::neighbor_index(tile as usize, e, w, h);
            next.and_then(live).is_some_and(|t| t != Terrain::Mountains)
        };
        home && (0..6).all(about)
            && (air.signs.iter()).all(|s| (s[0] - at[0]).hypot(s[1] - at[1]) > CLEAR)
    }

    /// How far on its way in, less than 0, or out it is: 1 at the end. `there` is what `Sky` has of it.
    fn away(since: f32, there: f32) -> f32 {
        let early = (1. - since / COMES).max(0.);
        let late = (1. - (STAY - since) / COMES).max(0.);
        late * late - early * early + (1. - there) * (1. - there)
    }

    /// `there` as `Sky` has it, and how much of that goes in a second.
    fn birds(&self, air: &Air, [there, goes]: [f32; 2], size: f32, out: &mut Vec<Bird>) {
        let [col, row] = self.home;
        let luck = |k: i32, salt| hash3(col * 4096 + row + k * 7919, self.round, salt) as f32;
        let coast = matches!(
            air.sight.tile((row * air.sight.size[0] + col) as u32),
            Some((Terrain::Coast, ..))
        );
        let [x, y] = geom::center(col, row);
        let floor = (air.ground)([x, y]);
        let way = if luck(0, 20) < 0.5 { -1. } else { 1. };
        let reach = 15. + 8. * luck(0, 21);
        let first = TAU * luck(0, 22);
        for k in 0..2 + (luck(0, 23) * 3.99) as i32 {
            let far = reach + 9. * (luck(k, 24) - 0.5);
            let pace = SPEED * (0.92 + 0.16 * luck(k, 25));
            let place = |since: f32, there: f32| {
                let angle = first + way * (pace * since / far + 1.1 * (luck(k, 26) - 0.5));
                // They drift with the wind (`WIND` in wind.wgsl).
                let gone = 0.35 * (since - STAY / 2.) + AWAY * Self::away(since, there);
                [
                    x + far * angle.cos() + 0.966 * gone,
                    y + far * angle.sin() - 0.259 * gone,
                ]
            };
            let at = place(self.since, there);
            let next = place(self.since + 0.1, there - 0.1 * goes);
            // A few wingbeats now and then, and long glides between them.
            let turn = (self.since / (6. + 4. * luck(k, 27)) + luck(k, 28)).fract();
            let gate = smooth(0., 0.06, turn) * (1. - smooth(0.2, 0.28, turn));
            let beat = gate * (TAU * 1.3 * self.since + 6. * luck(k, 29)).sin();
            let rise = (0.25 * self.since + 5. * luck(k, 30)).sin();
            let climb = Self::away(self.since, there).abs();
            out.push(Bird {
                at: [
                    at[0],
                    at[1],
                    floor + HIGH + 5. * luck(k, 31) + 1.2 * rise + 10. * climb,
                ],
                turn: (next[1] - at[1]).atan2(next[0] - at[0]),
                wide: WIDE * (0.88 + 0.24 * luck(k, 32)) * size,
                beat: 0.42 * beat,
                bank: 0.3 * way * (1. - climb).max(0.),
                pale: f32::from(coast),
            });
        }
    }
}

impl Sky {
    /// Every bird in view after so many seconds. None fly on a stopped clock. `near` is the device pixels to a map unit.
    fn birds(
        &mut self,
        [seconds, passed]: [f32; 2],
        air: &Air,
        sees: &impl Fn([f32; 3], f32) -> bool,
        near: impl Fn([f32; 3]) -> f32,
    ) -> Vec<Bird> {
        let mut out = Vec::new();
        let before = std::mem::take(&mut self.0);
        if seconds <= 0. {
            return out;
        }
        let [w, h] = air.sight.size;
        let parts = (0..=(h - 1) / PART[1])
            .flat_map(|row| (0..=(w - 1) / PART[0]).map(move |col| [col, row]));
        for part in parts {
            let Some(flock) = flock(part, seconds) else {
                continue;
            };
            let [x, y] = geom::center(flock.home[0], flock.home[1]);
            let middle = [x, y, HIGH];
            if !sees(middle, 50.) {
                continue;
            }
            let step = passed.clamp(0., 0.5) / FLEES;
            // One that comes into view is already on the wing.
            let there = match (flock.free(air), before.get(&part)) {
                (true, None) => 1.,
                (true, Some(v)) => (v + step).min(1.),
                (false, v) => (v.unwrap_or(&0.) - step).max(0.),
            };
            self.0.insert(part, there);
            let goes = match before.get(&part) {
                Some(v) if *v != there => (v - there).signum() / FLEES,
                _ => 0.,
            };
            let age = flock.since;
            let life = smooth(0., FADE, age) * (1. - smooth(STAY - FADE, STAY, age));
            let size = smooth(0., 0.6, there) * life * smooth(1.2, 2.2, WIDE * near(middle));
            if size > 0.02 {
                flock.birds(air, [there, goes], size, &mut out);
            }
        }
        out
    }
}

impl Birds {
    pub fn new(d: &Device, light: &BindGroupLayout) -> Self {
        let parts = [include_str!("light.wgsl"), include_str!("birds.wgsl")];
        let module = gpu::module(d, "birds", &parts);
        let attributes = vertex_attr_array![0 => Float32x3, 1 => Float32, 2 => Float32, 3 => Float32, 4 => Float32, 5 => Float32];
        let draw = Draw {
            module: &module,
            groups: &[light],
            vertex: "bird",
            fragment: Some("bird_color"),
            buffers: &[wgpu::VertexBufferLayout {
                array_stride: size_of::<Bird>() as u64,
                step_mode: VertexStepMode::Instance,
                attributes: &attributes,
            }],
            strip: false,
        };
        Self {
            pipe: draw.pipeline(d, Into::Picture),
            rows: Rows::default(),
            sky: Sky::default(),
        }
    }

    pub fn clear(&mut self) {
        self.sky = Sky::default();
    }

    /// Set out the flocks in view, and say how many frames a second they ask for.
    pub fn fly(
        &mut self,
        d: &Device,
        q: &Queue,
        time: [f32; 2],
        air: &Air,
        sees: &impl Fn([f32; 3], f32) -> bool,
        near: impl Fn([f32; 3]) -> f32,
    ) -> u8 {
        let birds = self.sky.birds(time, air, sees, near);
        self.rows.set(d, q, &birds);
        if birds.is_empty() { 0 } else { RATE }
    }

    pub fn draw(&self, pass: &mut RenderPass) {
        if let Some(rows) = self.rows.get() {
            pass.set_pipeline(&self.pipe);
            pass.set_vertex_buffer(0, rows.slice(..));
            pass.draw(0..30, 0..self.rows.count);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::board::packets::FORMAT;

    /// Everything flown over a land all of one kind in ten minutes, a frame at a time, and how many frames had none.
    fn flown(terrain: &str, live: bool, signs: &[[f32; 2]]) -> (Vec<Vec<Bird>>, usize) {
        let tiles = vec![(terrain, live, 0); 27 * 24];
        let land = serde_json::json!({"format": FORMAT, "seat": 0, "size": [27, 24], "tiles": tiles, "wonders": []});
        let sight = Sight::read(&land.to_string()).unwrap();
        let ground = |_| 3.;
        let air = Air {
            sight: &sight,
            ground: &ground,
            signs,
        };
        let mut sky = Sky::default();
        let step = 1. / f32::from(RATE);
        let frames = (1..4800).map(|n| {
            let time = [n as f32 * step, step];
            sky.birds(time, &air, &|_, _| true, |_| 2.5)
        });
        let frames: Vec<_> = frames.collect();
        let none = frames.iter().filter(|f| f.is_empty()).count();
        (frames, none)
    }

    #[test]
    fn a_few_birds_come_now_and_then_and_move_smoothly() {
        let (frames, none) = flown("Forest", true, &[]);
        let most = frames.iter().map(Vec::len).max().unwrap();
        println!(
            "{none} of {} frames without a bird, {most} at most",
            frames.len()
        );
        // Nine parts of the map, about two of them in one view.
        assert!(most <= 30 && none < frames.len() / 2);
        for pair in frames.windows(2).filter(|p| p[0].len() == p[1].len()) {
            for (a, b) in pair[0].iter().zip(&pair[1]) {
                let far = (0..3)
                    .map(|i| (a.at[i] - b.at[i]).powi(2))
                    .sum::<f32>()
                    .sqrt();
                assert!(far < 1.3, "{far}");
                assert!((a.wide - b.wide).abs() < 0.2);
            }
        }
        // No round is like the one before it.
        let first = frames.iter().find(|f| !f.is_empty()).unwrap();
        let again = frames
            .iter()
            .filter(|f| f.first().map(|b| b.at) == Some(first[0].at));
        assert_eq!(again.count(), 1);
    }

    #[test]
    fn birds_keep_to_woods_and_coasts_in_sight_away_from_signs() {
        assert!(
            flown("Coast", true, &[])
                .0
                .iter()
                .flatten()
                .all(|b| b.pale == 1.)
        );
        for (terrain, live) in [("Forest", false), ("Grassland", true), ("Mountains", true)] {
            let birds = flown(terrain, live, &[]).0.concat();
            assert!(birds.is_empty(), "{terrain} {live}");
        }
        let signs = [geom::center(9, 8), geom::center(18, 14)];
        let (frames, _) = flown("Forest", true, &signs);
        assert!(!frames.concat().is_empty());
        for b in frames.iter().flatten() {
            let far = |s: &[f32; 2]| (b.at[0] - s[0]).hypot(b.at[1] - s[1]);
            assert!(signs.iter().all(|s| far(s) > 65.), "{b:?}");
        }
    }

    #[test]
    fn a_flock_makes_off_when_a_unit_comes_near_and_none_fly_on_a_stopped_clock() {
        let tiles = vec![("Forest", true, 0); 27 * 24];
        let land = serde_json::json!({"format": FORMAT, "seat": 0, "size": [27, 24], "tiles": tiles, "wonders": []});
        let sight = Sight::read(&land.to_string()).unwrap();
        let mut sky = Sky::default();
        let mut wide = |seconds: f32, signs: &[[f32; 2]]| {
            let air = Air {
                sight: &sight,
                ground: &|_| 0.,
                signs,
            };
            let birds = sky.birds([seconds, 0.125], &air, &|_, _| true, |_| 2.5);
            birds.iter().map(|b| b.wide).sum::<f32>()
        };
        let start = (1..4800)
            .map(|n| n as f32 / 8.)
            .find(|&t| wide(t, &[]) > 2.)
            .unwrap()
            + 4.;
        let whole = wide(start, &[]);
        let all: Vec<_> = (0..27 * 24).map(|i| geom::center(i % 27, i / 27)).collect();
        let after: Vec<_> = (1..48).map(|n| wide(start + n as f32 / 8., &all)).collect();
        assert!(
            after[0] > 0.8 * whole && after[46] == 0.,
            "{whole} {after:?}"
        );
        assert_eq!(wide(0., &[]), 0.);
    }
}
