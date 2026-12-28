//! Now and then a few gulls wheel over the water along a coast in sight, or a flock crosses open grass and fields (birds.wgsl).
//! They fly only where what lies behind them is plain, or no one would see them. Beside the trees they are larger than life,
//! as units are, and they sail slowly, so that the page's slow clock carries them without a jump.
use super::gpu::{self, Draw, Into, Rows};
use super::land::SEA;
use super::light::SUN;
use super::packets::Sight;
use super::relief::smooth;
use crate::{geom, noise::hash3};
use legatum_core::types::Terrain;
use std::collections::BTreeMap;
use std::f32::consts::TAU;
use wgpu::{
    BindGroupLayout, Device, Queue, RenderPass, RenderPipeline, VertexBufferLayout, VertexStepMode,
    vertex_attr_array,
};

/// Each part of the map this many hexes across and down has at most one flock, and a chance of one in every round.
const PART: [i32; 2] = [9, 8];
const CHANCE: f32 = 0.45;
/// Seconds from one chance to the next, and how long a flock stays.
const ROUND: f32 = 60.;
const STAY: f32 = 36.;
/// How many places in its part a flock looks at for one that is free.
const LOOKS: i32 = 24;
/// Gulls come in from upwind and climb away downwind, in so many seconds and over so many map units. Every bird grows from
/// nothing and shrinks to it in the outer `FADE` of them.
const COMES: f32 = 8.;
const AWAY: f32 = 24.;
const FADE: f32 = 3.;
/// Seconds in which one makes off that has to.
const FLEES: f32 = 5.;
/// Map units a second.
const SPEED: f32 = 7.;
/// How high over the ground or the water they sail.
const HIGH: f32 = 14.;
/// From wing tip to wing tip.
const WIDE: f32 = 10.;
/// No bird's way comes this near to a town or a unit, whose signs stand over them.
const CLEAR: f32 = 85.;
/// They fade away between these of the page's pixels to a map unit (not the screen's, so that a plain screen and a sharp one
/// show the same).
const NEAR: [f32; 2] = [0.65, 0.95];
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

/// The flock each part of the map has now.
#[derive(Default)]
struct Sky(BTreeMap<[i32; 2], Flock>);

/// What a flock looks about for.
pub struct Air<'a> {
    pub sight: &'a Sight,
    pub ground: &'a dyn Fn([f32; 2]) -> f32,
    /// Every town and unit.
    pub signs: &'a [[f32; 2]],
}

/// A flock on its round, and the way it flies.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Flock {
    own: i32,
    round: i32,
    middle: [f32; 2],
    /// The way a flock crosses the fields. Gulls have none: they wheel about their middle.
    way: Option<[f32; 2]>,
    /// How much of it is still there, from 1 down to 0 as it makes off.
    there: f32,
}

/// The round a part of the map is in, and the seconds since it began, if it is one with a flock.
fn round([col, row]: [i32; 2], seconds: f32) -> Option<(i32, f32)> {
    let own = col * 4096 + row;
    let clock = seconds / ROUND + hash3(own, 0, 1) as f32;
    let (round, since) = (clock.floor() as i32, clock.fract() * ROUND);
    (hash3(own, round, 2) < CHANCE.into() && since < STAY).then_some((round, since))
}

impl Flock {
    /// The first place in this part of the map that suits a flock.
    fn new([col, row]: [i32; 2], round: i32, air: &Air) -> Option<Self> {
        let own = col * 4096 + row;
        let [w, h] = air.sight.size;
        (0..LOOKS).find_map(|look| {
            let luck = |salt| hash3(own + look * 7919, round, salt) as f32;
            let home = [
                col * PART[0] + (luck(3) * PART[0] as f32) as i32,
                row * PART[1] + (luck(4) * PART[1] as f32) as i32,
            ];
            let live = home[0] < w && home[1] < h;
            let (terrain, ..) = air
                .sight
                .tile((home[1] * w + home[0]) as u32)
                .filter(|_| live)?;
            let angle = TAU * luck(5);
            let way = match terrain {
                Terrain::Coast => None,
                Terrain::Grassland | Terrain::Plains => Some([angle.cos(), angle.sin()]),
                _ => return None,
            };
            let flock = Self {
                own,
                round,
                middle: geom::center(home[0], home[1]),
                way,
                there: 1.,
            };
            flock.free(air).then_some(flock)
        })
    }

