//! The school in the water of each Fish hex in sight (fish.wgsl). The renderer draws the fish itself: there is no pack.
//!
//! A school goes round one part of its hex that is open water, clear of the boats or pens that work it. Where every fish
//! is follows from the hex and the clock alone.
use super::gpu;
use super::land::{Land, SEA};
use crate::{geom, noise::rnd};
use std::f32::consts::{FRAC_PI_3, TAU};
use wgpu::{
    BindGroup, BindGroupLayout, BlendState, Device, Queue, RenderPass, RenderPipeline,
    VertexBufferLayout, VertexStepMode, vertex_attr_array,
};

/// One fish or one ripple, flat on the water.
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, bytemuck::Pod, bytemuck::Zeroable)]
struct Row {
    at: [f32; 3],
    /// Radians clockwise from the east.
    turn: f32,
    /// A fish's length, or how far out a ripple can reach.
    long: f32,
    /// Where a fish is in the beat of its tail, or how far through its life a ripple is.
    beat: f32,
    /// From 0 to 1, how pale it is.
    pale: f32,
    /// 1 for a ripple.
    ripple: f32,
}

/// Where a school goes round: the middle of its way, and how wide that is.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Haunt {
    tile: u32,
    middle: [f32; 2],
    wide: f32,
}

/// How far each fish swims behind the first, and to the side of its way.
const PLACES: [[f32; 2]; 6] = [
    [0., 0.],
    [6.5, 4.],
    [8., -3.8],
    [14.5, 0.8],
    [17., 5.6],
    [20.5, -3.4],
];
/// Units from the first fish's way to the outermost one's side.
const BESIDE: f32 = 7.;
/// Units a school swims in a second.
const SPEED: f32 = 3.6;
/// How flat its way round is.
const FLAT: f32 = 0.72;
/// The longest way out of a hex's middle that is surely in the hex.
const INSIDE: f32 = 30.;
/// How long a ripple lasts, in seconds.
const RIPPLE: f32 = 3.;
/// A fish shorter than this many device pixels is no longer a fish. Nor does it ask for frames.
const LEAST: f32 = 7.;

fn luck(tile: u32, what: i64) -> f32 {
    rnd(i64::from(tile), what, 3391) as f32
}

impl Haunt {
    /// The widest way round that is all open water. `free` is how far a place is from the hex's land work.
    fn find(tile: u32, land: &Land, free: impl Fn([f32; 2]) -> f32) -> Option<Self> {
        let width = land.width();
        let [x, y] = geom::center(tile as i32 % width, tile as i32 / width);
        let open = |[a, b]: [f32; 2]| {
            a.hypot(b) < INSIDE && land.at(x + a, y + b) < SEA + 0.05 && free([a, b]) > 1.
        };
        // A little south of the middle first: the hex's medallion hangs over its north.
        let round = (0..6).map(|k| k as f32 * FRAC_PI_3);
        let ways = [[0., 6.], [0., 0.]].into_iter().chain(
            [10., 15.]
                .into_iter()
                .flat_map(|out| round.clone().map(move |a| [out * a.sin(), out * a.cos()])),
        );
        let ways: Vec<_> = ways.collect();
        [17., 13., 10., 7.].into_iter().find_map(|wide| {
            let clear = |[a, b]: &[f32; 2]| {
                (0..16).all(|k| {
                    let (s, c) = (k as f32 * TAU / 16.).sin_cos();
                    [0.5, 1.].iter().all(|r| {
                        let r = r * (wide + 0.4 * BESIDE);
                        open([a + r * c, b + r * s])
                    })
                })
            };
            let [a, b] = *ways.iter().find(|w| clear(w))?;
            Some(Self {
                tile,
                middle: [x + a, y + b],
                wide,
            })
        })
    }

    /// How far the school has come at a time, in units. It dawdles and hurries a little.
    fn come(&self, seconds: f32) -> f32 {
        let own = luck(self.tile, 0);
        TAU * self.wide * own + SPEED * (seconds + 1.6 * (0.45 * seconds + TAU * own).sin())
    }

    /// A place so far along the way round and so far to the side of it, and the way a fish there faces.
    fn at(&self, come: f32, side: f32) -> ([f32; 2], f32) {
        let hand = if luck(self.tile, 1) < 0.5 { 1. } else { -1. };
        let (s, c) = (hand * come / self.wide).sin_cos();
        let (lean_s, lean_c) = (TAU * luck(self.tile, 2)).sin_cos();
        let put = |x: f32, y: f32| [lean_c * x - lean_s * y, lean_s * x + lean_c * y];
        let out = self.wide + side;
        let [x, y] = put(out * c, FLAT * out * s);
        let [dx, dy] = put(-hand * s, hand * FLAT * c);
        ([self.middle[0] + x, self.middle[1] + y], dy.atan2(dx))
    }

