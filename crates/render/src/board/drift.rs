//! Now and then the wind takes a thin veil of snow off the crest of a high peak in sight (drift.wgsl). It is a few flat threads
//! that stream off level and thin out over the lee slope: never a round puff and never rising, or it would look like smoke.
//!
//! When and where follows from the hex, its drawn ground and the clock alone.
use super::gpu::{self, Draw, Into, Rows};
use super::land::{Land, open_ground};
use super::relief::smooth;
use crate::{geom, noise};
use legatum_core::types::Terrain;
use wgpu::{
    BindGroupLayout, Device, Queue, RenderPass, RenderPipeline, VertexStepMode, vertex_attr_array,
};

/// One thread of a veil, from the snow it leaves.
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, bytemuck::Pod, bytemuck::Zeroable)]
struct Thread {
    at: [f32; 3],
    /// How far it streams.
    long: f32,
    /// How much of it shows, from 0 to 1.
    shown: f32,
    /// Seconds since the gust began.
    age: f32,
    /// What tells it from the others.
    own: f32,
}

/// The way the wind blows, as in wind.wgsl.
const WIND: [f32; 2] = [0.966, -0.259];
/// Seconds from one gust on a peak to its next, and how long one lasts.
const ROUND: f32 = 75.;
const STAY: f32 = 11.;
/// The threads of a veil lie this far apart along the crest, and each is so long, and at the most so much longer.
const THREADS: usize = 5;
const APART: f32 = 1.7;
const LONG: [f32; 2] = [13., 7.];
/// A peak's top is looked for this far round its hex's middle.
const TOP: i32 = 12;
/// How far to either side of a thread's place its crest is looked for.
const CREST: i32 = 6;
/// A veil fades in between these device pixels to a map unit. Farther off no one could see it, and it asks for no frames.
const NEAR: [f32; 2] = [0.6, 1.1];
/// Frames a second it asks for while it blows, and while the peak waits for its next gust.
const RATE: [u8; 2] = [8, 1];

fn luck(tile: u32, what: i64) -> f32 {
    noise::rnd(i64::from(tile), what, 3648) as f32
}

/// The seconds since a peak's last gust began, or less than 0 for one about to begin, and which gust it is.
fn gust(tile: u32, seconds: f32) -> (f32, i64) {
    let rounds = seconds / ROUND + luck(tile, 0);
    let round = rounds.floor() as i64;
    // Not at the same time in every round.
    let begins = 2. + (ROUND - STAY - 4.) * luck(tile, 100 + round);
    (rounds.fract() * ROUND - begins, round)
}

/// The rock and snow of the ground (`Land::rock`) from which it is painted white: `line` in ground.wgsl, and a little more.
fn snow_line(land: &Land, tile: u32) -> f32 {
    let ground = land.sight.as_ref().and_then(|s| open_ground(s, tile));
    match ground {
        Some(2) => 0.99,
        Some(3) => 0.58,
        _ => 0.81,
    }
}

/// Whether this is a mountain in sight with nothing but land in sight round it, so that no veil goes into the fog of war or over
/// land the seat only remembers.
fn open(land: &Land, tile: u32) -> bool {
    let Some(sight) = &land.sight else {
        return false;
    };
    let [w, h] = sight.size;
    let live = |t: usize| sight.tile(t as u32).filter(|k| k.1).map(|k| k.0);
    let round = |e| noise::neighbor_index(tile as usize, e, w, h);
    live(tile as usize) == Some(Terrain::Mountains)
        && (0..6).all(|e| round(e).is_some_and(|t| live(t).is_some()))
}

/// The snowy places on a peak's crest where the threads of its veil begin, with their number.
fn crest(land: &Land, tile: u32) -> Vec<(usize, [f32; 3])> {
    let width = land.width();
    let [x, y] = geom::center(tile as i32 % width, tile as i32 / width);
    let high = |[x, y]: [f32; 2]| [x, y, land.at(x, y)];
    let highest = |all: &mut dyn Iterator<Item = [f32; 2]>| {
        all.map(high)
            .max_by(|a, b| a[2].total_cmp(&b[2]))
            .unwrap_or([x, y, 0.])
    };
    let steps = || (-TOP..=TOP).step_by(2).map(|v| v as f32);
    let [x, y, _] = highest(&mut steps().flat_map(|a| steps().map(move |b| [x + a, y + b])));
    let line = snow_line(land, tile);
    let start = |k| {
        let side = APART * (k as f32 - (THREADS - 1) as f32 / 2.);
        let mut along = (-CREST..=CREST).map(|s| {
            let s = s as f32;
            [
                x + s * WIND[0] - side * WIND[1],
                y + s * WIND[1] + side * WIND[0],
            ]
        });
        let top = highest(&mut along);
        (land.rocky(top[0], top[1]) > line).then_some((k, top))
    };
    (0..THREADS).filter_map(start).collect()
}

