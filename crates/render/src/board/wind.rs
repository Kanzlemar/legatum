//! The wind in what grows: how far each tree, hedge and tuft gives way (wind.wgsl moves it). One wind blows over the whole
//! board, the way the sea's swell runs.
use super::relief::smooth;

/// How far the top of a plant goes in the strongest gust, as a share of its height.
pub const TREE: f32 = 0.085;
pub const HEDGE: f32 = 0.05;
pub const GRASS: f32 = 0.26;

/// Frames a second it asks of the page's slow clock: the water's own.
pub const RATE: u8 = 8;

/// `Stand::blend` of a plant `high` map units high where a map unit is so many device pixels: how far its top goes in
/// hundredths of a map unit, then its height in eighths. Nothing where the player could not see it move.
pub fn give(share: f32, high: f32, pixels: f32) -> [u8; 4] {
    let far = share * high;
    let far = far * smooth(0.4, 1., far * pixels);
    let byte = |v: f32| v.round().clamp(0., 255.) as u8;
    [byte(100. * far), byte(8. * high).max(1), 0, 0]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_plant_bends_by_its_height_and_stands_still_far_off() {
        let [far, high, ..] = give(TREE, 12., 2.5);
        assert_eq!((far, high), (102, 96));
        assert!(give(GRASS, 2.5, 5.)[0] > 60);
        assert_eq!(give(TREE, 12., 0.3)[0], 0);
        // The tallest tree there is still fits.
        assert!(give(TREE, 25., 9.)[0] < 255 && give(TREE, 25., 9.)[1] < 255);
    }
}
