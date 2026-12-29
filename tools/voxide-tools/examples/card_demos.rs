//! `card_demos <card.mcd> OUTDIR`: copy the recordings on a card to files.
fn main() {
    let mut args = std::env::args().skip(1);
    let (card, dir) = (args.next().expect("card"), args.next().expect("OUTDIR"));
    for (name, data) in files(&std::fs::read(card).expect("read")) {
        if data.starts_with(b"VXDM") {
            let out = format!("{dir}/{name}.VXD");
            std::fs::write(&out, &data).expect("write");
            println!("{out} {} bytes", data.len());
        }
    }
}

/// `(name, payload)` for every file on the card, payload decompressed.
fn files(image: &[u8]) -> Vec<(String, Vec<u8>)> {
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
        if !name.starts_with("BESLES-00000VX") {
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
