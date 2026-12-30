//! The far view: untextured shapes in the average colour of the blocks they
//! stand for, past the nine chunks that are there in full.
//!
//! A far chunk is never generated. Its ground comes from the same noise the
//! generator uses, looked at once per cell (2, 4 or 8 blocks wide, by
//! distance), so it takes a few hundred bytes and a fraction of a frame. It is
//! only looked at: nothing here is read by the simulation, so a recorded take
//! plays the same whatever the far view had time to build.
//!
//! Faces are one word each, grouped by the way they face. The GTE does the
//! rest: the corners, the depth that sorts them, and the fade into the haze.
use super::*;
use crate::tex;
use psx_gpu::prim::QuadFlat;
use psx_gte::math::Vec3I32;
use psx_gte::{read_data, scene, write_data};

/// Lever: VOXIDE_LOD=0 leaves the far view out. Splitscreen has none, and the
/// PC draws real chunks as far as it likes.
pub const ON: bool = cfg!(target_arch = "mips")
    && !crate::duo::ON
    && match option_env!("VOXIDE_LOD") {
        Some(v) => v.as_bytes()[0] != b'0',
        None => true,
    };
const fn num(v: Option<&str>, or: usize) -> usize {
    match v {
        Some(v) => {
            let (v, mut n, mut i) = (v.as_bytes(), 0, 0);
            while i < v.len() {
                n = n * 10 + (v[i] - b'0') as usize;
                i += 1;
            }
            n
        }
        None => or,
    }
}
/// Lever: VOXIDE_LOD_R, chunks the far view reaches each way from the player's.
pub const R: i32 = num(option_env!("VOXIDE_LOD_R"), 5) as i32;
/// Lever: VOXIDE_LOD_QUADS, the most far faces a frame draws (48 bytes each).
const QUADS: usize = if ON { num(option_env!("VOXIDE_LOD_QUADS"), 560) } else { 1 };
/// Lever: VOXIDE_LOD_WORDS, faces kept for the whole ring (4 bytes each).
const WORDS: usize = if ON { num(option_env!("VOXIDE_LOD_WORDS"), 5000) } else { 1 };
const SIDE: usize = if ON { 2 * R as usize + 1 } else { 1 };
const SLOTS: usize = SIDE * SIDE;

/// Where the last far shape is solid haze, world units.
pub const FAR: i32 = (R * CW - 4) * BLOCK;
/// A far face wholly nearer than this is not drawn: the real ones are there.
const SKIP: i32 = FAR_SIDE_Z - BLOCK / 2;
/// Nearer than this a corner is not projected; the face is cut first.
const CUT: i32 = 5 * BLOCK;

const OT_LEN: usize = if ON { 256 } else { 2 };
/// Corner depths summed, to a slot: OTZ = sum * ZSF4 >> 12.
const ZSF4: i32 = (OT_LEN as i32 * 1024) / (FAR + 2 * CW * BLOCK);

const EMPTY: QuadFlat = QuadFlat { tag: 0, color_cmd: 0, v0: 0, v1: 0, v2: 0, v3: 0 };
static mut PACKETS: [[QuadFlat; QUADS]; 2] = [[EMPTY; QUADS]; 2];
static mut OT: [psx_gpu::ot::OrderingTable<OT_LEN>; 2] =
    [psx_gpu::ot::OrderingTable::new(), psx_gpu::ot::OrderingTable::new()];
/// The empty node that leads from the far shapes to the world's own table.
static mut TO_WORLD: [u32; 2] = [0; 2];

const NONE: u8 = 0xFF;
/// Faces by way they face: up, +x, -x, +z, -z, then trees.
const KINDS: usize = 6;
#[derive(Clone, Copy)]
struct Slot {
    cx: i16,
    cz: i16,
    start: u16,
    n: [u8; KINDS],
    /// log2 of the cell width it was built with; NONE when empty.
    level: u8,
    stale: bool,
}
static mut RING: [Slot; SLOTS] =
    [Slot { cx: 0, cz: 0, start: 0, n: [0; KINDS], level: NONE, stale: false }; SLOTS];
static mut FACES: [u32; WORDS] = [0; WORDS];
static mut USED: usize = 0;
/// Nothing to build until the player changes chunk or something goes stale.
static mut SETTLED: bool = false;
static mut AT: (i32, i32) = (i32::MIN, 0);

/// Colours the far shapes have, and what the light makes of each on a top, an
/// x side and a z side.
const COLOURS: usize = if ON { 128 } else { 1 };
static mut BASE: [[u8; 3]; COLOURS] = [[0; 3]; COLOURS];
static mut LIT: [[u32; COLOURS]; 3] = [[0; COLOURS]; 3];
static mut NCOL: usize = 0;
/// The palette index of a tile's average, plus one.
static mut TILE_COL: [u8; if ON { 256 } else { 1 }] = [0; if ON { 256 } else { 1 }];
/// How far into the haze a slot of the table is, 0..=4096.
static mut HAZE: [u16; OT_LEN] = [0; OT_LEN];

/// Faces drawn last frame, and chunks built since boot: the bench's.
pub static mut DRAWN: usize = 0;
pub static mut BUILT: u32 = 0;

/// Is the far view up? Not underground, not off the overworld.
#[inline]
pub fn showing() -> bool {
    ON && dimension() == DIM_OVERWORLD && unsafe { crate::CAVE } < crate::CAVE_SOLID
}

/// The nearest colour there is, or a new one.
#[optimize(size)]
fn colour(c: [u8; 3]) -> u8 {
    unsafe {
        let (mut best, mut at, mut i) = (u32::MAX, 0, 0);
        while i < NCOL {
            let b = BASE[i];
            let mut d = 0;
            let mut k = 0;
            while k < 3 {
                let e = b[k] as i32 - c[k] as i32;
                d += (e * e) as u32;
                k += 1;
            }
            if d < best {
                best = d;
                at = i;
            }
            i += 1;
        }
        if best > 48 && NCOL < COLOURS {
            BASE[NCOL] = c;
            at = NCOL;
            NCOL += 1;
            relight_one(at);
        }
        at as u8
    }
}

