//! vis.rs never hides a cell the camera has a straight view of.

#![feature(optimize_attribute)]
#[path = "../../../game/src/vis.rs"]
mod vis;
use vis::*;

struct Rng(u32);
impl Rng {
    fn next(&mut self, n: u32) -> u32 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 17;
        self.0 ^= self.0 << 5;
        self.0 % n
    }
}

/// 80 x 128 x 80 cells, solid but for random rooms and tunnels.
struct World(Vec<bool>);
impl World {
    fn at(&self, x: i32, y: i32, z: i32) -> Option<bool> {
        ((0..80).contains(&x) && (0..80).contains(&z) && (0..128).contains(&y))
            .then(|| self.0[((y * 80 + z) * 80 + x) as usize])
    }
    fn dig(&mut self, c: [i32; 3], r: i32) {
        for y in c[1] - r..=c[1] + r {
            for z in c[2] - r..=c[2] + r {
                for x in c[0] - r..=c[0] + r {
                    if self.at(x, y, z).is_some() {
                        self.0[((y * 80 + z) * 80 + x) as usize] = true;
                    }
                }
            }
        }
    }
}

#[test]
fn a_straight_view_is_never_hidden_and_most_of_a_cave_world_is() {
    let mut hidden = 0;
    let mut total = 0;
    for seed in 1..25u32 {
        let mut r = Rng(seed * 7919);
        let mut w = World(vec![false; 80 * 80 * 128]);
        for _ in 0..14 {
            let mut p = [r.next(80) as i32, r.next(128) as i32, r.next(80) as i32];
            for _ in 0..40 {
                let size = r.next(3) as i32;
                w.dig(p, size);
                let a = r.next(3) as usize;
                p[a] += r.next(9) as i32 - 4;
            }
        }
        let mut conn = vec![[OPEN; SECTIONS]; 25];
        for c in 0..25 {
            let mut cols = [[0u32; 4]; 256];
            for i in 0..256 {
                for y in 0..128 {
                    let (x, z) = ((c % 5) * 16 + (i & 15), (c / 5) * 16 + (i >> 4));
                    if w.at(x as i32, y as i32, z as i32).unwrap() {
                        cols[i][y >> 5] |= 1 << (y & 31);
                    }
                }
            }
            for s in 0..SECTIONS {
                conn[c][s] = unsafe { connect(cols.as_ptr(), s) };
            }
        }
        let slot = core::array::from_fn(|i| i as u8);
        for _ in 0..40 {
            // An eye in the middle chunk, in the open.
            let eye = loop {
                let e = [32 + r.next(16) as i32, r.next(128) as i32, 32 + r.next(16) as i32];
                if w.at(e[0], e[1], e[2]) == Some(true) || r.next(400) == 0 {
                    break e;
                }
            };
            let mut out = [0u8; W * W];
            walk(eye[1] as usize / 16, &slot, &conn, &mut out);
            hidden += out.iter().map(|m| m.count_zeros()).sum::<u32>();
            total += 200;
            for _ in 0..400 {
                let d = [0; 3].map(|_: i32| r.next(2001) as f64 / 1000.0 - 1.0);
                let mut p = [0, 1, 2].map(|i| eye[i] as f64 + 0.5);
                loop {
                    // To the next cell wall, one axis at a time.
                    let c = p.map(|v| v.floor());
                    let t = [0, 1, 2].map(|i| {
                        if d[i] > 0.0 {
                            (c[i] + 1.0 - p[i]) / d[i]
                        } else if d[i] < 0.0 {
                            (c[i] - p[i]) / d[i]
                        } else {
                            f64::MAX
                        }
                    });
                    let a = if t[0] <= t[1] && t[0] <= t[2] { 0 } else if t[1] <= t[2] { 1 } else { 2 };
                    let mut q = c.map(|v| v as i32);
                    q[a] += if d[a] > 0.0 { 1 } else { -1 };
                    for i in 0..3 {
                        if i != a {
                            p[i] = (p[i] + d[i] * t[a]).clamp(c[i], c[i] + 0.999_999_9);
                        }
                    }
                    p[a] = q[a] as f64 + if d[a] > 0.0 { 0.0 } else { 0.999_999_9 };
                    let Some(open) = w.at(q[0], q[1], q[2]) else { break };
                    let m = out[(q[2] as usize / 16) * W + q[0] as usize / 16];
                    assert!(m >> (q[1] / 16) & 1 != 0, "seed {seed}: eye {eye:?} sees {q:?}, hidden");
                    if !open {
                        break;
                    }
                }
            }
        }
    }
    println!("hidden {hidden} of {total} sections");
    assert!(hidden * 2 > total);
}
