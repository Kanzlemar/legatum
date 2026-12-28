//! Now and then a few gulls wheel over the water along a coast, or a flock crosses open grass and fields (birds.wgsl). They fly
//! only where what lies behind them is plain, or no one would see them. Beside the trees they are larger than life, as units
//! are, and they sail slowly, so that the page's slow clock carries them without a jump.
//!
//! There is one flock at a time. It is looked for once in a round, in the part of the map in view, and kept until it has gone.
use super::gpu::{self, Draw, Into, Rows};
use super::land::SEA;
use super::light::SUN;
use super::packets::Sight;
use super::relief::smooth;
use crate::{geom, noise::hash3, view::View};
use legatum_core::types::Terrain;
use std::f32::consts::{FRAC_PI_3, TAU};
use wgpu::{
    BindGroupLayout, Device, Queue, RenderPass, RenderPipeline, VertexBufferLayout, VertexStepMode,
    vertex_attr_array,
};

/// Seconds from one search to the next, and how long a flock stays.
const ROUND: f32 = 60.;
const STAY: f32 = 36.;
/// How many places it looks at for one that is free.
const LOOKS: i32 = 24;
/// A flock comes in from upwind and climbs away downwind, in so many seconds and over so many map units. Every bird grows from
/// nothing and shrinks to it in the outer `FADE` of them.
const COMES: f32 = 8.;
const AWAY: f32 = 24.;
const FADE: f32 = 3.;
/// Map units a second.
const SPEED: f32 = 7.;
/// How high over the ground or the water they sail.
const HIGH: f32 = 14.;
/// From wing tip to wing tip.
const WIDE: f32 = 10.;
/// How far a bird or its shadow reaches from its middle, and how much more room it has to have when it is chosen.
const REACH: f32 = 7.;
const ROOM: f32 = 5.;
/// The middle of a flock keeps this far from a town or a unit, whose signs stand over them, and makes off when one comes nearer.
const CLEAR: f32 = 85.;
/// A bird or a shadow this near to one is gone at once.
const UNDER: f32 = 30.;
/// They fade away between these zooms of the map.
const ZOOM: [f32; 2] = [0.65, 0.95];
/// A frame rate that moves no bird by more than its own chord.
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
    gull: f32,
    under: [f32; 4],
}

pub struct Birds {
    pipe: RenderPipeline,
    shade: RenderPipeline,
    rows: Rows,
    sky: Sky,
}

#[derive(Default)]
struct Sky {
    /// The last round in which a flock was looked for, found or not.
    round: Option<i32>,
    flock: Option<Flock>,
}

/// What a flock looks about for.
pub struct Air<'a> {
    pub sight: &'a Sight,
    pub ground: &'a dyn Fn([f32; 2]) -> f32,
    /// Whether a town or a unit is so near to a place.
    pub sign: &'a dyn Fn([f32; 2], f32) -> bool,
    pub view: &'a View,
    /// Whether a ball is in view.
    pub sees: &'a dyn Fn([f32; 3], f32) -> bool,
}

impl Air<'_> {
    /// What lies at a place, if the seat sees it now.
    fn over(&self, [x, y]: [f32; 2]) -> Option<Terrain> {
        let ([w, h], (col, row)) = (self.sight.size, geom::tile_at(x, y));
        let on = (0..w).contains(&col) && (0..h).contains(&row);
        let (terrain, live, _) = self.sight.tile((row * w + col) as u32).filter(|_| on)?;
        live.then_some(terrain)
    }
}

struct Flock {
    seed: i32,
    /// When it came, and when it will have gone.
    from: f32,
    until: f32,
    middle: [f32; 2],
    /// The way a flock crosses the fields. Gulls have none: they wheel about their middle.
    way: Option<[f32; 2]>,
}

