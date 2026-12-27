//! What a demo file is made of, and what each part costs after v2.
//!
//! Usage: `demo-report <DEMO*.VXD>...`
//!
//! Parses the container (44-byte header, event stream, sim-tick RLE, jukebox
//! table, world snapshot) and runs each section through the v2 codec, so a
//! compression plan is based on where the bytes actually are rather than on the
//! total. Every encoded section is decoded back before its size is printed.

use voxide_tools::demo::{self, blocks_for_len};

#[path = "../../../game/src/fastlz.rs"]
mod fastlz;
#[path = "../../../game/src/fastlz_v2.rs"]
mod fastlz_v2;

fn v2_best(src: &[u8]) -> Option<usize> {
    let mut t = fastlz::Tables::new();
    let mut scratch = vec![0u8; fastlz::bound(src.len())];
    let mut dst = vec![0u8; fastlz_v2::v2_bound(src.len())];
    let n = fastlz_v2::compress_v2(src, &mut dst, &mut t, &mut scratch)?;
    let mut back = vec![0u8; src.len()];
    let got = psx_mc::v2::decompress(&dst[..n], &mut back)?;
    if got != src.len() || back != src {
        return None;
    }
    // Never report a "win" that is larger than storing it plainly.
    Some(n.min(src.len()))
}

fn main() {
    let paths: Vec<String> = std::env::args().skip(1).collect();
    if paths.is_empty() {
        eprintln!("usage: demo-report <DEMO*.VXD>...");
        std::process::exit(2);
    }

    println!(
        "{:<14} {:>7} {:>4} | {:>7} {:>6} | {:>7} {:>6} | {:>8} {:>7} | {:>7} {:>4}",
        "file", "bytes", "blk", "input", "v2", "sim", "v2", "snapshot", "v2", "total", "blk"
    );

    for path in &paths {
        let buf = std::fs::read(path).expect("read demo");
        let Some(h) = demo::parse_header(&buf) else {
            eprintln!("{path}: not a demo");
            continue;
        };
        let body = &buf[demo::HEADER_LEN..];
        let ilen = h.input_len as usize;
        let slen = h.sim_len as usize;
        let alen = h.audio_len as usize;
        let snap = h.snapshot_len as usize;
        let (input, rest) = body.split_at(ilen.min(body.len()));
        let (sim, rest) = rest.split_at(slen.min(rest.len()));
        let (_audio, rest) = rest.split_at(alen.min(rest.len()));
        let snapshot = &rest[..snap.min(rest.len())];

        let i2 = v2_best(input).unwrap_or(input.len());
        let s2 = v2_best(sim).unwrap_or(sim.len());
        let n2 = v2_best(snapshot).unwrap_or(snapshot.len());
        // New total: header + the three sections (audio is kept verbatim; its
        // table is at most 256 * 7 bytes).
        let total = demo::HEADER_LEN + i2 + s2 + alen + n2;
        let name = std::path::Path::new(path)
            .file_name()
            .map(|s| s.to_string_lossy().to_string())
            .unwrap_or_default();
        println!(
            "{:<14} {:>7} {:>4} | {:>7} {:>6} | {:>7} {:>6} | {:>8} {:>7} | {:>7} {:>4}",
            name,
            buf.len(),
            blocks_for_len(buf.len()),
            ilen,
            i2,
            slen,
            s2,
            snap,
            n2,
            total,
            blocks_for_len(total)
        );
    }
}
