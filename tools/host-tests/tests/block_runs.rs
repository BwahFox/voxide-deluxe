//! The chunks' blocks as shared runs (`game/src/world/rle.rs`) against plain arrays:
//! packing, single and bulk edits, moving regions about, and an arena too small for all.

mod common;

/// What rle.rs takes from world.rs, and the checks. The arena is the splitscreen one.
const HARNESS: &str = r#"
#![allow(static_mut_refs, dead_code, unused)]
#![feature(optimize_attribute)]
pub mod duo { pub const ON: bool = true; }
pub const CWU: usize = 16;
pub const CHU: usize = 128;
pub const CHUNK_VOL: usize = CWU * CWU * CHU;
pub const NCHUNKS: usize = 9;
pub const AIR: u8 = 0;
pub const DIRT: u8 = 2;
pub const LEAVES: u8 = 5;
pub const CLS_MESH: u8 = 1;
pub static BCLASS: [u8; 256] = [0; 256];
pub static mut GEN_SCRATCH: [u8; CHUNK_VOL] = [0; CHUNK_VOL];
pub static mut LOST: [bool; NCHUNKS] = [false; NCHUNKS];
pub static mut GAVE_UP: u32 = 0;
pub fn chunks() -> usize { NCHUNKS }
pub fn is_cross_plant(_: u8) -> bool { false }
pub fn gen_give_up() { unsafe { GAVE_UP += 1 } }
/// Throw out the highest other slot.
pub fn shed(keep: usize) -> bool {
    unsafe {
        for s in (0..NCHUNKS).rev() {
            if s != keep && !LOST[s] && rle::held(s) {
                LOST[s] = true;
                rle::free(s);
                return true;
            }
        }
        false
    }
}
mod rle {
    use super::*;
    //RLE
    pub fn check(s: usize, model: &[u8]) {
        unsafe {
            for i in 0..CHUNK_VOL {
                assert_eq!(rget(s, i), model[i], "slot {s} column {} y {}", i & 255, i >> 8);
            }
            assert!(COL_OFF[s][PARTS] as u32 <= RCAP[s] && RBASE[s] + RCAP[s] <= BLK_BYTES as u32);
            let mut used = std::collections::BTreeMap::new();
            for c in 0..PARTS {
                let o = COL_OFF[s][c] as usize;
                let (mut n, mut left) = (0, if c < COLS { CHU - CUT } else { CUT });
                while left > 0 {
                    left -= BLK[RBASE[s] as usize + o + n + 1] as usize;
                    n += 2;
                }
                used.insert(o, n);
            }
            // Every byte in use belongs to one column's runs: no holes, no overlaps.
            let mut at = 0;
            for (o, n) in used {
                assert_eq!(o, at);
                at += n;
            }
            assert_eq!(at, COL_OFF[s][PARTS] as usize);
            // The other readers of the runs.
            for c in 0..COLS {
                let mut col = [0; CHU];
                col_unpack(s, c, &mut col);
                assert!((0..CHU).all(|y| col[y] == model[y << 8 | c]));
                let mut span = [9; 40];
                let y0 = (c as i32 * 7) % 150 - 20;
                col_span(s, c, y0, &mut span);
                for (k, b) in span.into_iter().enumerate() {
                    let y = y0 + k as i32;
                    assert_eq!(b, if (0..128).contains(&y) { model[(y as usize) << 8 | c] } else { AIR });
                }
                let (from, n) = (c * 113 % 100 << 8 | c, 1000);
                let want = (0..n).find(|&k| matches!(model[from + k], 3 | 6)).unwrap_or(n);
                assert_eq!(find_either(s, from, n, 3, 6), want);
            }
        }
    }
    pub fn bytes(s: usize) -> usize { unsafe { COL_OFF[s][PARTS] as usize } }
    pub fn short() -> u32 { unsafe { BLK_SHORT } }
}
struct R(u32);
impl R {
    fn n(&mut self, n: usize) -> usize {
        self.0 ^= self.0 << 13; self.0 ^= self.0 >> 17; self.0 ^= self.0 << 5;
        self.0 as usize % n
    }
}
/// `kinds` different columns; a chunk of a tower has few, one of caves many.
fn chunk(r: &mut R, kinds: usize, cuts: usize) -> Vec<u8> {
    let cols: Vec<Vec<u8>> = (0..kinds).map(|_| {
        let mut c = vec![0u8; CHU];
        for _ in 0..cuts {
            let (a, b, k) = (r.n(CHU), r.n(CHU), r.n(7) as u8);
            c[a.min(b)..=a.max(b)].fill(k);
        }
        c
    }).collect();
    let mut out = vec![0; CHUNK_VOL];
    for c in 0..256 {
        let k = r.n(kinds);
        for y in 0..CHU { out[y << 8 | c] = cols[k][y]; }
    }
    out
}
fn pack(s: usize, m: &[u8]) -> bool {
    unsafe {
        GEN_SCRATCH.copy_from_slice(m);
        (0..16).all(|b| rle::pack_cols(s, b * 16, b * 16 + 16))
    }
}
fn main() {
    let mut r = R(0x1234_5678);
    // Towers: all nine fit, though not as columns of their own.
    let mut m: Vec<Vec<u8>> = (0..NCHUNKS).map(|_| chunk(&mut r, 40, 40)).collect();
    let mut apart = 0;
    for s in 0..NCHUNKS {
        assert!(pack(s, &m[s]));
        apart += 512 + 2 * (0..CHUNK_VOL - 256).filter(|&i| m[s][i] != m[s][i + 256]).count();
    }
    let held: usize = (0..NCHUNKS).map(rle::bytes).sum();
    assert!(held * 4 < apart, "{held} of {apart}");
    for s in 0..NCHUNKS { rle::check(s, &m[s]); }
    for round in 0..60 {
        for _ in 0..400 {
            let s = r.n(NCHUNKS);
            if unsafe { LOST[s] } { continue; }
            if r.n(8) == 0 {
                // A blast: the same rows out of a square of columns.
                let (x, z, w, y0) = (r.n(12), r.n(12), 1 + r.n(5), r.n(140) as i32 - 8);
                let mask = (r.n(1 << 30) as u32) << 2 | r.n(4) as u32;
                for c in (z..(z + w).min(16)).flat_map(|z| (x..(x + w).min(16)).map(move |x| z << 4 | x)) {
                    rle::rset_mask(s, c, y0, mask, 0);
                    for k in 0..32 {
                        let y = y0 + k;
                        if mask >> k & 1 != 0 && (0..CHU as i32).contains(&y) { m[s][(y as usize) << 8 | c] = 0; }
                    }
                }
            } else {
                let (i, b) = (r.n(CHUNK_VOL), r.n(7) as u8);
                rle::rset(s, i, b);
                // And sometimes back, or the same beside it.
                m[s][i] = b;
                if i & 15 < 15 && r.n(2) == 0 { rle::rset(s, i + 1, b); m[s][i + 1] = b; }
            }
        }
        for s in 0..NCHUNKS {
            if unsafe { !LOST[s] } { rle::check(s, &m[s]); }
        }
        // One comes in anew; a lost one gets its turn again.
        let s = r.n(NCHUNKS);
        rle::free(s);
        let (kinds, cuts) = (1 + r.n(256), 1 + r.n(30));
        m[s] = chunk(&mut r, kinds, cuts);
        unsafe { LOST[s] = false; }
        let mut tries = 0;
        while !pack(s, &m[s]) {
            tries += 1;
            assert!(tries < NCHUNKS, "no room though the others made way");
        }
        rle::check(s, &m[s]);
    }
    let lost = unsafe { LOST.iter().filter(|l| **l).count() };
    println!("{held} bytes of {apart}, {lost} chunks lost at the end, {} times full", rle::short());
    // More than the whole arena: refused, and nobody else is harmed by it.
    let big: Vec<u8> = (0..CHUNK_VOL).map(|i| ((i >> 8) * 31 + (i & 255) * (i >> 9)) as u8 % 97).collect();
    while !pack(0, &big) && unsafe { GAVE_UP } == 0 {}
}
"#;

#[test]
fn shared_runs_hold_what_plain_arrays_hold() {
    let source = std::fs::read_to_string(common::root().join("game/src/world/rle.rs")).unwrap();
    let start = source.find("use super::*;").unwrap() + "use super::*;".len();
    let cut = |from: &str, to: &str, s: &str| {
        let (a, b) = (s.find(from).unwrap(), s.find(to).unwrap());
        format!("{}{}", &s[..a], &s[b..])
    };
    // Up to the readers of the mesher, which take half of world.rs.
    let end = source.find("/// The cells `y0..y1` (at most 32").unwrap();
    let body = cut("/// Highest sky-blocking", "/// Block at chunk-local index `i`", &source[start..end]);
    let scratch = common::Scratch::new("voxide-block-runs-");
    let program = HARNESS.replace("//RLE", &body);
    let out = common::compile_and_run(&scratch, &program, &["--edition=2021", "-O", "-Cdebug-assertions=on"], &[], &common::root());
    println!("{}", String::from_utf8_lossy(&out.stdout));
}