impl Flock {
    /// One at a place in view, if it can stay its whole time there.
    fn new(seed: i32, from: f32, air: &Air) -> Option<Self> {
        let luck = |salt| hash3(seed, 0, salt) as f32;
        let home = [0, 1].map(|i| {
            let wide = air.view.size[i] / air.view.zoom;
            air.view.aim[i] + (luck(3 + i as i32) - 0.5) * wide
        });
        let way = match air.over(home)? {
            Terrain::Coast => {
                let beside = |k| {
                    let (s, c) = (k as f32 * FRAC_PI_3).sin_cos();
                    air.over([home[0] + geom::HEX_W * c, home[1] + geom::HEX_W * s])
                };
                let dry = |t| !matches!(t, Terrain::Coast | Terrain::Ocean);
                (0..6).filter_map(beside).any(dry).then_some(None)?
            }
            Terrain::Grassland | Terrain::Plains => Some((TAU * luck(5)).sin_cos().into()),
            _ => return None,
        };
        let flock = Self {
            seed,
            from,
            until: from + STAY,
            middle: home,
            way,
        };
        let free = |second| {
            let now = from + second as f32;
            let [x, y] = flock.middle(now);
            (air.sees)([x, y, HIGH], -40.)
                && !(air.sign)([x, y], CLEAR)
                && (flock.birds(now, 1., air).iter()).all(|b| flock.open(b, REACH + ROOM, air))
        };
        (0..=STAY as i32).all(free).then_some(flock)
    }

    fn middle(&self, now: f32) -> [f32; 2] {
        let on = SPEED * (now - self.from - STAY / 2.);
        let ([x, y], [dx, dy]) = (self.middle, self.way.unwrap_or_default());
        [x + on * dx, y + on * dy]
    }

    /// Whether the seat sees all that lies under a bird and its shadow now, it is plain, and nothing stands there.
    fn open(&self, bird: &Bird, reach: f32, air: &Air) -> bool {
        let plain = |t| match t {
            Terrain::Grassland | Terrain::Plains => true,
            Terrain::Coast | Terrain::Ocean => self.way.is_none(),
            _ => false,
        };
        [[bird.at[0], bird.at[1]], [bird.under[0], bird.under[1]]]
            .into_iter()
            .all(|[x, y]| {
                let corners = [[-1., -1.], [-1., 1.], [1., -1.], [1., 1.]];
                (corners.iter())
                    .all(|[a, b]| air.over([x + reach * a, y + reach * b]).is_some_and(plain))
                    && !(air.sign)([x, y], UNDER - REACH + reach)
            })
    }

    /// Its birds at a time, `size` of their own size.
    fn birds(&self, now: f32, size: f32, air: &Air) -> Vec<Bird> {
        let luck = |k: i32, salt| hash3(self.seed, k, salt) as f32;
        let ([x, y], since, stay) = (self.middle, now - self.from, self.until - self.from);
        // How far on its way in, less than 0, or out it is: 1 at the end.
        let away = |since: f32| {
            let early = (1. - since / COMES).max(0.);
            let late = (1. - (stay - since) / COMES).max(0.);
            late * late - early * early
        };
        let climb = away(since).abs();
        let floor = |at: [f32; 2]| (air.ground)(at).max(SEA);
        let turns = if luck(0, 20) < 0.5 { -1. } else { 1. };
        let (round, first) = (15. + 7. * luck(0, 21), TAU * luck(0, 22));
        let count = match self.way {
            None => 4 + (luck(0, 23) * 2.99) as i32,
            Some(_) => 7 + (luck(0, 23) * 4.99) as i32,
        };
        let bird = |k: i32| {
            let sway = |s: f32, salt| (0.45 * s + TAU * luck(k, salt)).sin();
            let place = |since: f32| {
                let [a, b] = match self.way {
                    None => {
                        let far = round + 9. * (luck(k, 24) - 0.5);
                        let pace = SPEED * (0.92 + 0.16 * luck(k, 25));
                        let apart = TAU * (k as f32 + 0.5 * luck(k, 26)) / count as f32;
                        let (s, c) = (first + turns * (pace * since / far + apart)).sin_cos();
                        [far * c, far * s]
                    }
                    // A loose wedge behind the first bird.
                    Some([dx, dy]) => {
                        let rank = ((k + 1) / 2) as f32;
                        let wing = if k % 2 == 0 { 1. } else { -1. };
                        let back = 7.5 * rank + 4. * (luck(k, 26) - 0.5) + 1.2 * sway(since, 33);
                        let side =
                            wing * (5.5 * rank + 3.5 * (luck(k, 27) - 0.5)) + sway(since, 34);
                        let on = SPEED * (since - STAY / 2.) - back + 12.;
                        [on * dx - side * dy, on * dy + side * dx]
                    }
                };
                // They come and go with the wind (`WIND` in wind.wgsl).
                let gone = AWAY * away(since);
                [x + a + 0.966 * gone, y + b - 0.259 * gone]
            };
            let (at, next) = (place(since), place(since + 0.1));
            // Wingbeats for a part of the time, and glides between them. Gulls glide more.
            let (part, pace) = self.way.map_or((0.4, 1.), |_| (0.75, 1.15));
            let turn = (since / (5. + 4. * luck(k, 28)) + luck(k, 29)).fract();
            let gate = smooth(0., 0.06, turn) * (1. - smooth(part, part + 0.08, turn));
            let high = HIGH + 4. * luck(k, 31) + 1.2 * sway(since, 32) + 10. * climb;
            let under = [0, 1].map(|i| at[i] - SUN[i] / SUN.z * high);
            let gull = f32::from(u8::from(self.way.is_none()));
            Bird {
                // Over the middle's ground, so that it does not follow every rise.
                at: [at[0], at[1], floor(self.middle) + high],
                turn: (next[1] - at[1]).atan2(next[0] - at[0]),
                wide: WIDE * (0.9 + 0.2 * luck(k, 35)) * size,
                beat: 0.55 * gate * (TAU * pace * since + 6. * luck(k, 30)).sin(),
                bank: gull * 0.3 * turns * (1. - climb),
                gull,
                under: [under[0], under[1], floor(under) + 0.3, size],
            }
        };
        (0..count).map(bird).collect()
    }
}

