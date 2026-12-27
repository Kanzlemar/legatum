//! Mineral deposit outcrops embedded in hills and mineral-bearing tiles.
//!
//! Each visible mineral deposit (`Copper`, `Iron`, `Stone`, `Coal`, `Niter`, `Silicon`) gets its own
//! geological silhouette and atlas-muted mineral palette built as a self-contained procedural [`Pack`],
//! so outcrops share the board's lighting, shadows, ground-blend skirts, and fog washing without extra
//! asset fetches. Outcrops are placed only for deposits already present in the seat's filtered [`Sight`].
use super::pack::{Corner, Level, Model, Pack, Pictures};
use super::packets::{Resource as Deposit, Sight};
use super::scatter::{self, from_road};
use crate::geom;
use crate::noise::rnd;
use std::collections::BTreeMap;
use std::f32::consts::{FRAC_PI_2, FRAC_PI_3, TAU};
use std::sync::OnceLock;
use wgpu::{Extent3d, Queue, TexelCopyBufferLayout, TexelCopyTextureInfo};

pub const PACK_NAME: &str = "deposits";
/// Minimum clearance from a hex's center so no part of a rotated rock cuts into an infantry unit's base disc (radius 10.836).
pub const UNIT_STAND: f32 = 12.2;
const HEX_LIMIT: f32 = 29.8;
const TEX_W: u32 = 256;
const BAND_H: u32 = 64;
const TEX_H: u32 = BAND_H * 6;
/// Buried skirt depth so outcrops never float on steep hill slopes even at 20-degree lean.
const SKIRT_Z: f32 = -4.2;

/// One mineral outcrop standing on a tile.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Outcrop {
    pub tile: u32,
    pub deposit: Deposit,
    pub main: bool,
    pub at: [f32; 2],
    pub scale: f32,
    pub turn: f32,
    /// Clear footprint radius in map units, for tufts and trees to keep clear of it.
    pub radius: f32,
}

impl Outcrop {
    pub fn model(&self) -> &'static str {
        model_name(self.deposit, self.main)
    }
}

pub fn model_name(deposit: Deposit, main: bool) -> &'static str {
    match (deposit, main) {
        (Deposit::Stone, true) => "stone-main",
        (Deposit::Stone, false) => "stone-side",
        (Deposit::Copper, true) => "copper-main",
        (Deposit::Copper, false) => "copper-side",
        (Deposit::Iron, true) => "iron-main",
        (Deposit::Iron, false) => "iron-side",
        (Deposit::Coal, true) => "coal-main",
        (Deposit::Coal, false) => "coal-side",
        (Deposit::Niter, true) => "niter-main",
        (Deposit::Niter, false) => "niter-side",
        (Deposit::Silicon, true) => "silicon-main",
        (Deposit::Silicon, false) => "silicon-side",
    }
}

fn band_index(deposit: Deposit) -> u32 {
    match deposit {
        Deposit::Stone => 0,
        Deposit::Copper => 1,
        Deposit::Iron => 2,
        Deposit::Coal => 3,
        Deposit::Niter => 4,
        Deposit::Silicon => 5,
    }
}

/// Maps local `(u, v)` in `[0, 1]` into the mineral's horizontal strip on the procedural atlas.
fn uv_in_band(deposit: Deposit, u: f32, v: f32) -> [u16; 2] {
    let b = band_index(deposit) as f32;
    let margin = 1.5 / BAND_H as f32;
    let v_local = margin + v.clamp(0., 1.) * (1. - 2. * margin);
    let v_atlas = (b + v_local) / 6.;
    [
        (u.rem_euclid(1.) * u16::MAX as f32).round() as u16,
        (v_atlas.clamp(0., 1.) * u16::MAX as f32).round() as u16,
    ]
}

fn norm_i8(n: [f32; 3], ao: f32) -> [i8; 4] {
    let len = (n[0] * n[0] + n[1] * n[1] + n[2] * n[2]).sqrt().max(1e-5);
    let q = |v: f32| (v / len * 127.).round().clamp(-127., 127.) as i8;
    [
        q(n[0]),
        q(n[1]),
        q(n[2]),
        (ao.clamp(0., 1.) * 127.).round() as i8,
    ]
}

fn ground_blend(z: f32) -> u8 {
    // Smoothly melts the buried foot into the hillside paint; upper faces show pure mineral colour.
    let t = ((0.60 - z) / 2.2).clamp(0., 1.);
    (t * t * (3. - 2. * t) * 215.).round() as u8
}

struct MeshBuilder {
    corners: Vec<Corner>,
    indices: Vec<u16>,
    base_corner: u32,
}

impl MeshBuilder {
    fn new(corners_len: usize) -> Self {
        Self {
            corners: Vec::new(),
            indices: Vec::new(),
            base_corner: corners_len as u32,
        }
    }

    /// Push one flat-shaded outward-facing triangle in left-handed tabletop coordinates (`x` east, `y` south, `z` up).
    fn tri(
        &mut self,
        pts: [[f32; 3]; 3],
        uvs: [[u16; 2]; 3],
        gloss: u8,
        ao: [f32; 3],
        center: [f32; 3],
        blend_skirt: bool,
    ) {
        let ab = [
            pts[1][0] - pts[0][0],
            pts[1][1] - pts[0][1],
            pts[1][2] - pts[0][2],
        ];
        let ac = [
            pts[2][0] - pts[0][0],
            pts[2][1] - pts[0][1],
            pts[2][2] - pts[0][2],
        ];
        // In left-handed coordinates, outward normal is oriented away from `center`.
        let mut n = [
            ab[1] * ac[2] - ab[2] * ac[1],
            ab[2] * ac[0] - ab[0] * ac[2],
            ab[0] * ac[1] - ab[1] * ac[0],
        ];
        let mid = [
            (pts[0][0] + pts[1][0] + pts[2][0]) / 3. - center[0],
            (pts[0][1] + pts[1][1] + pts[2][1]) / 3. - center[1],
            (pts[0][2] + pts[1][2] + pts[2][2]) / 3. - center[2],
        ];
        if n[0] * mid[0] + n[1] * mid[1] + n[2] * mid[2] < 0. {
            n = [-n[0], -n[1], -n[2]];
        }
        let start = self.corners.len() as u16;
        for k in 0..3 {
            let p = pts[k];
            let through = if blend_skirt { ground_blend(p[2]) } else { 0 };
            self.corners.push(Corner {
                position: p,
                normal: norm_i8(n, ao[k]),
                uv: uvs[k],
                extra: [0, gloss, through, 0],
            });
        }
        self.indices.extend([start, start + 1, start + 2]);
    }

