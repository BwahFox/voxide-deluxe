//! What each codec lever buys, on real payloads.
//!
//! Usage: `codec-lab [--card <card.mcd>]... [--voxs <file>]...`
//!
//! For every world payload it measures four stores and checks each one decodes
//! back to the original bytes:
//!
//! * `base`   — today's chain finder, the SDK bitstream;
//! * `long`   — the same plus a length escape (matches past 18 bytes);
//! * `huff`   — today's stream plus a canonical Huffman;
//! * `l+h`    — both.
//!
//! Blocks are `demo::blocks_for_len`, the rule the save path preflights with.
use voxide_tools::demo::blocks_for_len;

#[path = "../../../game/src/fastlz.rs"]
mod fastlz;

struct Row {
    name: String,
    payload: usize,
    base: usize,
    long: usize,
    huff: usize,
    both: usize,
    base_ms: f64,
    long_ms: f64,
    huff_ms: f64,
}

fn main() {
    let mut cards = Vec::new();
    let mut voxs = Vec::new();
    let mut dump: Option<String> = None;
    let mut args = std::env::args().skip(1);
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--card" => cards.push(args.next().expect("--card needs a path")),
            "--voxs" => voxs.push(args.next().expect("--voxs needs a path")),
            "--dump" => dump = Some(args.next().expect("--dump needs a directory")),
            // Bare paths are payloads (a shell glob gives many after one
            // `--voxs`).
            other => voxs.push(other.to_string()),
        }
    }

    let mut rows = Vec::new();
    for path in &voxs {
        let payload = std::fs::read(path).expect("read voxs");
        let name = std::path::Path::new(path)
            .file_stem()
            .map(|s| s.to_string_lossy().to_string())
            .unwrap_or_else(|| path.clone());
        rows.push(measure(name, payload, dump.as_deref()));
    }
    for path in &cards {
        let image = std::fs::read(path).expect("read card");
        for (name, payload) in world_payloads(&image) {
            rows.push(measure(name, payload, dump.as_deref()));
        }
    }

    rows.sort_by_key(|r| r.payload);
    println!(
        "{:<12} {:>8} | {:>7} {:>3} | {:>7} {:>3} | {:>7} {:>3} | {:>7} {:>3}",
        "world", "payload", "base", "blk", "long", "blk", "huff", "blk", "l+h", "blk"
    );
    for r in &rows {
        println!(
            "{:<12} {:>8} | {:>7} {:>3} | {:>7} {:>3} | {:>7} {:>3} | {:>7} {:>3}",
            r.name,
            r.payload,
            r.base,
            blocks_for_len(r.base),
            r.long,
            blocks_for_len(r.long),
            r.huff,
            blocks_for_len(r.huff),
            r.both,
            blocks_for_len(r.both),
        );
    }

    println!();
    println!(
        "{:<12} {:>9} {:>9} {:>9} {:>9}",
        "world", "base ms", "long ms", "huff ms", "encode"
    );
    for r in &rows {
        println!(
            "{:<12} {:>9.2} {:>9.2} {:>9.2}",
            r.name, r.base_ms, r.long_ms, r.huff_ms
        );
    }
}

fn measure(name: String, payload: Vec<u8>, dump: Option<&str>) -> Row {
    let mut table = fastlz::Tables::new();

    let t = std::time::Instant::now();
    let base = {
        let mut dst = vec![0u8; fastlz::bound(payload.len())];
        let n = fastlz::compress(&payload, &mut dst, &mut table).expect("base");
        dst.truncate(n);
        dst
    };
    let base_ms = t.elapsed().as_secs_f64() * 1000.0;
    let mut back = vec![0u8; payload.len()];
    assert_eq!(
        fastlz::decompress(&base, &mut back),
        Some(payload.len()),
        "{name}: base does not decode"
    );
    assert_eq!(back, payload, "{name}: base bytes");

    let t = std::time::Instant::now();
    let long = {
        let mut dst = vec![0u8; fastlz::bound(payload.len())];
        let n = fastlz::compress_long(&payload, &mut dst, &mut table).expect("long");
        dst.truncate(n);
        dst
    };
    let long_ms = t.elapsed().as_secs_f64() * 1000.0;
    let mut back = vec![0u8; payload.len()];
    assert_eq!(
        fastlz::decompress_long(&long, &mut back),
        Some(payload.len()),
        "{name}: long does not decode"
    );
    assert_eq!(back, payload, "{name}: long bytes");

    if let Some(dir) = dump {
        let safe: String = name
            .chars()
            .map(|c| if c.is_ascii_alphanumeric() || c == '-' { c } else { '_' })
            .collect();
        let _ = std::fs::write(std::path::Path::new(dir).join(format!("{safe}.long")), &long);
        let _ = std::fs::write(std::path::Path::new(dir).join(format!("{safe}.base")), &base);
    }

    let t = std::time::Instant::now();
    let huff_only = huff(&base);
    let huff_ms = t.elapsed().as_secs_f64() * 1000.0;
    let both = huff(&long);

    Row {
        name,
        payload: payload.len(),
        base: base.len(),
        long: long.len(),
        huff: huff_only.len(),
        both: both.len(),
        base_ms,
        long_ms,
        huff_ms,
    }
}

fn huff(src: &[u8]) -> Vec<u8> {
    let mut dst = vec![0u8; fastlz::bound_huff(src.len())];
    let n = fastlz::huff_encode(src, &mut dst).expect("huffman encode");
    dst.truncate(n);
    let mut back = vec![0u8; src.len()];
    assert_eq!(
        fastlz::huff_decode(&dst, &mut back),
        Some(src.len()),
        "huffman does not decode"
    );
    assert_eq!(back, src, "huffman bytes");
    dst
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
        out.push((
            if label.is_empty() { file.to_string() } else { label },
            buf,
        ));
    }
    out
}
