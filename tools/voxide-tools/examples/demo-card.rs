//! Build a memory-card image holding demo files, for emulator journeys.
//!
//! Usage: `demo-card <out.mcd> <DEMO*.VXD>...`
//!
//! Each input becomes `BESLES-00000VXDEMO<n>` (1-based, in argument order) with
//! the same 20-byte name and `VOXIDE DEMO` title the game uses, so the card demo
//! list finds them. Inputs are stored byte for byte; run `demo-convert` first if
//! they are not already v3.

use psx_mc::{Card, RamCard};
use voxide_tools::demo;
use voxide_tools::demo_pack;

fn fail(msg: &str) -> ! {
    eprintln!("demo-card: {msg}");
    std::process::exit(1);
}

/// Print the demo files on an existing card: slot, blocks, stored bytes, body
/// codec, stored name and duration. Used to check what an emulator run left
/// behind.
fn list(path: &str) {
    let image = std::fs::read(path).unwrap_or_else(|e| fail(&format!("{path}: {e}")));
    let ram =
        RamCard::from_image(&image).unwrap_or_else(|e| fail(&format!("{path}: {e:?}")));
    let mut card = Card::new(ram);
    let mut list = [psx_mc::Entry {
        name: [0; psx_mc::MAX_NAME_LEN + 1],
        name_len: 0,
        blocks: 0,
    }; psx_mc::DATA_BLOCKS];
    let n = card.list(&mut list).unwrap_or_else(|e| fail(&format!("list: {e:?}")));
    let mut used = 0usize;
    for e in &list[..n] {
        let name = e.name();
        used += e.blocks as usize;
        if !name.starts_with("BESLES-00000VXDEMO") {
            println!("{name:<20} {} blocks (not a demo)", e.blocks);
            continue;
        }
        let mut buf = vec![0u8; 64 * 1024];
        let len = card
            .read(&name, &mut buf)
            .unwrap_or_else(|e| fail(&format!("{name}: {e:?}")));
        match demo_pack::read(&buf[..len]) {
            Some((h, _body, codec)) => println!(
                "{name:<20} slot {:>2} {} blocks {:>6} B codec {} name {:?} {} frames {} ticks",
                h.slot + 1,
                e.blocks,
                len,
                codec,
                String::from_utf8_lossy(&h.world_name),
                h.frame_count,
                h.sim_ticks
            ),
            None => println!("{name:<20} {} blocks {len} B BAD DEMO", e.blocks),
        }
    }
    println!("{used} data blocks used");
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.len() == 2 && args[0] == "--list" {
        list(&args[1]);
        return;
    }
    if args.len() < 2 {
        eprintln!("usage: demo-card <out.mcd> <DEMO*.VXD>...");
        eprintln!("       demo-card --list <card.mcd>");
        std::process::exit(2);
    }
    let out = &args[0];
    let inputs = &args[1..];
    if inputs.len() > demo::MAX_SLOTS {
        fail(&format!("{} demos, at most {} slots", inputs.len(), demo::MAX_SLOTS));
    }
    let mut card = Card::new(RamCard::new());
    card.format().unwrap_or_else(|e| fail(&format!("format: {e:?}")));
    let mut total = 0usize;
    for (i, path) in inputs.iter().enumerate() {
        let mut file = std::fs::read(path).unwrap_or_else(|e| fail(&format!("{path}: {e}")));
        if demo::parse_stored(&file).is_none() {
            fail(&format!("{path}: not a valid demo"));
        }
        // The card file name must name the slot the header carries, or the game
        // lists the demo as `BAD DEMO` (it checks the two agree), so each input
        // is re-slotted to its argument position.
        let slot = i as u8;
        if !demo::patch_slot(&mut file, slot) {
            fail(&format!("{path}: cannot set slot {slot}"));
        }
        let name = format!("BESLES-00000VXDEMO{:02}", slot as usize + 1);
        card.write(&name, "VOXIDE DEMO", &file)
            .unwrap_or_else(|e| fail(&format!("{name}: {e:?}")));
        total += demo::blocks_for_len(file.len());
        println!(
            "{name}: {} bytes, {} blocks",
            file.len(),
            demo::blocks_for_len(file.len())
        );
    }
    card.validate_filesystem()
        .unwrap_or_else(|e| fail(&format!("validate: {e:?}")));
    std::fs::write(out, card.into_inner().image()).unwrap_or_else(|e| fail(&format!("{out}: {e}")));
    println!("{out}: {} demos, {total} blocks", inputs.len());
}