    /// Whether it has plain land or water in sight below it all the way, and no sign near.
    fn free(&self, air: &Air) -> bool {
        let [w, h] = air.sight.size;
        let [x, y] = self.middle;
        let live = |col, row| {
            let on = (0..w).contains(&col) && (0..h).contains(&row);
            let tile = air.sight.tile((row * w + col) as u32).filter(|_| on)?;
            tile.1.then_some(tile.0)
        };
        let [dx, dy] = self.way.unwrap_or_default();
        let half = SPEED * STAY / 2.;
        let plain = match self.way {
            // Over the water, with land beside it.
            None => {
                let (col, row) = geom::tile_at(x, y);
                let home = row * w + col;
                let about = |e| {
                    let next = crate::noise::neighbor_index(home as usize, e, w, h)?;
                    live(next as i32 % w, next as i32 / w)
                };
                let dry = |t: &Terrain| !matches!(t, Terrain::Coast | Terrain::Ocean);
                let all: Vec<_> = (0..6).filter_map(about).collect();
                all.len() == 6 && (1..5).contains(&all.iter().filter(|t| dry(t)).count())
            }
            Some(_) => (-7..=7).all(|k| {
                let far = k as f32 / 7. * half;
                [-24., 24.].iter().all(|side| {
                    let (col, row) =
                        geom::tile_at(x + far * dx - side * dy, y + far * dy + side * dx);
                    matches!(live(col, row), Some(Terrain::Grassland | Terrain::Plains))
                })
            }),
        };
        plain
            && air.signs.iter().all(|s| {
                let (a, b) = (s[0] - x, s[1] - y);
                let along = (a * dx + b * dy).clamp(-half, half);
                (a - along * dx).hypot(b - along * dy) > CLEAR
            })
    }

    /// How far on its way in, less than 0, or out it is: 1 at the end.
    fn away(since: f32, there: f32) -> f32 {
        let early = (1. - since / COMES).max(0.);
        let late = (1. - (STAY - since) / COMES).max(0.);
        late * late - early * early + (1. - there) * (1. - there)
    }

    /// Its birds so many seconds after it came. `goes` is how much of `there` is lost in a second.
    fn birds(&self, since: f32, goes: f32, air: &Air, size: f32, out: &mut Vec<Bird>) {
        let luck = |k: i32, salt| hash3(self.own + k * 7919, self.round, salt) as f32;
        let [x, y] = self.middle;
        let turns = if luck(0, 20) < 0.5 { -1. } else { 1. };
        let (reach, first) = (15. + 7. * luck(0, 21), TAU * luck(0, 22));
        let count = match self.way {
            None => 4 + (luck(0, 23) * 2.99) as i32,
            Some(_) => 7 + (luck(0, 23) * 4.99) as i32,
        };
        for k in 0..count {
            let far = reach + 9. * (luck(k, 24) - 0.5);
            let pace = SPEED * (0.92 + 0.16 * luck(k, 25));
            let sway = |s: f32, salt| (0.45 * s + TAU * luck(k, salt)).sin();
            let place = |since: f32, there: f32| {
                let gone = AWAY * Self::away(since, there);
                match self.way {
                    None => {
                        let angle = first
                            + turns
                                * (pace * since / far
                                    + TAU * (k as f32 + 0.5 * luck(k, 26)) / count as f32);
                        // They drift with the wind (`WIND` in wind.wgsl).
                        let gone = gone + 0.2 * (since - STAY / 2.);
                        [
                            x + far * angle.cos() + 0.966 * gone,
                            y + far * angle.sin() - 0.259 * gone,
                        ]
                    }
                    // A loose wedge behind the first bird.
                    Some([dx, dy]) => {
                        let rank = ((k + 1) / 2) as f32;
                        let wing = if k % 2 == 0 { 1. } else { -1. };
                        let back = 7.5 * rank + 4. * (luck(k, 26) - 0.5) + 1.2 * sway(since, 33);
                        let side =
                            wing * (5.5 * rank + 3.5 * (luck(k, 27) - 0.5)) + sway(since, 34);
                        let on = SPEED * (since - STAY / 2.) - back + 12.;
                        [
                            x + on * dx - side * dy + 0.966 * (1. - there) * AWAY,
                            y + on * dy + side * dx - 0.259 * (1. - there) * AWAY,
                        ]
                    }
                }
            };
            let at = place(since, self.there);
            let next = place(since + 0.1, self.there - 0.1 * goes);
            // Wingbeats for a part of the time, and glides between them. Gulls glide more.
            let (part, pace) = if self.way.is_some() {
                (0.75, 1.15)
            } else {
                (0.4, 1.)
            };
            let turn = (since / (5. + 4. * luck(k, 28)) + luck(k, 29)).fract();
            let gate = smooth(0., 0.06, turn) * (1. - smooth(part, part + 0.08, turn));
            let beat = gate * (TAU * pace * since + 6. * luck(k, 30)).sin();
            let climb = Self::away(since, self.there).abs();
            let floor = |at: [f32; 2]| (air.ground)(at).max(SEA);
            let high = HIGH + 4. * luck(k, 31) + 1.2 * sway(since, 32) + 10. * climb;
            // From the middle's ground, so that it does not follow every rise.
            let z = floor(self.middle) + high;
            let fall = [0, 1].map(|i| at[i] - SUN.to_array()[i] / SUN.z * high);
            out.push(Bird {
                at: [at[0], at[1], z],
                turn: (next[1] - at[1]).atan2(next[0] - at[0]),
                wide: WIDE * (0.9 + 0.2 * luck(k, 35)) * size,
                beat: 0.55 * beat,
                bank: if self.way.is_none() {
                    0.3 * turns * (1. - climb).max(0.)
                } else {
                    0.
                },
                gull: f32::from(u8::from(self.way.is_none())),
                under: [fall[0], fall[1], floor(fall) + 0.3, size],
            });
        }
    }
}

