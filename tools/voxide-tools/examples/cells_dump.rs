//! Load a card's world into the game's own edit store and dump the cells it
//! ends up holding, so a load can be compared against an independent parse of
//! the same bytes.
//!
//! Usage: `cells-dump <card.mcd> [--parser] [--world <file>]`
//!
//! `--parser` reads the edit section with `voxide_tools::save::world_cells`
//! (a second implementation) instead of `Edits::read_packed`. Diffing the two
//! outputs tells a repack apart from a load that drops records.
use std::collections::HashMap;

fn main() {
    let mut args = std::env::args().skip(1);
    let Some(path) = args.next() else {
        eprintln!("usage: cells-dump <card.mcd> [--parser] [--world <file>]");
        std::process::exit(2);
    };
    let mut parser = false;
    let mut resave = false;
    let mut compact = false;
    let mut filter: Option<String> = None;
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--parser" => parser = true,
            "--resave" => resave = true,
            "--compact" => compact = true,
            "--world" => filter = args.next(),
            other => {
                eprintln!("unknown argument {other}");
                std::process::exit(2);
            }
        }
    }
    let image = std::fs::read(&path).expect("read card");
    if parser {
        for (name, cells) in voxide_tools::save::world_cells(&image, filter.as_deref())
            .expect("parse")
        {
            eprintln!("{name}: {} cells", cells.len());
            for ((dim, x, y, z), b) in cells {
                println!("{dim},{x},{y},{z},{b}");
            }
        }
        return;
    }

    // The store path: read the file, find the edit section, load it.
    let payload = world_payload(&image, filter.as_deref()).expect("world payload");
    let at = voxide_tools::save::edits_offset_of(&payload).expect("edits offset");
    let mut ed = voxide_tools::edits::Edits::new();
    let len = ed
        .read_packed(&payload[at..], |b| b)
        .expect("read_packed rejected the section");
    let mut cells: HashMap<(u8, i32, i32, i32), u8> = HashMap::new();
    let mut n = 0usize;
    ed.for_each(|dim, x, y, z, b| {
        cells.insert((dim, x, y, z), b);
        n += 1;
    });
    eprintln!("store after load: {} cells ({len} B section)", cells.len());
    if compact {
        let merged = {
            let mut tick = |_: usize| {};
            ed.compact_for_card_ticked(&mut tick)
        };
        eprintln!("compact_for_card folded {merged} cells");
        let mut after: HashMap<(u8, i32, i32, i32), u8> = HashMap::new();
        ed.for_each(|dim, x, y, z, b| {
            after.insert((dim, x, y, z), b);
        });
        report("load -> compact", &cells, &after);
    }
    if resave {
        let mut buf = vec![0u8; 160 * 1024];
        let written = ed.write_packed(&mut buf);
        eprintln!("write_packed: {written} B");
        let mut back = voxide_tools::edits::Edits::new();
        back.read_packed(&buf[..written], |b| b).expect("reload");
        let mut after: HashMap<(u8, i32, i32, i32), u8> = HashMap::new();
        back.for_each(|dim, x, y, z, b| {
            after.insert((dim, x, y, z), b);
        });
        report("save -> reload", &cells, &after);
    }
    for ((dim, x, y, z), b) in cells {
        println!("{dim},{x},{y},{z},{b}");
    }
}

fn report(
    what: &str,
    a: &HashMap<(u8, i32, i32, i32), u8>,
    b: &HashMap<(u8, i32, i32, i32), u8>,
) {
    let (missing, added, changed, sample) = voxide_tools::save::cell_diff(a, b);
    eprintln!(
        "{what}: {} -> {} cells; {missing} missing, {added} added, {changed} changed",
        a.len(),
        b.len()
    );
    for (dim, x, y, z, before, after) in sample {
        eprintln!("   d{dim} {x},{y},{z}: {before} -> {after}");
    }
}

fn world_payload(image: &[u8], filter: Option<&str>) -> Option<Vec<u8>> {
    let dev = psx_mc::RamCard::from_image(image).ok()?;
    let mut list = [psx_mc::Entry {
        name: [0; psx_mc::MAX_NAME_LEN + 1],
        name_len: 0,
        blocks: 0,
    }; psx_mc::DATA_BLOCKS];
    let mut card = psx_mc::Card::new(dev);
    let n = card.list(&mut list).ok()?;
    for e in &list[..n] {
        let name = core::str::from_utf8(&e.name[..e.name_len as usize]).ok()?;
        if !name.starts_with("BESLES-00000VOXIDE") {
            continue;
        }
        if let Some(f) = filter {
            if name != f {
                continue;
            }
        }
        let mut buf = vec![0u8; 140 * 1024];
        let len = card.read(name, &mut buf).ok()?;
        buf.truncate(len);
        return Some(buf);
    }
    None
}