/// The average colour of a tile.
#[optimize(size)]
fn tile_rgb(material: u8) -> [u8; 3] {
    let pal = tex::tile_palette(material);
    let tile = tex::material_tile(material);
    let (mut s, mut n) = ([0u32; 3], 0);
    let mut i = 0;
    while i < 256 {
        let c = pal[tex::tile_texel(tile, i & 15, i >> 4) as usize];
        // Black is what a cut-out tile has where it is not there.
        if (c.0 | c.1 | c.2) != 0 {
            s[0] += c.0 as u32;
            s[1] += c.1 as u32;
            s[2] += c.2 as u32;
            n += 1;
        }
        i += 1;
    }
    let n = n.max(1);
    [(s[0] / n) as u8, (s[1] / n) as u8, (s[2] / n) as u8]
}

#[inline(never)]
fn tile_colour(tile: u8) -> u8 {
    unsafe {
        let at = tile as usize % TILE_COL.len();
        if TILE_COL[at] == 0 {
            TILE_COL[at] = colour(tile_rgb(tile)) + 1;
        }
        TILE_COL[at] - 1
    }
}

#[optimize(size)]
fn relight_one(i: usize) {
    unsafe {
        let c = BASE[i];
        let mut s = 0;
        while s < 3 {
            let t = crate::face_tint([2, 0, 4][s]);
            let m = |c: u8, t: u8| (c as u32 * t as u32 / 128).min(255);
            LIT[s][i] = 0x2800_0000 | m(c[0], t.0) | m(c[1], t.1) << 8 | m(c[2], t.2) << 16;
            s += 1;
        }
    }
}

/// The light or the haze has moved (`refresh_mat_ccmd`).
#[optimize(size)]
pub fn relight() {
    if !ON {
        return;
    }
    unsafe {
        let mut i = 0;
        while i < NCOL {
            relight_one(i);
            i += 1;
        }
        // Clear to a third of the way, then evenly into the haze.
        let from = OT_LEN as i32 * 10 / 32;
        let to = FAR * ZSF4 / 1024;
        let mut i = 0;
        while i < OT_LEN {
            HAZE[i] = ((i as i32 - from).max(0) * 4096 / (to - from)).min(4096) as u16;
            i += 1;
        }
    }
}

/// The block under the camera moved to another chunk, or the world changed.
pub fn forget() {
    if ON {
        unsafe {
            let mut i = 0;
            while i < SLOTS {
                RING[i].level = NONE;
                i += 1;
            }
            USED = 0;
            SETTLED = false;
        }
    }
}

/// A block of this chunk changed.
#[inline]
pub fn touched(cx: i32, cz: i32) {
    if ON {
        unsafe {
            let s = &mut RING[at(cx, cz)];
            if s.cx as i32 == cx && s.cz as i32 == cz {
                s.stale = true;
                SETTLED = false;
                QUIET = 0;
            }
        }
    }
}

#[inline]
fn at(cx: i32, cz: i32) -> usize {
    let n = SIDE as i32;
    (cz.rem_euclid(n) * n + cx.rem_euclid(n)) as usize
}

/// log2 of the cell width for a chunk `d` chunks away.
#[inline]
fn level_for(d: i32) -> u8 {
    if d <= 2 {
        1
    } else if d <= 5 {
        2
    } else {
        3
    }
}

/// Build the nearest far chunk that is missing or out of date. False when there
/// is none.
#[inline(never)]
pub fn build_one() -> bool {
    if !ON || !showing() {
        return false;
    }
    unsafe {
        QUIET = QUIET.saturating_add(1);
        if JOB != IDLE {
            build_more();
            return true;
        }
        let (px, pz) = (PLAYER_CX, PLAYER_CZ);
        if AT != (px, pz) {
            AT = (px, pz);
            SETTLED = false;
        }
        if SETTLED {
            return false;
        }
        let mut waiting = false;
        let (mut best, mut bx, mut bz) = (i32::MAX, 0, 0);
        let mut j = -R;
        while j <= R {
            let mut i = -R;
            while i <= R {
                let d = i.abs().max(j.abs());
                let s = &RING[at(px + i, pz + j)];
                let mine = s.level != NONE && s.cx as i32 == px + i && s.cz as i32 == pz + j;
                let l = level_for(d);
                // A finer one than needed can stay; a missing one goes first.
                let want = if !mine {
                    d
                } else if s.stale && QUIET < SETTLE {
                    waiting = true;
                    i32::MAX
                } else if s.stale || s.level > l {
                    d + 64
                } else {
                    i32::MAX
                };
                if want < best {
                    (best, bx, bz) = (want, px + i, pz + j);
                }
                i += 1;
            }
            j += 1;
        }
        if best == i32::MAX {
            SETTLED = !waiting;
            return false;
        }
        build(bx, bz, level_for(best & 63));
        BUILT += 1;
        true
    }
}

/// The chunk being built: a cell more on every side. Heights are of the top
/// block; the row above is where a face goes.
const GRID_N: usize = 10;

/// Looks (about one a frame) without a change before what changed is built
/// again: somebody laying bricks would have it built once a brick.
const SETTLE: u16 = 60;
static mut QUIET: u16 = 0;

/// The chunk with a player's blocks in it that is being built, a step a call:
/// its blocks in `GEN_SCRATCH`, then its cells there, then its faces.
const IDLE: u8 = 0;
const CELLS: u8 = 1;
const TOPS: u8 = 2;
const SIDES: u8 = 3;
static mut JOB: u8 = IDLE;
static mut JOB_AT: (i32, i32, u8) = (0, 0, 0);
/// Rows with something to show, the first and one past the last.
static mut ROWS: (usize, usize) = (0, 0);
static mut JOB_N: [u8; KINDS] = [0; KINDS];
static mut JOB_END: usize = 0;

/// The generator wants its scratch: what was being built starts over.
#[inline]
pub fn scratch_taken() {
    if ON {
        unsafe {
            if JOB != IDLE {
                JOB = IDLE;
                SETTLED = false;
            }
        }
    }
}
static mut TOP: [u8; GRID_N * GRID_N] = [0; GRID_N * GRID_N];
static mut COL: [u8; GRID_N * GRID_N] = [0; GRID_N * GRID_N];
/// What the sides of a cell are made of: first the top blocks, then below.
static mut MAT: [u8; GRID_N * GRID_N] = [0; GRID_N * GRID_N];

struct Out {
    at: usize,
    n: usize,
}
impl Out {
    #[inline]
    fn put(&mut self, w: u32) {
        unsafe {
            if self.at < WORDS && self.n < 255 {
                FACES[self.at] = w;
                self.at += 1;
                self.n += 1;
            }
        }
    }
    fn end(&mut self) -> u8 {
        let n = self.n as u8;
        self.n = 0;
        n
    }
}

