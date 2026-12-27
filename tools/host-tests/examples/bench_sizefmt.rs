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

/// The SDK encoder with the search window as a parameter, so the ratio/time
/// trade of a shorter scan can be measured without touching the codec. The
/// decoder still accepts 4096, so a smaller encoder window is format-neutral;
/// at 4096 this must produce byte-identical output to `psx_mc::compress`.
fn compress_window(src: &[u8], dst: &mut [u8], window: usize) -> Option<usize> {
    let mut pos = 0usize;
    let mut push = |dst: &mut [u8], pos: &mut usize, b: u8| -> Option<()> {
        if *pos == dst.len() {
            return None;
        }
        dst[*pos] = b;
        *pos += 1;
        Some(())
    };
    let mut i = 0;
    while i < src.len() {
        let flag_pos = pos;
        push(dst, &mut pos, 0)?;
        let mut flag = 0u8;
        let mut bit = 0;
        while bit < 8 && i < src.len() {
            let start = i.saturating_sub(window);
            let max_len = 18.min(src.len() - i);
            let mut best_len = 0;
            let mut best_dist = 0;
            let mut j = start;
            while j < i {
                let mut l = 0;
                while l < max_len && src[j + l] == src[i + l] {
                    l += 1;
                }
                if l > best_len {
                    best_len = l;
                    best_dist = i - j;
                    if l == max_len {
                        break;
                    }
                }
                j += 1;
            }
            if best_len >= 3 {
                let token = (((best_dist - 1) as u16) << 4) | (best_len - 3) as u16;
                push(dst, &mut pos, (token >> 8) as u8)?;
                push(dst, &mut pos, token as u8)?;
                i += best_len;
            } else {
                flag |= 1 << bit;
                push(dst, &mut pos, src[i])?;
                i += 1;
            }
            bit += 1;
        }
        dst[flag_pos] = flag;
    }
    Some(pos)
}

/// The same bitstream through a hash-chain finder instead of the linear scan.
/// `head[h]` is the newest position hashing to `h`, `prev[i]` chains older ones;
/// each position follows at most `limit` candidates. This is the classic LZSS
/// match finder: two orders of magnitude less work, and usually *better*
/// matches than the exhaustive scan because the budget goes to plausible
/// candidates instead of every byte in the window.
fn compress_chain(src: &[u8], dst: &mut [u8], limit: usize) -> Option<usize> {
    const WIN: usize = 4096;
    const HASH: usize = 4096;
    let mut head = vec![usize::MAX; HASH];
    let mut prev = vec![usize::MAX; WIN];
    let mut pos = 0usize;
    let mut put = |dst: &mut [u8], pos: &mut usize, b: u8| -> Option<()> {
        if *pos == dst.len() {
            return None;
        }
        dst[*pos] = b;
        *pos += 1;
        Some(())
    };
    let mut i = 0usize;
    while i < src.len() {
        let flag_pos = pos;
        put(dst, &mut pos, 0)?;
        let mut flag = 0u8;
        let mut bit = 0;
        while bit < 8 && i < src.len() {
            let max_len = 18.min(src.len() - i);
            let mut best_len = 0;
            let mut best_dist = 0;
            if max_len >= 3 {
                let h = (((src[i] as usize) << 5) ^ (src[i + 1] as usize) ^ ((src[i + 2] as usize) << 10))
                    & (HASH - 1);
                let mut cand = head[h];
                let mut taken = 0;
                while cand != usize::MAX && taken < limit {
                    let dist = i - cand;
                    if dist > WIN {
                        break;
                    }
                    let mut l = 0;
                    while l < max_len && src[cand + l] == src[i + l] {
                        l += 1;
                    }
                    if l > best_len {
                        best_len = l;
                        best_dist = dist;
                        if l == max_len {
                            break;
                        }
                    }
                    cand = prev[cand & (WIN - 1)];
                    taken += 1;
                }
            }
            if best_len >= 3 {
                let token = (((best_dist - 1) as u16) << 4) | (best_len - 3) as u16;
                put(dst, &mut pos, (token >> 8) as u8)?;
                put(dst, &mut pos, token as u8)?;
                for k in 0..best_len {
                    if i + k + 2 < src.len() {
                        let h = (((src[i + k] as usize) << 5)
                            ^ (src[i + k + 1] as usize)
                            ^ ((src[i + k + 2] as usize) << 10))
                            & (HASH - 1);
                        prev[(i + k) & (WIN - 1)] = head[h];
                        head[h] = i + k;
                    }
                }
                i += best_len;
            } else {
                if i + 2 < src.len() {
                    let h = (((src[i] as usize) << 5)
                        ^ (src[i + 1] as usize)
                        ^ ((src[i + 2] as usize) << 10))
                        & (HASH - 1);
                    prev[i & (WIN - 1)] = head[h];
                    head[h] = i;
                }
                flag |= 1 << bit;
                put(dst, &mut pos, src[i])?;
                i += 1;
            }
            bit += 1;
        }
        dst[flag_pos] = flag;
    }
    Some(pos)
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
        for limit in [4usize, 16] {
            let t = std::time::Instant::now();
            let got = compress_chain(&src, &mut out, limit).expect("compress");
            let e = t.elapsed();
            println!(
                "hash chain limit {limit:2}: {got} B, {:?} ({:.1} MB/s)",
                e,
                n as f64 / 1e6 / e.as_secs_f64()
            );
        }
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
    if std::env::args().any(|a| a == "--window") {
        println!("window sweep (same bitstream, shorter search):");
        for w in [4096usize, 2048, 1024, 512, 256, 128] {
            let t = std::time::Instant::now();
            let n = compress_window(&bytes, &mut out, w).expect("compress");
            let ms = t.elapsed().as_secs_f64() * 1e3;
            let same = w != 4096 || out[..n] == out[..whole];
            println!(
                "  window {w:4}: {n:6} B ({:5.1}%)  {ms:7.1} ms{}",
                100.0 * n as f64 / bytes.len() as f64,
                if w == 4096 && same { "  (identical to the SDK codec)" } else { "" }
            );
        }
    }
    if std::env::args().any(|a| a == "--chain") {
        println!("hash-chain finder on the whole payload:");
        for limit in [4usize, 16, 64] {
            let t = std::time::Instant::now();
            let n = compress_chain(&bytes, &mut out, limit).expect("compress");
            let ms = t.elapsed().as_secs_f64() * 1e3;
            let mut back = vec![0u8; bytes.len()];
            let mut i = 0usize;
            let got = psx_mc::compress::decompress_from(
                || {
                    if i == n {
                        None
                    } else {
                        i += 1;
                        Some(out[i - 1])
                    }
                },
                &mut back,
            );
            let ok = got == Some(bytes.len()) && back == bytes;
            println!(
                "  limit {limit:3}: {n:6} B ({:5.1}%)  {ms:6.2} ms  round trip {}",
                100.0 * n as f64 / bytes.len() as f64,
                if ok { "identical" } else { "BROKEN" }
            );
        }
    }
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