    /// Push a faceted rock lobe with a buried skirt, mid-shoulder ring, upper ridge ring, and closed cap.
    #[allow(clippy::too_many_arguments)]
    fn add_rock(
        &mut self,
        deposit: Deposit,
        offset: [f32; 2],
        rx: f32,
        ry: f32,
        high: f32,
        yaw: f32,
        sides: usize,
        flat_top: f32,
        jagged: f32,
        gloss: u8,
        v_range: [f32; 2],
        seed: i64,
    ) {
        let (sy, cy) = yaw.sin_cos();
        let rot = |x: f32, y: f32| [offset[0] + cy * x - sy * y, offset[1] + sy * x + cy * y];
        let mut rings: [Vec<([f32; 3], f32, f32)>; 4] = Default::default();
        let v0 = v_range[0];
        let v1 = v_range[1];
        let z_levels = [SKIRT_Z, 0.35 * high, 0.78 * high, high];
        let r_scales = [1.14, 1.0, 0.70 + 0.18 * flat_top, 0.16 + 0.44 * flat_top];
        let tilt_x = (rnd(seed, 1, 71) as f32 - 0.5) * 0.24 * rx * (1. - 0.7 * flat_top);
        let tilt_y = (rnd(seed, 2, 71) as f32 - 0.5) * 0.24 * ry * (1. - 0.7 * flat_top);

        for (ri, ((&z_base, &r_sc), ring)) in z_levels
            .iter()
            .zip(&r_scales)
            .zip(rings.iter_mut())
            .enumerate()
        {
            let v_t = ri as f32 / 3.;
            let v = v0 + (v1 - v0) * v_t;
            for s in 0..sides {
                let jitter_a =
                    (rnd(seed, s as i64, 11) as f32 - 0.5) * 0.42 * jagged / sides as f32;
                let a = TAU * (s as f32 / sides as f32) + jitter_a;
                let radial =
                    1. + (rnd(seed + ri as i64 * 17, s as i64, 23) as f32 - 0.5) * 0.42 * jagged;
                let lx = a.cos() * rx * r_sc * radial + tilt_x * v_t;
                let ly = a.sin() * ry * r_sc * radial + tilt_y * v_t;
                let dz = if ri == 0 {
                    0.
                } else {
                    (rnd(seed + ri as i64 * 31, s as i64, 37) as f32 - 0.5)
                        * 0.26
                        * high
                        * jagged
                        * (1. - 0.65 * flat_top)
                };
                let [wx, wy] = rot(lx, ly);
                let u = s as f32 / sides as f32 + 0.08 * ri as f32;
                ring.push(([wx, wy, z_base + dz], u, v));
            }
        }
        let center = [offset[0], offset[1], 0.25 * high];
        let ao_ring = [0.55, 0.76, 0.92, 1.0];
        for ri in 0..3 {
            for s in 0..sides {
                let next = (s + 1) % sides;
                let (a, ua, va) = rings[ri][s];
                let (b, ub, vb) = rings[ri][next];
                let (c, uc, vc) = rings[ri + 1][next];
                let (d, ud, vd) = rings[ri + 1][s];
                let uvs1 = [
                    uv_in_band(deposit, ua, va),
                    uv_in_band(deposit, ub, vb),
                    uv_in_band(deposit, uc, vc),
                ];
                let uvs2 = [
                    uv_in_band(deposit, ua, va),
                    uv_in_band(deposit, uc, vc),
                    uv_in_band(deposit, ud, vd),
                ];
                self.tri(
                    [a, b, c],
                    uvs1,
                    gloss,
                    [ao_ring[ri], ao_ring[ri], ao_ring[ri + 1]],
                    center,
                    true,
                );
                self.tri(
                    [a, c, d],
                    uvs2,
                    gloss,
                    [ao_ring[ri], ao_ring[ri + 1], ao_ring[ri + 1]],
                    center,
                    true,
                );
            }
        }
        // Cap the top.
        let top_x = offset[0] + cy * tilt_x - sy * tilt_y;
        let top_y = offset[1] + sy * tilt_x + cy * tilt_y;
        let cap = [top_x, top_y, high * (1. + 0.08 * (1. - flat_top))];
        let cap_uv = uv_in_band(deposit, 0.5, v1);
        for s in 0..sides {
            let next = (s + 1) % sides;
            let (a, ua, va) = rings[3][s];
            let (b, ub, vb) = rings[3][next];
            self.tri(
                [a, b, cap],
                [
                    uv_in_band(deposit, ua, va),
                    uv_in_band(deposit, ub, vb),
                    cap_uv,
                ],
                gloss,
                [0.95, 0.95, 1.0],
                center,
                false,
            );
        }
    }

