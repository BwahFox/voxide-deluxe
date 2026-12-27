//! The two format experiments, proven by round trip before they are measured:
//! long matches (a length escape) and a canonical Huffman over the finished
//! token stream. If any of these decoders disagree with their encoder the
//! numbers in `docs/MEGA-EDITS.md` are meaningless, so this file is the gate.

#![allow(dead_code)]

#[path = "../../../game/src/fastlz.rs"]
mod fastlz;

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

fn chain(src: &[u8]) -> Vec<u8> {
    let mut dst = vec![0u8; fastlz::bound(src.len())];
    let mut t = fastlz::Tables::new();
    let n = fastlz::compress(src, &mut dst, &mut t).expect("chain compress");
    dst.truncate(n);
    dst
}

fn chain_long(src: &[u8]) -> Vec<u8> {
    let mut dst = vec![0u8; fastlz::bound(src.len())];
    let mut t = fastlz::Tables::new();
    let n = fastlz::compress_long(src, &mut dst, &mut t).expect("long compress");
    dst.truncate(n);
    dst
}

fn huff(src: &[u8]) -> Vec<u8> {
    let mut dst = vec![0u8; fastlz::bound_huff(src.len())];
    let n = fastlz::huff_encode(src, &mut dst).expect("huffman encode");
    dst.truncate(n);
    dst
}

fn corpus() -> Vec<(&'static str, Vec<u8>)> {
    vec![
        ("records", record_like(96 * 1024)),
        ("noise", noise(32 * 1024)),
        ("long run", vec![7u8; 20_000]),
        ("empty", Vec::new()),
        ("one byte", vec![42u8]),
        ("two symbols", (0..8000).map(|i| (i % 3) as u8).collect()),
    ]
}

#[test]
fn the_stock_decoder_agrees_with_the_sdk() {
    for (name, src) in corpus() {
        let stored = chain(&src);
        let mut mine = vec![0u8; src.len()];
        let mut theirs = vec![0u8; src.len()];
        assert_eq!(
            fastlz::decompress(&stored, &mut mine),
            Some(src.len()),
            "{name}: own decoder length"
        );
        let mut i = 0usize;
        let got = psx_mc::compress::decompress_from(
            || {
                if i == stored.len() {
                    None
                } else {
                    i += 1;
                    Some(stored[i - 1])
                }
            },
            &mut theirs,
        );
        assert_eq!(got, Some(src.len()), "{name}: sdk decoder length");
        assert_eq!(mine, src, "{name}: own decoder bytes");
        assert_eq!(theirs, src, "{name}: sdk decoder bytes");
    }
}

#[test]
fn the_long_format_round_trips() {
    for (name, src) in corpus() {
        let stored = chain_long(&src);
        let mut back = vec![0u8; src.len()];
        assert_eq!(
            fastlz::decompress_long(&stored, &mut back),
            Some(src.len()),
            "{name}: length"
        );
        assert_eq!(back, src, "{name}: bytes");
    }
}

#[test]
fn the_long_format_wins_on_runs_and_costs_nothing_on_noise() {
    let run = vec![9u8; 20_000];
    let plain = chain(&run).len();
    let long = chain_long(&run).len();
    assert!(
        long * 8 < plain,
        "a 20,000-byte run: long {long} B vs plain {plain} B"
    );

    let n = noise(16 * 1024);
    let plain_n = chain(&n).len();
    let long_n = chain_long(&n).len();
    // Noise is all literals, so the two encoders must agree exactly: no escape
    // is ever emitted for a match that does not exist.
    assert_eq!(long_n, plain_n, "noise must not pay for the escape");
}

#[test]
fn the_huffman_coder_round_trips() {
    for (name, src) in corpus() {
        let stored = huff(&src);
        let mut back = vec![0u8; src.len()];
        assert_eq!(
            fastlz::huff_decode(&stored, &mut back),
            Some(src.len()),
            "{name}: length"
        );
        assert_eq!(back, src, "{name}: bytes");
    }
}

#[test]
fn huffman_on_the_token_stream_round_trips() {
    for (name, src) in corpus() {
        let tokens = chain_long(&src);
        let stored = huff(&tokens);
        let mut unpacked = vec![0u8; tokens.len()];
        assert_eq!(
            fastlz::huff_decode(&stored, &mut unpacked),
            Some(tokens.len()),
            "{name}: huffman length"
        );
        let mut back = vec![0u8; src.len()];
        assert_eq!(
            fastlz::decompress_long(&unpacked, &mut back),
            Some(src.len()),
            "{name}: lzss length"
        );
        assert_eq!(back, src, "{name}: bytes");
    }
}

#[test]
fn huffman_shrinks_skewed_data_and_declines_only_what_it_must() {
    let src = record_like(32 * 1024);
    let stored = huff(&src);
    assert!(
        stored.len() < src.len(),
        "records: {} B in, {} B out",
        src.len(),
        stored.len()
    );
    // The header is 260 B; a tiny payload can lose, and the save path is
    // expected to keep whichever of the two forms is smaller.
    let n = noise(4096);
    assert!(fastlz::huff_encode(&n, &mut vec![0u8; fastlz::bound_huff(n.len())]).is_some());
}
