//! Build a memory-card image holding one world file, optionally compressed.
//!
//! Usage: `pack_card <payload.voxs> <out.mcd> [--plain]`. A `--plain` card
//! stores the payload verbatim (what the game writes today); otherwise it goes
//! through `Card::write_compressed`, the path the save experiment uses.
//! The file is written as slot 01 with the shipping name and title, and no
//! settings file, so the card has room for a re-save of either shape.
use psx_mc::{Card, RamCard, SaveIcon};

const WORLD: &str = "BESLES-00000VOXIDE01";
const TITLE: &str = "VOXIDE DELUXE";
const CARD_SIZE: usize = 128 * 1024;

fn main() {
    let mut args = std::env::args().skip(1);
    let src = args.next().expect("usage: pack_card <payload.voxs> <out.mcd> [--plain]");
    let out = args.next().expect("out.mcd");
    let plain = args.any(|a| a == "--plain");
    let payload = std::fs::read(&src).expect("read payload");
    let mut card = Card::new(RamCard::new());
    card.format().expect("format");
    let icon = SaveIcon::new([0u16; 16], [0u8; 128]);
    if plain {
        card.write_with_icon(WORLD, TITLE, &payload, &icon)
            .expect("write plain");
    } else {
        let mut scratch = vec![0u8; 32 * 1024];
        card.write_compressed(WORLD, TITLE, &payload, &mut scratch)
            .expect("write compressed");
    }
    std::fs::write(&out, card.device().image()).expect("write mcd");
    let mut list = [psx_mc::Entry {
        name: [0; psx_mc::MAX_NAME_LEN + 1],
        name_len: 0,
        blocks: 0,
    }; psx_mc::DATA_BLOCKS];
    let mut card = Card::new(RamCard::from_image(&std::fs::read(&out).unwrap()).unwrap());
    let n = card.list(&mut list).expect("list");
    for e in &list[..n] {
        let name = core::str::from_utf8(&e.name[..e.name_len as usize]).unwrap_or("?");
        println!("{name}: {} blocks", e.blocks);
    }
    // Round trip through the container the game reads: same bytes out?
    let image = std::fs::read(&out).unwrap();
    let mut card = Card::new(RamCard::from_image(&image).unwrap());
    let mut buf = vec![0u8; payload.len()];
    let n = card.read(WORLD, &mut buf).expect("read");
    let identical = n == payload.len() && buf[..n] == payload[..];
    println!("round trip: {n} B, {}", if identical { "IDENTICAL" } else { "MISMATCH" });

    println!(
        "{} -> {} B payload in a {} byte card",
        payload.len(),
        std::fs::metadata(&out).map(|m| m.len()).unwrap_or(CARD_SIZE as u64),
        CARD_SIZE
    );
}