/// Close the gaps chunks that went away left.
#[inline(never)]
#[optimize(size)]
fn compact() {
    unsafe {
        let mut to = 0usize;
        let mut from = 0usize;
        loop {
            // The next chunk's faces in the arena.
            let (mut s, mut i) = (usize::MAX, 0);
            while i < SLOTS {
                let r = &RING[i];
                if r.level != NONE
                    && r.start as usize >= from
                    && (s == usize::MAX || r.start < RING[s].start)
                    && count(r) != 0
                {
                    s = i;
                }
                i += 1;
            }
            if s == usize::MAX {
                break;
            }
            let (a, n) = (RING[s].start as usize, count(&RING[s]));
            RING[s].start = to as u16;
            let mut k = 0;
            while k < n {
                FACES[to + k] = FACES[a + k];
                k += 1;
            }
            to += n;
            from = a + n;
        }
        USED = to;
    }
}

fn count(s: &Slot) -> usize {
    let (mut n, mut k) = (0, 0);
    while k < KINDS {
        n += s.n[k] as usize;
        k += 1;
    }
    n
}

/// The most faces one chunk may take.
const MOST: usize = 400;

#[inline(never)]
fn build(cx: i32, cz: i32, level: u8) {
    unsafe {
        let built = (*core::ptr::addr_of!(crate::EDITS)).near_chunk(DIM_OVERWORLD, cx, cz);
        if built && GEN_S != usize::MAX {
            return; // the generator has the scratch; a frame or two
        }
        if USED + MOST > WORDS {
            compact();
        }
        ground(cx * CW, cz * CW, level as u32);
        JOB_AT = (cx, cz, level);
        if built && blocks(cx, cz, level as u32) {
            JOB = CELLS;
            return;
        }
        let mut out = Out { at: USED, n: 0 };
        let n = mesh(&mut out, level as u32, cx * CW, cz * CW);
        finish(n, out.at);
    }
}

fn finish(n: [u8; KINDS], end: usize) {
    unsafe {
        let (cx, cz, level) = JOB_AT;
        RING[at(cx, cz)] =
            Slot { cx: cx as i16, cz: cz as i16, start: USED as u16, n, level, stale: false };
        USED = end;
        JOB = IDLE;
    }
}

/// The colour a block shows on top (0) or on a side (1), plus one; 0 for what
/// is not worth a shape: air, plants, torches, rails.
fn block_colour(b: u8, side: usize) -> u8 {
    let b = crate::kind_of(b);
    if b == AIR || matches!(crate::shape::solid(b), crate::shape::Solid::No) && !is_water(b) && !is_lava(b) {
        return 0;
    }
    tile_colour(crate::face_material(b, [2, 0][side])) + 1
}
/// `block_colour` of every block, worked out once.
static mut BLOCK_COL: [[u8; 256]; if ON { 2 } else { 0 }] = [[0; 256]; if ON { 2 } else { 0 }];
static mut BLOCKS_KNOWN: bool = false;

/// A chunk's blocks as they are near the surface: the ground the cells say,
/// with the player's edits on it. False if no edit is in it after all.
#[inline(never)]
fn blocks(cx: i32, cz: i32, level: u32) -> bool {
    unsafe {
        let blk = &mut *core::ptr::addr_of_mut!(GEN_SCRATCH);
        if !BLOCKS_KNOWN {
            BLOCKS_KNOWN = true;
            let mut b = 0;
            while b < 256 {
                BLOCK_COL[0][b] = block_colour(b as u8, 0);
                BLOCK_COL[1][b] = block_colour(b as u8, 1);
                b += 1;
            }
        }
        let n = CWU >> level;
        let (mut lo, mut hi) = (CHU, 0usize);
        let mut j = 0;
        while j < n + 2 {
            let mut i = 0;
            while i < n + 2 {
                let h = TOP[j * GRID_N + i] as usize;
                lo = lo.min(h);
                hi = hi.max(h);
                i += 1;
            }
            j += 1;
        }
        // A pit is looked into this far.
        lo = lo.saturating_sub(12);
        blk[lo * CWU * CWU..].fill(AIR);
        let c = CWU >> n.trailing_zeros();
        let mut lz = 0;
        while lz < CWU {
            let mut lx = 0;
            while lx < CWU {
                let k = (lz / c + 1) * GRID_N + lx / c + 1;
                let h = TOP[k] as usize;
                let (top, sub) = match MAT[k] {
                    tex::T_WATER => (WATER, WATER),
                    tex::T_SAND => (SAND, SAND),
                    tex::T_SNOW_SIDE => (SNOW, DIRT),
                    tex::T_STONE => (STONE, STONE),
                    _ => (GRASS, DIRT),
                };
                let mut y = lo;
                while y <= h {
                    blk[lidx(lx, y, lz)] = if y == h {
                        top
                    } else if y + 4 >= h {
                        sub
                    } else {
                        STONE
                    };
                    y += 1;
                }
                lx += 1;
            }
            lz += 1;
        }
        // The trees stand in it while the edits go on, to see which are felled.
        let mut out = Out { at: USED, n: 0 };
        trees(&mut out, level, cx * CW, cz * CW);
        let trees = out.n;
        let spot = |w: u32| ((w & 15) as usize, (w >> 8) as usize, (w >> 4 & 15) as usize);
        let mut t = 0;
        while t < trees {
            let (x, y, z) = spot(FACES[USED + t]);
            blk[lidx(x, y, z)] = WOOD;
            blk[lidx(x, y + 1, z)] = WOOD;
            blk[lidx(x, y + 5, z)] = LEAVES;
            t += 1;
        }
        let mut any = false;
        (*core::ptr::addr_of_mut!(crate::EDITS)).peek_chunk(DIM_OVERWORLD, cx, cz, &mut |x, y, z, b| {
            any = true;
            let y = y as usize;
            if y >= lo {
                blk[lidx((x - cx * CW) as usize, y, (z - cz * CW) as usize)] = crate::bstate::migrate(b);
                hi = hi.max(y);
            }
        });
        if !any {
            return false;
        }
        let (mut t, mut kept) = (0, 0);
        while t < trees {
            let w = FACES[USED + t];
            let (x, y, z) = spot(w);
            let (a, b, l) = (lidx(x, y, z), lidx(x, y + 1, z), lidx(x, y + 5, z));
            if blk[a] == WOOD && blk[b] == WOOD && blk[l] == LEAVES {
                FACES[USED + kept] = w;
                kept += 1;
                blk[a] = AIR;
                blk[b] = AIR;
                blk[l] = AIR;
            }
            t += 1;
        }
        JOB_N = [0; KINDS];
        JOB_N[5] = kept as u8;
        ROWS = (lo, (hi + 2).min(CHU));
        true
    }
}

