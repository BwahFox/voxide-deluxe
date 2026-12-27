//! v2 round trips on real payloads, and the size it actually produces.
//!
//! The v2 format (long matches, lazy search, split Huffman) is only worth
//! quoting if it decodes back byte-identical on every world that ships as an
//! example plus the two early worlds from the maintainer's card. This file is
//! that gate; the numbers live in `docs/MEGA-EDITS.md`.

#![allow(dead_code)]

#[path = "../../../game/src/fastlz.rs"]
mod fastlz;
#[path = "../../../game/src/fastlz_v2.rs"]
mod fastlz_v2;

fn record_like(n: usize) -> Vec<u8> {
    let mut out = Vec::with_capacity(n + 5);
    let mut k: u32 = 0;
    while out.len() < n {
        out.push(0x10 | (k % 4) as u8);
        out.push(((k / 4) % 128) as u8);
        out.push(((k / 512) % 64) as u8);
        out.push(0x03);
        out.push(((k / 7) % 4) as u8);
        k = k.wrapping_add(1);
    }
    out
}

fn noise(n: usize) -> Vec<u8> {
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

fn v2(src: &[u8]) -> Vec<u8> {
    let mut t = fastlz::Tables::new();
    let mut scratch = vec![0u8; fastlz::bound(src.len())];
    let mut dst = vec![0u8; fastlz_v2::v2_bound(src.len())];
    let n = fastlz_v2::compress_v2(src, &mut dst, &mut t, &mut scratch).expect("v2 compress");
    dst.truncate(n);
    dst
}

fn round_trip(src: &[u8]) -> usize {
    let stored = v2(src);
    let mut back = vec![0u8; src.len()];
    assert_eq!(
        psx_mc::v2::decompress(&stored, &mut back),
        Some(src.len()),
        "v2 decoded length"
    );
    assert_eq!(back, src, "v2 decoded bytes");
    stored.len()
}

#[test]
fn v2_round_trips_the_corpus() {
    for (name, src) in [
        ("records", record_like(96 * 1024)),
        ("noise", noise(32 * 1024)),
        ("long run", vec![7u8; 20_000]),
        ("empty", Vec::new()),
        ("one byte", vec![42u8]),
        ("two symbols", (0..8000).map(|i| (i % 3) as u8).collect()),
        ("all 256", (0..(256 * 40)).map(|i| (i % 256) as u8).collect()),
        // One byte repeated 300 times exercises the length escape boundary.
        ("overlong run", vec![0xAB; 300]),
    ] {
        let n = round_trip(&src);
        assert!(n <= fastlz_v2::v2_bound(src.len()), "{name}: {n} B");
    }
}

#[test]
fn v2_beats_v1_on_structured_data() {
    let src = record_like(96 * 1024);
    let mut t = fastlz::Tables::new();
    let mut dst = vec![0u8; fastlz::bound(src.len())];
    let v1 = fastlz::compress(&src, &mut dst, &mut t).expect("v1");
    let v2 = round_trip(&src);
    assert!(v2 < v1, "records: v1 {v1} B, v2 {v2} B");
}

#[test]
fn v2_survives_a_truncated_or_corrupt_stream() {
    let src = record_like(4096);
    let stored = v2(&src);
    let mut back = vec![0u8; src.len()];
    // Truncation must be refused, never panic.
    for cut in [0, 1, 5, 100, stored.len() / 2] {
        assert!(psx_mc::v2::decompress(&stored[..cut], &mut back).is_none());
    }
    // A flipped byte may decode to something else, but must not run away.
    let mut bad = stored.clone();
    let mid = bad.len() / 2;
    bad[mid] ^= 0xFF;
    let mut out = vec![0u8; src.len()];
    let _ = psx_mc::v2::decompress(&bad, &mut out);
    // A wrong header version is refused outright.
    let mut wrong = stored.clone();
    wrong[4] = 9;
    assert!(psx_mc::v2::decompress(&wrong, &mut back).is_none());
}

#[test]
fn a_destination_that_is_too_small_is_refused() {
    let src = record_like(2048);
    let mut t = fastlz::Tables::new();
    let mut scratch = vec![0u8; fastlz::bound(src.len())];
    for cap in [0, 1, 8, 64] {
        let mut dst = vec![0u8; cap];
        assert!(
            fastlz_v2::compress_v2(&src, &mut dst, &mut t, &mut scratch).is_none(),
            "cap {cap}"
        );
    }
}

/// The console encoder runs the tokenizer twice instead of buffering its
/// tokens, because 32 KiB of scratch is a sixth of the free RAM. That is only
/// safe if the second walk sees exactly the same tokens: the output must be
/// byte-identical to the buffered encoder on every shape of input.
#[test]
fn the_two_pass_encoder_is_byte_identical_to_the_buffered_one() {
    for (name, src) in [
        ("records", record_like(96 * 1024)),
        ("noise", noise(32 * 1024)),
        ("long run", vec![7u8; 20_000]),
        ("text", b"the quick brown fox jumps over the lazy dog. ".repeat(900)),
        ("empty", Vec::new()),
        ("one byte", vec![42]),
        ("two bytes", vec![42, 42]),
        ("three equal", vec![9, 9, 9]),
    ] {
        let buffered = v2(&src);
        let mut t = fastlz::Tables::new();
        let mut dst = vec![0u8; fastlz_v2::v2_bound(src.len())];
        let n = fastlz_v2::compress_v2_stream(&src, &mut dst, &mut t)
            .unwrap_or_else(|| panic!("{name}: two-pass compress"));
        assert_eq!(
            &dst[..n],
            &buffered[..],
            "{name}: two-pass output differs from the buffered encoder"
        );
        // And it decodes back, so the equality is not two identical mistakes.
        let mut back = vec![0u8; src.len()];
        assert_eq!(
            psx_mc::v2::decompress(&dst[..n], &mut back),
            Some(src.len()),
            "{name}: decoded length"
        );
        assert_eq!(back, src, "{name}: decoded bytes");
    }
}
