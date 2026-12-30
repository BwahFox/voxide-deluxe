//! viewrect.rs: every point of a plane inside the view is inside its rectangle.

mod far {
    pub const MAX_BLOCKS: i32 = 16;
    pub type Cell = i8;
    pub type Long = i32;
}
#[path = "../../../game/src/viewrect.rs"]
mod viewrect;
use viewrect::*;
include!("viewrect_check/body.rs");

/// Whatever point of a chunk is on screen, at any height and pitch, the chunk is seen.
#[test]
fn a_chunk_with_a_point_on_screen_is_seen() {
    const B: i32 = 64;
    let mut on = 0;
    for (cx, h) in [(160, 178), (160, 140), (80, 140), (213, 178)] {
        let t = cx as f64 / h as f64;
        for pitch in (-90..=90).step_by(10) {
            let (s, c) = (pitch as f64).to_radians().sin_cos();
            for yaw in (0..90).step_by(15) {
                let (sy, cy) = (yaw as f64).to_radians().sin_cos();
                for cam in [2, 30, 64, 100, 127] {
                    for gx in -3..=3 {
                        for gz in -3..=3 {
                            // The chunk's middle from the camera, in blocks.
                            let (mx, mz) = (gx as f64 * 16.0 + 5.0, gz as f64 * 16.0 - 3.0);
                            let turn = |x: f64, z: f64| (x * sy + z * cy, x * cy - z * sy);
                            let hit = (0..=4).any(|i| (0..=4).any(|j| (0..=8).any(|k| {
                                let (z, x) = turn(mx - 8.0 + i as f64 * 4.0, mz - 8.0 + j as f64 * 4.0);
                                let depth = (k * 16 - cam) as f64 * s + z * c;
                                depth > 0.1 && x.abs() <= depth * t
                            })));
                            if !hit {
                                continue;
                            }
                            on += 1;
                            let (z, x) = turn(mx * 64.0, mz * 64.0);
                            assert!(
                                chunk_seen(
                                    (z as i32, x as i32),
                                    (cam * B, (128 - cam) * B),
                                    ((s * 4096.0) as i32, (c * 4096.0) as i32),
                                    (cx, h),
                                    B,
                                ),
                                "pitch {pitch} yaw {yaw} height {cam} chunk {gx},{gz}"
                            );
                        }
                    }
                }
            }
        }
    }
    assert!(on > 1000);
}