impl Sky {
    /// Every bird in view after so many seconds. None fly on a stopped clock. `near` is the page's pixels to a map unit.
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
            let Some((round, since)) = round(part, seconds) else {
                continue;
            };
            let old = before.get(&part).filter(|f| f.round == round);
            // One that comes into view is already on the wing.
            let Some(mut flock) = old.copied().or_else(|| Flock::new(part, round, air)) else {
                continue;
            };
            let on = SPEED * (since - STAY / 2.);
            let [dx, dy] = flock.way.unwrap_or_default();
            let middle = [flock.middle[0] + on * dx, flock.middle[1] + on * dy, HIGH];
            if !sees(middle, 70.) {
                continue;
            }
            let step = passed.clamp(0., 0.5) / FLEES;
            let there = if flock.free(air) {
                flock.there + step
            } else {
                flock.there - step
            };
            let there = there.clamp(0., 1.);
            let goes = f32::from(i8::from(flock.there > there) - i8::from(flock.there < there));
            flock.there = there;
            self.0.insert(part, flock);
            let life = smooth(0., FADE, since) * (1. - smooth(STAY - FADE, STAY, since));
            let size = smooth(0., 0.6, flock.there) * life * smooth(NEAR[0], NEAR[1], near(middle));
            if size > 0.02 {
                flock.birds(since, goes / FLEES, air, size, &mut out);
            }
        }
        out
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
        let draw = Draw {
            module: &module,
            groups: &[light],
            vertex: "bird",
            fragment: Some("bird_color"),
            buffers: std::slice::from_ref(&rows),
            strip: false,
        };
        let pipe = draw.pipeline(d, Into::Picture);
        let layout = d.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("bird shade"),
            bind_group_layouts: &[Some(light)],
            immediate_size: 0,
        });
        let shade = d.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("bird shade"),
            layout: Some(&layout),
            vertex: wgpu::VertexState {
                module: &module,
                entry_point: Some("bird_shade"),
                compilation_options: Default::default(),
                buffers: &[Some(rows)],
            },
            primitive: wgpu::PrimitiveState {
                topology: wgpu::PrimitiveTopology::TriangleStrip,
                ..Default::default()
            },
            // What stands in front hides it, and it hides nothing itself.
            depth_stencil: Some(wgpu::DepthStencilState {
                format: gpu::DEPTH,
                depth_write_enabled: Some(false),
                depth_compare: Some(wgpu::CompareFunction::LessEqual),
                stencil: Default::default(),
                bias: Default::default(),
            }),
            multisample: wgpu::MultisampleState {
                count: crate::gpu::SAMPLES,
                ..Default::default()
            },
            fragment: Some(wgpu::FragmentState {
                module: &module,
                entry_point: Some("bird_shade_color"),
                compilation_options: Default::default(),
                targets: &[Some(wgpu::ColorTargetState {
                    format: gpu::PICTURE,
                    blend: Some(wgpu::BlendState::ALPHA_BLENDING),
                    write_mask: wgpu::ColorWrites::ALL,
                })],
            }),
            multiview_mask: None,
            cache: None,
        });
        Self {
            pipe,
            shade,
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

    const STEP: f32 = 1. / RATE as f32;

    fn sight(land: impl Fn(i32, i32) -> (&'static str, bool)) -> Sight {
        let tiles: Vec<_> = (0..27 * 24)
            .map(|i| land(i % 27, i / 27))
            .map(|(terrain, live)| (terrain, live, 0))
            .collect();
        let land = serde_json::json!({"format": FORMAT, "seat": 0, "size": [27, 24], "tiles": tiles, "wonders": []});
        Sight::read(&land.to_string()).unwrap()
    }

    /// Everything flown over this land in ten minutes, a frame at a time.
    fn flown(sight: &Sight, signs: &[[f32; 2]]) -> Vec<Vec<Bird>> {
        let ground = |_| 3.;
        let air = Air {
            sight,
            ground: &ground,
            signs,
        };
        let mut sky = Sky::default();
        (1..4800)
            .map(|n| sky.birds([n as f32 * STEP, STEP], &air, &|_, _| true, |_| 1.25))
            .collect()
    }

    #[test]
    fn birds_come_now_and_then_and_move_smoothly() {
        let coast = |_, row| {
            if row < 12 {
                ("Grassland", true)
            } else {
                ("Coast", true)
            }
        };
        let frames = flown(&sight(coast), &[]);
        let none = frames.iter().filter(|f| f.is_empty()).count();
        let most = frames.iter().map(Vec::len).max().unwrap();
        println!(
            "{none} of {} frames without a bird, {most} at most",
            frames.len()
        );
        assert!(most <= 60);
        let all = frames.concat();
        assert!(all.iter().any(|b| b.gull == 1.) && all.iter().any(|b| b.gull == 0.));
        for pair in frames.windows(2).filter(|p| p[0].len() == p[1].len()) {
            for (a, b) in pair[0].iter().zip(&pair[1]).filter(|p| p.0.wide > 3.) {
                let far = |a: &[f32], b: &[f32]| {
                    glam::Vec3::from_slice(a).distance(glam::Vec3::from_slice(b))
                };
                assert!(far(&a.at, &b.at) < 1.8, "{a:?} {b:?}");
                assert!(far(&a.under, &b.under) < 2., "{a:?} {b:?}");
                assert!((a.wide - b.wide).abs() < 1.);
            }
        }
    }

    #[test]
    fn birds_keep_to_plain_land_and_coasts_in_sight() {
        for (terrain, live) in [
            ("Forest", true),
            ("Hills", true),
            ("Coast", true),
            ("Grassland", false),
        ] {
            assert!(
                flown(&sight(|_, _| (terrain, live)), &[])
                    .concat()
                    .is_empty(),
                "{terrain} {live}"
            );
        }
        // Gulls stay over the water, and the others off the wood.
        let land = |col, row| match (col, row) {
            (_, 16..) => ("Coast", true),
            (12..15, _) => ("Forest", true),
            _ => ("Plains", true),
        };
        let sight = sight(land);
        let birds = flown(&sight, &[]).concat();
        assert!(birds.iter().any(|b| b.gull == 1.) && birds.iter().any(|b| b.gull == 0.));
        let over = |b: &Bird| {
            let (col, row) = geom::tile_at(b.at[0], b.at[1]);
            land(col, row).0
        };
        let gulls = || birds.iter().filter(|b| b.gull == 1.);
        let out = gulls().filter(|b| over(b) == "Coast").count();
        assert!(
            out * 10 > gulls().count() * 9,
            "{out} of {}",
            gulls().count()
        );
        for b in birds.iter().filter(|b| b.wide > 0.9 * WIDE) {
            assert_ne!(over(b), "Forest", "{b:?}");
        }
    }

    #[test]
    fn birds_keep_clear_of_signs_and_make_off_when_a_unit_comes_near() {
        let sight = sight(|_, _| ("Grassland", true));
        let signs = [geom::center(9, 8), geom::center(18, 14)];
        let frames = flown(&sight, &signs);
        assert!(!frames.concat().is_empty());
        for b in frames.iter().flatten() {
            let far = |s: &[f32; 2]| (b.at[0] - s[0]).hypot(b.at[1] - s[1]);
            assert!(signs.iter().all(|s| far(s) > 45.), "{b:?}");
        }
        let mut sky = Sky::default();
        let mut wide = |seconds: f32, signs: &[[f32; 2]]| {
            let air = Air {
                sight: &sight,
                ground: &|_| 0.,
                signs,
            };
            let birds = sky.birds([seconds, STEP], &air, &|_, _| true, |_| 1.25);
            birds.iter().map(|b| b.wide).sum::<f32>()
        };
        let come = (1..4800)
            .map(|n| n as f32 * STEP)
            .find(|&t| wide(t, &[]) > 2.);
        let start = come.unwrap() + 4.;
        let whole = wide(start, &[]);
        let all: Vec<_> = (0..27 * 24).map(|i| geom::center(i % 27, i / 27)).collect();
        let after: Vec<_> = (1..48)
            .map(|n| wide(start + n as f32 * STEP, &all))
            .collect();
        assert!(
            after[0] > 0.8 * whole && after[46] == 0.,
            "{whole} {after:?}"
        );
        assert_eq!(wide(0., &[]), 0., "a stopped clock");
    }
}