#[inline(never)]
fn build_more() {
    unsafe {
        let (_, _, level) = JOB_AT;
        match JOB {
            CELLS => {
                cells(level as u32);
                JOB = TOPS;
            }
            TOPS => {
                // The trees were put first; they are counted last.
                let kept = JOB_N[5] as usize;
                let mut i = 0;
                while i < kept {
                    KEPT[i % KEPT.len()] = FACES[USED + i];
                    i += 1;
                }
                JOB_N[5] = kept.min(KEPT.len()) as u8;
                let mut out = Out { at: USED, n: 0 };
                tops(&mut out, level as u32);
                JOB_N[0] = out.end();
                JOB_END = out.at;
                JOB = SIDES;
            }
            _ => {
                let mut out = Out { at: JOB_END, n: 0 };
                let mut dir = 0;
                while dir < 4 {
                    sides(&mut out, level as u32, dir);
                    JOB_N[1 + dir] = out.end();
                    dir += 1;
                }
                let mut i = 0;
                while i < JOB_N[5] as usize {
                    out.put(KEPT[i]);
                    i += 1;
                }
                JOB_N[5] = out.end();
                finish(JOB_N, out.at);
            }
        }
    }
}
static mut KEPT: [u32; if ON { 24 } else { 1 }] = [0; if ON { 24 } else { 1 }];

/// A row of blocks (256 of them) turned into a row of cells: the colours of
/// their tops, then of their sides, 0 where there is nothing.
const CELL_SIDE: usize = 64;

/// Mixed colours met lately: the four or so that went in, and what came out.
static mut MIXED: [(u32, u8); if ON { 32 } else { 1 }] = [(0, 0); if ON { 32 } else { 1 }];

/// The average of the colours in `c`, `n` of them.
#[inline(never)]
fn mix(c: &[u8; 16], n: usize) -> u8 {
    unsafe {
        let (mut same, mut key, mut i) = (true, n as u32, 0);
        while i < n {
            same &= c[i] == c[0];
            key = (key ^ c[i] as u32).wrapping_mul(0x0101_4B35);
            i += 1;
        }
        if same {
            return c[0];
        }
        let m = &mut *core::ptr::addr_of_mut!(MIXED[(key >> 24) as usize % MIXED.len()]);
        if m.0 != key {
            let mut s = [0u32; 3];
            let mut i = 0;
            while i < n {
                let b = BASE[c[i] as usize - 1];
                s[0] += b[0] as u32;
                s[1] += b[1] as u32;
                s[2] += b[2] as u32;
                i += 1;
            }
            let n = n as u32;
            *m = (key, colour([(s[0] / n) as u8, (s[1] / n) as u8, (s[2] / n) as u8]) + 1);
        }
        m.1
    }
}

#[inline(never)]
fn cells(level: u32) {
    unsafe {
        let blk = &mut *core::ptr::addr_of_mut!(GEN_SCRATCH);
        let c = 1usize << level;
        let n = CWU >> level;
        let (lo, hi) = ROWS;
        let mut y = lo;
        while y < hi {
            let row = &mut blk[y * CWU * CWU..(y + 1) * CWU * CWU];
            // Most rows over the ground are empty.
            let words = row.as_ptr() as *const u32;
            let (mut some, mut i) = (0, 0);
            while i < 64 {
                some |= *words.add(i);
                i += 1;
            }
            if some == 0 {
                y += 1;
                continue;
            }
            let mut made = [[0u8; 64]; 2];
            let mut j = 0;
            while j < n {
                let mut i = 0;
                while i < n {
                    let (mut a, mut b) = ([0u8; 16], [0u8; 16]);
                    let mut k = 0;
                    // A fourth of a wide cell's blocks are looked at.
                    let s = (c / 4).max(1);
                    let mut z = 0;
                    while z < c {
                        let mut x = 0;
                        while x < c {
                            let q = row[(j * c + z) * CWU + i * c + x] as usize;
                            let t = BLOCK_COL[0][q];
                            if t != 0 {
                                a[k] = t;
                                b[k] = BLOCK_COL[1][q];
                                k += 1;
                            }
                            x += s;
                        }
                        z += s;
                    }
                    // A wall one block thick fills half of a cell two wide.
                    if k >= c / s {
                        made[0][j * 8 + i] = mix(&a, k);
                        made[1][j * 8 + i] = mix(&b, k);
                    }
                    i += 1;
                }
                j += 1;
            }
            row[..64].copy_from_slice(&made[0]);
            row[CELL_SIDE..CELL_SIDE + 64].copy_from_slice(&made[1]);
            y += 1;
        }
        // How high each cell column goes, to tell a room from the open.
        let mut k = 0;
        while k < 64 {
            let mut y = hi;
            while y > lo && blk[(y - 1) * 256 + k] == 0 {
                y -= 1;
            }
            HIGH[k] = y as u8;
            k += 1;
        }
    }
}
/// One past the highest filled cell of each column.
static mut HIGH: [u8; 64] = [0; 64];

/// Is an empty cell in the open: nothing over it, or over one beside it?
#[inline]
fn open(i: usize, j: usize, n: usize, y: usize) -> bool {
    unsafe {
        let k = j * 8 + i;
        let y = y as u8;
        HIGH[k] <= y
            || i == 0
            || j == 0
            || i + 1 == n
            || j + 1 == n
            || HIGH[k - 1] <= y
            || HIGH[k + 1] <= y
            || HIGH[k - 8] <= y
            || HIGH[k + 8] <= y
    }
}

#[inline(never)]
fn tops(out: &mut Out, level: u32) {
    unsafe {
        let blk = &*core::ptr::addr_of!(GEN_SCRATCH);
        let n = CWU >> level;
        let u = level - 1;
        let (lo, hi) = ROWS;
        let mut y = lo;
        while y + 1 < hi {
            let mut show = [0u8; 64];
            let mut any = false;
            let mut j = 0;
            while j < n {
                let mut i = 0;
                while i < n {
                    let k = j * 8 + i;
                    let c = blk[y * 256 + k];
                    if c != 0 && blk[(y + 1) * 256 + k] == 0 && open(i, j, n, y + 1) {
                        show[k] = c;
                        any = true;
                    }
                    i += 1;
                }
                j += 1;
            }
            if any {
                let mut k = 0;
                while k < 64 {
                    let c = show[k];
                    if c == 0 {
                        k += 1;
                        continue;
                    }
                    let (i, j) = (k & 7, k >> 3);
                    let mut w = 1;
                    while i + w < n && show[k + w] == c {
                        w += 1;
                    }
                    let mut d = 1;
                    'rows: while j + d < n {
                        let mut x = 0;
                        while x < w {
                            if show[k + d * 8 + x] != c {
                                break 'rows;
                            }
                            x += 1;
                        }
                        d += 1;
                    }
                    let mut z = 0;
                    while z < d {
                        let mut x = 0;
                        while x < w {
                            show[k + z * 8 + x] = 0;
                            x += 1;
                        }
                        z += 1;
                    }
                    out.put(top_word(i, j, w, d, y + 1, c - 1, u));
                    k += w;
                }
            }
            y += 1;
        }
    }
}