/// The veil of a peak whose gust began `age` seconds ago.
fn veil(land: &Land, tile: u32, (age, round): (f32, i64), near: f32) -> Vec<Thread> {
    // It swells and dies away with the gust.
    let blows = smooth(0., 2.5, age) * (1. - smooth(STAY - 5., STAY, age));
    let shown = blows * smooth(NEAR[0], NEAR[1], near);
    if shown < 0.01 {
        return vec![];
    }
    let thread = |(k, [x, y, z]): (usize, [f32; 3])| {
        let own = |what| luck(tile, 10_000 + 64 * round + 8 * k as i64 + what);
        Thread {
            at: [x, y, z + 0.3],
            long: LONG[0] + LONG[1] * own(0),
            shown: shown * (0.6 + 0.4 * own(1)),
            age,
            own: own(2),
        }
    };
    crest(land, tile).into_iter().map(thread).collect()
}

/// Every veil in view, and the frames a second they ask for. On a stopped clock there are none.
fn veils(
    seconds: f32,
    land: &Land,
    sees: &impl Fn([f32; 3], f32) -> bool,
    near: impl Fn([f32; 3]) -> f32,
) -> (Vec<Thread>, u8) {
    let (mut threads, mut asks) = (vec![], 0);
    let [w, h] = land.sight.as_ref().map_or([0; 2], |s| s.size);
    for tile in (0..(w * h) as u32).filter(|_| seconds > 0.) {
        let [x, y] = geom::center(tile as i32 % w, tile as i32 / w);
        let middle = [x, y, 40.];
        let pixels = near(middle);
        if pixels <= NEAR[0] || !sees(middle, 45.) || !open(land, tile) {
            continue;
        }
        let gust = gust(tile, seconds);
        // The faster clock starts just before the gust, so that it comes softly.
        if (-1.5..STAY).contains(&gust.0) {
            asks = RATE[0];
            threads.extend(veil(land, tile, gust, pixels));
        } else {
            asks = asks.max(RATE[1]);
        }
    }
    (threads, asks)
}

pub struct Drift {
    pipe: RenderPipeline,
    rows: Rows,
}

impl Drift {
    pub fn new(d: &Device, light: &BindGroupLayout) -> Self {
        let parts = [include_str!("light.wgsl"), include_str!("drift.wgsl")];
        let module = gpu::module(d, "drift", &parts);
        let attributes = vertex_attr_array![0 => Float32x4, 1 => Float32x3];
        let draw = Draw {
            module: &module,
            groups: &[light],
            vertex: "drift",
            fragment: Some("drift_color"),
            buffers: &[wgpu::VertexBufferLayout {
                array_stride: size_of::<Thread>() as u64,
                step_mode: VertexStepMode::Instance,
                attributes: &attributes,
            }],
            strip: true,
        };
        Self {
            pipe: draw.pipeline(d, Into::Over),
            rows: Rows::default(),
        }
    }

    /// Set out the veils in view, and say how many frames a second they ask for.
    pub fn blow(
        &mut self,
        d: &Device,
        q: &Queue,
        seconds: f32,
        land: &Land,
        sees: &impl Fn([f32; 3], f32) -> bool,
        near: impl Fn([f32; 3]) -> f32,
    ) -> u8 {
        let (threads, asks) = veils(seconds, land, sees, near);
        self.rows.set(d, q, &threads);
        asks
    }

    /// Over everything solid.
    pub fn draw(&self, pass: &mut RenderPass) {
        let Some(rows) = self.rows.get() else { return };
        pass.set_pipeline(&self.pipe);
        pass.set_vertex_buffer(0, rows.slice(..));
        pass.draw(0..18, 0..self.rows.count);
    }
}

