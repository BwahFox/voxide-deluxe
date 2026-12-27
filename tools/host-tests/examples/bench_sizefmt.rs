//! What a world file costs today, and what it would cost compressed.
//!
//! Usage: `bench_size <save.voxs>`. Reports the payload sections and then runs
//! the whole payload through `psx_mc::compress` (the LZSS codec the card
//! already knows how to read back, `Card::write_compressed`) to see how much of
//! a world file is redundancy rather than information.
#![feature(optimize_attribute)]
#![allow(dead_code)]
#[path = "../../../game/src/edits.rs"]
mod edits;

use edits::Edits;

fn section_of(bytes: &[u8]) -> Option<&[u8]> {
    let mut best: Option<&[u8]> = None;
    for at in 0..bytes.len().saturating_sub(4) {
        let rest = &bytes[at..];
        if let Some(len) = Edits::validate_packed(rest) {
            if best.map_or(true, |b| len > b.len()) {
                best = Some(&rest[..len]);
            }
        }
    }
    best
}

/// Encoder worst case: bytes with no redundancy at all. Every position scans
/// the full 4 KB window and finds nothing, so this is the slowest the codec can
/// be for a given length (the reverse of the showcase, where long matches skip
/// most positions).
fn random_bytes(n: usize) -> Vec<u8> {
    let mut out = Vec::with_capacity(n);
    let mut x: u32 = 0x1234_5678;
    while out.len() < n {
        x ^= x << 13;
        x ^= x >> 17;
        x ^= x << 5;
        out.extend_from_slice(&x.to_le_bytes());
    }
    out.truncate(n);
    out
}

fn main() {
    let path = std::env::args().nth(1).expect("usage: bench_size <save.voxs> | --random [bytes]");
    if path == "--random" {
        let n: usize = std::env::args()
            .nth(2)
            .and_then(|s| s.parse().ok())
            .unwrap_or(100 * 1024);
        let src = random_bytes(n);
        let mut out = vec![0u8; src.len() * 2 + 4096];
        let t = std::time::Instant::now();
        let got = psx_mc::compress::compress(&src, &mut out).expect("compress");
        let enc = t.elapsed();
        println!("incompressible {n} B -> {got} B ({:.1}%)", 100.0 * got as f64 / n as f64);
        println!("encode time (host release): {enc:?}");
        println!("host MB/s: {:.1}", n as f64 / 1e6 / enc.as_secs_f64());
        return;
    }
    let bytes = std::fs::read(&path).expect("read save");
    let section = section_of(&bytes).expect("no packed edit section");
    let at = section.as_ptr() as usize - bytes.as_ptr() as usize;
    println!("payload {} B", bytes.len());
    println!(
        "  edits {} B at {} ({:.1}%), everything else {} B",
        section.len(),
        at,
        100.0 * section.len() as f64 / bytes.len() as f64,
        bytes.len() - section.len()
    );

    let mut e = Edits::new();
    let n = e.read_packed_direct(section, |v| v).expect("read packed");
    assert_eq!(n, section.len());
    println!(
        "  {} records over {} named chunks, {} B/record",
        e.len(),
        e.chunks(),
        section.len() / e.len().max(1)
    );

    let t = std::time::Instant::now();
    let mut out = vec![0u8; bytes.len() * 2 + 4096];
    let whole = psx_mc::compress::compress(&bytes, &mut out).expect("compress");
    let enc = t.elapsed();
    println!("encode time (host release): {:?}", enc);
    println!(
        "whole payload: {} -> {} B ({:.1}%)",
        bytes.len(),
        whole,
        100.0 * whole as f64 / bytes.len() as f64
    );
    let mut out2 = vec![0u8; section.len() * 2 + 4096];
    let ed = psx_mc::compress::compress(section, &mut out2).expect("compress");
    println!(
        "edit section:  {} -> {} B ({:.1}%)",
        section.len(),
        ed,
        100.0 * ed as f64 / section.len() as f64
    );
    // The rest of the payload (header, player, signs, vehicles) is a few
    // hundred bytes here and is not what a big world spends its blocks on.

    // Round-trip the compressed edit section through the decoder to prove the
    // codec agrees, then report where the budget goes if it were stored packed.
    let mut back = vec![0u8; section.len()];
    let mut i = 0usize;
    let got = psx_mc::compress::decompress_from(
        || {
            if i == ed {
                None
            } else {
                i += 1;
                Some(out2[i - 1])
            }
        },
        &mut back,
    );
    println!(
        "round trip: {:?} bytes, identical {}, fits 14 blocks {}",
        got,
        back == section,
        ed + (bytes.len() - section.len()) <= 114_432
    );
}