    /// Push a crisp 6-sided quartz crystal prism with pyramidal termination, tilted along `(lean_x, lean_y)`.
    #[allow(clippy::too_many_arguments)]
    fn add_crystal(
        &mut self,
        deposit: Deposit,
        base: [f32; 3],
        radius: f32,
        shaft: f32,
        tip_extra: f32,
        lean: [f32; 2],
        yaw: f32,
        gloss: u8,
    ) {
        // Local orthonormal frame tilted along `lean`.
        let up_raw = [lean[0], lean[1], 1.];
        let ulen = (up_raw[0] * up_raw[0] + up_raw[1] * up_raw[1] + up_raw[2] * up_raw[2]).sqrt();
        let up = [up_raw[0] / ulen, up_raw[1] / ulen, up_raw[2] / ulen];
        let ref_x = [yaw.cos(), yaw.sin(), 0.];
        // t1 = normalize(ref_x - dot(ref_x, up) * up)
        let d = ref_x[0] * up[0] + ref_x[1] * up[1];
        let t1_raw = [ref_x[0] - d * up[0], ref_x[1] - d * up[1], -d * up[2]];
        let t1_len = (t1_raw[0] * t1_raw[0] + t1_raw[1] * t1_raw[1] + t1_raw[2] * t1_raw[2])
            .sqrt()
            .max(1e-5);
        let t1 = [t1_raw[0] / t1_len, t1_raw[1] / t1_len, t1_raw[2] / t1_len];
        let t2 = [
            up[1] * t1[2] - up[2] * t1[1],
            up[2] * t1[0] - up[0] * t1[2],
            up[0] * t1[1] - up[1] * t1[0],
        ];
        let pt = |a: f32, r: f32, h: f32| {
            let (s, c) = a.sin_cos();
            [
                base[0] + up[0] * h + (t1[0] * c + t2[0] * s) * r,
                base[1] + up[1] * h + (t1[1] * c + t2[1] * s) * r,
                base[2] + up[2] * h + (t1[2] * c + t2[2] * s) * r,
            ]
        };
        let bot: [[f32; 3]; 6] =
            std::array::from_fn(|k| pt(k as f32 * FRAC_PI_3, radius * 1.05, -0.6));
        let top: [[f32; 3]; 6] =
            std::array::from_fn(|k| pt(k as f32 * FRAC_PI_3, radius * 0.90, shaft));
        let tip = pt(0., 0., shaft + tip_extra);
        let center = pt(0., 0., shaft * 0.45);
        for k in 0..6 {
            let next = (k + 1) % 6;
            let u0 = k as f32 / 6.;
            let u1 = (k + 1) as f32 / 6.;
            self.tri(
                [bot[k], bot[next], top[next]],
                [
                    uv_in_band(deposit, u0, 0.42),
                    uv_in_band(deposit, u1, 0.42),
                    uv_in_band(deposit, u1, 0.84),
                ],
                gloss,
                [0.78, 0.78, 0.96],
                center,
                false,
            );
            self.tri(
                [bot[k], top[next], top[k]],
                [
                    uv_in_band(deposit, u0, 0.42),
                    uv_in_band(deposit, u1, 0.84),
                    uv_in_band(deposit, u0, 0.84),
                ],
                gloss,
                [0.78, 0.96, 0.96],
                center,
                false,
            );
            self.tri(
                [top[k], top[next], tip],
                [
                    uv_in_band(deposit, u0, 0.84),
                    uv_in_band(deposit, u1, 0.84),
                    uv_in_band(deposit, (u0 + u1) * 0.5, 0.98),
                ],
                gloss,
                [0.96, 0.96, 1.0],
                center,
                false,
            );
        }
    }

    fn finish(self, all_corners: &mut Vec<Corner>, all_indices: &mut Vec<u16>) -> Model {
        let idx_start = all_indices.len() as u32;
        let radius = self
            .corners
            .iter()
            .map(|c| c.position[0].hypot(c.position[1]))
            .fold(1.0f32, f32::max);
        let high = self
            .corners
            .iter()
            .map(|c| c.position[2])
            .fold(1.0f32, f32::max);
        let level = Level {
            corners: self.base_corner..self.base_corner + self.corners.len() as u32,
            indices: idx_start..idx_start + self.indices.len() as u32,
        };
        all_corners.extend(self.corners);
        all_indices.extend(self.indices);
        Model {
            radius,
            high,
            levels: vec![level],
        }
    }
}

