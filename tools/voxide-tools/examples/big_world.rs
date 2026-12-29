//! `big_world OUT.mcd <card.mcd>...`: the first world of the first card with
//! the worlds of the others (and then all of them again) set down beside it
//! until the card is full. For finding out how much fits and how it plays.
use voxide_tools::edits::{pages::{Store, LIMIT}, Edits};

/// Move a v28 section `by` chunks along x, or None if that leaves the world.
fn shifted(src: &[u8], by: i32) -> Option<Vec<u8>> {
    let mut plain = Box::new(Edits::new());
    plain.read_packed_direct(src, |b| b)?;
    let mut out = Box::new(Edits::new());
    if !plain.shift_x_into(by * 16, &mut out) {
        return None;
    }
    let mut buf = vec![0; 200_000];
    let n = out.write_packed(&mut buf);
    out.clear();
    buf.truncate(n);
    (n > 0).then_some(buf)
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let image = std::fs::read(&args[1]).unwrap();
    let mut worlds = Vec::new();
    for path in &args[1..] {
        for (name, payload) in world_payloads(&std::fs::read(path).unwrap()) {
            let at = voxide_tools::save::edits_offset_of(&payload).unwrap();
            if let Some(n) = Edits::validate_packed(&payload[at..]) {
                worlds.push((name, payload[at..at + n].to_vec()));
            }
        }
    }
    let mut s = Box::new(Store::new());
    let mut best = Vec::new();
    let (mut edits, mut spot) = (0, 0);
    for _ in 0..8 {
        for (name, src) in &worlds {
            // 0, 40, -40, 80, ... chunks from the middle.
            let by = (spot + 1) / 2 * 40 * if spot % 2 == 1 { 1 } else { -1 };
            spot += 1;
            let Some(src) = shifted(src, by) else { continue };
            s.append_old(&src, |b| b).expect("does not fit beside the rest");
            let mut out = vec![0; 200_000];
            let n = s.write(&mut out, &mut |_| {});
            if n == 0 || n > LIMIT {
                // Take it out again; a smaller one may still go in.
                s.read(&best).unwrap();
                spot -= 1;
                continue;
            }
            out.truncate(n);
            println!("{name} at chunk {by}: {} edits, {n} bytes, {} pages", s.len(), s.pages());
            (best, edits) = (out, s.len());
        }
    }
    let card = voxide_tools::save::with_pages(&image, &worlds[0].0, &best, edits).unwrap();
    std::fs::write(&args[0], card).unwrap();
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
