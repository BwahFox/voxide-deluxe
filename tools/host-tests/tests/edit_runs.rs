//! `Edits::record_runs`, the blast hole log: a whole crater merged into the
//! store in one pass must leave exactly the cells logging them one at a time
//! does, and the store must still answer lookups over the same cells.

#![feature(optimize_attribute)]
#![allow(dead_code)]

#[path = "../../../game/src/edits.rs"]
mod edits;

use edits::{Edits, Run, CAP};
use std::collections::HashMap;

const AIR: u8 = 0;
const STONE: u8 = 3;

/// A crater about the origin: one vertical run a column of a sphere of reach
/// `r`, in store key order (home chunk, x, z), as `world::blast_log` walks it.
fn crater(r: i32) -> Vec<Run> {
    let mut runs = Vec::new();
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
                        runs.push(Run {
                            x: x as i16,
                            z: z as i16,
                            y0: (30 - h) as u8,
                            y1: (30 + h) as u8,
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
    runs
}

/// Scattered single-cell edits in home chunks well away from the crater.
fn scatter(e: &mut Edits, count: usize) {
    let mut seed = 0x9e37_79b9u32;
    let mut rnd = || {
        seed ^= seed << 13;
        seed ^= seed >> 17;
        seed ^= seed << 5;
        seed
    };
    let mut i = 0;
    while i < count {
        let cx = (rnd() % 40) as i32 + 20;
        let cz = (rnd() % 40) as i32 + 20;
        let x = cx * 16 + (rnd() % 16) as i32;
        let z = cz * 16 + (rnd() % 16) as i32;
        let y = (rnd() % 60) as i32 + 4;
        e.record(0, x, y, z, STONE);
        i += 1;
    }
}

fn cell_of(r: Run) -> (i32, i32, i32) {
    (r.x as i32, r.y0 as i32, r.z as i32)
}

/// Every cell of `runs` must read `blk`, and the cells just outside the crater
/// must be untouched, on both stores.
fn same_cells(a: &Edits, b: &Edits, runs: &[Run], r: i32) {
    let mut y = 18;
    while y <= 42 {
        let mut z = -r - 2;
        while z <= r + 2 {
            let mut x = -r - 2;
            while x <= r + 2 {
                assert_eq!(
                    a.get(0, x, y, z),
                    b.get(0, x, y, z),
                    "cell ({x}, {y}, {z}) differs"
                );
                x += 1;
            }
            z += 1;
        }
        y += 1;
    }
    for &run in runs {
        let (x, y, z) = cell_of(run);
        assert_eq!(a.get(0, x, y, z), Some(AIR), "hole at ({x}, {y}, {z})");
        assert_eq!(b.get(0, x, y, z), Some(AIR), "hole at ({x}, {y}, {z})");
    }
}

#[test]
fn a_crater_logged_in_one_pass_is_the_crater_logged_a_cell_at_a_time() {
    let runs = crater(6);
    for fill in [0usize, 500, 4_000] {
        let mut by_cell = Edits::new();
        let mut by_run = Edits::new();
        if fill > 0 {
            scatter(&mut by_cell, fill);
            scatter(&mut by_run, fill);
        }
        let mut i = 0;
        while i < runs.len() {
            let run = runs[i];
            let mut y = run.y0 as i32;
            while y <= run.y1 as i32 {
                by_cell.record(0, run.x as i32, y, run.z as i32, AIR);
                y += 1;
            }
            i += 1;
        }
        assert!(by_run.record_runs(0, &runs, AIR), "batch refused, fill {fill}");
        same_cells(&by_cell, &by_run, &runs, 6);
        // Same cells, so the same home chunks; the batch keeps fewer records
        // by merging the runs it logged.
        assert_eq!(by_cell.chunks(), by_run.chunks(), "home chunks, fill {fill}");
        assert!(by_run.len() <= by_cell.len(), "batch grew the store, fill {fill}");
    }
}

#[test]
fn a_batch_over_an_existing_edit_is_refused_whole() {
    let runs = crater(4);
    let mut e = Edits::new();
    // A wall the player built across the crater, four cells thick.
    let mut y = 26;
    while y <= 34 {
        let mut x = -2;
        while x <= 2 {
            e.record(0, x, y, 1, STONE);
            x += 1;
        }
        y += 1;
    }
    let before: Vec<_> = runs.iter().map(|&r| e.get(0, r.x as i32, r.y0 as i32, r.z as i32)).collect();
    assert!(!e.record_runs(0, &runs, AIR), "a batch over an edit was taken");
    let after: Vec<_> = runs.iter().map(|&r| e.get(0, r.x as i32, r.y0 as i32, r.z as i32)).collect();
    assert_eq!(before, after, "the refused batch changed the store");

    // The caller's fallback then applies the cells one at a time, and the wall
    // is pierced exactly as `record` pierces it.
    let mut i = 0;
    while i < runs.len() {
        let run = runs[i];
        let mut y = run.y0 as i32;
        while y <= run.y1 as i32 {
            e.record(0, run.x as i32, y, run.z as i32, AIR);
            y += 1;
        }
        i += 1;
    }
    let mut model: HashMap<(i32, i32, i32), u8> = HashMap::new();
    let mut y = 26;
    while y <= 34 {
        let mut x = -2;
        while x <= 2 {
            model.insert((x, y, 1), STONE);
            x += 1;
        }
        y += 1;
    }
    for &run in &runs {
        let mut y = run.y0 as i32;
        while y <= run.y1 as i32 {
            model.insert((run.x as i32, y, run.z as i32), AIR);
            y += 1;
        }
    }
    for ((x, y, z), blk) in model {
        assert_eq!(e.get(0, x, y, z), Some(blk), "cell ({x}, {y}, {z})");
    }
}

#[test]
fn a_batch_with_no_room_is_refused() {
    let mut e = Edits::new();
    let runs = crater(3);
    scatter(&mut e, 40);
    // Room for one fewer record than the batch needs (`held_back` is the
    // store's own way of holding capacity back, as a card job does).
    assert!(e.room() > runs.len());
    e.held_back = CAP - e.len() - (runs.len() - 1);
    assert_eq!(e.room(), runs.len() - 1);
    let before = e.len();
    assert!(!e.record_runs(0, &runs, AIR), "a batch with no room was taken");
    assert_eq!(e.len(), before, "the refused batch logged something");
    // One more slot and the same batch goes in.
    e.held_back -= 1;
    assert!(e.record_runs(0, &runs, AIR), "the batch fits now");
}

#[test]
fn a_batch_is_much_cheaper_than_a_run_at_a_time() {
    // The point of the batch is the cost: `record` shifts the stored tail once a
    // cell. Timing on the host is only indicative, so this compares the two
    // paths on the same store fill rather than against a fixed millisecond
    // bound, which a busy machine fails (the ratio does not move with load).
    let runs = crater(6);
    let mut by_cell = Edits::new();
    let mut by_run = Edits::new();
    scatter(&mut by_cell, 4_000);
    scatter(&mut by_run, 4_000);
    let t = std::time::Instant::now();
    for r in &runs {
        let mut y = r.y0 as i32;
        while y <= r.y1 as i32 {
            assert!(by_cell.record(0, r.x as i32, y, r.z as i32, AIR));
            y += 1;
        }
    }
    let cells = t.elapsed();
    let t = std::time::Instant::now();
    assert!(by_run.record_runs(0, &runs, AIR));
    let batch = t.elapsed();
    assert!(
        batch * 4 < cells,
        "a batch of {} runs took {batch:?}, a cell at a time took {cells:?}",
        runs.len()
    );
}