#[inline]
fn top_word(i: usize, j: usize, w: usize, d: usize, y: usize, c: u8, u: u32) -> u32 {
    (i << u) as u32
        | ((j << u) as u32) << 3
        | ((w << u) - 1) as u32 * 64
        | ((d << u) - 1) as u32 * 512
        | (y as u32) << 12
        | (c as u32) << 20
}

#[inline(never)]
fn sides(out: &mut Out, level: u32, dir: usize) {
    unsafe {
        let blk = &*core::ptr::addr_of!(GEN_SCRATCH);
        let n = CWU >> level;
        let u = level - 1;
        let (lo, hi) = ROWS;
        let step: isize = [1, -1, 8, -8][dir];
        let (across, along) = if dir < 2 { (1, 8) } else { (8, 1) };
        let edge = if dir & 1 == 0 { n - 1 } else { 0 };
        let mut p = 0;
        while p < n {
            let plane = ((p + 1 - (dir & 1)) << u) as u32;
            // The faces of this plane, a row of `n` colours a layer.
            let show = |y: usize, a: usize| -> u8 {
                let k = p * across + a * along;
                let c = blk[y * 256 + CELL_SIDE + k];
                if c == 0 {
                    return 0;
                }
                let shut = if p == edge {
                    // The next chunk's ground, as the noise has it.
                    let g = if dir < 2 {
                        (a + 1) * GRID_N + if dir == 0 { n + 1 } else { 0 }
                    } else {
                        a + 1 + if dir == 2 { (n + 1) * GRID_N } else { 0 }
                    };
                    TOP[g] as usize >= y
                } else {
                    let q = (k as isize + step) as usize;
                    blk[y * 256 + q] != 0 || !open(q & 7, q >> 3, n, y)
                };
                if shut { 0 } else { c }
            };
            // Rects still growing upward: where along, how long, colour, from
            // which row. One can start at each cell.
            let mut grow = [(0u8, 0u8, 0u8); 8];
            let mut y = lo;
            while y <= hi {
                let mut row = [0u8; 8];
                if y < hi {
                    let mut a = 0;
                    while a < n {
                        row[a] = show(y, a);
                        a += 1;
                    }
                }
                // Those that go on take their cells; the others are done.
                let mut a = 0;
                while a < n {
                    let (len, c, from) = grow[a];
                    if len != 0 {
                        let mut same = true;
                        let mut x = 0;
                        while x < len as usize {
                            same &= row[a + x] == c;
                            x += 1;
                        }
                        // Not where a longer run would cover it whole.
                        if same {
                            while x > 0 {
                                x -= 1;
                                row[a + x] = 0;
                            }
                        } else {
                            out.put(
                                plane
                                    | ((a << u) as u32) << 4
                                    | (((len as usize) << u) - 1) as u32 * 128
                                    | (from as u32) << 10
                                    | (y as u32 - from as u32) << 17
                                    | (c as u32 - 1) << 24,
                            );
                            grow[a].0 = 0;
                        }
                    }
                    a += 1;
                }
                let mut a = 0;
                while a < n {
                    let c = row[a];
                    if c == 0 {
                        a += 1;
                        continue;
                    }
                    let mut len = 1;
                    while a + len < n && row[a + len] == c {
                        len += 1;
                    }
                    grow[a] = (len as u8, c, y as u8);
                    a += len;
                }
                y += 1;
            }
            p += 1;
        }
    }
}

/// Heights and colours of the cells, from the generator's own noise.
#[inline(never)]
fn ground(ox: i32, oz: i32, level: u32) {
    let c = 1i32 << level;
    let n = CWU >> level;
    let flat = crate::mode::flat();
    let sky = crate::mode::sky();
    unsafe {
        let t = &mut *core::ptr::addr_of_mut!(GEN_TILES);
        if !flat && !sky {
            shape_noise(t, ox - 4, oz - 4);
            t.ox = ox;
            t.oz = oz;
            if crate::mode::alpha() {
                let mut k = 0;
                while k < 4 {
                    let (a, b) = climate_alpha(ox + (k & 1) * 8, oz + (k >> 1) * 8);
                    t.bio[k as usize * 2] = a;
                    t.bio[k as usize * 2 + 1] = b;
                    k += 1;
                }
            }
        }
        let mut j = 0;
        while j < n + 2 {
            let mut i = 0;
            while i < n + 2 {
                let wx = ox + (i as i32 - 1) * c + c / 2;
                let wz = oz + (j as i32 - 1) * c + c / 2;
                let k = j * GRID_N + i;
                let inside = i >= 1 && j >= 1 && i <= n && j <= n;
                let (h, bm) = if flat || sky {
                    (height_at(wx, wz), B_PLAINS)
                } else {
                    let h = height_at_tiled(t, wx, wz);
                    (h, if inside { biome_at_tiled(t, wx, wz, h) } else { B_PLAINS })
                };
                let mut top = h;
                let (face, side) = if !flat && !sky && h < SEA {
                    top = SEA;
                    (tex::T_WATER, tex::T_WATER)
                } else {
                    match bm {
                        B_DESERT | B_OCEAN => (tex::T_SAND, tex::T_SAND),
                        B_SNOW => (tex::T_SNOW_TOP, tex::T_SNOW_SIDE),
                        B_MOUNTAIN if h > rock_line() => {
                            if crate::mode::alpha() && h <= summit_line() {
                                (tex::T_STONE, tex::T_STONE)
                            } else {
                                (tex::T_SNOW_TOP, tex::T_SNOW_SIDE)
                            }
                        }
                        _ => (tex::T_GRASS_TOP, tex::T_GRASS_SIDE),
                    }
                };
                TOP[k] = top as u8;
                if inside {
                    COL[k] = tile_colour(face);
                    MAT[k] = side;
                }
                i += 1;
            }
            j += 1;
        }
    }
}