fn build_model(
    deposit: Deposit,
    main: bool,
    corners: &mut Vec<Corner>,
    indices: &mut Vec<u16>,
) -> Model {
    let mut b = MeshBuilder::new(corners.len());
    match (deposit, main) {
        // Pale bedded limestone ledges: stepped sedimentary slabs emerging from the slope.
        (Deposit::Stone, true) => {
            b.add_rock(
                deposit,
                [-0.9, 0.4],
                6.3,
                4.4,
                4.7,
                0.25,
                8,
                0.90,
                0.48,
                22,
                [0.0, 1.0],
                101,
            );
            b.add_rock(
                deposit,
                [3.1, -1.7],
                4.6,
                3.4,
                3.3,
                -0.35,
                7,
                0.92,
                0.42,
                22,
                [0.0, 0.95],
                102,
            );
            b.add_rock(
                deposit,
                [-3.6, -1.6],
                3.4,
                2.7,
                2.5,
                0.80,
                6,
                0.88,
                0.44,
                22,
                [0.0, 0.90],
                103,
            );
        }
        (Deposit::Stone, false) => {
            b.add_rock(
                deposit,
                [0.0, 0.0],
                4.7,
                3.3,
                3.5,
                0.55,
                7,
                0.90,
                0.44,
                22,
                [0.0, 1.0],
                104,
            );
            b.add_rock(
                deposit,
                [2.4, 1.5],
                2.8,
                2.2,
                2.2,
                -0.4,
                6,
                0.88,
                0.40,
                22,
                [0.0, 0.92],
                105,
            );
        }
        // Verdigris-stained bronze-copper crags: jagged asymmetric ridge + companions.
        (Deposit::Copper, true) => {
            b.add_rock(
                deposit,
                [0.0, 0.0],
                5.7,
                4.3,
                6.1,
                0.3,
                8,
                0.18,
                0.92,
                76,
                [0.0, 1.0],
                201,
            );
            b.add_rock(
                deposit,
                [3.5, 1.5],
                3.9,
                3.0,
                4.3,
                1.4,
                7,
                0.22,
                0.88,
                76,
                [0.0, 1.0],
                202,
            );
            b.add_rock(
                deposit,
                [-3.3, -1.7],
                3.5,
                2.7,
                3.6,
                -0.9,
                7,
                0.20,
                0.85,
                76,
                [0.0, 0.96],
                203,
            );
        }
        (Deposit::Copper, false) => {
            b.add_rock(
                deposit,
                [0.0, 0.0],
                4.4,
                3.3,
                4.5,
                -0.4,
                7,
                0.20,
                0.90,
                76,
                [0.0, 1.0],
                204,
            );
            b.add_rock(
                deposit,
                [-2.4, 1.6],
                2.7,
                2.2,
                2.9,
                0.9,
                6,
                0.22,
                0.85,
                76,
                [0.0, 0.95],
                205,
            );
        }
        // Deep rust-red hematite & iron-slate blocky ore ledges.
        (Deposit::Iron, true) => {
            b.add_rock(
                deposit,
                [-0.5, 0.2],
                5.9,
                4.4,
                5.6,
                -0.2,
                7,
                0.44,
                0.80,
                58,
                [0.0, 1.0],
                301,
            );
            b.add_rock(
                deposit,
                [3.6, -1.3],
                4.1,
                3.2,
                4.1,
                0.75,
                6,
                0.48,
                0.76,
                58,
                [0.0, 1.0],
                302,
            );
            b.add_rock(
                deposit,
                [-3.3, 2.2],
                3.2,
                2.6,
                3.2,
                -1.1,
                6,
                0.42,
                0.78,
                58,
                [0.0, 0.94],
                303,
            );
        }
        (Deposit::Iron, false) => {
            b.add_rock(
                deposit,
                [0.0, 0.0],
                4.5,
                3.5,
                4.2,
                0.4,
                7,
                0.46,
                0.78,
                58,
                [0.0, 1.0],
                304,
            );
            b.add_rock(
                deposit,
                [2.3, -1.6],
                2.7,
                2.2,
                2.7,
                -0.8,
                6,
                0.44,
                0.74,
                58,
                [0.0, 0.92],
                305,
            );
        }
        // Glossy charcoal-black cleaved anthracite coal seams & chunky lumps.
        (Deposit::Coal, true) => {
            b.add_rock(
                deposit,
                [0.0, 0.0],
                5.6,
                4.5,
                5.2,
                0.15,
                8,
                0.38,
                0.84,
                142,
                [0.0, 1.0],
                401,
            );
            b.add_rock(
                deposit,
                [-3.3, 1.7],
                3.8,
                3.2,
                3.8,
                1.1,
                7,
                0.34,
                0.86,
                142,
                [0.0, 1.0],
                402,
            );
            b.add_rock(
                deposit,
                [3.4, -1.5],
                3.5,
                2.8,
                3.5,
                -0.6,
                7,
                0.36,
                0.84,
                142,
                [0.0, 0.96],
                403,
            );
        }
        (Deposit::Coal, false) => {
            b.add_rock(
                deposit,
                [0.0, 0.0],
                4.3,
                3.4,
                3.9,
                -0.5,
                7,
                0.36,
                0.84,
                142,
                [0.0, 1.0],
                404,
            );
            b.add_rock(
                deposit,
                [-2.2, -1.5],
                2.7,
                2.3,
                2.6,
                0.7,
                6,
                0.34,
                0.80,
                142,
                [0.0, 0.94],
                405,
            );
        }
        // Rugged dark-umber rock crag streaked with chalky saltpetre crust & jagged efflorescence.
        (Deposit::Niter, true) => {
            b.add_rock(
                deposit,
                [-0.4, 0.2],
                5.8,
                3.8,
                4.9,
                0.35,
                8,
                0.16,
                0.92,
                26,
                [0.0, 0.88],
                501,
            );
            b.add_rock(
                deposit,
                [3.2, 1.5],
                3.9,
                2.7,
                3.6,
                -0.55,
                7,
                0.18,
                0.88,
                26,
                [0.0, 0.86],
                502,
            );
            b.add_rock(
                deposit,
                [-3.4, -1.3],
                3.3,
                2.4,
                2.9,
                1.05,
                6,
                0.20,
                0.86,
                26,
                [0.0, 0.82],
                503,
            );
            // Stubby chalky saltpetre crystal crusts erupting from the dark rock seams.
            b.add_crystal(
                deposit,
                [0.6, -0.3, 1.8],
                1.10,
                1.9,
                0.95,
                [0.22, -0.18],
                0.4,
                36,
            );
            b.add_crystal(
                deposit,
                [-1.4, 0.7, 1.5],
                0.95,
                1.6,
                0.85,
                [-0.28, 0.16],
                1.6,
                36,
            );
        }
        (Deposit::Niter, false) => {
            b.add_rock(
                deposit,
                [0.0, 0.0],
                4.5,
                3.1,
                3.8,
                -0.25,
                7,
                0.18,
                0.88,
                26,
                [0.0, 0.86],
                504,
            );
            b.add_rock(
                deposit,
                [2.3, -1.2],
                2.7,
                2.0,
                2.5,
                0.85,
                6,
                0.20,
                0.84,
                26,
                [0.0, 0.84],
                505,
            );
            b.add_crystal(
                deposit,
                [-0.3, 0.2, 1.4],
                0.90,
                1.6,
                0.80,
                [-0.18, -0.22],
                0.9,
                36,
            );
        }
        // Cool slate-granite host boulder with bold hexagonal blue-white quartz crystal spires.
        (Deposit::Silicon, true) => {
            b.add_rock(
                deposit,
                [0.0, 0.0],
                5.4,
                4.5,
                3.4,
                0.2,
                8,
                0.50,
                0.70,
                28,
                [0.0, 0.33],
                601,
            );
            b.add_rock(
                deposit,
                [3.0, 1.4],
                3.4,
                2.8,
                2.4,
                -0.6,
                6,
                0.46,
                0.64,
                28,
                [0.0, 0.33],
                602,
            );
            b.add_crystal(
                deposit,
                [0.1, -0.2, 1.7],
                1.70,
                4.5,
                1.95,
                [0.08, -0.10],
                0.2,
                174,
            );
            b.add_crystal(
                deposit,
                [-1.9, 0.8, 1.3],
                1.35,
                3.5,
                1.55,
                [-0.28, 0.16],
                1.1,
                174,
            );
            b.add_crystal(
                deposit,
                [2.0, 0.7, 1.2],
                1.25,
                3.1,
                1.45,
                [0.26, 0.18],
                2.0,
                174,
            );
            b.add_crystal(
                deposit,
                [-0.5, -1.8, 1.1],
                1.05,
                2.6,
                1.25,
                [-0.10, -0.30],
                0.7,
                174,
            );
        }
        (Deposit::Silicon, false) => {
            b.add_rock(
                deposit,
                [0.0, 0.0],
                4.1,
                3.4,
                2.6,
                -0.3,
                7,
                0.50,
                0.66,
                28,
                [0.0, 0.33],
                603,
            );
            b.add_crystal(
                deposit,
                [0.0, 0.0, 1.3],
                1.40,
                3.6,
                1.65,
                [0.14, -0.14],
                0.5,
                174,
            );
            b.add_crystal(
                deposit,
                [-1.3, 0.9, 1.0],
                1.05,
                2.6,
                1.25,
                [-0.24, 0.20],
                1.7,
                174,
            );
        }
    }
    b.finish(corners, indices)
}

/// Smooth deterministic value noise in `[0, 1]` for procedural mineral painting.
fn tex_noise(x: f32, y: f32, salt: i64) -> f32 {
    let (ix, iy) = (x.floor() as i64, y.floor() as i64);
    let (fx, fy) = (x - x.floor(), y - y.floor());
    let (sx, sy) = (fx * fx * (3. - 2. * fx), fy * fy * (3. - 2. * fy));
    let at = |dx, dy| rnd(ix + dx, iy + dy, salt) as f32;
    let a = at(0, 0) * (1. - sx) + at(1, 0) * sx;
    let b = at(0, 1) * (1. - sx) + at(1, 1) * sx;
    a * (1. - sy) + b * sy
}

