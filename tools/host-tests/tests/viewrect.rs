//! viewrect.rs: every point of a plane inside the view is inside its rectangle.

pub const DRAW_BLOCKS: i32 = 16;
#[path = "../../../game/src/viewrect.rs"]
mod viewrect;
use viewrect::*;

#[test]
fn nothing_in_view_is_outside_its_rectangle() {
    std::thread::scope(|s| {
        for part in 0..9 {
            s.spawn(move || check(part * 100..part * 100 + 100));
        }
    });
}

fn check(steps: core::ops::Range<i32>) {
    let mut t = [[EMPTY; LEN]; 3];
    let mut spans = [(-N, N); 3];
    let (mut cells, mut seen) = (0u64, 0u64);
    let far = 17.0f64;
    for step in steps {
        let yaw = step as f64 * 0.7071;
        let pitch = ((step * 37) % 181) as f64 / 180.0 * 3.1 - 1.55;
        let (sy, cy, sp, cp) = (yaw.sin(), yaw.cos(), pitch.sin(), pitch.cos());
        let right = [cy, 0.0, -sy];
        let fwd = [sy * cp, sp, cy * cp];
        let up = [-sy * sp, cp, -cy * sp];
        let eye = [0, 1, 2].map(|i| ((step * (311 + 97 * i)) % 1024) as f64 / 1024.0);
        let (tx, ty) = (164.0 / 178.0, 124.0 / 178.0);
        let corner = |x: f64, y: f64| {
            [0, 1, 2].map(|i| ((eye[i] + far * (fwd[i] + x * tx * right[i] + y * ty * up[i])) * 1024.0).round() as i32)
        };
        let c = [corner(-1.0, -1.0), corner(1.0, -1.0), corner(1.0, 1.0), corner(-1.0, 1.0)];
        build(&mut t, &mut spans, eye.map(|v| (v * 1024.0).round() as i32), &c);
        for axis in 0..3 {
            let (a, b) = [(1, 2), (0, 2), (0, 1)][axis];
            for k in -N..=N {
                let r = t[axis][(k + N) as usize];
                if r.a0 <= r.a1 {
                    cells += (r.a1 as i32 - r.a0 as i32 + 1) as u64 * (r.b1 as i32 - r.b0 as i32 + 1) as u64;
                }
                for i in -60..60 {
                    for j in -60..60 {
                        let mut p = [0.0; 3];
                        p[axis] = k as f64;
                        p[a] = i as f64 * 0.5 + 0.13;
                        p[b] = j as f64 * 0.5 + 0.13;
                        let d = [0, 1, 2].map(|i| p[i] - eye[i]);
                        let dot = |v: [f64; 3]| v[0] * d[0] + v[1] * d[1] + v[2] * d[2];
                        let z = dot(fwd);
                        if z >= 0.0 && z <= far && dot(right).abs() <= tx * z && dot(up).abs() <= ty * z {
                            seen += 1;
                            assert!(k >= spans[axis].0 && k <= spans[axis].1);
                            let (ca, cb) = (p[a].floor() as i32, p[b].floor() as i32);
                            assert!(
                                ca >= r.a0 as i32 && ca <= r.a1 as i32 && cb >= r.b0 as i32 && cb <= r.b1 as i32,
                                "step {step} axis {axis} k {k}: cell {ca},{cb}"
                            );
                        }
                    }
                }
            }
        }
    }
    // A quarter-block grid point each: how tight the rectangles are.
    assert!(cells < seen / 4 * 3);
}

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
