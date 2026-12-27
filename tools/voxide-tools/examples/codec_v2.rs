//! What v2 actually stores, on real payloads, with its own round trip checked.
//!
//! Usage: `codec-v2 <payload.voxs>... [--card <card.mcd>]`
//!
//! Reports the v1 store (long matches + lazy, no entropy stage), the v2 store,
//! the card blocks each needs, and the host encode/decode times. Every stream is
//! decoded back to the original before its size is printed.

use voxide_tools::demo::blocks_for_len;

#[path = "../../../game/src/fastlz.rs"]
mod fastlz;
#[path = "../../../game/src/fastlz_v2.rs"]
mod fastlz_v2;

fn main() {
    let depth: usize = std::env::var("DEPTH").ok().and_then(|v| v.parse().ok()).unwrap_or(fastlz::SEARCH_LIMIT);
    let mut paths = Vec::new();
    let mut cards = Vec::new();
    let mut args = std::env::args().skip(1);
    while let Some(a) = args.next() {
        if a == "--card" {
            cards.push(args.next().expect("--card needs a path"));
        } else {
            paths.push(a);
        }
    }

    let mut payloads: Vec<(String, Vec<u8>)> = Vec::new();
    for p in &paths {
        let name = std::path::Path::new(p)
            .file_stem()
            .map(|s| s.to_string_lossy().to_string())
            .unwrap_or_else(|| p.clone());
        payloads.push((name, std::fs::read(p).expect("read payload")));
    }
    for c in &cards {
        for (name, payload) in world_payloads(&std::fs::read(c).expect("read card")) {
            payloads.push((name, payload));
        }
    }
    payloads.sort_by_key(|(_, p)| p.len());

    println!(
        "{:<24} {:>8} {:>8} {:>4} {:>8} {:>4} {:>7} {:>7}",
        "world", "payload", "v1", "blk", "v2", "blk", "enc ms", "dec ms"
    );
    let mut total_v1 = 0usize;
    let mut total_v2 = 0usize;
    for (name, payload) in &payloads {
        let mut t = fastlz::Tables::new();
        let mut scratch = vec![0u8; fastlz::bound(payload.len())];
        let mut dst = vec![0u8; fastlz_v2::v2_bound(payload.len())];

        let clock = std::time::Instant::now();
        let v1n = fastlz::compress_long_cfg(
            payload,
            &mut scratch,
            &mut t,
            fastlz::SEARCH_LIMIT,
            true,
        )
        .expect("v1");
        let enc1 = clock.elapsed().as_secs_f64() * 1000.0;

        let clock = std::time::Instant::now();
        let v2n = fastlz_v2::compress_v2_cfg(payload, &mut dst, &mut t, &mut scratch, depth)
            .expect("v2 compress");
        let enc2 = clock.elapsed().as_secs_f64() * 1000.0;

        let clock = std::time::Instant::now();
        let mut back = vec![0u8; payload.len()];
        let got = fastlz_v2::decompress_v2(&dst[..v2n], &mut back).expect("v2 decode");
        let dec = clock.elapsed().as_secs_f64() * 1000.0;
        assert_eq!(got, payload.len(), "{name}: length");
        assert_eq!(&back, payload, "{name}: bytes");

        total_v1 += v1n;
        total_v2 += v2n;
        println!(
            "{:<24} {:>8} {:>8} {:>4} {:>8} {:>4} {:>7.3} {:>7.3}",
            name,
            payload.len(),
            v1n,
            blocks_for_len(v1n),
            v2n,
            blocks_for_len(v2n),
            enc2,
            dec
        );
        let _ = enc1;
    }
    println!();
    println!(
        "total: v1 {total_v1} B -> v2 {total_v2} B ({:.1}% of v1)",
        total_v2 as f64 / total_v1.max(1) as f64 * 100.0
    );
}

fn world_payloads(image: &[u8]) -> Vec<(String, Vec<u8>)> {
    let mut out = Vec::new();
    let Ok(dev) = psx_mc::RamCard::from_image(image) else {
        return out;
    };
    let mut list = [psx_mc::Entry {
        name: [0; psx_mc::MAX_NAME_LEN + 1],
        name_len: 0,
        blocks: 0,
    }; psx_mc::DATA_BLOCKS];
    let mut card = psx_mc::Card::new(dev);
    let Ok(n) = card.list(&mut list) else {
        return out;
    };
    for e in &list[..n] {
        let Ok(file) = core::str::from_utf8(&e.name[..e.name_len as usize]) else {
            continue;
        };
        if !file.starts_with("BESLES-00000VOXIDE") {
            continue;
        }
        let mut buf = vec![0u8; 140 * 1024];
        let Ok(len) = card.read(file, &mut buf) else {
            continue;
        };
        buf.truncate(len);
        let label = voxide_tools::save::validate_payload(&buf)
            .map(|(_, name, _, _)| name)
            .unwrap_or_default();
        out.push((if label.is_empty() { file.to_string() } else { label }, buf));
    }
    out
}