fn lerp3(a: [f32; 3], b: [f32; 3], t: f32) -> [f32; 3] {
    let t = t.clamp(0., 1.);
    [0, 1, 2].map(|k| a[k] + (b[k] - a[k]) * t)
}

fn smoothstep(a: f32, b: f32, x: f32) -> f32 {
    let t = ((x - a) / (b - a)).clamp(0., 1.);
    t * t * (3. - 2. * t)
}

/// Paint the `TEX_W x TEX_H` RGBA8 sRGB texture atlas with muted historical-atlas mineral pigments.
fn paint_atlas() -> Vec<u8> {
    let mut pixels = vec![0u8; (TEX_W * TEX_H * 4) as usize];
    for deposit in [
        Deposit::Stone,
        Deposit::Copper,
        Deposit::Iron,
        Deposit::Coal,
        Deposit::Niter,
        Deposit::Silicon,
    ] {
        let band = band_index(deposit);
        let y0 = band * BAND_H;
        for ly in 0..BAND_H {
            let v = (ly as f32 + 0.5) / BAND_H as f32;
            for x in 0..TEX_W {
                let u = (x as f32 + 0.5) / TEX_W as f32;
                let n1 = tex_noise(u * 10., v * 5., 700 + band as i64 * 13);
                let n2 = tex_noise(u * 24., v * 12., 701 + band as i64 * 13);
                let n3 = tex_noise(u * 52., v * 26., 702 + band as i64 * 13);
                let grain = 0.55 * n1 + 0.30 * n2 + 0.15 * n3;
                let rgb = match deposit {
                    Deposit::Stone => {
                        // Warm pale cream-buff limestone with deeper weathered sedimentary bedding seams.
                        let base =
                            lerp3([146., 138., 122.], [224., 214., 188.], 0.30 + 0.70 * grain);
                        let strata = ((v * 5.4 + 0.35 * n1).fract() - 0.5).abs();
                        let seam = 1. - smoothstep(0.02, 0.13, strata);
                        let weathered = lerp3(base, [108., 100., 86.], 0.68 * seam);
                        lerp3(
                            weathered,
                            [234., 226., 202.],
                            0.24 * smoothstep(0.60, 0.95, v),
                        )
                    }
                    Deposit::Copper => {
                        // Burnished bronze-copper ore boldly streaked with cool teal-verdigris malachite patina.
                        let ore = lerp3([128., 72., 40.], [198., 122., 68.], grain);
                        let patina_mask = smoothstep(0.38, 0.62, 0.58 * n1 + 0.42 * n2 + 0.24 * v);
                        let verdigris = lerp3([54., 142., 122.], [96., 184., 158.], n2);
                        let c = lerp3(ore, verdigris, 0.90 * patina_mask);
                        // Dark oxidised pockets in crevices.
                        lerp3(c, [62., 38., 24.], 0.34 * (1. - smoothstep(0.16, 0.38, n3)))
                    }
                    Deposit::Iron => {
                        // Deep oxblood hematite with ochre rust and cool iron-slate metallic veins.
                        let rust = lerp3([104., 40., 28.], [168., 70., 44.], grain);
                        let ochre =
                            lerp3(rust, [174., 98., 52.], 0.28 * smoothstep(0.58, 0.84, n2));
                        let vein = smoothstep(0.50, 0.70, 0.55 * n1 + 0.45 * (1. - n2));
                        let slate = lerp3([62., 68., 76.], [104., 112., 122.], n3);
                        lerp3(ochre, slate, 0.78 * vein)
                    }
                    Deposit::Coal => {
                        // Deep blue-black anthracite with cool slate-blue fractured highlights (no brown/rust).
                        let deep = lerp3([24., 28., 36.], [52., 60., 72.], grain);
                        let facet = smoothstep(0.52, 0.82, 0.5 * n2 + 0.5 * n3 + 0.16 * v);
                        lerp3(deep, [92., 104., 122.], 0.68 * facet)
                    }
                    Deposit::Niter => {
                        // Lower/mid rock: dark umber-slate earth crag streaked irregularly with chalky saltpetre crust.
                        // Upper band (used by efflorescence crystals): warm chalk-ivory saltpetre.
                        let rock = lerp3([56., 46., 38.], [96., 80., 64.], grain);
                        let streak = smoothstep(0.50, 0.74, 0.60 * n1 + 0.40 * n2 + 0.18 * v);
                        let nitre = lerp3([212., 202., 178.], [238., 230., 210.], n3);
                        let c = lerp3(rock, nitre, 0.82 * streak);
                        let crystal_tip = smoothstep(0.76, 0.90, v);
                        lerp3(c, nitre, 0.92 * crystal_tip)
                    }
                    Deposit::Silicon => {
                        // Lower third: cool medium-dark slate-granite host rock (contrasts even on snow/tundra).
                        // Upper two-thirds: pale icy blue-white quartz crystals.
                        if v < 0.36 {
                            lerp3([94., 100., 110.], [138., 144., 154.], grain)
                        } else {
                            let qv = (v - 0.36) / 0.64;
                            let crystal =
                                lerp3([154., 196., 226.], [238., 246., 254.], 0.30 + 0.70 * qv);
                            let streak = smoothstep(0.42, 0.76, 0.6 * n2 + 0.4 * n3);
                            lerp3(crystal, [112., 162., 200.], 0.36 * (1. - qv) * streak)
                        }
                    }
                };
                let idx = ((y0 + ly) * TEX_W + x) as usize * 4;
                pixels[idx] = rgb[0].round().clamp(0., 255.) as u8;
                pixels[idx + 1] = rgb[1].round().clamp(0., 255.) as u8;
                pixels[idx + 2] = rgb[2].round().clamp(0., 255.) as u8;
                pixels[idx + 3] = 255;
            }
        }
    }
    pixels
}

/// Build the self-contained procedural `deposits` pack and its RGBA8 sRGB paint sheet.
pub fn pack() -> (Pack, Vec<u8>) {
    let mut corners = Vec::new();
    let mut indices = Vec::new();
    let mut models = BTreeMap::new();
    for deposit in [
        Deposit::Stone,
        Deposit::Copper,
        Deposit::Iron,
        Deposit::Coal,
        Deposit::Niter,
        Deposit::Silicon,
    ] {
        for main in [true, false] {
            let model = build_model(deposit, main, &mut corners, &mut indices);
            models.insert(model_name(deposit, main).into(), model);
        }
    }
    let pack = Pack {
        models,
        corners,
        indices,
        bend: None,
        size: [TEX_W, TEX_H],
        manifest: serde_json::json!({ "format": 1 }),
    };
    (pack, paint_atlas())
}

