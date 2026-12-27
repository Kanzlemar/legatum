//! The stone travels with the piece. A foot bearing weight stays on that stone.
use super::{models::Clip, pack::Bend, relief};
use std::f32::consts::TAU;

/// A half cycle is one footfall. Start on double support and blend with the
/// current standing pose only over the first and last quarter-step of the road.
pub fn step(share: f32, steps: f32) -> (f32, u8) {
    let edge = steps * share.min(1. - share);
    let rest = 1. - relief::smooth(0., 0.25, edge);
    (0.0625 + 0.5 * steps * share, (255. * rest).round() as u8)
}

/// The packs walk on a treadmill. Keep their swing, but bring each chain back
/// to its planted pose for support. Do this once, before uploading the poses.
/// The gun has two extra bones ahead of its crew, the rider one fewer ahead
/// of the horse's legs. Leave wheel rotations and all other clips alone.
pub fn prepare(name: &str, bend: &mut Bend, clip: &Clip) {
    let gun = name == "unit-gun";
    let (first, lift): (usize, &[f32]) = match bend.bones {
        20..=25 => (if gun { 12 } else { 10 }, &[0.0625, 0.5625]),
        32 => (
            if name == "unit-rider" { 5 } else { 6 },
            &[0.68, 0., 0.47, 0.64],
        ),
        _ => return,
    };
    let width = bend.bones as usize * 12;
    let (rest, walk) = bend.poses.split_at_mut(usize::from(clip.first) * width);
    for (i, pose) in walk
        .chunks_exact_mut(width)
        .take(clip.count.into())
        .enumerate()
    {
        let phase = i as f32 / f32::from(clip.count);
        for (k, bone) in pose
            .as_chunks_mut::<12>()
            .0
            .iter_mut()
            .enumerate()
            .skip(if gun { 3 } else { 1 })
        {
            // The arms lie between the legs on the human rig. On the horse
            // all four chains are consecutive. Keep the torso's sway small.
            let leg = k.checked_sub(first).and_then(|n| match bend.bones {
                32 => lift.get(n / 3),
                _ if n % 6 < 3 => lift.get(n / 6),
                _ => None,
            });
            let amount = leg.map_or(0.45, |start| {
                0.85 * (TAU * (phase - start)).sin().max(0.).powi(2)
            });
            for (m, &base) in bone.iter_mut().zip(&rest[k * 12..]) {
                *m = base + amount * (*m - base);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::board::{cast, pack};

    #[test]
    fn one_step_per_hex_without_stopping_at_the_bends() {
        for steps in [1., 3.] {
            assert_eq!(step(0., steps), (0.0625, 255));
            for i in 1..(4. * steps) as u32 {
                let (phase, rest) = step(i as f32 / (4. * steps), steps);
                assert_eq!(rest, 0);
                assert_eq!(phase, 0.0625 + i as f32 / 8.);
            }
            assert_eq!(step(1., steps), (0.0625 + steps / 2., 255));
        }
    }

    #[test]
    fn a_supporting_foot_stays_on_the_stone_and_wheels_keep_their_shape() {
        for piece in cast::PIECES {
            let name = format!("unit-{piece}");
            let pack = pack::Pack::read(&pack::files(&name)).unwrap();
            let Some(march) = pack.manifest["clips"].get("march") else {
                continue;
            };
            let clip: Clip = serde_json::from_value(march.clone()).unwrap();
            let mut b = pack.bend.unwrap();
            let width = b.bones as usize * 12;
            let old = b.poses.clone();
            prepare(&name, &mut b, &clip);
            let feet: &[usize] = match piece {
                "gun" => &[14, 20],
                "rider" => &[7, 10, 13, 16],
                _ if b.bones == 32 => &[8, 11, 14, 17],
                _ if b.bones >= 20 => &[12, 18],
                _ => {
                    assert_eq!(old, b.poses);
                    continue;
                }
            };
            let mut lifts = vec![0; feet.len()];
            for i in usize::from(clip.first)..usize::from(clip.first + clip.count) {
                let at = i * width;
                let fixed = if piece == "gun" { 36 } else { 12 };
                assert_eq!(old[at..at + fixed], b.poses[at..at + fixed]);
                let mut planted = 0;
                for (j, &foot) in feet.iter().enumerate() {
                    let k = foot * 12;
                    if b.poses[k..k + 12] == b.poses[at + k..at + k + 12] {
                        planted += 1;
                    } else {
                        lifts[j] += 1;
                    }
                }
                assert!(planted > 0, "{name} row {i}");
            }
            assert!(lifts.iter().all(|&n| n > 0));
            let end = usize::from(clip.first + clip.count) * width;
            assert_eq!(old[end..], b.poses[end..]);
        }
    }
}