#[cfg(test)]
mod tests {
    use super::super::packets::Sight;
    use super::*;
    use legatum_core::types::PlayerId;

    const SIZE: [i32; 2] = [12, 9];
    const COUNT: u32 = (SIZE[0] * SIZE[1]) as u32;

    /// Mountains on every third hex. `of` says what the others are, and `live` which hexes are in sight.
    fn peaks(of: Terrain, live: impl Fn(u32) -> bool) -> Land {
        let kind = |t| if t % 3 == 0 { Terrain::Mountains } else { of };
        let mut land = Land::default();
        land.see(Sight {
            resources: vec![],
            format: 1,
            seat: PlayerId(0),
            size: SIZE,
            tiles: (0..COUNT).map(|t| Some((kind(t), live(t), 0))).collect(),
            wonders: vec![],
        });
        land.raise(usize::MAX);
        land
    }

    /// Every veil at each of so many eighths of a second.
    fn blown(land: &Land, frames: usize) -> Vec<(Vec<Thread>, u8)> {
        (1..frames)
            .map(|n| veils(n as f32 / 8., land, &|_, _| true, |_| 2.5))
            .collect()
    }

    #[test]
    fn most_peaks_are_quiet_and_each_blows_in_its_own_time() {
        let blows = |tile, n: usize| (0. ..STAY).contains(&gust(tile, n as f32 / 2.).0);
        for n in 1..2000 {
            let all = (0..COUNT).filter(|&t| blows(t, n)).count() as u32;
            assert!(all * 3 < COUNT, "{all} at once");
        }
        for tile in 0..COUNT {
            let share = (0..6000).filter(|&n| blows(tile, n)).count() as f32 / 6000.;
            assert!((0.1..0.2).contains(&share), "{share}");
        }
    }

    #[test]
    fn a_veil_leaves_snow_and_comes_and_goes_softly() {
        let land = peaks(Terrain::Tundra, |_| true);
        let frames = blown(&land, 1200);
        assert!(frames.iter().any(|f| f.0.is_empty()));
        assert!(frames.iter().any(|f| f.0.len() >= THREADS - 1));
        for t in frames.iter().flat_map(|f| &f.0) {
            let [x, y, z] = t.at;
            assert!(land.rocky(x, y) > 0.58 && z > 20., "{t:?}");
            let (c, r) = geom::tile_at(x, y);
            assert_eq!((r * SIZE[0] + c) % 3, 0, "off its own mountain: {t:?}");
        }
        for pair in frames.windows(2) {
            let shown = |f: &[Thread], at| {
                let same = f.iter().find(|t| t.at == at);
                same.map_or(0., |t| t.shown)
            };
            for t in pair.iter().flat_map(|f| &f.0) {
                let [a, b] = [0, 1].map(|k| shown(&pair[k].0, t.at));
                assert!((a - b).abs() < 0.1, "{a} {b}");
            }
            // Whatever shows has the faster clock, from before it begins.
            assert!(pair[1].0.is_empty() || pair[0].1 == RATE[0]);
        }
    }

    #[test]
    fn no_veil_and_no_frames_without_snow_in_sight_near_by_on_a_running_clock() {
        let quiet = |land: &Land| blown(land, 1200).iter().all(|f| *f == (vec![], 0));
        assert!(quiet(&peaks(Terrain::Tundra, |_| false)));
        // Every mountain here has remembered land beside it.
        assert!(quiet(&peaks(Terrain::Tundra, |t| t % 3 == 0)));
        let land = peaks(Terrain::Tundra, |_| true);
        assert_eq!(veils(0., &land, &|_, _| true, |_| 2.5), (vec![], 0));
        for n in 1..600 {
            let far = veils(n as f32 / 8., &land, &|_, _| true, |_| NEAR[0]);
            let aside = veils(n as f32 / 8., &land, &|_, _| false, |_| 2.5);
            assert_eq!([far, aside], [(vec![], 0), (vec![], 0)]);
        }
        // In a desert only the very highest carry any.
        let threads = |land: &Land| blown(land, 1200).iter().map(|f| f.0.len()).sum::<usize>();
        let desert = threads(&peaks(Terrain::Desert, |_| true));
        assert!(desert * 5 < threads(&land), "{desert}");
    }
}
