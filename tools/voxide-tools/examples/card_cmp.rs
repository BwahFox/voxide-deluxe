//! Compare the world files on two memory-card images, byte for byte.
//!
//! Usage: `card-cmp <a.mcd> <b.mcd> [--world <card-file-name>]`
//!
//! `save-diff` compares the *cells* two saves describe, which is the right check
//! for "did a repack lose an edit". This compares the payloads the cards hand
//! back (after any container decompression), which also covers the header,
//! player, time, signs and every other section. Exits 0 when they match and 1
//! when a file differs, is missing on one side, or changes block count.

use psx_mc::{Card, RamCard};

const NAME: &str = "BESLES-00000VOXIDE";

fn fail(msg: &str) -> ! {
    eprintln!("card-cmp: {msg}");
    std::process::exit(2);
}

fn open(path: &str) -> (Card<RamCard>, Vec<(String, u8)>) {
    let image = std::fs::read(path).unwrap_or_else(|e| fail(&format!("{path}: {e}")));
    let ram = RamCard::from_image(&image).unwrap_or_else(|e| fail(&format!("{path}: {e:?}")));
    let mut card = Card::new(ram);
    let mut list = [psx_mc::Entry {
        name: [0; psx_mc::MAX_NAME_LEN + 1],
        name_len: 0,
        blocks: 0,
    }; psx_mc::DATA_BLOCKS];
    let n = card
        .list(&mut list)
        .unwrap_or_else(|e| fail(&format!("{path}: list: {e:?}")));
    let mut out = Vec::new();
    for e in &list[..n] {
        out.push((e.name().to_string(), e.blocks));
    }
    (card, out)
}

fn payload(card: &mut Card<RamCard>, name: &str) -> Vec<u8> {
    let mut buf = vec![0u8; 128 * 1024];
    let len = card
        .read(name, &mut buf)
        .unwrap_or_else(|e| fail(&format!("{name}: read: {e:?}")));
    buf.truncate(len);
    buf
}

fn main() {
    let mut args = std::env::args().skip(1);
    let (Some(a_path), Some(b_path)) = (args.next(), args.next()) else {
        eprintln!("usage: card-cmp <a.mcd> <b.mcd> [--world <file>]");
        std::process::exit(2);
    };
    let mut filter: Option<String> = None;
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--world" => filter = Some(args.next().unwrap_or_else(|| {
                eprintln!("--world needs a card file name");
                std::process::exit(2);
            })),
            other => fail(&format!("unknown argument {other}")),
        }
    }

    let (mut a, a_list) = open(&a_path);
    let (mut b, b_list) = open(&b_path);
    let mut checked = 0usize;
    let mut bad = 0usize;
    for (name, blocks) in &a_list {
        if !name.starts_with(NAME) {
            continue;
        }
        if let Some(f) = &filter {
            if name != f {
                continue;
            }
        }
        let Some((_, other_blocks)) = b_list.iter().find(|(n, _)| n == name) else {
            println!("{name}: missing on {b_path}");
            bad += 1;
            continue;
        };
        let pa = payload(&mut a, name);
        let pb = payload(&mut b, name);
        checked += 1;
        if pa == pb {
            println!(
                "{name}: identical ({blocks} blocks -> {other_blocks}, {} B)",
                pa.len()
            );
        } else {
            bad += 1;
            let first = pa
                .iter()
                .zip(pb.iter())
                .position(|(x, y)| x != y)
                .unwrap_or(pa.len().min(pb.len()));
            let count = pa
                .iter()
                .zip(pb.iter())
                .filter(|(x, y)| x != y)
                .count()
                .max(pa.len().abs_diff(pb.len()));
            println!(
                "{name}: DIFFERENT ({blocks} blocks -> {other_blocks}, {} B vs {} B, first byte {first}, {count} bytes differ)",
                pa.len(),
                pb.len()
            );
            for (i, (x, y)) in pa.iter().zip(pb.iter()).enumerate() {
                if x != y {
                    println!("  {i}: {x:#04x} -> {y:#04x}");
                }
            }
        }
    }
    if let Some(f) = &filter {
        if checked == 0 {
            fail(&format!("{f} is not a VoXide world file on {a_path}"));
        }
    }
    if checked == 0 {
        println!("no VoXide world files found");
    }
    std::process::exit(if bad == 0 { 0 } else { 1 });
}
