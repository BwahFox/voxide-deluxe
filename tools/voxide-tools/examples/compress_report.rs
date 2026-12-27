//! What LZSS does to the world payload of a card, file by file.
//!
//! Usage: `compress-report <card.mcd>... [--dump DIR]`
//!
//! `--dump` writes the chain finder's output to `DIR/<card file>.lzss`, so a
//! second tool can ask what an entropy stage on top of it would buy.
//!
//! Reads each world file through `psx_mc` (so an already-compressed file comes
//! back as its original bytes), compresses it with the game's hash-chain finder
//! and prints the stored length and card blocks both ways. The block rule is
//! `demo::blocks_for_len`, the same one the save path preflights with.
use voxide_tools::demo::blocks_for_len;

#[path = "../../../game/src/fastlz.rs"]
mod fastlz;

fn main() {
    let mut paths = Vec::new();
    let mut dump: Option<String> = None;
    let mut args = std::env::args().skip(1);
    while let Some(arg) = args.next() {
        if arg == "--dump" {
            match args.next() {
                Some(dir) => dump = Some(dir),
                None => {
                    eprintln!("--dump needs a directory");
                    std::process::exit(2);
                }
            }
        } else {
            paths.push(arg);
        }
    }
    if paths.is_empty() {
        eprintln!("usage: compress-report <card.mcd>... [--dump DIR]");
        std::process::exit(2);
    }
    println!(
        "{:<10} {:<10} {:>9} {:>7} {:>9} {:>7} {:>8} {:>8}",
        "file", "world", "payload", "blocks", "stored", "blocks", "ratio", "encode"
    );
    for path in &paths {
        let image = match std::fs::read(path) {
            Ok(b) => b,
            Err(e) => {
                eprintln!("{path}: {e}");
                continue;
            }
        };
        for (name, payload) in world_payloads(&image) {
            let (version, world, _dim, _regions) =
                voxide_tools::save::validate_payload(&payload).unwrap_or((0, String::new(), 0, 0));
            let label = if world.is_empty() {
                format!("v{version}")
            } else {
                world
            };
            let mut dst = vec![0u8; fastlz::bound(payload.len())];
            let mut tables = fastlz::Tables::new();
            let start = std::time::Instant::now();
            let clen = fastlz::compress(&payload, &mut dst, &mut tables)
                .unwrap_or(payload.len());
            let elapsed = start.elapsed();
            let (stored, ratio) = if clen < payload.len() {
                (clen, clen as f64 / payload.len() as f64)
            } else {
                (payload.len(), 1.0)
            };
            if let Some(dir) = &dump {
                let out = std::path::Path::new(dir).join(format!("{name}.lzss"));
                if let Err(e) = std::fs::write(&out, &dst[..clen]) {
                    eprintln!("{}: {e}", out.display());
                }
            }
            println!(
                "{:<10} {:<10} {:>9} {:>7} {:>9} {:>7} {:>7.1}% {:>7.2}ms",
                name,
                label,
                payload.len(),
                blocks_for_len(payload.len()),
                stored,
                blocks_for_len(stored),
                ratio * 100.0,
                elapsed.as_secs_f64() * 1000.0
            );
        }
    }
}

/// `(name, payload)` for every world file on the card, payload decompressed.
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
        let Ok(name) = core::str::from_utf8(&e.name[..e.name_len as usize]) else {
            continue;
        };
        if !name.starts_with("BESLES-00000VOXIDE") {
            continue;
        }
        let mut buf = vec![0u8; 140 * 1024];
        let Ok(len) = card.read(name, &mut buf) else {
            continue;
        };
        buf.truncate(len);
        out.push((name.to_string(), buf));
    }
    out
}