/// The cells' faces, in the order `Slot::n` counts them.
#[inline(never)]
fn mesh(out: &mut Out, level: u32, ox: i32, oz: i32) -> [u8; KINDS] {
    let n = CWU >> level;
    // Cells to the two-block units a face word counts in.
    let u = level - 1;
    let mut counts = [0u8; KINDS];
    unsafe {
        // Tops: the widest run, then as many rows of it as match.
        let mut done = [0u16; GRID_N];
        let mut j = 1;
        while j <= n {
            let mut i = 1;
            while i <= n {
                if done[j] >> i & 1 != 0 {
                    i += 1;
                    continue;
                }
                let k = j * GRID_N + i;
                let (h, c) = (TOP[k], COL[k]);
                let mut w = 1;
                while i + w <= n && done[j] >> (i + w) & 1 == 0 && TOP[k + w] == h && COL[k + w] == c {
                    w += 1;
                }
                let mut d = 1;
                'rows: while j + d <= n {
                    let mut x = 0;
                    while x < w {
                        let q = k + d * GRID_N + x;
                        if done[j + d] >> (i + x) & 1 != 0 || TOP[q] != h || COL[q] != c {
                            break 'rows;
                        }
                        x += 1;
                    }
                    d += 1;
                }
                let mut y = 0;
                while y < d {
                    done[j + y] |= (((1u32 << w) - 1) << i) as u16;
                    y += 1;
                }
                out.put(
                    ((i - 1) << u) as u32
                        | (((j - 1) << u) as u32) << 3
                        | ((w << u) - 1) as u32 * 64
                        | ((d << u) - 1) as u32 * 512
                        | (h as u32 + 1) << 12
                        | (c as u32) << 20,
                );
                i += w;
            }
            j += 1;
        }
        counts[0] = out.end();
        // Sides, where the next cell over is lower.
        let mut dir = 0;
        while dir < 4 {
            let step: isize = [1, -1, GRID_N as isize, -(GRID_N as isize)][dir];
            let along = if dir < 2 { GRID_N } else { 1 };
            let across = if dir < 2 { 1 } else { GRID_N };
            let mut p = 1;
            while p <= n {
                let plane = ((p - (dir & 1)) << u) as u32;
                let mut a = 1;
                while a <= n {
                    let k = p * across + a * along;
                    let (h, l) = (TOP[k], TOP[(k as isize + step) as usize]);
                    if l >= h {
                        a += 1;
                        continue;
                    }
                    let m = MAT[k];
                    let mut len = 1;
                    while a + len <= n {
                        let q = k + len * along;
                        if TOP[q] != h || MAT[q] != m || TOP[(q as isize + step) as usize] != l {
                            break;
                        }
                        len += 1;
                    }
                    let mut put = |y0: u32, y1: u32, tile: u8| {
                        out.put(
                            plane
                                | (((a - 1) << u) as u32) << 4
                                | ((len << u) - 1) as u32 * 128
                                | y0 << 10
                                | (y1 - y0) << 17
                                | (tile_colour(tile) as u32) << 24,
                        )
                    };
                    let (y0, y1) = (l as u32 + 1, h as u32 + 1);
                    let soil = m == tex::T_GRASS_SIDE || m == tex::T_SNOW_SIDE;
                    if y1 - y0 <= 1 || m == tex::T_STONE || m == tex::T_WATER {
                        put(y0, y1, m);
                    } else {
                        // The generator's own layers: four of soil, then stone.
                        let s = if soil { tex::T_DIRT } else { m };
                        let mid = y0.max(y1 - 4.min(y1));
                        put(mid, y1, s);
                        if mid > y0 {
                            put(y0, mid, tex::T_STONE);
                        }
                    }
                    a += len;
                }
                p += 1;
            }
            counts[1 + dir] = out.end();
            dir += 1;
        }
        if level <= 2 {
            trees(out, level, ox, oz);
        }
        counts[5] = out.end();
    }
    counts
}

/// The generator's trees (`maybe_tree`), a word each.
#[inline(never)]
fn trees(out: &mut Out, level: u32, ox: i32, oz: i32) {
    if crate::mode::flat() {
        return;
    }
    let green = unsafe { tile_colour(tex::T_GRASS_TOP) };
    let seed = seedx();
    let mut lz = 2;
    while lz <= 13 {
        let mut lx = 2;
        while lx <= 13 {
            let (wx, wz) = (ox + lx, oz + lz);
            let r = hash2(wx, wz, seed + 300);
            // Most columns are settled by the hash alone.
            if r % 13 == 0 || r % 48 == 0 {
                let k = (((lz >> level) + 1) * GRID_N as i32 + (lx >> level) + 1) as usize;
                if unsafe { COL[k] } == green {
                    let dens = vnoise::<24>(wx, wz, seed + 200);
                    if r % if dens > 168 { 13 } else { 48 } == 0 {
                        let h = height_at(wx, wz);
                        if h >= SEA && h + 7 < CH {
                            out.put(lx as u32 | (lz as u32) << 4 | (h as u32 + 1) << 8);
                        }
                    }
                }
            }
            lx += 1;
        }
        lz += 1;
    }
}

/// What a chunk's faces need to become packets.
struct Pen {
    arena: usize,
    n: usize,
    /// The chunk reaches near enough for `SKIP` and `CUT` to matter.
    near: bool,
    leaf: u32,
    leaf_x: u32,
    leaf_z: u32,
    bark: u32,
}

/// How far a face reaches past its edges, so that no sky shows between two that
/// only nearly meet once they are rounded to pixels.
const LAP: u32 = 5;

/// Four corners, y and x in one word as the GTE takes them.
#[derive(Clone, Copy)]
struct Quad {
    xy: [u32; 4],
    z: [i32; 4],
}

