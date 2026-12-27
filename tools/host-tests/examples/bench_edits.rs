//! Time the save-time edit work on a real packed section, on the host.
//!
//! Usage: `bench_edits <save.voxs|section.bin> [runs]` times a real save;
//! `bench_edits --synth [runs]` builds a worst-case scattered store instead.
//! The whole `.voxs` is scanned for the packed edit section. Reports the store
//! size, then the host time for the coalescing pass and the pack, so the two
//! halves of the pre-card work can be told apart.
#![feature(optimize_attribute)]
#[allow(dead_code)]
#[path = "../../../game/src/edits.rs"]
mod edits;

use edits::{Edits, CARD_MAX};
use std::time::Instant;

fn section_of(bytes: &[u8]) -> &[u8] {
    // Signs and vehicles follow the edits in a world file, so take the longest
    // offset that validates as a packed section.
    let mut best: Option<&[u8]> = None;
    for at in 0..bytes.len().saturating_sub(4) {
        let rest = &bytes[at..];
        if let Some(len) = Edits::validate_packed(rest) {
            if best.map_or(true, |b| len > b.len()) {
                best = Some(&rest[..len]);
            }
        }
    }
    best.expect("no packed edit section found")
}

fn main() {
    let mut args = std::env::args().skip(1);
    let path = args.next().expect("usage: bench_edits <save|--synth> [runs]");
    let runs: usize = args
        .next()
        .map(|s| s.parse().expect("runs"))
        .unwrap_or(1);
    let mut out = vec![0u8; CARD_MAX];
    if path == "--synth" {
        // Worst realistic case for compaction: a hand-built world stored as
        // scattered single cells, eight to a home chunk across every chunk the
        // card can name. Insertion leaves them single; the save-time greedy
        // pass has to scan all of them.
        let chunks = 1_280; // the most the v27 card layout can name
        let mut seed = 0x1234_5678u32;
        let mut rnd = || {
            seed ^= seed << 13;
            seed ^= seed >> 17;
            seed ^= seed << 5;
            seed
        };
        for i in 0..runs {
            let mut e = Edits::new();
            for c in 0..chunks {
                let cx = (c % 40) as i32 - 20;
                let cz = (c / 40) as i32 - 32;
                for _ in 0..8 {
                    let x = cx * 16 + (rnd() % 16) as i32;
                    let z = cz * 16 + (rnd() % 16) as i32;
                    let y = (rnd() % 64) as i32;
                    e.record(0, x, y, z, 3);
                }
            }
            println!("synth: {} records, {} chunks", e.len(), e.chunks());
            let t = Instant::now();
            let saved = e.compact_blocks();
            let compact = t.elapsed();
            let t = Instant::now();
            let wrote = e.write_packed(&mut out);
            let pack = t.elapsed();
            println!(
                "run {i}: compact {:7.3} ms (saved {saved}), pack {:7.3} ms ({} B)",
                compact.as_secs_f64() * 1e3,
                pack.as_secs_f64() * 1e3,
                wrote
            );
        }
        return;
    }
    let bytes = std::fs::read(&path).expect("read save");
    let section = section_of(&bytes);
    let mut e = Edits::new();
    let t = Instant::now();
    let n = e.read_packed_direct(section, |v| v).expect("read packed");
    println!("decode {:7.3} ms", t.elapsed().as_secs_f64() * 1e3);
    assert_eq!(n, section.len());
    println!(
        "section {} B, {} records, {} chunks",
        section.len(),
        e.len(),
        e.chunks()
    );

    for i in 0..runs {
        let mut e = Edits::new();
        e.read_packed_direct(section, |v| v).expect("read packed");
        let t = Instant::now();
        let saved = e.compact_blocks();
        let compact = t.elapsed();
        let t = Instant::now();
        let wrote = e.write_packed(&mut out);
        let pack = t.elapsed();
        println!(
            "run {i}: compact {:7.3} ms (saved {saved}), pack {:7.3} ms ({} B)",
            compact.as_secs_f64() * 1e3,
            pack.as_secs_f64() * 1e3,
            wrote
        );
    }
}
