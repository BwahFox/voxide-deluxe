//! `pages_check <card.mcd>...`: every world of a card through the paged store,
//! as the console would load it (11,000 unpacked slots) and save it again. Says
//! what it takes and fails if one edited cell is not the same afterwards.
use std::collections::BTreeMap;
use voxide_tools::edits::{pages::Store, Edits, CAP};

/// Every cell with its blocks in the order a replay sets them: the last stands.
/// A save of 1.4.0 or older can hold a cell twice.
fn cells(s: &mut Store) -> BTreeMap<(u8, i32, i32, i32), Vec<u8>> {
    let mut m: BTreeMap<_, Vec<u8>> = BTreeMap::new();
    s.for_each(|d, x, y, z, b| m.entry((d, x, y, z)).or_default().push(b));
    m
}

fn main() {
    println!("{:34} {:>8} {:>7} {:>7} {:>7} {:>5}", "world", "cells", "edits", "before", "after", "pages");
    for path in std::env::args().skip(1) {
        let image = std::fs::read(&path).unwrap();
        for (name, payload) in world_payloads(&image) {
            let Some(at) = voxide_tools::save::edits_offset_of(&payload) else { continue };
            let Some(len) = Edits::validate_packed(&payload[at..]) else { continue };
            let src = &payload[at..at + len];
            let mut plain = Box::new(Edits::new());
            if plain.read_packed_direct(src, |b| b).is_none() {
                println!("{path} {name}: 1.4.0 refuses it");
                continue;
            }
            let mut want: BTreeMap<_, Vec<u8>> = BTreeMap::new();
            plain.for_each(|d, x, y, z, b| want.entry((d, x, y, z)).or_default().push(b));
            for (at, v) in want.iter().filter(|(_, v)| v.len() > 1).take(6) {
                println!("  twice in the old save: {at:?} {v:?}");
            }
            let mut s = Box::new(Store::new());
            s.hot.held_back = CAP - 11_000;
            s.read_old(src, |b| b).expect("does not load");
            assert!(cells(&mut s) == want, "{path} {name}: loaded wrong");
            let mut out = vec![0; 200_000];
            let n = s.write(&mut out, &mut |_| {});
            assert!(n > 0, "{path} {name}: does not fit");
            let mut t = Box::new(Store::new());
            t.hot.held_back = CAP - 11_000;
            assert_eq!(t.read(&out[..n]), Some(n));
            assert!(cells(&mut t) == want, "{path} {name}: saved wrong");
            let stem = path.rsplit('/').next().unwrap();
            println!("{:34} {:8} {:7} {:7} {:7} {:5}", format!("{stem} {}", &name[name.len() - 2..]), want.len(), s.len(), len, n, s.pages());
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