impl Sky {
    /// Every bird that shows, itself or its shadow. None fly on a stopped clock.
    fn birds(&mut self, now: f32, air: &Air) -> Vec<Bird> {
        if now <= 0. {
            *self = Self::default();
        }
        let near = smooth(ZOOM[0], ZOOM[1], air.view.zoom);
        if now <= 0. || near == 0. {
            return vec![];
        }
        self.flock.take_if(|f| !(f.from..f.until).contains(&now));
        let round = (now / ROUND) as i32;
        if self.flock.is_none() && self.round.replace(round) != Some(round) {
            let mut looks = round * LOOKS..(round + 1) * LOOKS;
            self.flock = looks.find_map(|seed| Flock::new(seed, now, air));
        }
        let Some(flock) = &mut self.flock else {
            return vec![];
        };
        if (air.sign)(flock.middle(now), CLEAR) {
            flock.until = flock.until.min(now + COMES);
        }
        let shown = smooth(0., FADE, now - flock.from) * smooth(0., FADE, flock.until - now);
        let mut birds = flock.birds(now, near * shown, air);
        if !birds.iter().all(|b| flock.open(b, REACH, air)) {
            self.flock = None;
            return vec![];
        }
        birds.retain(|b| {
            let [x, y, z, _] = b.under;
            (air.sees)(b.at, REACH) || (air.sees)([x, y, z], REACH)
        });
        birds
    }
}

impl Birds {
    pub fn new(d: &Device, light: &BindGroupLayout) -> Self {
        let parts = [include_str!("light.wgsl"), include_str!("birds.wgsl")];
        let module = gpu::module(d, "birds", &parts);
        let attributes = vertex_attr_array![0 => Float32x3, 1 => Float32, 2 => Float32, 3 => Float32, 4 => Float32, 5 => Float32, 6 => Float32x4];
        let rows = VertexBufferLayout {
            array_stride: size_of::<Bird>() as u64,
            step_mode: VertexStepMode::Instance,
            attributes: &attributes,
        };
        let pipe = |vertex, fragment, strip, into| {
            let draw = Draw {
                module: &module,
                groups: &[light],
                vertex,
                fragment: Some(fragment),
                buffers: std::slice::from_ref(&rows),
                strip,
            };
            draw.pipeline(d, into)
        };
        Self {
            pipe: pipe("bird", "bird_color", false, Into::Picture),
            shade: pipe("bird_shade", "bird_shade_color", true, Into::Over),
            rows: Rows::default(),
            sky: Sky::default(),
        }
    }

    pub fn clear(&mut self) {
        self.sky = Sky::default();
    }

    /// Set out the flock, and say how many frames a second it asks for.
    pub fn fly(&mut self, d: &Device, q: &Queue, now: f32, air: &Air) -> u8 {
        let birds = self.sky.birds(now, air);
        self.rows.set(d, q, &birds);
        if birds.is_empty() { 0 } else { RATE }
    }