/// Build the far view's packets. Call with the camera's rotation in the GTE; it
/// leaves the translation zero again.
#[inline(never)]
pub fn draw(cam: &Camera, rows: &[[i32; 3]; 3], arena: usize, haze: (u8, u8, u8), limit: u32) {
    if !ON {
        return;
    }
    unsafe {
        scene::set_average_z_weights(0x555, ZSF4 as i16);
        scene::load_far_color(Vec3I32::new(
            (haze.0 as i32) << 4,
            (haze.1 as i32) << 4,
            (haze.2 as i32) << 4,
        ));
        let leaf = tile_colour(tex::T_LEAVES) as usize;
        let mut pen = Pen {
            arena,
            n: 0,
            near: true,
            leaf: LIT[0][leaf],
            leaf_x: LIT[1][leaf],
            leaf_z: LIT[2][leaf],
            bark: LIT[1][tile_colour(tex::T_WOOD_SIDE) as usize],
        };
        let (px, pz) = (floor_div(floor_div(cam.x, BLOCK), CW), floor_div(floor_div(cam.z, BLOCK), CW));
        let mut d = 0;
        'rings: while d <= R {
            let mut j = -d;
            while j <= d {
                let mut i = -d;
                while i <= d {
                    chunk(cam, rows, px + i, pz + j, &mut pen);
                    // Whole rows at the ring's ends, two chunks in between.
                    i += if j.abs() == d { 1 } else { 2 * d };
                }
                j += 1;
            }
            // Nearest first: a frame with no time left loses the farthest.
            if crate::slack::used() > limit || pen.n >= QUADS {
                break 'rings;
            }
            d += 1;
        }
        DRAWN = pen.n;
        #[cfg(feature = "perf-bench")]
        tell(d);
        scene::load_translation(Vec3I32::new(0, 0, 0));
    }
}

/// Every hundredth frame: the most faces a frame drew and the arena held, the
/// chunks built, the rings drawn least, the colours.
#[cfg(feature = "perf-bench")]
fn tell(rings: i32) {
    static mut P: [u32; 6] = [0, 0, 0, 0, 0, 0];
    unsafe {
        P[0] += 1;
        P[1] = P[1].max(DRAWN as u32);
        P[2] = P[2].max(USED as u32);
        P[3] = BUILT;
        P[4] = P[4].max((R - rings).max(0) as u32);
        P[5] = NCOL as u32;
        if P[0] % 100 == 0 {
            let mut b = *b"LOD 0000 0000 0000 0000 0000 0000";
            for i in 0..6 {
                for d in 0..4 {
                    b[4 + i * 5 + d] = b"0123456789abcdef"[(P[i] >> (12 - d * 4) & 15) as usize];
                }
            }
            crate::telemetry::debug_log(core::str::from_utf8_unchecked(&b));
            P[1] = 0;
            P[4] = 0;
        }
    }
}

/// Start a frame's far table, between the sky and the world: the head to walk.
/// `draw` fills it.
pub fn link(arena: usize, world: *const u32) -> *const u32 {
    unsafe {
        OT[arena].clear();
        let node = core::ptr::addr_of_mut!(TO_WORLD[arena]);
        (*core::ptr::addr_of_mut!(OT))[arena].insert(0, node, 0);
        *node = world as u32 & 0x00FF_FFFF;
        OT[arena].submit_head()
    }
}

#[inline(never)]
fn chunk(cam: &Camera, rows: &[[i32; 3]; 3], cx: i32, cz: i32, pen: &mut Pen) {
    unsafe {
        let s = &RING[at(cx, cz)];
        if s.level == NONE || s.cx as i32 != cx || s.cz as i32 != cz {
            return;
        }
        let r = 12 * BLOCK;
        let (ox, oz) = (cx * CW * BLOCK - cam.x, cz * CW * BLOCK - cam.z);
        let (mx, mz) = (ox + CW / 2 * BLOCK, oz + CW / 2 * BLOCK);
        let zc = (mx * cam.sy + mz * cam.cy) >> 12;
        let xc = (mx * cam.cy - mz * cam.sy) >> 12;
        if zc + r < SKIP || !chunk_seen(cam, zc, xc) {
            return;
        }
        // A pitched view brings a tall chunk nearer than its middle is.
        pen.near = zc - r - (cam.sp.abs() * (CH * BLOCK) >> 12) < SKIP + BLOCK;
        let oy = -cam.y;
        let mut t = [0i32; 3];
        let mut k = 0;
        while k < 3 {
            t[k] = (rows[k][0] * ox + rows[k][1] * oy + rows[k][2] * oz) >> 12;
            k += 1;
        }
        scene::load_translation(Vec3I32::new(t[0], t[1], t[2]));
        let mut f = (core::ptr::addr_of!(FACES) as *const u32).add(s.start as usize);
        let mut kind = 0;
        while kind < KINDS {
            let n = s.n[kind] as usize;
            // A side faces away when the eye is behind the chunk's whole width.
            let hidden = match kind {
                1 => ox >= 0,
                2 => ox <= -CW * BLOCK,
                3 => oz >= 0,
                4 => oz <= -CW * BLOCK,
                _ => false,
            };
            if n != 0 && !hidden {
                faces(f, n, kind, (-ox, cam.y, -oz), pen);
            }
            f = f.add(n);
            kind += 1;
        }
    }
}

