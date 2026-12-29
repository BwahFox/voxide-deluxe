//! Work out the edit coder's starting odds from real worlds.
//!
//! Usage: `train_odds [--test] <card.mcd>...`: writes `game/src/pageodds.rs`'s
//! text to standard output, or with `--test` prints what each world packs to.
//! Every world counts the same whatever its size, so a big one does not decide.
use voxide_tools::edits::{pages, Edits};

fn main() {
    let mut args: Vec<String> = std::env::args().skip(1).collect();
    let test = args.first().is_some_and(|a| a == "--test");
    if test {
        args.remove(0);
    }
    let mut odds = vec![[0.4f64; 2]; pages::ODDS];
    for path in &args {
        for (name, payload) in world_payloads(&std::fs::read(path).expect("read")) {
            let Some(at) = voxide_tools::save::edits_offset_of(&payload) else { continue };
            let mut ed = Box::new(Edits::new());
            if ed.read_packed(&payload[at..], |b| b).is_none() {
                continue;
            }
            if test {
                let mut st = Box::new(pages::Store::new());
                let old = st.read_old(&payload[at..], |b| b).expect("old");
                let mut out = vec![0u8; 200_000];
                let n = st.write(&mut out, &mut |_| {});
                println!("{:24} {name} edits {:6} was {old:6} now {n:6} {:.2} a record", path.rsplit('/').next().unwrap(), st.len(), n as f64 / st.len() as f64);
                continue;
            }
            let mut c = Box::new([[0u32; 2]; pages::ODDS]);
            pages::tally(&ed, &mut c);
            let w = 1.0 / (ed.len() as f64).max(50.0).sqrt();
            for (o, c) in odds.iter_mut().zip(c.iter()) {
                o[0] += c[0] as f64 * w;
                o[1] += c[1] as f64 * w;
            }
        }
    }
    if test {
        return;
    }
    println!("//! Starting odds of the edit coder: chances of a one, in 4096ths.\n//! Written by `tools/voxide-tools/examples/train_odds.rs`; do not edit.\nuse super::ODDS;\n\npub const START: [u16; ODDS] = [");
    for line in odds.chunks(16) {
        let v: Vec<String> = line.iter().map(|o| ((o[1] / (o[0] + o[1]) * 4096.0) as u32).clamp(120, 3976).to_string()).collect();
        println!("    {},", v.join(", "));
    }
    println!("];");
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
