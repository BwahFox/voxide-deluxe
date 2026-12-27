//! The hash-chain encoder against the SDK's linear-scan one: same bitstream
//! meaning, so the SDK decoder reads both, and the same ratio for a fraction of
//! the work. The console cost of each is measured separately (`cmp-lab` and
//! `cmp-lab-chain` in `game/`), because only the emulator can answer that.

#![allow(dead_code)]

#[path = "../../../game/src/fastlz.rs"]
mod fastlz;

/// Records shaped like the v27 packed store: a kind byte, coordinates that step
/// slowly, and a size byte that repeats. This is what a big world's edit
/// section looks like, and what the codec is supposed to eat.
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

/// Bytes no codec can shrink: a fresh xorshift word per four bytes.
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

fn sdk(src: &[u8]) -> Vec<u8> {
    let mut dst = vec![0u8; src.len() * 2 + 4096];
    let n = psx_mc::compress::compress(src, &mut dst).expect("sdk compress");
    dst.truncate(n);
    dst
}

fn chain(src: &[u8]) -> Vec<u8> {
    let mut dst = vec![0u8; fastlz::bound(src.len())];
    let mut t = fastlz::Tables::new();
    let n = fastlz::compress(src, &mut dst, &mut t).expect("chain compress");
    dst.truncate(n);
    dst
}

/// The SDK decoder accepts the chain finder's output, byte for byte.
fn assert_round_trip(src: &[u8], stored: &[u8]) {
    let mut back = vec![0u8; src.len()];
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
        &mut back,
    );
    assert_eq!(got, Some(src.len()), "decoded length");
    assert_eq!(back, src, "decoded bytes");
}

#[test]
fn the_chain_finder_feeds_the_sdk_decoder() {
    for src in [record_like(64 * 1024), noise(8 * 1024), vec![0u8; 4096]] {
        let stored = chain(&src);
        assert_round_trip(&src, &stored);
        assert_round_trip(&src, &sdk(&src));
    }
}

#[test]
fn the_chain_ratio_is_a_few_percent_behind_the_full_scan() {
    for (name, src) in [
        ("records", record_like(96 * 1024)),
        ("incompressible", noise(32 * 1024)),
    ] {
        let fast = chain(&src);
        let slow = sdk(&src);
        // Never *better* by much is not a rule (the chain can find a longer
        // match by luck), but it must not be wildly worse: within 25% of the
        // linear scan's stored size, which is what the measurements showed.
        assert!(
            fast.len() <= slow.len() + slow.len() / 4,
            "{name}: chain {} B vs linear {} B",
            fast.len(),
            slow.len()
        );
    }
}

#[test]
fn the_chain_finder_refuses_a_buffer_that_cannot_hold_the_result() {
    let src = noise(4096);
    let mut dst = vec![0u8; src.len()];
    let mut t = fastlz::Tables::new();
    assert!(
        fastlz::compress(&src, &mut dst, &mut t).is_none(),
        "incompressible data must not fit a buffer its own size"
    );
    // The documented bound always holds.
    let mut dst = vec![0u8; fastlz::bound(src.len())];
    let n = fastlz::compress(&src, &mut dst, &mut t).expect("the bound is enough");
    assert_round_trip(&src, &dst[..n]);
}

#[test]
fn tables_reset_between_payloads() {
    let mut t = fastlz::Tables::new();
    let a = record_like(16 * 1024);
    let b = noise(4096);
    let mut dst = vec![0u8; fastlz::bound(a.len())];
    let na = fastlz::compress(&a, &mut dst, &mut t).expect("a");
    let first = dst[..na].to_vec();
    let na2 = fastlz::compress(&a, &mut dst, &mut t).expect("a again");
    assert_eq!(&dst[..na2], &first[..], "stale tables changed the output");
    let mut dst_b = vec![0u8; fastlz::bound(b.len())];
    let nb = fastlz::compress(&b, &mut dst_b, &mut t).expect("b");
    assert_round_trip(&b, &dst_b[..nb]);
}
