//! Dump a card's edit records, one a line, for the codec lab.
//!
//! Usage: `recs-dump OUTDIR <card.mcd|payload.voxs>...`
fn main() {
    let mut args = std::env::args().skip(1);
    let dir = args.next().expect("OUTDIR");
    for path in args {
        let image = std::fs::read(&path).expect("read");
        let stem = std::path::Path::new(&path).file_stem().unwrap().to_string_lossy().replace(' ', "_");
        let mut worlds = world_payloads(&image);
        if worlds.is_empty() && image.starts_with(b"VOXS") {
            worlds.push(("raw".into(), image));
        }
        for (name, payload) in worlds {
            let Some(at) = voxide_tools::save::edits_offset_of(&payload) else {
                eprintln!("{path} {name}: no edits");
                continue;
            };
            let mut ed = Box::new(voxide_tools::edits::Edits::new());
            if ed.read_packed(&payload[at..], |b| b).is_none() {
                eprintln!("{path} {name}: rejected");
                continue;
            }
            let mut out = String::new();
            for i in 0..ed.len() {
                let r = ed.raw(i).map(|v| v.to_string()).join(" ");
                out.push_str(&r);
                out.push('\n');
            }
            println!("{stem} {name} payload {} edits {} packed {}", payload.len(), ed.len(), ed.packed_bytes());
            std::fs::write(format!("{dir}/{stem}-{name}.recs"), out).unwrap();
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