/// Upload callback for `Models::install` using the in-memory procedural paint sheet.
pub fn upload_pictures<'a>(
    q: &'a Queue,
    pixels: &'a [u8],
) -> impl Fn(&str, [u32; 2], TexelCopyTextureInfo) -> Result<(), String> + 'a {
    move |file, size, to| {
        if file != "paint.webp" || size != [TEX_W, TEX_H] {
            return Err(format!("Unexpected deposit sheet {file} {size:?}"));
        }
        q.write_texture(
            to,
            pixels,
            TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(4 * TEX_W),
                rows_per_image: None,
            },
            Extent3d {
                width: TEX_W,
                height: TEX_H,
                depth_or_array_layers: 1,
            },
        );
        Ok(())
    }
}

/// Helper to install the procedural deposits pack onto `models`.
pub fn install(
    d: &wgpu::Device,
    q: &Queue,
    models: &mut super::models::Models,
) -> Result<(), String> {
    let (pack, pixels) = pack();
    let copy = upload_pictures(q, &pixels);
    models.install(d, q, PACK_NAME, pack, &copy as Pictures<'_>)
}

/// 2D convex hull of a model's full mesh footprint, in CCW order, plus its bounding radius.
struct Footprint {
    hull: Vec<[f32; 2]>,
    radius: f32,
}

fn cross2(o: [f32; 2], a: [f32; 2], b: [f32; 2]) -> f32 {
    (a[0] - o[0]) * (b[1] - o[1]) - (a[1] - o[1]) * (b[0] - o[0])
}

/// Monotone-chain 2D convex hull (CCW) of all vertex XY coordinates in a model.
fn convex_hull(mut pts: Vec<[f32; 2]>) -> Vec<[f32; 2]> {
    pts.sort_by(|a, b| a[0].total_cmp(&b[0]).then_with(|| a[1].total_cmp(&b[1])));
    pts.dedup_by(|a, b| (a[0] - b[0]).abs() < 1e-4 && (a[1] - b[1]).abs() < 1e-4);
    if pts.len() <= 2 {
        return pts;
    }
    let mut lower: Vec<[f32; 2]> = Vec::new();
    for p in &pts {
        while lower.len() >= 2 && cross2(lower[lower.len() - 2], lower[lower.len() - 1], *p) <= 0. {
            lower.pop();
        }
        lower.push(*p);
    }
    let mut upper: Vec<[f32; 2]> = Vec::new();
    for p in pts.iter().rev() {
        while upper.len() >= 2 && cross2(upper[upper.len() - 2], upper[upper.len() - 1], *p) <= 0. {
            upper.pop();
        }
        upper.push(*p);
    }
    lower.pop();
    upper.pop();
    lower.extend(upper);
    lower
}

fn footprints() -> &'static [[Footprint; 2]; 6] {
    static FOOTPRINTS: OnceLock<[[Footprint; 2]; 6]> = OnceLock::new();
    FOOTPRINTS.get_or_init(|| {
        let (p, _) = pack();
        let all = [
            Deposit::Stone,
            Deposit::Copper,
            Deposit::Iron,
            Deposit::Coal,
            Deposit::Niter,
            Deposit::Silicon,
        ];
        std::array::from_fn(|bi| {
            let dep = all[bi];
            std::array::from_fn(|si| {
                let main = si == 0;
                let m = &p.models[model_name(dep, main)];
                let l = &m.levels[0];
                let pts: Vec<[f32; 2]> = p.corners
                    [l.corners.start as usize..l.corners.end as usize]
                    .iter()
                    .map(|c| [c.position[0], c.position[1]])
                    .collect();
                Footprint {
                    hull: convex_hull(pts),
                    radius: m.radius,
                }
            })
        })
    })
}

fn footprint(deposit: Deposit, main: bool) -> &'static Footprint {
    &footprints()[band_index(deposit) as usize][usize::from(!main)]
}

fn hex_edge(p: [f32; 2]) -> f32 {
    p[0].abs().max(0.5 * p[0].abs() + 0.866_025_4 * p[1].abs())
}

/// Transform a local XY point exactly as `models.wgsl::placed` does (`at + turned(p * scale, turn)`).
fn place_xy(p: [f32; 2], at: [f32; 2], scale: f32, turn: f32) -> [f32; 2] {
    let (s, c) = turn.sin_cos();
    [
        at[0] + (c * p[0] - s * p[1]) * scale,
        at[1] + (s * p[0] + c * p[1]) * scale,
    ]
}

fn seg_dist_origin(a: [f32; 2], b: [f32; 2]) -> f32 {
    let ab = [b[0] - a[0], b[1] - a[1]];
    let len2 = ab[0] * ab[0] + ab[1] * ab[1];
    if len2 <= 1e-10 {
        return a[0].hypot(a[1]);
    }
    let t = (-(a[0] * ab[0] + a[1] * ab[1]) / len2).clamp(0., 1.);
    (a[0] + ab[0] * t).hypot(a[1] + ab[1] * t)
}

/// Exact distance from the hex center `(0, 0)` to the nearest point of the rotated, scaled rock footprint.
/// Returns `0.0` if the hex center lies inside the footprint.
pub fn nearest_to_origin(
    deposit: Deposit,
    main: bool,
    local: [f32; 2],
    scale: f32,
    turn: f32,
) -> f32 {
    let hull = &footprint(deposit, main).hull;
    let n = hull.len();
    let mut inside = true;
    let mut best = f32::MAX;
    for i in 0..n {
        let a = place_xy(hull[i], local, scale, turn);
        let b = place_xy(hull[(i + 1) % n], local, scale, turn);
        if cross2(a, b, [0., 0.]) < 0. {
            inside = false;
        }
        best = best.min(seg_dist_origin(a, b));
    }
    if inside { 0. } else { best }
}

/// Farthest hex-edge coordinate of any vertex of the rotated, scaled rock footprint.
fn max_hex_edge(deposit: Deposit, main: bool, local: [f32; 2], scale: f32, turn: f32) -> f32 {
    footprint(deposit, main)
        .hull
        .iter()
        .map(|&p| hex_edge(place_xy(p, local, scale, turn)))
        .fold(0f32, f32::max)
}

