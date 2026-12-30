// The check of viewrect.rs and viewrect_far.rs.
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
    let far = (far::MAX_BLOCKS + 1) as f64;
    let scale = far::MAX_BLOCKS as f64 / 16.0; // of the points looked at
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
            for k in (-N..=N).step_by(scale as usize) {
                let r = t[axis][(k + N) as usize];
                if r.a0 <= r.a1 {
                    cells += (r.a1 as i32 - r.a0 as i32 + 1) as u64 * (r.b1 as i32 - r.b0 as i32 + 1) as u64;
                }
                for i in -60..60 {
                    for j in -60..60 {
                        let mut p = [0.0; 3];
                        p[axis] = k as f64;
                        p[a] = i as f64 * 0.5 * scale + 0.13;
                        p[b] = j as f64 * 0.5 * scale + 0.13;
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
    // A quarter-block grid point each, at the console's distance: how tight
    // the rectangles are.
    assert!((cells as f64) < seen as f64 * scale * scale * 0.75);
}
