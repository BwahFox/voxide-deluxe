//! "How many edited cells can a save hold?" - answered by building one.
//!
//! A store's cell count is not its record count: one record is a shape, and the
//! shape can be huge. These tests take a target cell count, build the cheapest
//! shapes that reach it, and check the store still saves: `card_representable`,
//! packed bytes, and the block count the card needs. The numbers live in
//! `docs/MEGA-EDITS.md`.

#![feature(optimize_attribute)]
#![allow(dead_code)]

#[path = "../../../game/src/edits.rs"]
mod edits;
#[path = "../../../game/src/fastlz.rs"]
mod fastlz;
#[path = "../../../game/src/fastlz_v2.rs"]
mod fastlz_v2;

use edits::{Edits, CARD_MAX};
use std::time::Instant;

/// 128 wide x 64 tall x 128 deep: the biggest box one record can carry.
const BOX_CELLS: usize = 128 * 128 * 64;

const CONT: usize = 16;
const FIRST: usize = 62 * 128;
const BLOCK: usize = 64 * 128;

fn blocks(stored: usize) -> usize {
    let total = CONT + stored;
    if total <= FIRST {
        1
    } else {
        1 + (total - FIRST).div_ceil(BLOCK)
    }
}

fn v2(src: &[u8]) -> Vec<u8> {
    let mut t = fastlz::Tables::new();
    let mut scratch = vec![0u8; fastlz::bound(src.len())];
    let mut dst = vec![0u8; fastlz_v2::v2_bound(src.len())];
    let n = fastlz_v2::compress_v2(src, &mut dst, &mut t, &mut scratch).expect("v2 compress");
    dst.truncate(n);
    dst
}

fn check(name: &str, e: &Edits, cells: usize, records_wanted: usize) {
    assert_eq!(e.len(), records_wanted, "{name}: record count");
    let packed_len = e.packed_bytes();
    assert!(
        e.card_representable(),
        "{name}: store not card representable"
    );
    let mut packed = vec![0u8; CARD_MAX];
    let n = e.write_packed(&mut packed);
    assert_eq!(n, packed_len, "{name}: packed_bytes vs writer");
    let stored = v2(&packed[..n]);
    let mut back = vec![0u8; n];
    assert_eq!(
        psx_mc::v2::decompress(&stored, &mut back),
        Some(n),
        "{name}: v2 decode"
    );
    assert_eq!(back, packed[..n], "{name}: v2 round trip");
    eprintln!(
        "{name}: {cells} cells, {records_wanted} records\n  \
         packed {n} B of CARD_MAX {CARD_MAX}, v2 {} B, verbatim {} blocks, \
         v2 {} blocks",
        stored.len(),
        blocks(n),
        blocks(stored.len())
    );
}

/// One 128x128x64 box per home chunk: a billion cells in 954 records.
#[test]
fn a_billion_cells() {
    let target = 1_000_000_000usize;
    let want = target.div_ceil(BOX_CELLS);
    let mut e = Box::new(Edits::new());
    let started = Instant::now();
    for i in 0..want {
        // 144 blocks apart (9 chunks): disjoint, and every home chunk distinct.
        let ix = (i % 32) as i32;
        let iz = (i / 32) as i32;
        let x0 = -16384 + ix * 144;
        let z0 = -16384 + iz * 144;
        assert!(e.record_box(0, x0, 0, z0, x0 + 127, 63, z0 + 127, 5));
    }
    eprintln!("built {want} boxes in {:.2?}", started.elapsed());
    check("1e9", &e, want * BOX_CELLS, want);
}

/// Fill each home chunk's full 143x143x64 reach (see `the_exact_ceiling`).
fn tiled(chunks: usize) -> Box<Edits> {
    let mut e = Box::new(Edits::new());
    for i in 0..chunks {
        // Home chunks nine chunks apart, so 143-wide footprints never touch.
        let cx = -512 + (i % 40) as i32 * 9;
        let cz = -512 + (i / 40) as i32 * 9;
        let x0 = cx * 16;
        let z0 = cz * 16;
        // Four quadrants: 15 + 128 on each axis. Every minimum corner is in
        // this 16x16 chunk, and the quadrants do not overlap. Different blocks
        // stop the store merging adjacent quadrants into a >128-wide box.
        assert!(e.record_box(0, x0, 0, z0, x0 + 14, 63, z0 + 14, 5));
        assert!(e.record_box(0, x0, 0, z0 + 15, x0 + 14, 63, z0 + 142, 6));
        assert!(e.record_box(0, x0 + 15, 0, z0, x0 + 142, 63, z0 + 14, 7));
        assert!(e.record_box(0, x0 + 15, 0, z0 + 15, x0 + 142, 63, z0 + 142, 8));
    }
    e
}

#[test]
fn a_billion_and_a_half_cells() {
    let chunks = 1_500_000_000usize.div_ceil(143 * 143 * 64);
    let e = tiled(chunks);
    check("1.5e9", &e, chunks * 143 * 143 * 64, chunks * 4);
}

/// The exact ceiling: inside one 16x16 home chunk every record's minimum corner
/// lies in the same 16x16 square, so a record can reach 15+128 = 143 blocks on
/// each horizontal axis and 64 in y. Four full-height quadrants (15+128 by
/// 15+128) tile that whole 143x143x64 box, so 1,280 chunk headers - the card's
/// limit - hold 1,675,182,080 cells in 5,120 records.
#[test]
fn the_exact_ceiling() {
    const CHUNKS: usize = 1_280;
    let started = Instant::now();
    let e = tiled(CHUNKS);
    let cells = CHUNKS * 143 * 143 * 64;
    eprintln!("built {CHUNKS} chunks ({cells}) in {:.2?}", started.elapsed());
    check("ceiling", &e, cells, CHUNKS * 4);
    assert_eq!(cells, 1_675_182_080);
    assert!(cells > 1_500_000_000 && cells < 2_000_000_000);
}