/// `n` faces of one kind. `eye` is the camera in the chunk's own units.
#[inline(never)]
fn faces(f: *const u32, n: usize, kind: usize, eye: (i32, i32, i32), pen: &mut Pen) {
    unsafe {
        let shade = [0, 1, 1, 2, 2, 0][kind];
        let lit = core::ptr::addr_of!(LIT[shade]) as *const u32;
        let end = f.add(n);
        let mut f = f;
        while f < end {
            let w = *f;
            f = f.add(1);
            if kind == 0 {
                let y = ((w >> 12 & 255) as i32) << 6;
                if y >= eye.1 {
                    continue;
                }
                let (x0, z0) = ((w & 7) << 7, ((w >> 3 & 7) << 7) as i32);
                let x1 = x0 + ((w >> 6 & 7) + 1 << 7) + LAP;
                let z1 = z0 + (((w >> 9 & 7) + 1 << 7) + LAP) as i32;
                let y = (y as u32) << 16;
                let q = Quad { xy: [y | x0, y | x1, y | x0, y | x1], z: [z0, z0, z1, z1] };
                emit(&q, *lit.add((w >> 20 & 255) as usize), pen);
            } else if kind < 5 {
                let p = (w & 15) << 7;
                let a0 = (w >> 4 & 7) << 7;
                let a1 = a0 + ((w >> 7 & 7) + 1 << 7) + LAP;
                let y0 = (w >> 10 & 127) << 22;
                let y1 = y0 + ((w >> 17 & 127) << 22);
                let c = *lit.add((w >> 24) as usize);
                let q = if kind < 3 {
                    if (kind == 1) != (eye.0 > p as i32) {
                        continue;
                    }
                    let (a0, a1) = (a0 as i32, a1 as i32);
                    Quad { xy: [y1 | p, y1 | p, y0 | p, y0 | p], z: [a0, a1, a0, a1] }
                } else {
                    if (kind == 3) != (eye.2 > p as i32) {
                        continue;
                    }
                    let p = p as i32;
                    Quad { xy: [y1 | a0, y1 | a1, y0 | a0, y0 | a1], z: [p, p, p, p] }
                };
                emit(&q, c, pen);
            } else {
                // A tree: its crown as a box, and a trunk turned to the eye.
                let x = ((w & 15) << 6) as i32 + BLOCK / 2;
                let z = ((w >> 4 & 15) << 6) as i32 + BLOCK / 2;
                let y = (w >> 8) << 6;
                const HALF: i32 = 2 * BLOCK + BLOCK / 8;
                let (y0, y1) = ((y + 3 * 64) << 16, (y + 5 * 64 + 40) << 16);
                // A crown reaches over its chunk's edge by a little: signed.
                let (x0, x1) = ((x - HALF) as u32 & 0xFFFF, (x + HALF) as u32 & 0xFFFF);
                let (z0, z1) = (z - HALF, z + HALF);
                if (y1 >> 16) as i32 <= eye.1 {
                    let q = Quad { xy: [y1 | x0, y1 | x1, y1 | x0, y1 | x1], z: [z0, z0, z1, z1] };
                    emit(&q, pen.leaf, pen);
                }
                let sx = if eye.0 > x { x1 } else { x0 };
                let q = Quad { xy: [y1 | sx, y1 | sx, y0 | sx, y0 | sx], z: [z0, z1, z0, z1] };
                emit(&q, pen.leaf_x, pen);
                let sz = if eye.2 > z { z1 } else { z0 };
                let q = Quad { xy: [y1 | x0, y1 | x1, y0 | x0, y0 | x1], z: [sz; 4] };
                emit(&q, pen.leaf_z, pen);
                let (yb, b) = (y << 16, 40);
                let q = if (eye.0 - x).abs() > (eye.2 - z).abs() {
                    let x = x as u32;
                    Quad { xy: [y0 | x, y0 | x, yb | x, yb | x], z: [z - b, z + b, z - b, z + b] }
                } else {
                    let (l, r) = ((x - b) as u32, (x + b) as u32);
                    Quad { xy: [y0 | l, y0 | r, yb | l, yb | r], z: [z; 4] }
                };
                emit(&q, pen.bark, pen);
            }
        }
    }
}

/// Right and bottom edge of the screen, packed as the GTE packs a corner.
const EDGE: u32 = 239 << 16 | 319;

#[inline(always)]
fn emit(q: &Quad, colour: u32, pen: &mut Pen) {
    unsafe {
        write_data!(0, q.xy[0]);
        write_data!(1, q.z[0] as u32);
        write_data!(2, q.xy[1]);
        write_data!(3, q.z[1] as u32);
        write_data!(4, q.xy[2]);
        write_data!(5, q.z[2] as u32);
        psx_gte::ops::project_triple();
        write_data!(0, q.xy[3]);
        write_data!(1, q.z[3] as u32);
        let a = read_data!(12);
        psx_gte::ops::project_single();
        let (b, c, d) = (read_data!(12), read_data!(13), read_data!(14));
        if pen.near {
            let (z0, z1) = (read_data!(16), read_data!(17));
            let (z2, z3) = (read_data!(18), read_data!(19));
            if z0.max(z1).max(z2.max(z3)) < SKIP as u32 {
                return;
            }
            if z0.min(z1).min(z2.min(z3)) < CUT as u32 {
                cut(q, colour, pen);
                return;
            }
        }
        // All four off the same edge of the screen.
        if (a & b & c & d | EDGE.wrapping_sub(a) & EDGE.wrapping_sub(b) & EDGE.wrapping_sub(c) & EDGE.wrapping_sub(d))
            & 0x8000_8000
            != 0
        {
            return;
        }
        put(a, b, c, d, colour, pen);
    }
}

#[inline(always)]
unsafe fn put(a: u32, b: u32, c: u32, d: u32, colour: u32, pen: &mut Pen) {
    unsafe {
        psx_gte::ops::average_z4();
        if pen.n >= QUADS {
            return;
        }
        let p = &mut PACKETS[pen.arena][pen.n];
        pen.n += 1;
        p.v0 = a;
        p.v1 = b;
        p.v2 = c;
        p.v3 = d;
        let z = (read_data!(7) as usize).min(OT_LEN - 1);
        write_data!(8, HAZE[z] as u32);
        write_data!(6, colour);
        psx_gte::ops::depth_cue_single();
        OT[pen.arena].insert_unchecked(z, p as *mut QuadFlat as *mut u32, QuadFlat::WORDS);
        p.color_cmd = read_data!(22);
    }
}

/// A face that comes too near the eye to project: halve it the longer way until
/// the pieces are near enough to leave out or far enough to draw.
#[inline(never)]
#[optimize(size)]
fn cut(q: &Quad, colour: u32, pen: &mut Pen) {
    let c = |i: usize| (q.xy[i] as i16 as i32, (q.xy[i] >> 16) as i16 as i32, q.z[i]);
    let far = |a: (i32, i32, i32), b: (i32, i32, i32)| {
        (a.0 - b.0).abs() + (a.1 - b.1).abs() + (a.2 - b.2).abs()
    };
    let (w, h) = (far(c(0), c(1)), far(c(0), c(2)));
    if w.max(h) <= BLOCK * 2 {
        return;
    }
    let mid = |i: usize, j: usize| {
        let (a, b) = (c(i), c(j));
        let xy = ((a.0 + b.0) / 2) as u32 & 0xFFFF | (((a.1 + b.1) / 2) as u32) << 16;
        (xy, (a.2 + b.2) / 2)
    };
    let (mut one, mut two) = (*q, *q);
    // Corners 0 1 / 2 3: across is 0-1, down is 0-2.
    let (p, r) = if w >= h { ((0, 1), (2, 3)) } else { ((0, 2), (1, 3)) };
    let (m, n) = (mid(p.0, p.1), mid(r.0, r.1));
    (one.xy[p.1], one.z[p.1]) = m;
    (one.xy[r.1], one.z[r.1]) = n;
    (two.xy[p.0], two.z[p.0]) = m;
    (two.xy[r.0], two.z[r.0]) = n;
    again(&one, colour, pen);
    again(&two, colour, pen);
}

#[inline(never)]
fn again(q: &Quad, colour: u32, pen: &mut Pen) {
    emit(q, colour, pen);
}