/// Place mineral outcrops on `tile` if `sight` reveals a mineral deposit there.
/// Outcrops keep their full rotated footprint clear of the center unit stand, hex borders,
/// roads, rivers, towns, wonders, and any land work (such as a Mine or Quarry), flanking the
/// work naturally when one stands on the tile.
#[allow(clippy::too_many_arguments)]
pub fn outcrops(
    sight: &Sight,
    tile: u32,
    town: bool,
    wonder: bool,
    road: u8,
    from_work: impl Fn([f32; 2]) -> f32,
    river: impl Fn([f32; 2]) -> f32,
) -> Vec<Outcrop> {
    if town || wonder {
        return Vec::new();
    }
    let Some(deposit) = sight.resource(tile) else {
        return Vec::new();
    };
    let [w, _] = sight.size;
    let (col, row) = (tile as i32 % w, tile as i32 / w);
    let [mx, my] = geom::center(col, row);
    let r = |salt: i64| rnd(col.into(), row.into(), 830 + salt) as f32;

    // Start from a deterministic per-tile bearing biased toward the visible front/side hillside shoulders
    // so main outcrops read clearly from the default tabletop view rather than hiding behind the north crest.
    let base_angle = -0.25 + r(1) * (std::f32::consts::PI + 0.50);
    let mut placed: Vec<Outcrop> = Vec::new();

    for (slot, (main, base_scale)) in [(true, 1.00f32), (false, 0.94f32)].into_iter().enumerate() {
        let model_r = footprint(deposit, main).radius;
        let base_turn = r(40 + slot as i64) * TAU;
        let mut chosen = None;
        'search: for scale_mult in [1.0f32, 0.88, 0.78] {
            let scale = base_scale * scale_mult * (0.94 + 0.10 * r(10 + slot as i64));
            let rad = model_r * scale;
            // Try shoulders from mid-slope outward; exact rotated footprint guarantees clear unit bases and hex bounds.
            for ring_r in [20.2f32, 22.0, 23.6, 18.6] {
                for k in 0..12 {
                    let step = if slot == 0 {
                        k as f32 * (TAU / 12.)
                    } else {
                        // Prefer opposite/flanking shoulder from the main outcrop.
                        std::f32::consts::PI * 0.78 + k as f32 * (TAU / 12.)
                    };
                    let a = base_angle + step + (r(20 + k as i64) - 0.5) * 0.18;
                    let ax = ring_r * a.cos();
                    let ay = ring_r * a.sin();
                    // On the first pass, avoid tucking the main outcrop straight behind the north hill crest.
                    if slot == 0 && scale_mult > 0.95 && ay < -10.5 {
                        continue;
                    }
                    // Keep the top-center resource medallion slot clear when possible on the first pass.
                    if scale_mult > 0.95 && ax.abs() < 6.5 && (-27. ..-13.).contains(&ay) {
                        continue;
                    }
                    // Clear of roads on this hex.
                    if from_road([ax, ay], road) < scatter::ROAD + rad * 0.65 {
                        continue;
                    }
                    // Clear of rivers.
                    let world = [mx + ax, my + ay];
                    if river(world) < 2.2 + rad * 0.60 {
                        continue;
                    }
                    // Clear of a Mine, Quarry, or other solid work on this hex.
                    if from_work([ax, ay]) < rad * 0.60 + 1.5 {
                        continue;
                    }
                    // Clear of previously placed outcrops on this hex.
                    if placed.iter().any(|o| {
                        (o.at[0] - world[0]).hypot(o.at[1] - world[1]) < o.radius + rad + 1.5
                    }) {
                        continue;
                    }
                    // Try the tile's natural turn first, then tangential orientation so elongated clusters
                    // hug the hillside shoulder without encroaching on the unit base or hex edge.
                    let tangent = a + FRAC_PI_2;
                    for turn in [base_turn, tangent, tangent + std::f32::consts::PI] {
                        if nearest_to_origin(deposit, main, [ax, ay], scale, turn) < UNIT_STAND {
                            continue;
                        }
                        if max_hex_edge(deposit, main, [ax, ay], scale, turn) > HEX_LIMIT {
                            continue;
                        }
                        chosen = Some(Outcrop {
                            tile,
                            deposit,
                            main,
                            at: world,
                            scale,
                            turn,
                            radius: rad,
                        });
                        break 'search;
                    }
                }
            }
        }
        if let Some(outcrop) = chosen {
            placed.push(outcrop);
        }
    }
    placed
}

#[cfg(test)]
mod tests {
    use super::*;
    use legatum_core::types::{PlayerId, Terrain};

    fn test_sight(resources: Vec<(u32, Deposit)>) -> Sight {
        Sight {
            format: super::super::packets::FORMAT,
            seat: PlayerId(0),
            size: [12, 10],
            tiles: vec![Some((Terrain::Hills, true, 0)); 120],
            wonders: vec![],
            resources,
        }
    }

    #[test]
    fn procedural_pack_has_valid_meshes_and_distinct_mineral_colours() {
        let (pack, pixels) = pack();
        assert_eq!(pixels.len(), (TEX_W * TEX_H * 4) as usize);
        assert_eq!(pack.models.len(), 12);
        for deposit in [
            Deposit::Stone,
            Deposit::Copper,
            Deposit::Iron,
            Deposit::Coal,
            Deposit::Niter,
            Deposit::Silicon,
        ] {
            for main in [true, false] {
                let name = model_name(deposit, main);
                let m = &pack.models[name];
                assert!(
                    m.radius > 2. && m.radius < 12.,
                    "{name}: radius {}",
                    m.radius
                );
                assert!(m.high > 2. && m.high < 9., "{name}: high {}", m.high);
                let l = &m.levels[0];
                let slice = &pack.corners[l.corners.start as usize..l.corners.end as usize];
                // Skirt extends deep enough never to float on a steep hill.
                let min_z = slice.iter().map(|c| c.position[2]).fold(f32::MAX, f32::min);
                assert!(min_z <= -3.5, "{name}: min_z {min_z}");
                assert!(
                    slice
                        .iter()
                        .all(|c| c.position.iter().all(|v| v.is_finite()))
                );
                let idx = &pack.indices[l.indices.start as usize..l.indices.end as usize];
                assert!(idx.len().is_multiple_of(3));
                assert!(idx.iter().all(|&i| u32::from(i) < l.corners.len() as u32));
            }
        }
        // Verify each mineral's atlas strip has a distinct mean RGB signature.
        let mean = |deposit: Deposit| -> [f32; 3] {
            let y0 = band_index(deposit) * BAND_H;
            let mut sum = [0f64; 3];
            let count = f64::from(TEX_W * BAND_H);
            for y in y0..y0 + BAND_H {
                for x in 0..TEX_W {
                    let i = (y * TEX_W + x) as usize * 4;
                    for k in 0..3 {
                        sum[k] += f64::from(pixels[i + k]);
                    }
                }
            }
            [0, 1, 2].map(|k| (sum[k] / count) as f32)
        };
        let all = [
            Deposit::Stone,
            Deposit::Copper,
            Deposit::Iron,
            Deposit::Coal,
            Deposit::Niter,
            Deposit::Silicon,
        ];
        for i in 0..all.len() {
            for j in i + 1..all.len() {
                let (a, b) = (mean(all[i]), mean(all[j]));
                let dist =
                    ((a[0] - b[0]).powi(2) + (a[1] - b[1]).powi(2) + (a[2] - b[2]).powi(2)).sqrt();
                assert!(
                    dist > 22.,
                    "{:?} ({a:?}) too close to {:?} ({b:?}): dist {dist}",
                    all[i],
                    all[j]
                );
            }
        }
    }

