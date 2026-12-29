//! `page_sizes <card.mcd>`: how many edits the pages of a saved world hold.
use voxide_tools::edits::pages::Store;
fn main() {
    let path = std::env::args().nth(1).unwrap();
    for (name, payload) in world_payloads(&std::fs::read(path).unwrap()) {
        let at = voxide_tools::save::edits_offset_of(&payload).unwrap();
        let mut s = Box::new(Store::new());
        if s.read(&payload[at..]).is_none() {
            continue;
        }
        let mut c: Vec<u16> = s.counts().to_vec();
        c.sort();
        let at = |p: usize| c[(c.len() - 1) * p / 100];
        println!("{name}: {} pages, edits in one: half {}, 90% {}, 99% {}, most {}", c.len(), at(50), at(90), at(99), at(100));
        println!("  biggest: {:?}", c.iter().rev().take(24).collect::<Vec<_>>());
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
