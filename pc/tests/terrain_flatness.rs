//! Measured flatness, not felt flatness (`docs/1.3-ROADMAP.md`).
//!
//! `voxide-terrain map` reports three numbers for a generated square: the share
//! of adjacent column pairs that step 3+ blocks (a staircase hillside), the
//! share of 8x8 footprints within three blocks of level (can a house go here),
//! and the water share. The 1.3 retune was picked on those numbers, so they are
//! the regression test: the chosen row may not drop below ~75% flat footprints,
//! no bench row may raise the 3+-block step share above 1%, and Classic (the
//! shipped 1.2 generator) must keep the numbers it shipped with -- a world
//! saved on 1.2 regenerates through that row, so a shared-code change that
//! moves it silently rewrites every pre-1.3 world.
//!
//! The sample is the inspector's own: seed 0, a 2048x2048 block square centred
//! on spawn (origin -1024, -1024), the frame `docs/1.3-ROADMAP.md` and the
//! shape table were measured on. The definitions are the inspector's too: one
//! block of step per column is a 45-degree slope, and a footprint counts when
//! its highest and lowest column are within three blocks.

use voxide_pc::terrain::{height_at, set_shape, SEA};

const SEED: i32 = 0;
const N: i32 = 2048;
const ORIGIN: (i32, i32) = (-(N / 2), -(N / 2));

struct Numbers {
    flat_pct: f64,
    big_pct: f64,
    mean: f64,
    water_pct: f64,
}

fn measure() -> Numbers {
    let (ox, oz) = ORIGIN;
    let n = N as usize;
    let mut h = vec![0i32; n * n];
    for z in 0..n {
        for x in 0..n {
            h[z * n + x] = height_at(SEED, ox + x as i32, oz + z as i32);
        }
    }
    let mut pairs = 0usize;
    let mut big = 0usize;
    for z in 0..n {
        for x in 0..n {
            let v = h[z * n + x];
            if x + 1 < n {
                pairs += 1;
                big += usize::from((v - h[z * n + x + 1]).abs() >= 3);
            }
            if z + 1 < n {
                pairs += 1;
                big += usize::from((v - h[(z + 1) * n + x]).abs() >= 3);
            }
        }
    }
    let mut flat = 0usize;
    let mut count = 0usize;
    let mut z = 0usize;
    while z + 8 <= n {
        let mut x = 0usize;
        while x + 8 <= n {
            let (mut lo, mut hi) = (i32::MAX, i32::MIN);
            for dz in 0..8 {
                for dx in 0..8 {
                    let v = h[(z + dz) * n + x + dx];
                    lo = lo.min(v);
                    hi = hi.max(v);
                }
            }
            flat += usize::from(hi - lo <= 3);
            count += 1;
            x += 8;
        }
        z += 8;
    }
    let sum: i64 = h.iter().map(|&v| v as i64).sum();
    Numbers {
        flat_pct: flat as f64 * 100.0 / count as f64,
        big_pct: big as f64 * 100.0 / pairs as f64,
        mean: sum as f64 / h.len() as f64,
        water_pct: h.iter().filter(|&&v| v < SEA).count() as f64 * 100.0 / h.len() as f64,
    }
}

/// Every row of the bench, in `--shape` order: 0 Classic (1.2), 1 calm,
/// 2 middle, 3 open, 4 ranges, 5 grand, 6 alpine, 7 wild, 8 crags (shipped
/// Alpha). The numbers are printed so a failing row is diagnosable.
#[test]
fn flatness_floors_hold_across_the_shape_table() {
    voxide_pc::mode::reset();
    let mut rows = Vec::new();
    for shape in 0..=8u8 {
        set_shape(shape);
        let m = measure();
        println!(
            "shape {shape}: flat {:.1}%, step3+ {:.2}%, mean {:.1}, water {:.1}%",
            m.flat_pct, m.big_pct, m.mean, m.water_pct
        );
        rows.push(m);
    }
    set_shape(0);
    voxide_pc::mode::reset();

    for (shape, m) in rows.iter().enumerate() {
        assert!(
            m.big_pct <= 1.0,
            "shape {shape}: {:.2}% of adjacent pairs step 3+ blocks (above the 1% floor)",
            m.big_pct
        );
    }

    // The chosen row: Alpha, shape 8 (`crags`), measured 77.5% / 0.4% / 10.4%.
    let alpha = &rows[8];
    assert!(
        alpha.flat_pct >= 75.0,
        "Alpha lost buildable ground: {:.1}% of 8x8 footprints level (floor 75%)",
        alpha.flat_pct
    );
    assert!(
        (7.0..=14.0).contains(&alpha.water_pct),
        "Alpha's water share moved to {:.1}% (1.3 measured 10.4%)",
        alpha.water_pct
    );
    assert!(
        (45.0..=51.0).contains(&alpha.mean),
        "Alpha's mean height moved to {:.1} (1.3 measured 47.9)",
        alpha.mean
    );

    // Classic is frozen: a pre-1.3 world must regenerate its own terrain. These
    // are its shipped numbers (70.0% flat, 0.2% step 3+, 24.0% water, mean 35.8),
    // not a target.
    let classic = &rows[0];
    assert!(
        (68.0..=72.0).contains(&classic.flat_pct),
        "Classic's flat share moved to {:.1}% (shipped 70.0%)",
        classic.flat_pct
    );
    assert!(
        classic.big_pct <= 0.5,
        "Classic's 3+-block step share moved to {:.2}% (shipped 0.2%)",
        classic.big_pct
    );
    assert!(
        (22.0..=26.0).contains(&classic.water_pct),
        "Classic's water share moved to {:.1}% (shipped 24.0%)",
        classic.water_pct
    );
    assert!(
        (33.0..=39.0).contains(&classic.mean),
        "Classic's mean height moved to {:.1} (shipped 35.8)",
        classic.mean
    );
}
