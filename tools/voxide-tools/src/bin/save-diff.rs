//! Compare the world cells of two PS1 memory-card images.
//!
//! Usage: `save-diff <a.mcd> <b.mcd> [--world <card-file-name>] [--dump out.csv]`
//!
//! A save that repacks the edit store changes the *records*; a save that loses
//! edits changes the *cells*. This prints which one happened, so "the world got
//! smaller" can be told apart from "the world got smaller and something went
//! missing". Exits 0 when the cell sets are identical, 1 when they differ.
//!
//! `--dump out.csv` writes `dim,x,y,z,block_here,block_there` for every
//! different cell, 255 for a cell that is absent on that side, so a run of
//! dropped cells can be grouped into the record shapes it came from.
use std::collections::HashMap;

fn main() {
    let mut args = std::env::args().skip(1);
    let (Some(a_path), Some(b_path)) = (args.next(), args.next()) else {
        eprintln!("usage: save-diff <a.mcd> <b.mcd> [--world <file>]");
        std::process::exit(2);
    };
    let mut filter: Option<String> = None;
    let mut dump: Option<String> = None;
    while let Some(arg) = args.next() {
        if arg == "--dump" {
            match args.next() {
                Some(path) => dump = Some(path),
                None => {
                    eprintln!("--dump needs a file name");
                    std::process::exit(2);
                }
            }
        } else if arg == "--world" {
            match args.next() {
                Some(name) => filter = Some(name),
                None => {
                    eprintln!("--world needs a card file name");
                    std::process::exit(2);
                }
            }
        } else {
            eprintln!("unknown argument {arg}");
            std::process::exit(2);
        }
    }
    let a_image = read(&a_path);
    let b_image = read(&b_path);
    let a = match voxide_tools::save::world_cells(&a_image, filter.as_deref()) {
        Ok(v) => v,
        Err(e) => fail(&a_path, e),
    };
    let b = match voxide_tools::save::world_cells(&b_image, filter.as_deref()) {
        Ok(v) => v,
        Err(e) => fail(&b_path, e),
    };
    if a.is_empty() || b.is_empty() {
        eprintln!("save-diff: no world files matched");
        std::process::exit(1);
    }
    let bmap: HashMap<&str, &HashMap<(u8, i32, i32, i32), u8>> =
        b.iter().map(|(n, m)| (n.as_str(), m)).collect();
    let mut differ = false;
    for (name, cells) in &a {
        let Some(other) = bmap.get(name.as_str()) else {
            println!("{name}: only in {a_path}");
            differ = true;
            continue;
        };
        let (missing, added, changed, sample) =
            voxide_tools::save::cell_diff(cells, other);
        println!(
            "{name}: {} cells here, {} there; {missing} missing, {added} added, {changed} changed",
            cells.len(),
            other.len()
        );
        for (dim, x, y, z, before, after) in sample {
            println!("   d{dim} {x},{y},{z}: {before} -> {after}");
        }
        if let Some(path) = &dump {
            let mut out = String::new();
            for (k, va) in cells {
                let vb = other.get(k);
                if vb != Some(va) {
                    out.push_str(&format!(
                        "{},{},{},{},{},{}\n",
                        k.0,
                        k.1,
                        k.2,
                        k.3,
                        va,
                        vb.copied().unwrap_or(255)
                    ));
                }
            }
            std::fs::write(path, out).expect("write dump");
        }
        if missing + added + changed > 0 {
            differ = true;
        }
    }
    for (name, _) in &b {
        if !a.iter().any(|(n, _)| n == name) {
            println!("{name}: only in {b_path}");
            differ = true;
        }
    }
    std::process::exit(if differ { 1 } else { 0 });
}

fn read(path: &str) -> Vec<u8> {
    match std::fs::read(path) {
        Ok(b) => b,
        Err(e) => {
            eprintln!("save-diff: {path}: {e}");
            std::process::exit(1);
        }
    }
}

fn fail(path: &str, e: String) -> ! {
    eprintln!("save-diff: {path}: {e}");
    std::process::exit(1);
}
