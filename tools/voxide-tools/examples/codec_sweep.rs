//! Do the encoder's own knobs pay for themselves, before any entropy stage?
//!
//! Usage: `codec-sweep <payload.voxs>...`
//!
//! Sweeps the hash-chain depth and one-step lazy matching over real payloads and
//! prints the token stream each produces. Every stream is decoded back to the
//! original before its size is reported, so a number here is a stream that
//! provably works.
//!
//! The point is narrow: a smaller token stream leaves more of the card block for
//! the entropy stage, so a knob that costs encoder time but saves bytes is worth
//! knowing about before a format is chosen.

#[path = "../../../game/src/fastlz.rs"]
mod fastlz;

fn main() {
    let mut paths: Vec<String> = Vec::new();
    let mut dump: Option<String> = None;
    let mut args = std::env::args().skip(1);
    while let Some(a) = args.next() {
        if a == "--dump" {
            dump = Some(args.next().expect("--dump needs a directory"));
        } else {
            paths.push(a);
        }
    }
    if paths.is_empty() {
        eprintln!("usage: codec-sweep <payload.voxs>...");
        std::process::exit(2);
    }

    println!(
        "{:<18} {:>8} | {:>7} {:>9} {:>9} {:>9} {:>9}",
        "world", "payload", "plain", "d16", "d16 lazy", "d64 lazy", "d256 lazy"
    );

    for path in &paths {
        let src = std::fs::read(path).expect("read payload");
        let name = std::path::Path::new(path)
            .file_stem()
            .map(|s| s.to_string_lossy().to_string())
            .unwrap_or_else(|| path.clone());

        let mut t = fastlz::Tables::new();
        let plain = run(&src, &mut t, fastlz::SEARCH_LIMIT, false);
        let d16 = run(&src, &mut t, 16, false);
        let lazy16 = run(&src, &mut t, 16, true);
        let lazy64 = run(&src, &mut t, 64, true);
        let lazy256 = run(&src, &mut t, 256, true);

        if let Some(dir) = &dump {
            let safe: String = name
                .chars()
                .map(|c| if c.is_ascii_alphanumeric() || c == '-' { c } else { '_' })
                .collect();
            let mut dst = vec![0u8; fastlz::bound(src.len())];
            let n = fastlz::compress_long_cfg(&src, &mut dst, &mut t, 64, true).expect("dump");
            let _ = std::fs::write(std::path::Path::new(dir).join(format!("{safe}.lazy")), &dst[..n]);
        }

        println!(
            "{:<18} {:>8} | {:>7} {:>9} {:>9} {:>9} {:>9}",
            name,
            src.len(),
            plain,
            d16,
            lazy16,
            lazy64,
            lazy256
        );
    }
}

fn run(src: &[u8], t: &mut fastlz::Tables, limit: usize, lazy: bool) -> usize {
    let mut dst = vec![0u8; fastlz::bound(src.len())];
    let n = fastlz::compress_long_cfg(src, &mut dst, t, limit, lazy).expect("compress");
    dst.truncate(n);
    let mut back = vec![0u8; src.len()];
    assert_eq!(
        fastlz::decompress_long(&dst, &mut back),
        Some(src.len()),
        "stream does not decode"
    );
    assert_eq!(back, src, "stream decodes to different bytes");
    n
}