    #[test]
    fn outcrops_only_appear_on_visible_deposits_and_clear_units_roads_and_mines() {
        let sight = test_sight(vec![(5, Deposit::Copper), (6, Deposit::Iron)]);
        // Plain hill (tile 4) gets zero outcrops.
        assert!(outcrops(&sight, 4, false, false, 0, |_| f32::MAX, |_| f32::MAX).is_empty());
        // Town or wonder suppresses outcrops.
        assert!(outcrops(&sight, 5, true, false, 0, |_| f32::MAX, |_| f32::MAX).is_empty());
        assert!(outcrops(&sight, 5, false, true, 0, |_| f32::MAX, |_| f32::MAX).is_empty());
        // Copper hill gets outcrops clear of center, road, river, and mine.
        let [mx, my] = geom::center(5, 0);
        let road = 0b001001; // east-west road across the hex
        let work = |[ax, ay]: [f32; 2]| (ax).hypot(ay + 20.) - 10.;
        let river = |[_, y]: [f32; 2]| (y - (my + 26.)).abs();
        let list = outcrops(&sight, 5, false, false, road, work, river);
        assert!(!list.is_empty());
        for o in &list {
            let local = [o.at[0] - mx, o.at[1] - my];
            assert!(
                nearest_to_origin(o.deposit, o.main, local, o.scale, o.turn) >= UNIT_STAND,
                "outcrop entered unit stand: {o:?}"
            );
            assert!(from_road(local, road) >= scatter::ROAD + o.radius * 0.65);
            assert!(work(local) >= o.radius * 0.60 + 1.5);
            assert!(river(o.at) >= 2.2 + o.radius * 0.60);
        }
    }

    #[test]
    fn full_turned_footprint_clears_unit_stand_for_all_six_minerals_at_every_turn() {
        let (p, _) = pack();
        let all = [
            Deposit::Stone,
            Deposit::Copper,
            Deposit::Iron,
            Deposit::Coal,
            Deposit::Niter,
            Deposit::Silicon,
        ];
        // Verify brute-force transformed mesh corners match nearest_to_origin across all 6 minerals & 72 turn angles.
        for dep in all {
            for main in [true, false] {
                let m = &p.models[model_name(dep, main)];
                let l = &m.levels[0];
                let slice = &p.corners[l.corners.start as usize..l.corners.end as usize];
                for step in 0..72 {
                    let turn = step as f32 * (TAU / 72.);
                    let local = [21.5, 4.0];
                    let scale = 1.0;
                    let exact = nearest_to_origin(dep, main, local, scale, turn);
                    let brute_min_corner = slice
                        .iter()
                        .map(|c| {
                            let w = place_xy([c.position[0], c.position[1]], local, scale, turn);
                            w[0].hypot(w[1])
                        })
                        .fold(f32::MAX, f32::min);
                    assert!(
                        exact <= brute_min_corner + 1e-3,
                        "{dep:?} main={main} turn={turn}: hull dist {exact} exceeded corner {brute_min_corner}"
                    );
                }
            }
        }
        // Check actual placement across 120 tiles (including (8, 6) = tile 80) for every mineral:
        // every placed outcrop's full rotated mesh clears the Spearman/infantry stand (10.836 < UNIT_STAND)
        // and stays inside the hex.
        for dep in all {
            let resources: Vec<(u32, Deposit)> = (0..120).map(|t| (t, dep)).collect();
            let sight = test_sight(resources);
            let mut count = 0usize;
            for tile in 0..120u32 {
                let [mx, my] = geom::center(tile as i32 % 12, tile as i32 / 12);
                let list = outcrops(&sight, tile, false, false, 0, |_| f32::MAX, |_| f32::MAX);
                assert!(!list.is_empty(), "{dep:?} tile {tile} placed no outcrop");
                for o in list {
                    count += 1;
                    let local = [o.at[0] - mx, o.at[1] - my];
                    let m = &p.models[o.model()];
                    let l = &m.levels[0];
                    let slice = &p.corners[l.corners.start as usize..l.corners.end as usize];
                    // Check every single triangle edge & corner of the rotated mesh against the unit stand and hex border.
                    for c in slice {
                        let w = place_xy([c.position[0], c.position[1]], local, o.scale, o.turn);
                        let r = w[0].hypot(w[1]);
                        assert!(
                            r >= UNIT_STAND - 1e-3,
                            "{dep:?} tile {tile} main={} vertex r={r:.2} < UNIT_STAND ({UNIT_STAND})",
                            o.main
                        );
                        assert!(
                            hex_edge(w) <= HEX_LIMIT + 1e-2,
                            "{dep:?} tile {tile} main={} vertex outside hex: {}",
                            o.main,
                            hex_edge(w)
                        );
                    }
                    let dist = nearest_to_origin(o.deposit, o.main, local, o.scale, o.turn);
                    assert!(
                        dist >= UNIT_STAND - 1e-3,
                        "{dep:?} tile {tile} main={} nearest edge {dist:.2} < UNIT_STAND ({UNIT_STAND})",
                        o.main
                    );
                }
            }
            assert!(count >= 120, "{dep:?} placed too few outcrops: {count}");
        }
    }
}