    /// Over the land and the water.
    pub fn draw(&self, pass: &mut RenderPass) {
        if let Some(rows) = self.rows.get() {
            pass.set_vertex_buffer(0, rows.slice(..));
            pass.set_pipeline(&self.shade);
            pass.draw(0..4, 0..self.rows.count);
            pass.set_pipeline(&self.pipe);
            pass.draw(0..48, 0..self.rows.count);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::board::packets::FORMAT;
    use std::cell::Cell;

    const STEP: f32 = 1. / RATE as f32;
    const NONE: fn([f32; 2], f32) -> bool = |_, _| false;

    fn sight(land: impl Fn(i32, i32) -> (&'static str, bool)) -> Sight {
        let tiles: Vec<_> = (0..27 * 24)
            .map(|i| land(i % 27, i / 27))
            .map(|(terrain, live)| (terrain, live, 0))
            .collect();
        let land = serde_json::json!({"format": FORMAT, "seat": 0, "size": [27, 24], "tiles": tiles, "wonders": []});
        Sight::read(&land.to_string()).unwrap()
    }

    fn view(zoom: f32) -> View {
        View::new([850., 640.], zoom, 50., 0., [1000., 600.]).unwrap()
    }

    /// One frame at a zoom, with `sign` near a place or not.
    fn look(
        sky: &mut Sky,
        now: f32,
        sight: &Sight,
        zoom: f32,
        sign: &dyn Fn([f32; 2], f32) -> bool,
    ) -> Vec<Bird> {
        let view = view(zoom);
        let air = Air {
            sight,
            ground: &|_| 3.,
            sign,
            view: &view,
            sees: &view.sees(),
        };
        sky.birds(now, &air)
    }

    /// Every frame of so many seconds.
    fn flown(sight: &Sight) -> Vec<Vec<Bird>> {
        let mut sky = Sky::default();
        (1..8 * 900)
            .map(|n| look(&mut sky, n as f32 * STEP, sight, 1.25, &NONE))
            .collect()
    }

    /// A flock over open land in full flight, and the time.
    fn flying(sight: &Sight) -> (Sky, f32) {
        let mut sky = Sky::default();
        let mut now = STEP;
        while look(&mut sky, now, sight, 1.25, &NONE).is_empty() {
            now += STEP;
        }
        (sky, now + STAY / 2.)
    }

    fn wide(birds: &[Bird]) -> f32 {
        birds.iter().map(|b| b.wide).sum()
    }

    #[test]
    fn birds_come_and_go_smoothly_and_only_over_plain_land_in_sight() {
        // Sea in the south, a wood in the west, and land it only remembers in the east.
        let land = |col, row| {
            let terrain = match (col, row) {
                (_, 13..) => "Coast",
                (..=6, _) => "Forest",
                _ => "Grassland",
            };
            (terrain, col < 21)
        };
        let frames = flown(&sight(land));
        let all = frames.concat();
        assert!(all.iter().any(|b| b.gull == 1.) && all.iter().any(|b| b.gull == 0.));
        assert!(frames.iter().any(Vec::is_empty) && frames.iter().all(|f| f.len() <= 11));
        for b in &all {
            for [x, y] in [[b.at[0], b.at[1]], [b.under[0], b.under[1]]] {
                for (a, c) in [(-6., 0.), (6., 0.), (0., -6.), (0., 6.)] {
                    let (col, row) = geom::tile_at(x + a, y + c);
                    let (terrain, live) = land(col, row);
                    assert!(live && terrain != "Forest", "{terrain} {live} {b:?}");
                    assert!(terrain == "Grassland" || b.gull == 1., "{b:?}");
                }
            }
        }
        for pair in frames.windows(2) {
            let (a, b) = (&pair[0], &pair[1]);
            if a.len() != b.len() {
                assert!(wide(a) < 5. && wide(b) < 5., "{} {}", wide(a), wide(b));
                continue;
            }
            for (a, b) in a.iter().zip(b) {
                let far = |a: &[f32], b: &[f32]| {
                    glam::Vec3::from_slice(a).distance(glam::Vec3::from_slice(b))
                };
                assert!(far(&a.at, &b.at) < 2. && far(&a.under, &b.under) < 2.5);
                assert!((a.wide - b.wide).abs() < 1.);
            }
        }
    }

    #[test]
    fn birds_go_at_once_with_the_sight_of_their_ground_and_stay_gone() {
        let open = sight(|_, _| ("Grassland", true));
        // Under the last bird, then under its shadow alone.
        for shadow in [false, true] {
            let (mut sky, now) = flying(&open);
            let birds = look(&mut sky, now, &open, 1.25, &NONE);
            assert!(wide(&birds) > 60.);
            let tile = |[x, y]: [f32; 2]| geom::tile_at(x, y);
            let own = |b: &Bird| tile([b.at[0], b.at[1]]);
            let shade = |b: &Bird| tile([b.under[0], b.under[1]]);
            let lost = if shadow {
                let alone = |t: &(i32, i32)| birds.iter().all(|b| own(b) != *t);
                birds.iter().map(shade).find(alone).unwrap()
            } else {
                own(birds.last().unwrap())
            };
            let less = sight(|col, row| ("Grassland", (col, row) != lost));
            assert!(look(&mut sky, now, &less, 1.25, &NONE).is_empty());
            // Seen again, the land stays empty for the rest of the round.
            for n in 1..80 {
                let then = now + n as f32 * STEP;
                assert!(then > ROUND || look(&mut sky, then, &open, 1.25, &NONE).is_empty());
            }
        }
    }

    #[test]
    fn birds_make_off_from_a_unit_and_never_fly_over_one() {
        let open = sight(|_, _| ("Grassland", true));
        let near = |at: [f32; 2]| move |[x, y]: [f32; 2], far| (x - at[0]).hypot(y - at[1]) < far;
        let (mut sky, now) = flying(&open);
        let birds = look(&mut sky, now, &open, 1.25, &NONE);
        // One beside them: they go, but not in a moment.
        let [x, y] = sky.flock.as_ref().unwrap().middle(now);
        let [dx, dy] = sky.flock.as_ref().unwrap().way.unwrap();
        let beside = near([x + 80. * dy, y - 80. * dx]);
        let after: Vec<_> = (0..80)
            .map(|n| wide(&look(&mut sky, now + n as f32 * STEP, &open, 1.25, &beside)))
            .collect();
        assert!(
            after[8] > 0.9 * wide(&birds) && after[70] == 0.,
            "{after:?}"
        );
        // One that appears under them.
        let (mut sky, now) = flying(&open);
        let under = near([birds[0].under[0], birds[0].under[1]]);
        assert!(look(&mut sky, now, &open, 1.25, &under).is_empty());
        assert!(look(&mut sky, now + STEP, &open, 1.25, &NONE).is_empty());
    }

    #[test]
    fn a_flock_is_looked_for_once_in_a_round_and_kept() {
        let open = sight(|_, _| ("Grassland", true));
        let asked = Cell::new(0);
        // Found or not, it is not looked for again.
        for taken in [false, true] {
            let sign = |_, _| {
                asked.set(asked.get() + 1);
                taken
            };
            let mut sky = Sky::default();
            look(&mut sky, 1., &open, 1.25, &sign);
            assert_eq!(sky.flock.is_none(), taken);
            assert!(asked.replace(0) > 0);
            for n in 1..200 {
                look(&mut sky, 1. + n as f32 * STEP, &open, 1.25, &sign);
                // The middle, and each bird and its shadow.
                assert!(asked.replace(0) <= if taken { 0 } else { 23 });
            }
        }
        // Far out there is no search at all, and the same flock is there on coming back.
        let (mut sky, now) = flying(&open);
        let birds = look(&mut sky, now, &open, 1.25, &NONE);
        let count = |_, _| {
            asked.set(asked.get() + 1);
            false
        };
        assert!(look(&mut sky, now, &open, 0.6, &count).is_empty());
        assert!(look(&mut Sky::default(), now, &open, 0.6, &count).is_empty());
        assert_eq!(asked.get(), 0);
        let away = View::new([9000., 640.], 1.25, 50., 0., [1000., 600.]).unwrap();
        let air = Air {
            sight: &open,
            ground: &|_| 3.,
            sign: &NONE,
            view: &away,
            sees: &away.sees(),
        };
        assert!(sky.birds(now, &air).is_empty());
        assert_eq!(look(&mut sky, now, &open, 1.25, &NONE), birds);
        assert!(look(&mut sky, 0., &open, 1.25, &NONE).is_empty() && sky.flock.is_none());
    }
}