    /// The school at a time. On a stopped clock it is there and still.
    fn school(&self, seconds: f32) -> Vec<Row> {
        let come = self.come(seconds);
        // A narrow way holds fewer, or the first would meet the last.
        let many = if self.wide > 13.5 { 6 } else { 4 };
        let snug = (self.wide / 17.).max(0.6);
        let fish = PLACES
            .iter()
            .take(many)
            .enumerate()
            .map(|(k, &[back, side])| {
                let own = |what| luck(self.tile, 10 * (k as i64 + 1) + what);
                let sway = (0.31 * seconds + TAU * own(0)).sin();
                let ([x, y], turn) = self.at(come - back + 1.2 * sway, snug * (side + 0.8 * sway));
                Row {
                    at: [x, y, SEA],
                    turn,
                    long: 7.6 + 2. * own(1),
                    beat: TAU * (0.85 * seconds + own(2)).fract(),
                    pale: own(3),
                    ripple: 0.,
                }
            });
        let mut rows: Vec<_> = fish.collect();
        // Now and then one of them comes up and marks the water.
        let every = 14. + 9. * luck(self.tile, 3);
        let since = seconds + every * luck(self.tile, 4);
        let age = since.rem_euclid(every);
        if seconds > 0. && age < RIPPLE {
            let ([x, y], turn) = self.at(self.come(seconds - age), 0.);
            // Halfway in from the school's way, so that all of it stays on this hex's open water.
            let [a, b] = self.middle;
            rows.push(Row {
                at: [(a + x) / 2., (b + y) / 2., SEA],
                turn,
                long: 0.5 * self.wide + 2.,
                beat: age / RIPPLE,
                pale: 0.,
                ripple: 1.,
            });
        }
        rows
    }
}

pub struct Fish {
    pipe: RenderPipeline,
    rows: gpu::Rows,
    tiles: Vec<u32>,
    haunts: Vec<Haunt>,
    /// The land, or what stands on it, may have moved since the haunts were found.
    pub stale: bool,
}

