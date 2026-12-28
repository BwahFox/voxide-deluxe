//! Time a blast's edit logging against a populated store, on the host.
//!
//! `bench_blast_edits [store-records ...]` fills the store with that many
//! records spread over the home chunks around the origin, then times logging a
//! crater shape the way `world::blast_column` does it (one `record` a cell,
//! column by column). Reports host time and the final record count, so the
//! scaling with store size can be seen. Host cycles are not R3000 cycles; the
//! shape of the curve is the point.
#![feature(optimize_attribute)]
#[allow(dead_code)]
#[path = "../../../game/src/edits.rs"]
mod edits;

use edits::Edits;
use std::time::Instant;

fn fill(e: &mut Edits, target: usize) {
    // Scatter single cells over a ring of home chunks well away from the
    // crater at the origin, eight a chunk (what the card layout names).
    let mut seed = 0x2468_ace1u32;
    let mut rnd = || {
        seed ^= seed << 13;
        seed ^= seed >> 17;
        seed ^= seed << 5;
        seed
    };
    let mut c = 0i32;
    while e.len() < target {
        let cx = (c % 20) as i32 + 40;
        let cz = (c / 20) as i32 + 40;
        for _ in 0..8 {
            let x = cx * 16 + (rnd() % 16) as i32;
            let z = cz * 16 + (rnd() % 16) as i32;
            let y = (rnd() % 60) as i32 + 4;
            e.record(0, x, y, z, 3);
        }
        c += 1;
    }
}

/// A blast crater around the origin: one or more vertical runs a column, the
/// shape of an explosion of reach `r`.
fn crater(e: &mut Edits, r: i32) {
    let mut dz = -r;
    while dz <= r {
        let mut dx = -r;
        while dx <= r {
            let d2 = dx * dx + dz * dz;
            if d2 > r * r {
                dx += 1;
                continue;
            }
            // The sphere's half-height at this column.
            let mut h = 0;
            while (h + 1) * (h + 1) + d2 <= r * r {
                h += 1;
            }
            let mut y = 30 - h;
            while y <= 30 + h {
                e.record(0, dx, y, dz, 0);
                y += 1;
            }
            dx += 1;
        }
        dz += 1;
    }
}

/// The same crater as `crater`, but as `record_runs` batches: the blast's
/// vertical runs in store order. Returns the number of runs.
fn crater_runs(runs: &mut Vec<edits::Run>, r: i32) {
    let mut hcx = -r >> 4;
    let hcx1 = r >> 4;
    while hcx <= hcx1 {
        let mut hcz = -r >> 4;
        let hcz1 = r >> 4;
        while hcz <= hcz1 {
            let mut x = (hcx << 4).max(-r);
            let x1 = ((hcx << 4) | 15).min(r);
            while x <= x1 {
                let mut z = (hcz << 4).max(-r);
                let z1 = ((hcz << 4) | 15).min(r);
                while z <= z1 {
                    let d2 = x * x + z * z;
                    if d2 <= r * r {
                        let mut h = 0;
                        while (h + 1) * (h + 1) + d2 <= r * r {
                            h += 1;
                        }
                        runs.push(edits::Run {
                            x: x as i16,
                            z: z as i16,
                            y0: (30 - h) as u8,
                            y1: (30 + h) as u8,
                            dz: 0,
                        });
                    }
                    z += 1;
                }
                x += 1;
            }
            hcz += 1;
        }
        hcx += 1;
    }
}

fn main() {
    let mut args = std::env::args().skip(1);
    let radius: i32 = args
        .next()
        .map(|s| s.parse().expect("radius"))
        .unwrap_or(11);
    let stores: Vec<usize> = args.map(|s| s.parse().expect("store size")).collect();
    let stores = if stores.is_empty() {
        vec![0, 1_000, 4_000, 10_000, 20_000]
    } else {
        stores
    };
    println!("crater reach {radius}");
    for target in stores {
        let mut e = Edits::new();
        if target > 0 {
            fill(&mut e, target);
        }
        let before = e.len();
        let t = Instant::now();
        crater(&mut e, radius);
        let took = t.elapsed();
        println!(
            "store {:6} -> {:6} records, crater logged in {:8.3} ms",
            before,
            e.len(),
            took.as_secs_f64() * 1000.0
        );
        let mut e = Edits::new();
        if target > 0 {
            fill(&mut e, target);
        }
        let mut runs = Vec::new();
        crater_runs(&mut runs, radius);
        let before = e.len();
        let t = Instant::now();
        let ok = e.record_runs(0, &runs, 0);
        let took = t.elapsed();
        println!(
            "store {:6} -> {:6} records, {} runs in one pass in {:8.3} ms ({ok})",
            before,
            e.len(),
            runs.len(),
            took.as_secs_f64() * 1000.0
        );
        // The deferred join the game uses: the batch lands as it stands and the
        // pass joins it a few records a call.
        let mut e = Edits::new();
        if target > 0 {
            fill(&mut e, target);
        }
        let before = e.len();
        let t = Instant::now();
        let ok = e.record_runs(0, &runs, 0);
        let took = t.elapsed();
        println!(
            "store {:6} -> {:6} records, {} runs landed in {:8.3} ms ({ok})",
            before,
            e.len(),
            runs.len(),
            took.as_secs_f64() * 1000.0
        );
        let t = Instant::now();
        let mut calls = 0;
        while e.merge_pending(1) > 0 {
            calls += 1;
        }
        println!(
            "store {:6} records after {calls} join calls in {:8.3} ms over all",
            e.len(),
            t.elapsed().as_secs_f64() * 1000.0
        );
    }
}
