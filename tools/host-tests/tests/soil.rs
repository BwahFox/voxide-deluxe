//! `soil_turns` (`game/src/world.rs`) against the cell by cell rule: bare soil takes grass from any
//! of the 26 cells around it, or snow if there is no grass.

mod common;

const HARNESS: &str = r#"
#![allow(static_mut_refs, dead_code, unused)]
const AIR: u8 = 0; const GRASS: u8 = 1; const DIRT: u8 = 2; const SNOW: u8 = 9;
const CWU: usize = 16; const CH: i32 = 128;
#[derive(Copy, Clone)] struct Chunk { loaded: bool, cx: i32, cz: i32 }
static mut CHUNKS: [Chunk; 4] = [Chunk { loaded: false, cx: 0, cz: 0 }; 4];
static mut CELLS: Vec<Vec<u8>> = Vec::new();
static mut RUNS: Vec<Vec<Vec<u8>>> = Vec::new();
fn slot(cx: i32, cz: i32) -> usize { ((cz & 1) * 2 + (cx & 1)) as usize }
// A column is two lists of runs, over and under CUT, as in rle.rs.
mod rle {
    pub const CUT: usize = 56;
    pub fn col_ptr(s: usize, c: usize) -> *const u8 { unsafe { super::RUNS[s][c].as_ptr() } }
    pub fn low_ptr(s: usize, c: usize) -> *const u8 { unsafe { super::RUNS[s][256 + c].as_ptr() } }
}
//CODE
fn get(x: i32, y: i32, z: i32) -> u8 {
    let s = slot(x >> 4, z >> 4);
    unsafe {
        let c = CHUNKS[s];
        if y < 0 || y >= CH || !c.loaded || c.cx != x >> 4 || c.cz != z >> 4 { return AIR; }
        CELLS[s][(y << 8 | (z & 15) << 4 | x & 15) as usize]
    }
}
fn near(x: i32, y: i32, z: i32, kind: u8) -> bool {
    (0..27).any(|k| k != 13 && get(x + k % 3 - 1, y + k / 9 - 1, z + k / 3 % 3 - 1) == kind)
}
fn main() {
    let mut r = 0x1234_5678u32;
    let mut n = |m: u32| { r ^= r << 13; r ^= r >> 17; r ^= r << 5; r % m };
    let mut seen = [0; 10];
    for round in 0..40 {
        unsafe {
            CELLS.clear(); RUNS.clear();
            for s in 0..4 {
                // One is not loaded, one holds another place's blocks.
                CHUNKS[s] = Chunk { loaded: n(6) != 0, cx: s as i32 & 1, cz: s as i32 >> 1 };
                if n(6) == 0 { CHUNKS[s].cx += 2; }
                let rare = 4 + n(150);
                let mut b = AIR;
                let mut cells = vec![AIR; 256 * 128];
                for c in 0..256 { for y in 0..128 {
                    if n(3) == 0 { b = match n(rare) { 0 => GRASS, 1 | 2 => SNOW, k if k & 1 == 0 => AIR, _ => 3 }; }
                    cells[y << 8 | c] = b;
                } }
                RUNS.push((0..512).map(|c| {
                    let (c, rows) = if c < 256 { (c, rle::CUT..128) } else { (c - 256, 0..rle::CUT) };
                    let mut runs: Vec<u8> = Vec::new();
                    for y in rows.rev() {
                        let b = cells[y << 8 | c];
                        if runs.len() > 0 && runs[runs.len() - 2] == b { *runs.last_mut().unwrap() += 1; } else { runs.extend([b, 1]); }
                    }
                    runs
                }).collect());
                CELLS.push(cells);
            }
        }
        for _ in 0..4000 {
            let (x, z) = (n(34) as i32 - 1, n(34) as i32 - 1);
            let y = match n(8) { 0 => 0, 1 => 127, 2 => 54 + n(4) as i32, _ => n(128) as i32 };
            // The soil itself is dirt, so its own cell never counts.
            if matches!(get(x, y, z), GRASS | SNOW) { continue; }
            let want = if near(x, y, z, GRASS) { GRASS } else if near(x, y, z, SNOW) { SNOW } else { AIR };
            assert_eq!(soil_turns(x, y, z), want, "round {round} at {x} {y} {z}");
            seen[want as usize] += 1;
        }
    }
    assert!(seen[0] > 1000 && seen[1] > 1000 && seen[9] > 1000, "{seen:?}");
}
"#;

#[test]
fn soil_takes_what_the_cells_around_it_hold() {
    let source = std::fs::read_to_string(common::root().join("game/src/world.rs")).unwrap();
    let item = |head: &str| {
        let a = source.find(head).unwrap();
        &source[a..a + source[a..].find("\n}\n").unwrap() + 3]
    };
    let code = format!("{}{}", item("fn soil_turns("), item("pub fn column_any("));
    let scratch = common::Scratch::new("voxide-soil-");
    common::compile_and_run(&scratch, &HARNESS.replace("//CODE", &code), &["--edition=2021", "-O"], &[], &common::root());
}