impl Fish {
    pub fn new(d: &Device, light: &BindGroupLayout, ground: &[BindGroupLayout; 2]) -> Self {
        let parts = [include_str!("light.wgsl"), include_str!("fish.wgsl")];
        let module = gpu::module(d, "fish", &parts);
        let groups = [Some(light), Some(&ground[0]), Some(&ground[1])];
        let layout = d.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("fish"),
            bind_group_layouts: &groups,
            immediate_size: 0,
        });
        let rows = VertexBufferLayout {
            array_stride: size_of::<Row>() as u64,
            step_mode: VertexStepMode::Instance,
            attributes: &vertex_attr_array![0 => Float32x3, 1 => Float32, 2 => Float32x4],
        };
        const { assert!(size_of::<Row>() == 32) };
        let color = wgpu::ColorTargetState {
            format: gpu::PICTURE,
            blend: Some(BlendState::ALPHA_BLENDING),
            write_mask: wgpu::ColorWrites::ALL,
        };
        let pipe = d.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("fish"),
            layout: Some(&layout),
            vertex: wgpu::VertexState {
                module: &module,
                entry_point: Some("fish"),
                compilation_options: Default::default(),
                buffers: &[Some(rows)],
            },
            primitive: wgpu::PrimitiveState {
                topology: wgpu::PrimitiveTopology::TriangleStrip,
                ..Default::default()
            },
            // The water is already there. Whatever stands before a fish hides it, and it hides nothing itself.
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
                entry_point: Some("fish_color"),
                compilation_options: Default::default(),
                targets: &[Some(color)],
            }),
            multiview_mask: None,
            cache: None,
        });
        Self {
            pipe,
            rows: Default::default(),
            tiles: vec![],
            haunts: vec![],
            stale: false,
        }
    }

    /// The hexes that hold fish, in order.
    pub fn set(&mut self, tiles: Vec<u32>) {
        self.stale |= tiles != self.tiles;
        self.tiles = tiles;
    }

    pub fn clear(&mut self) {
        self.set(vec![]);
        self.haunts.clear();
    }

    /// Find the open water again, after the land has been settled. `free` is how far a place, counted from the middle of
    /// its hex, is from the land work there. A hex out of sight shows no school, whatever the page says.
    pub fn settle(&mut self, land: &Land, free: impl Fn(u32, [f32; 2]) -> f32) {
        if !std::mem::take(&mut self.stale) {
            return;
        }
        let live = |t: &&u32| {
            let known = land.sight.as_ref().and_then(|s| s.tile(**t));
            known.is_some_and(|k| k.1)
        };
        let haunts = self.tiles.iter().filter(live);
        self.haunts = haunts
            .filter_map(|&t| Haunt::find(t, land, |at| free(t, at)))
            .collect();
    }

    /// Set out every school in view, and say whether there is one. `near` is the device pixels to a unit at a place.
    pub fn swim(
        &mut self,
        d: &Device,
        q: &Queue,
        seconds: f32,
        sees: &impl Fn([f32; 3], f32) -> bool,
        near: impl Fn([f32; 3]) -> f32,
    ) -> bool {
        let shows = |h: &&Haunt| {
            let middle = [h.middle[0], h.middle[1], SEA];
            sees(middle, h.wide + BESIDE + 5.) && near(middle) * 8. > LEAST
        };
        let rows: Vec<_> = (self.haunts.iter().filter(shows))
            .flat_map(|h| h.school(seconds))
            .collect();
        self.rows.set(d, q, &rows);
        !rows.is_empty()
    }

    /// Over the ground, whose bindings it shares.
    pub fn draw(&self, pass: &mut RenderPass, ground: &[BindGroup; 2]) {
        let Some(rows) = self.rows.get() else { return };
        pass.set_pipeline(&self.pipe);
        pass.set_bind_group(1, &ground[0], &[]);
        pass.set_bind_group(2, &ground[1], &[]);
        pass.set_vertex_buffer(0, rows.slice(..));
        pass.draw(0..4, 0..self.rows.count);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const HAUNT: Haunt = Haunt {
        tile: 7,
        middle: [100., 200.],
        wide: 17.,
    };

    #[test]
    fn a_school_swims_forward_slowly_and_stays_in_its_water() {
        let far = |a: [f32; 3], b: [f32; 2]| (a[0] - b[0]).hypot(a[1] - b[1]);
        for tile in 0..40 {
            let haunt = Haunt { tile, ..HAUNT };
            for tick in 1..400 {
                let [a, b] = [tick, tick + 1].map(|n| haunt.school(n as f32 / 8.));
                for (a, b) in a.iter().zip(&b).filter(|(a, b)| a.ripple + b.ripple == 0.) {
                    assert!(far(a.at, haunt.middle) < haunt.wide + BESIDE);
                    let step = [b.at[0] - a.at[0], b.at[1] - a.at[1]];
                    // At the slow tick of the map a fish moves by a small part of its own length.
                    assert!(step[0].hypot(step[1]) < 0.17 * a.long, "{tile} {step:?}");
                    let ahead = step[0] * a.turn.cos() + step[1] * a.turn.sin();
                    assert!(ahead > 0., "{tile} at {tick} swims backward: {step:?}");
                }
            }
        }
    }

    #[test]
    fn a_stopped_clock_shows_the_fish_and_no_ripple() {
        for tile in 0..200 {
            let school = Haunt { tile, ..HAUNT }.school(0.);
            assert_eq!(school.len(), 6);
            assert!(school.iter().all(|r| r.ripple == 0.));
        }
    }

    #[test]
    fn a_ripple_is_rare_and_stays_where_it_began() {
        let ripples: Vec<_> = (1..8 * 120)
            .filter_map(|n| {
                HAUNT
                    .school(n as f32 / 8.)
                    .into_iter()
                    .find(|r| r.ripple > 0.)
            })
            .collect();
        let share = ripples.len() as f32 / (8. * 120.);
        assert!((0.08..0.25).contains(&share), "{share}");
        for r in &ripples {
            let from = (r.at[0] - HAUNT.middle[0]).hypot(r.at[1] - HAUNT.middle[1]);
            assert!(
                from + r.long < HAUNT.wide + 0.4 * BESIDE,
                "{r:?} leaves the open water"
            );
        }
        for pair in ripples.windows(2).filter(|p| p[1].beat > p[0].beat) {
            let [a, b] = [pair[0].at, pair[1].at];
            assert!((a[0] - b[0]).hypot(a[1] - b[1]) < 0.05, "{a:?} {b:?}");
        }
    }
}
