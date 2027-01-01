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

/// Lever: VOXIDE_LOD=0 leaves the far view out. The PC draws real chunks as far
/// as it likes.
pub const ON: bool = cfg!(target_arch = "mips")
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
pub const R: i32 = num(option_env!("VOXIDE_LOD_R"), if crate::duo::ON { 5 } else { 10 }) as i32;
/// Lever: VOXIDE_LOD_WORDS, faces kept for the whole ring (4 bytes each).
const WORDS: usize = num(option_env!("VOXIDE_LOD_WORDS"), if crate::duo::ON { 9000 } else { 14000 });
/// Lever: VOXIDE_LOD_AFTER, clock ticks (8 cycles) of a frame kept for what
/// comes after the far view; it reaches less far while they are not left.
pub const AFTER: u32 = num(option_env!("VOXIDE_LOD_AFTER"), 45_000) as u32;
const SIDE: usize = if ON { 2 * R as usize + 1 } else { 1 };
const SLOTS: usize = SIDE * SIDE;
/// Splitscreen has a ring around each player.
const RINGS: usize = if ON && crate::duo::ON { 2 } else { 1 };
/// Vblanks a frame may last.
const PERIOD: u32 = if crate::duo::ON { 3 } else { 2 };

/// Exchange what is one player's with the other's.
#[cfg(feature = "duo")]
pub fn seat_statics() {
    if ON {
        crate::seat_swap!(SETTLED, AT, UNDER, ROOFED, WAITED, HUNGRY, LOOK, REACH, ROOMY, LATE, EASE, PAUSE, CALM, GREW, OVER, RING_COST);
    }
}

/// Where the last far shape is solid haze, world units.
pub const FAR: i32 = (R * CW - 4) * BLOCK;
/// A far face wholly nearer than this is not drawn: the real ones are there.
const SKIP: i32 = (crate::DRAW_BLOCKS - 2) * BLOCK - BLOCK / 2;
/// Nearer than this a corner is not projected; the face is cut first.
const CUT: i32 = 5 * BLOCK;
/// Chunks with something nearer than this have their faces' corners looked at.
/// Past it, one on screen has them all within the GTE's reach and the GPU's.
const CLOSE: i32 = 20 * BLOCK;
/// Taller faces are looked at wherever they are: the GPU draws nothing that is
/// over 511 lines high.
const TALL: u32 = 24;
/// From a chunk's middle to a corner, and some.
const HALF: i32 = 12 * BLOCK;

const OT_LEN: usize = if ON { 256 } else { 2 };
/// Corner depths summed, to a slot: OTZ = sum * ZSF4 >> 12.
const ZSF4: i32 = (OT_LEN as i32 * 1024) / (FAR + 2 * CW * BLOCK);

/// What the near world, its plants and its close triangles left of their packet
/// pools this frame. The far shapes are built there and need no room of their
/// own: a view full of near things sees little of what is far.
#[derive(Clone, Copy)]
pub struct Spare {
    pub at: *mut u32,
    pub end: *mut u32,
}
static mut OT: [psx_gpu::ot::OrderingTable<OT_LEN>; 2] =
    [psx_gpu::ot::OrderingTable::new(), psx_gpu::ot::OrderingTable::new()];
/// The empty node that leads from the far shapes to the world's own table.
static mut TO_WORLD: [u32; 2] = [0; 2];

const NONE: u8 = 0xFF;
/// Faces by way they face: up, +x, -x, +z, -z, then trees, then down.
const KINDS: usize = 7;
#[derive(Clone, Copy)]
struct Slot {
    cx: i16,
    cz: i16,
    start: u16,
    n: [u8; KINDS],
    /// log2 of the cell width it was built with; NONE when empty.
    level: u8,
    stale: bool,
    /// Blocks from the floor to over its highest shape.
    top: u8,
}
/// What is known of the faces. It lies right after them and goes with them, so
/// while CAP is 0 there is none to ask.
struct Store {
    ring: [Slot; SLOTS * RINGS],
    /// See `ORDERS`.
    order: [u16; ORDERS],
    /// Underground: which cells of each row are solid, and which are empty inside
    /// the land. Most of it is rock through and through, with nothing to show.
    rock: [[u32; 2]; CHU],
    void: [[u32; 2]; CHU],
}
static mut STORE: *mut Store = core::ptr::null_mut();
#[inline(always)]
fn store() -> &'static mut Store {
    unsafe { &mut *STORE }
}
/// The faces lie at the end of the card buffer (`save::idle`), which is only in
/// use while something is saved, loaded or listed. Room for CAP of them; 0 when
/// it was taken back, and then the ring is empty.
static mut FACES: *mut u32 = core::ptr::null_mut();
static mut CAP: usize = 0;
static mut USED: usize = 0;
/// Nothing to build until the player changes chunk or something goes stale.
static mut SETTLED: bool = false;
/// Something did, a bit a player.
static mut STIRRED: u8 = 0;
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

/// The first colours are those of the blocks that shine, lumistone and lava:
/// night and rock over them do not dim these, and no other block shares them.
const GLOWS: usize = 2;

/// The colours of crowns and trunks.
static mut LEAF: u8 = 0;
static mut BARK: u8 = 0;

/// Faces drawn last frame, and chunks built since boot: the bench's.
pub static mut DRAWN: usize = 0;
pub static mut BUILT: u32 = 0;
/// Faces looked at, for `tell`.
static mut SEEN: u32 = 0;

/// Is the far view up? Not off the overworld.
#[inline]
pub fn showing() -> bool {
    ON && dimension() == DIM_OVERWORLD
}

/// Underground the far shapes are the caves', from inside: floors, walls and
/// roofs. There is one ring for the two, so going under or coming up builds it
/// anew.
static mut UNDER: bool = false;
/// Chunks of caves each way.
const DEEP: i32 = num(option_env!("VOXIDE_LOD_DEEP"), 4) as i32;
#[inline]
pub fn under() -> bool {
    ON && unsafe { UNDER }
}

/// There is a roof over the player: buildings are seen from the inside.
pub static mut ROOFED: bool = false;

/// How enclosed the camera is (`CAVE`), each frame. Coming up takes longer than
/// going down, so that a cave's mouth does not flip it.
pub fn covered(cave: u8) {
    if !ON {
        return;
    }
    unsafe {
        let now = dimension() == DIM_OVERWORLD && if UNDER { cave >= 32 } else { cave >= crate::CAVE_SOLID };
        if now != UNDER {
            UNDER = now;
            if RINGS == 1 {
                empty();
                return;
            }
            // The other player's stays.
            if JOB.seat == crate::duo::seat() {
                JOB.phase = IDLE;
            }
            let mut i = 0;
            while CAP != 0 && i < SLOTS {
                store().ring[crate::duo::seat() * SLOTS + i].level = NONE;
                i += 1;
            }
            SETTLED = false;
        }
    }
}

/// The nearest colour there is, or a new one.
#[inline(never)]
#[optimize(size)]
fn colour(c: [u8; 3]) -> u8 {
    unsafe {
        if ON && NCOL == 0 {
            BASE[0] = tile_rgb(crate::face_material(crate::LUMISTONE, 2));
            BASE[1] = tile_rgb(crate::face_material(LAVA, 2));
            NCOL = GLOWS;
            relight_one(0);
            relight_one(1);
        }
        let (mut best, mut at, mut i) = (u32::MAX, 0, GLOWS);
        while i < NCOL {
            let b = BASE[i];
            // Green alone settles most.
            let e = b[1] as i32 - c[1] as i32;
            let mut d = (e * e) as u32;
            if d < best {
                let e = b[0] as i32 - c[0] as i32;
                d += (e * e) as u32;
                let e = b[2] as i32 - c[2] as i32;
                d += (e * e) as u32;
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

/// The average colour of each tile, taken at boot: the code that draws the tiles
/// is gone after it.
static mut AVERAGE: [[u8; 3]; if ON { tex::MATERIAL_COUNT } else { 1 }] = [[0; 3]; if ON { tex::MATERIAL_COUNT } else { 1 }];

/// Fill `AVERAGE`. Once, at boot.
#[inline(never)]
#[cfg_attr(target_arch = "mips", link_section = ".text.boot_only.voxide_tex.average")]
pub fn remember_tiles() {
    let kept = unsafe { &mut *core::ptr::addr_of_mut!(AVERAGE) };
    if ON {
        for (i, c) in kept.iter_mut().enumerate() {
            *c = average(i as u8);
        }
    }
}

fn tile_rgb(material: u8) -> [u8; 3] {
    crate::texpack::average(material).unwrap_or(unsafe { AVERAGE[material as usize] })
}

#[inline(always)]
fn average(material: u8) -> [u8; 3] {
    let pal = tex::tile_palette(material);
    let tile = tex::material_tile(material);
    let (mut s, mut n) = ([0u32; 3], 0);
    // Every other texel of every other row will do.
    let mut i = 0;
    while i < 256 {
        if i >> 4 & 1 != 0 {
            i += 16;
            continue;
        }
        let c = pal[tex::tile_texel(tile, i & 15, i >> 4) as usize];
        // Black is what a cut-out tile has where it is not there.
        if (c.0 | c.1 | c.2) != 0 {
            s[0] += c.0 as u32;
            s[1] += c.1 as u32;
            s[2] += c.2 as u32;
            n += 1;
        }
        i += 2;
    }
    let n = n.max(1);
    [(s[0] / n) as u8, (s[1] / n) as u8, (s[2] / n) as u8]
}

#[inline(never)]
#[optimize(size)]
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
            let mut t = crate::face_tint([2, 0, 4][s]);
            if i < GLOWS {
                t = (128, 128, 128);
            } else if UNDER {
                // As dark as the near blocks no daylight gets to.
                let k = crate::SKY_SCALE[0];
                let dim = |c: u8| (c as u32 * k / 128) as u8;
                t = (dim(t.0), dim(t.1), dim(t.2));
            }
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
        LEAF = tile_colour(tex::T_LEAVES);
        BARK = tile_colour(tex::T_WOOD_SIDE);
        let mut i = 0;
        while i < NCOL {
            relight_one(i);
            i += 1;
        }
        // Clear to a third of the way, then evenly into the haze.
        let (from, to) = if UNDER {
            (CW * BLOCK * ZSF4 / 1024, (DEEP * CW + 8) * BLOCK * ZSF4 / 1024)
        } else {
            (OT_LEN as i32 * 10 / 32, FAR * ZSF4 / 1024)
        };
        let mut i = 0;
        while i < OT_LEN {
            HAZE[i] = ((i as i32 - from).max(0) * 4096 / (to - from)).min(4096) as u16;
            i += 1;
        }
    }
}

/// Take the idle end of the card buffer, if there is enough of it.
#[optimize(size)]
fn hold() -> bool {
    unsafe {
        if CAP == 0 {
            let (from, to) = crate::save::idle();
            let n = (to.saturating_sub(from + 8 + core::mem::size_of::<Store>()) / 4).min(WORDS);
            if n >= 4 * MOST {
                let end = (crate::save::buf_at() as usize + to) & !3;
                STORE = (end - core::mem::size_of::<Store>()) as *mut Store;
                FACES = (STORE as *mut u32).sub(n);
                CAP = n;
                empty();
            }
        }
        CAP != 0
    }
}

/// Where in the card buffer the faces begin, if they are there.
pub fn held_from() -> Option<usize> {
    unsafe { if ON && CAP != 0 { Some(FACES as usize - crate::save::buf_at() as usize) } else { None } }
}

/// The blocks have other pictures: work their colours out again. The shapes that
/// had the old ones have to be gone (`evicted`).
#[optimize(size)]
pub fn repaint() {
    if ON {
        unsafe {
            NCOL = 0;
            TILE_COL.fill(0);
        }
    }
}

/// The card buffer is wanted whole: the faces are gone.
#[inline]
pub fn evicted() {
    if ON && unsafe { CAP } != 0 {
        forget();
    }
}

/// Another world, or its faces are gone.
#[inline(never)]
#[optimize(size)]
pub fn forget() {
    if ON {
        unsafe {
            CAP = 0;
        }
        empty();
    }
}

/// Nothing is built.
#[optimize(size)]
fn empty() {
    if ON {
        unsafe {
            JOB.phase = IDLE;
            ORDERED = 0;
            let mut i = 0;
            while CAP != 0 && i < SLOTS * RINGS {
                store().ring[i].level = NONE;
                i += 1;
            }
            USED = 0;
            STIRRED = 3;
        }
    }
}

/// A block of this chunk changed.
#[inline]
pub fn touched(cx: i32, cz: i32) {
    if ON {
        unsafe {
            let mut ring = 0;
            while CAP != 0 && ring < RINGS {
                let s = &mut store().ring[at_in(ring, cx, cz)];
                if s.cx as i32 == cx && s.cz as i32 == cz {
                    s.stale = true;
                    STIRRED = 3;
                    TOUCHED = psx_rt::interrupts::vblank_count();
                }
                ring += 1;
            }
        }
    }
}

#[inline]
fn at(cx: i32, cz: i32) -> usize {
    at_in(if RINGS == 1 { 0 } else { crate::duo::seat() }, cx, cz)
}
#[inline(always)]
fn at_in(ring: usize, cx: i32, cz: i32) -> usize {
    let n = SIDE as i32;
    ring * SLOTS + (cz.rem_euclid(n) * n + cx.rem_euclid(n)) as usize
}

/// log2 of the cell width for a chunk `d` chunks away.
#[inline]
fn level_for(d: i32) -> u8 {
    if crate::duo::ON {
        // Half a screen shows less, and has half the time.
        if d <= 3 || under() { 2 } else { 3 }
    } else if d <= 2 || under() {
        1
    } else if d <= 5 {
        2
    } else {
        3
    }
}

/// Clock ticks a step is allowed for: none takes much over 40K cycles.
const STEP: u32 = 5_000;
/// Frames without time for a step after which one is taken anyway, if the frame
/// has any time at all.
const PATIENCE: u8 = 4;
static mut WAITED: u8 = 0;

/// Behind a loading screen: build the nearest rings, for two or three seconds at the most.
#[inline(never)]
#[optimize(size)]
pub fn prefill() {
    if !ON || !showing() || !hold() {
        return;
    }
    unsafe {
        let since = psx_rt::interrupts::vblank_count();
        while psx_rt::interrupts::vblank_count().wrapping_sub(since) < 150 {
            let j = &mut *core::ptr::addr_of_mut!(JOB);
            if j.phase == IDLE {
                let (px, pz) = (PLAYER_CX, PLAYER_CZ);
                let Some((cx, cz, level)) = next(px, pz) else { return };
                if (cx - px).abs().max((cz - pz).abs()) > 5 {
                    return;
                }
                (j.at, j.level, j.phase) = ((cx, cz), level, START);
                j.seat = crate::duo::seat();
            }
            if !step(j) {
                return;
            }
        }
    }
}

/// Build what is missing or out of date, nearest first, in small steps for as
/// long as another still ends before `end`; now and then one before `hard`.
#[inline(never)]
pub fn build_until(end: u32, hard: u32) {
    if !ON || !showing() || !hold() {
        return;
    }
    unsafe {
        let (px, pz) = (PLAYER_CX, PLAYER_CZ);
        let me = 1u8 << crate::duo::seat();
        if AT != (px, pz) || STIRRED & me != 0 {
            AT = (px, pz);
            STIRRED &= !me;
            SETTLED = false;
        }
        let (end, hard) = (end.saturating_sub(EASE), hard.saturating_sub(EASE));
        // The other player's chunk is built in the other's pass.
        if RINGS > 1 && JOB.phase != IDLE && JOB.seat != crate::duo::seat() {
            return;
        }
        let mut stepped = false;
        loop {
            let t = crate::slack::busy();
            if t + STEP > end && (stepped || WAITED < PATIENCE || t + STEP > hard) {
                WAITED = if stepped { 0 } else { WAITED.saturating_add(1) };
                return;
            }
            if JOB.phase == IDLE {
                if SETTLED {
                    return;
                }
                let Some((cx, cz, level)) = next(px, pz) else { return };
                JOB.at = (cx, cz);
                JOB.level = level;
                JOB.phase = START;
                JOB.seat = crate::duo::seat();
            }
            #[cfg(feature = "perf-bench")]
            let phase = JOB.phase as usize;
            if !step(&mut *core::ptr::addr_of_mut!(JOB)) {
                return; // the generator has the scratch
            }
            stepped = true;
            WAITED = 0;
            #[cfg(feature = "perf-bench")]
            {
                COST[phase] = COST[phase].max(crate::slack::busy() - t);
            }
        }
    }
}
/// The dearest step of each phase since the last `tell`.
#[cfg(feature = "perf-bench")]
static mut COST: [u32; PHASES] = [0; PHASES];

/// The chunk being built is one of the nearest: with no time for it the horizon
/// comes in as far as `HUNGRY_REACH` until they stand, if there is a roof over
/// the player and little of it to be seen.
static mut HUNGRY: bool = false;
const NEXT_DOOR: i32 = 2;
const HUNGRY_REACH: i32 = num(option_env!("VOXIDE_LOD_HUNGRY"), 5) as i32;

/// Which way the camera looked last (q12).
static mut LOOK: (i32, i32) = (0, 4096);

/// The chunk to build next.
#[inline(never)]
#[optimize(size)]
fn next(px: i32, pz: i32) -> Option<(i32, i32, u8)> {
    unsafe {
        let calm = psx_rt::interrupts::vblank_count().wrapping_sub(TOUCHED) > SETTLE;
        let mut waiting = false;
        let (mut best, mut bx, mut bz, mut far) = (i32::MAX, 0, 0, 0);
        let r = if UNDER { DEEP } else { R };
        let mut j = -r;
        while j <= r {
            let mut i = -r;
            while i <= r {
                let d = i.abs().max(j.abs());
                let s = &store().ring[at(px + i, pz + j)];
                let mine = s.level != NONE && s.cx as i32 == px + i && s.cz as i32 == pz + j;
                let l = level_for(d);
                // The nearest first. A finer one than needed can stay, and one too
                // coarse is better than none: it waits for the missing ones up to
                // three farther out, no more, and next door not at all, or the
                // rooms there would have no roof until the whole horizon stood.
                let want = if !mine {
                    // Caves take long to build: those in front go first.
                    if UNDER && d > 0 && i * LOOK.0 + j * LOOK.1 < 0 { d + 8 } else { d }
                } else if s.level > l || s.stale && calm {
                    if s.level <= l {
                        d + 16
                    } else if d <= NEXT_DOOR {
                        d
                    } else {
                        d + 3
                    }
                } else {
                    waiting |= s.stale;
                    i32::MAX
                };
                if want < best {
                    (best, bx, bz, far) = (want, px + i, pz + j, d);
                }
                i += 1;
            }
            j += 1;
        }
        HUNGRY = far <= NEXT_DOOR && best != i32::MAX;
        if best == i32::MAX {
            SETTLED = !waiting;
            return None;
        }
        Some((bx, bz, level_for(far)))
    }
}

/// The cells of the chunk being built and one more on every side. Heights are of
/// the top block; the row above is where a face goes.
const GRID_N: usize = 10;
static mut TOP: [u8; GRID_N * GRID_N] = [0; GRID_N * GRID_N];
static mut COL: [u8; GRID_N * GRID_N] = [0; GRID_N * GRID_N];
/// What the sides of a cell are made of: first the top blocks, then below.
static mut MAT: [u8; GRID_N * GRID_N] = [0; GRID_N * GRID_N];

/// Vblanks without a change before what changed is built again: somebody laying
/// bricks would have it built once a brick.
const SETTLE: u32 = 120;
static mut TOUCHED: u32 = 0;

/// The steps of a chunk. All come by START and GROUND; then a bare one by TOPS
/// to WOODS, one with a player's blocks in it by CLEAR and on, which works in
/// `GEN_SCRATCH` and so only while the generator does not.
const IDLE: u8 = 0;
const START: u8 = 1;
const GROUND: u8 = 2;
const TOPS: u8 = 3;
const SIDES: u8 = 4;
const WOODS: u8 = 5;
const CLEAR: u8 = 6;
const FILL: u8 = 7;
const PLANT: u8 = 8;
const EDITED: u8 = 9;
const CELLS: u8 = 10;
const CELL_TOPS: u8 = 11;
const CELL_SIDES: u8 = 12;
/// Underground only: the generator's tunnels and its rooms. Then the roofs.
const CAVES: u8 = 13;
const ROOMS: u8 = 14;
const ROOFS: u8 = 15;
#[cfg(feature = "perf-bench")]
const PHASES: usize = 16;

struct Job {
    /// Whose ring it is for.
    seat: usize,
    phase: u8,
    level: u8,
    /// Where the phase has got to.
    row: usize,
    at: (i32, i32),
    /// Rows of blocks with something to show, the first and one past the last.
    lo: usize,
    hi: usize,
    any: bool,
    n: [u8; KINDS],
    out: Out,
    /// Its trees, while the player's edits may still fell them.
    kept: usize,
}
static mut JOB: Job = Job {
    seat: 0,
    phase: IDLE,
    level: 1,
    row: 0,
    at: (0, 0),
    lo: 0,
    hi: 0,
    any: false,
    n: [0; KINDS],
    out: Out { at: 0, n: 0 },
    kept: 0,
};
static mut PEEK: crate::edits::pages::Peek = crate::edits::pages::Peek::new();
const TREES: usize = if ON { 48 } else { 1 };
/// Marks a block of lumistone among the trees.
const LAMP: u32 = 1 << 16;
/// Where the edits being put on the ground have lumistone, as a tree's word.
static mut LAMPS: [u16; TREES] = [0; TREES];
static mut LAMPS_N: usize = 0;
static mut KEPT: [u32; TREES] = [0; TREES];

/// The generator wants its scratch: what was being built there starts over.
#[inline]
pub fn scratch_taken() {
    if ON {
        unsafe {
            if JOB.phase > CLEAR {
                JOB.phase = CLEAR;
            }
        }
    }
}

struct Out {
    at: usize,
    n: usize,
}
impl Out {
    #[inline]
    fn put(&mut self, w: u32) {
        unsafe {
            if self.at < CAP && self.n < 255 {
                *FACES.add(self.at) = w;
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

/// The slots in the order their faces lie in `FACES`, each at most once; `GONE`
/// is where one was that has been built again since.
const ORDERS: usize = SLOTS * RINGS + 64;
const GONE: u16 = 0xFFFF;
static mut ORDERED: usize = 0;

/// Close the gaps chunks that went away left.
#[inline(never)]
#[optimize(size)]
fn compact() {
    unsafe {
        let (mut to, mut kept, mut i) = (0usize, 0, 0);
        while i < ORDERED {
            let s = store().order[i];
            i += 1;
            if s == GONE || store().ring[s as usize].level == NONE {
                continue;
            }
            let r = &mut store().ring[s as usize];
            let (from, n) = (r.start as usize, count(r));
            r.start = to as u16;
            store().order[kept] = s;
            kept += 1;
            if from != to {
                let mut k = 0;
                while k < n {
                    *FACES.add(to + k) = *FACES.add(from + k);
                    k += 1;
                }
            }
            to += n;
        }
        ORDERED = kept;
        USED = to;
    }
}

#[inline(always)]
fn count(s: &Slot) -> usize {
    let (mut n, mut k) = (0, 0);
    while k < KINDS {
        n += s.n[k] as usize;
        k += 1;
    }
    n
}

/// Blocks from the floor to over the highest of a chunk's shapes.
#[optimize(size)]
fn highest(s: &Slot) -> u8 {
    let (mut f, mut top) = (s.start as usize, 0);
    for k in 0..KINDS {
        for _ in 0..s.n[k] {
            let w = unsafe { *FACES.add(f) };
            f += 1;
            top = top.max(match k {
                0 => w >> 12 & 0xFF,
                5 => (w >> 8 & 0xFF) + 6,
                6 => w >> 12 & 0xFF,
                _ => (w >> 10 & 127) + (w >> 17 & 127),
            });
        }
    }
    top.min(255) as u8
}

/// The most faces one chunk may take.
const MOST: usize = 400;

#[optimize(size)]
fn finish(j: &mut Job) {
    unsafe {
        let (cx, cz) = j.at;
        let s = at(cx, cz);
        store().ring[s] = Slot { cx: cx as i16, cz: cz as i16, start: USED as u16, n: j.n, level: j.level, stale: false, top: 0 };
        store().ring[s].top = highest(&store().ring[s]);
        let mut i = 0;
        while i < ORDERED {
            if store().order[i] == s as u16 {
                store().order[i] = GONE;
            }
            i += 1;
        }
        store().order[ORDERED] = s as u16;
        ORDERED += 1;
        USED = j.out.at;
        j.phase = IDLE;
        BUILT += 1;
    }
}

/// One step. False if it has to wait for the generator.
#[inline(never)]
#[optimize(size)]
fn step(j: &mut Job) -> bool {
    let level = j.level as u32;
    let n = CWU >> level;
    let (cx, cz) = j.at;
    unsafe {
        match j.phase {
            START if BLOCKS_KNOWN < BLOCK_COL[0].len() => {
                let to = BLOCKS_KNOWN + 1;
                while BLOCKS_KNOWN < to {
                    BLOCK_COL[0][BLOCKS_KNOWN] = block_colour(BLOCKS_KNOWN as u8, 0);
                    BLOCK_COL[1][BLOCKS_KNOWN] = block_colour(BLOCKS_KNOWN as u8, 1);
                    BLOCKS_KNOWN += 1;
                }
            }
            START => {
                store().ring[at(cx, cz)].level = NONE;
                if USED + MOST > CAP || ORDERED == ORDERS {
                    compact();
                }
                j.out = Out { at: USED, n: 0 };
                j.n = [0; KINDS];
                j.row = 0;
                noise(cx * CW, cz * CW, level);
                j.phase = GROUND;
            }
            GROUND => {
                ground(cx * CW, cz * CW, level, j.row);
                j.row += 1;
                if j.row == n + 2 {
                    j.row = 0;
                    let built = (*core::ptr::addr_of!(crate::EDITS)).near_chunk(DIM_OVERWORLD, cx, cz);
                    j.phase = if UNDER {
                        if built || !crate::mode::flat() { CLEAR } else { ROOFS }
                    } else if built {
                        CLEAR
                    } else {
                        TOPS
                    };
                    (j.lo, j.hi) = (0, 1);
                }
            }
            TOPS => {
                bare_tops(&mut j.out, level);
                j.n[0] = j.out.end();
                j.phase = SIDES;
            }
            SIDES => {
                bare_sides(&mut j.out, level, j.row);
                j.n[1 + j.row] = j.out.end();
                j.row += 1;
                if j.row == 4 {
                    j.row = 0;
                    j.phase = WOODS;
                }
            }
            WOODS => {
                if level <= 2 && j.row < 6 {
                    trees(level, cx * CW, cz * CW, j.row, &mut |w| j.out.put(w));
                    j.row += 1;
                } else {
                    j.n[5] = j.out.end();
                    finish(j);
                }
            }
            CLEAR => {
                if gen_busy() {
                    return false;
                }
                clear(j, n);
                // It may have come back here half made (`scratch_taken`).
                j.out = Out { at: USED, n: 0 };
                j.row = 0;
                j.kept = 0;
                j.phase = FILL;
            }
            FILL => {
                fill(j.lo, level, j.row);
                j.row += 1;
                if j.row == CWU {
                    j.row = 0;
                    j.phase = PLANT;
                    if UNDER {
                        let mut i = 0;
                        while i < CWU * CWU {
                            GEN_H[i] = TOP[((i / CWU >> level) + 1) * GRID_N + (i % CWU >> level) + 1] as i16;
                            i += 1;
                        }
                        CAVE_I = 0;
                        CAVE_T = -1;
                        j.phase = CAVES;
                    }
                }
            }
            CAVES => {
                if crate::mode::flat() || cave_tick(cx, cz, 24) {
                    chamber_init(cx, cz);
                    let mut k = 0;
                    while k < 64 {
                        HIGH[k] = TOP[((k >> 3) + 1) * GRID_N + (k & 7) + 1];
                        k += 1;
                    }
                    j.phase = ROOMS;
                }
            }
            ROOMS => {
                if !crate::mode::alpha() || crate::mode::sky() || crate::mode::flat() || chamber_tick(cx, cz, 16) {
                    (*core::ptr::addr_of_mut!(PEEK)).start(DIM_OVERWORLD, cx, cz);
                    j.any = false;
                    LAMPS_N = 0;
                    j.phase = EDITED;
                }
            }
            PLANT => {
                if level <= 2 && j.row < 6 {
                    trees(level, cx * CW, cz * CW, j.row, &mut |w| {
                        if j.kept < TREES {
                            KEPT[j.kept] = w;
                            j.kept += 1;
                        }
                    });
                    j.row += 1;
                } else {
                    // They stand in it while the edits go on, to see which are felled.
                    let mut i = 0;
                    while i < j.kept {
                        let t = spot(KEPT[i]);
                        let blk = &mut *core::ptr::addr_of_mut!(GEN_SCRATCH);
                        (blk[t[0]], blk[t[1]], blk[t[2]]) = (WOOD, WOOD, LEAVES);
                        i += 1;
                    }
                    (*core::ptr::addr_of_mut!(PEEK)).start(DIM_OVERWORLD, cx, cz);
                    j.any = false;
                    LAMPS_N = 0;
                    j.phase = EDITED;
                }
            }
            EDITED => {
                if edited(j) {
                    j.row = j.lo;
                    j.phase = if j.any || UNDER { CELLS } else { TOPS };
                    if !j.any && !UNDER {
                        j.row = 0;
                    }
                }
            }
            CELLS => {
                let to = (j.row + if UNDER { 3 } else { 1 }).min(j.hi);
                while j.row < to {
                    cells(level, j.row);
                    if UNDER {
                        sift(j.row);
                    }
                    j.row += 1;
                }
                if j.row == j.hi {
                    if !UNDER {
                        highs(j.lo, j.hi);
                    }
                    j.row = j.lo;
                    j.phase = CELL_TOPS;
                }
            }
            CELL_TOPS => {
                let to = (j.row + 4).min(j.hi - 1);
                while j.row < to {
                    if !UNDER || meet(&store().rock[j.row], &store().void[j.row + 1]) {
                        tops(&mut j.out, level, j.row, false);
                    }
                    j.row += 1;
                }
                if j.row == j.hi - 1 {
                    j.n[0] = j.out.end();
                    j.row = 0;
                    j.phase = CELL_SIDES;
                }
            }
            ROOFS => {
                let to = (j.row + 4).min(j.hi - 1);
                while j.row < to {
                    if !UNDER || meet(&store().rock[j.row + 1], &store().void[j.row]) {
                        tops(&mut j.out, level, j.row, true);
                    }
                    j.row += 1;
                }
                if j.row == j.hi - 1 {
                    j.n[6] = j.out.end();
                    finish(j);
                }
            }
            _ => {
                let dir = j.row / n;
                sides(&mut j.out, level, j.lo, j.hi, dir, j.row % n);
                j.row += 1;
                if j.row % n == 0 {
                    j.n[1 + dir] = j.out.end();
                }
                if j.row == 4 * n {
                    let mut i = 0;
                    while !UNDER && i < j.kept {
                        j.out.put(KEPT[i]);
                        i += 1;
                    }
                    j.n[5] = j.out.end();
                    if UNDER || level <= INSIDE {
                        j.row = j.lo;
                        j.phase = ROOFS;
                    } else {
                        finish(j);
                    }
                }
            }
        }
    }
    true
}

/// The colour a block shows on top (0) or on a side (1), plus one; 0 for what
/// is not worth a shape: air, plants, torches, rails.
#[optimize(size)]
fn block_colour(b: u8, side: usize) -> u8 {
    let b = crate::kind_of(b);
    if b == AIR || matches!(crate::shape::solid(b), crate::shape::Solid::No) && !is_water(b) && !is_lava(b) {
        return 0;
    }
    if b == crate::LUMISTONE {
        return 1;
    }
    if is_lava(b) {
        return 2;
    }
    tile_colour(crate::face_material(b, [2, 0][side])) + 1
}
/// `block_colour` of every block, worked out once.
static mut BLOCK_COL: [[u8; if ON { 256 } else { 1 }]; 2] = [[0; if ON { 256 } else { 1 }]; 2];
static mut BLOCKS_KNOWN: usize = 0;

/// Empty the scratch from a little under the lowest ground up.
#[inline(never)]
#[optimize(size)]
fn clear(j: &mut Job, n: usize) {
    unsafe {
        let (mut lo, mut hi) = (CHU, 0usize);
        let mut z = 0;
        while z < n + 2 {
            let mut x = 0;
            while x < n + 2 {
                let h = TOP[z * GRID_N + x] as usize;
                lo = lo.min(h);
                hi = hi.max(h);
                x += 1;
            }
            z += 1;
        }
        // A pit is looked into this far.
        j.lo = if UNDER { 0 } else { lo.saturating_sub(12) };
        j.hi = (hi + 2).min(CHU);
        let blk = &mut *core::ptr::addr_of_mut!(GEN_SCRATCH);
        blk[j.lo * CWU * CWU..].fill(AIR);
    }
}

/// One row of the ground's blocks, as the cells say.
#[inline(never)]
fn fill(lo: usize, level: u32, lz: usize) {
    unsafe {
        let blk = &mut *core::ptr::addr_of_mut!(GEN_SCRATCH);
        let mut lx = 0;
        while lx < CWU {
            let k = ((lz >> level) + 1) * GRID_N + (lx >> level) + 1;
            let h = TOP[k] as usize;
            let (top, sub, deep) = match MAT[k] {
                tex::T_WATER => (WATER, WATER, WATER),
                tex::T_SAND => (SAND, SAND, STONE),
                tex::T_SNOW_SIDE => (SNOW, DIRT, STONE),
                tex::T_STONE => (STONE, STONE, STONE),
                _ => (GRASS, DIRT, STONE),
            };
            let soil = h.saturating_sub(4).max(lo);
            let mut y = lo;
            let mut i = lidx(lx, lo, lz);
            while y < h {
                blk[i] = if y < soil { deep } else { sub };
                i += CWU * CWU;
                y += 1;
            }
            blk[lidx(lx, h, lz)] = top;
            lx += 1;
        }
    }
}

/// Where a tree word's trunk and crown are looked for: two of its logs, a leaf.
fn spot(w: u32) -> [usize; 3] {
    let (x, y, z) = ((w & 15) as usize, (w >> 8) as usize, (w >> 4 & 15) as usize);
    [lidx(x, y, z), lidx(x, y + 1, z), lidx(x, y + 5, z)]
}

/// Put some of the player's edits on the ground. True when all are.
#[inline(never)]
#[optimize(size)]
fn edited(j: &mut Job) -> bool {
    unsafe {
        let blk = &mut *core::ptr::addr_of_mut!(GEN_SCRATCH);
        let (lo, mut hi, mut any) = (j.lo, j.hi, j.any);
        let peek = &mut *core::ptr::addr_of_mut!(PEEK);
        let done = (*core::ptr::addr_of_mut!(crate::EDITS)).peek(peek, 5, &mut |a, b, blk_id| {
            any = true;
            let v = crate::bstate::migrate(blk_id);
            let mut y = (a[1] as usize).max(lo);
            let top = (b[1] as usize).min(CHU - 1);
            if y > top {
                return;
            }
            hi = hi.max((top + 2).min(CHU));
            if v == crate::LUMISTONE && LAMPS_N < TREES {
                LAMPS[LAMPS_N] = ((a[0] & 15) | (a[2] & 15) << 4) as u16 | (y as u16) << 8;
                LAMPS_N += 1;
            }
            while y <= top {
                let mut z = a[2];
                while z <= b[2] {
                    let i = lidx((a[0] & 15) as usize, y, (z & 15) as usize);
                    let mut x = 0;
                    while x <= (b[0] - a[0]) as usize {
                        blk[i + x] = v;
                        x += 1;
                    }
                    z += 1;
                }
                y += 1;
            }
        });
        (j.hi, j.any) = (hi, any);
        if !done {
            return false;
        }
        let (mut i, mut kept) = (0, 0);
        while i < j.kept {
            let t = spot(KEPT[i]);
            if blk[t[0]] == WOOD && blk[t[1]] == WOOD && blk[t[2]] == LEAVES {
                KEPT[kept] = KEPT[i];
                kept += 1;
                (blk[t[0]], blk[t[1]], blk[t[2]]) = (AIR, AIR, AIR);
            }
            i += 1;
        }
        let mut i = 0;
        while !UNDER && i < LAMPS_N && kept < TREES {
            let w = LAMPS[i] as u32;
            let (x, z) = ((w & 15) as usize, (w >> 4 & 15) as usize);
            let k = lidx(x, (w >> 8) as usize, z);
            // Still there, and to be seen from some side.
            if blk[k] == crate::LUMISTONE
                && (x == 0
                    || x == 15
                    || z == 0
                    || z == 15
                    || blk[k - 1] == AIR
                    || blk[k + 1] == AIR
                    || blk[k - CWU] == AIR
                    || blk[k + CWU] == AIR)
            {
                KEPT[kept] = w | LAMP;
                kept += 1;
            }
            i += 1;
        }
        j.kept = kept;
        true
    }
}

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
        let mut lights = [0usize; GLOWS];
        while i < n {
            if c[i] as usize <= GLOWS {
                lights[c[i] as usize - 1] += 1;
            }
            same &= c[i] == c[0];
            key = (key ^ c[i] as u32).wrapping_mul(0x0101_4B35);
            i += 1;
        }
        if same {
            return c[0];
        }
        // A light in a fourth of it is what one sees of a cell. A single one in
        // the open is a shape of its own (`LAMP`).
        let g = (lights[1] > lights[0]) as usize;
        if lights[g] * 4 >= n && (UNDER || lights[g] > 1) {
            return g as u8 + 1;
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
fn cells(level: u32, y: usize) {
    unsafe {
        let blk = &mut *core::ptr::addr_of_mut!(GEN_SCRATCH);
        let c = 1usize << level;
        let n = CWU >> level;
        let row = &mut blk[y * CWU * CWU..(y + 1) * CWU * CWU];
        // Most rows over the ground are empty.
        let words = row.as_ptr() as *const u32;
        let (mut some, mut i) = (0, 0);
        while i < 64 {
            some |= *words.add(i);
            i += 1;
        }
        if some == 0 {
            return;
        }
        let mut made = [[0u8; 64]; 2];
        // A fourth of a wide cell's blocks are looked at.
        let s = (c / 4).max(1);
        let mut j = 0;
        while j < n {
            let mut i = 0;
            while i < n {
                if c == 2 {
                    // Mostly four of a kind, and mostly air.
                    let p = row.as_ptr().add(j * 32 + i * 2) as *const u16;
                    let w = *p;
                    if w == *p.add(8) && w >> 8 == w & 255 {
                        made[0][j * 8 + i] = BLOCK_COL[0][w as usize & 255];
                        made[1][j * 8 + i] = BLOCK_COL[1][w as usize & 255];
                        i += 1;
                        continue;
                    }
                }
                let (mut a, mut b) = ([0u8; 16], [0u8; 16]);
                let mut k = 0;
                let mut trunk = false;
                let mut z = 0;
                while z < c {
                    let mut x = 0;
                    while x < c {
                        let q = row[(j * c + z) * CWU + i * c + x] as usize;
                        let t = BLOCK_COL[0][q];
                        if t != 0 {
                            a[k] = t;
                            b[k] = BLOCK_COL[1][q];
                            trunk |= q == WOOD as usize || UNDER && t as usize <= GLOWS;
                            k += 1;
                        }
                        x += s;
                    }
                    z += s;
                }
                // A wall one block thick fills half of a cell two wide. A tree's
                // trunk does not, but its crown must not float.
                if k >= c / s || trunk && c == 2 {
                    made[0][j * 8 + i] = mix(&a, k);
                    made[1][j * 8 + i] = mix(&b, k);
                }
                i += 1;
            }
            j += 1;
        }
        row[..64].copy_from_slice(&made[0]);
        row[CELL_SIDE..CELL_SIDE + 64].copy_from_slice(&made[1]);
    }
}

/// How high each cell column goes, to tell a room from the open.
#[inline(never)]
fn highs(lo: usize, hi: usize) {
    unsafe {
        let blk = &*core::ptr::addr_of!(GEN_SCRATCH);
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

/// Has the first of the two rows a cell where the second has one?
#[inline]
fn meet(a: &[u32; 2], b: &[u32; 2]) -> bool {
    (a[0] & b[0]) | (a[1] & b[1]) != 0
}

#[inline(never)]
fn sift(y: usize) {
    unsafe {
        let blk = &*core::ptr::addr_of!(GEN_SCRATCH);
        let (mut rock, mut void) = ([0u32; 2], [0u32; 2]);
        let mut k = 0;
        while k < 64 {
            let bit = 1u32 << (k & 31);
            if blk[y * 256 + k] != 0 {
                rock[k >> 5] |= bit;
            } else if (y as u8) < HIGH[k] {
                void[k >> 5] |= bit;
            }
            k += 1;
        }
        store().rock[y] = rock;
        store().void[y] = void;
    }
}

/// The cells of row `y` in plane `p` with a side to show that way, a bit each.
#[inline(always)]
fn bare(y: usize, dir: usize, p: usize) -> u32 {
    unsafe {
        let v = &store().void[y];
        if v[0] | v[1] == 0 {
            return 0;
        }
        let r = &store().rock[y];
        if dir < 2 {
            let q = if dir == 0 { p + 1 } else { p.wrapping_sub(1) };
            if q > 7 {
                return 0;
            }
            // A bit from each byte.
            let four = |i: usize| ((r[i] >> p & v[i] >> q & 0x0101_0101).wrapping_mul(0x0102_0408)) >> 24 & 15;
            four(0) | four(1) << 4
        } else {
            let q = if dir == 2 { p + 1 } else { p.wrapping_sub(1) };
            if q > 7 {
                return 0;
            }
            r[p >> 2] >> ((p & 3) * 8) & v[q >> 2] >> ((q & 3) * 8) & 0xFF
        }
    }
}

/// The coarsest level that has the rooms of buildings, and roofs from below.
/// From farther off a building is its outside.
const INSIDE: u32 = num(option_env!("VOXIDE_LOD_INSIDE"), 1) as u32;

/// Is an empty cell in the open: nothing over it, or over one beside it?
#[inline]
fn open(i: usize, j: usize, n: usize, y: usize) -> bool {
    unsafe {
        let k = j * 8 + i;
        let y = y as u8;
        if UNDER {
            // What is empty inside the land.
            return y < HIGH[k];
        }
        // Near enough, the rooms of what stands on the land.
        if n >= CWU >> INSIDE && y > TOP[(j + 1) * GRID_N + i + 1] {
            return true;
        }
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
fn tops(out: &mut Out, level: u32, y: usize, roof: bool) {
    unsafe {
        let blk = &*core::ptr::addr_of!(GEN_SCRATCH);
        let n = CWU >> level;
        let u = level - 1;
        let mut show = [0u8; 64];
        let mut any = false;
        let mut j = 0;
        while j < n {
            let mut i = 0;
            while i < n {
                let k = j * 8 + i;
                // The block with the face and the empty one: under it for a roof.
                let (at, by) = if roof { (y + 1, y) } else { (y, y + 1) };
                let c = blk[at * 256 + k];
                if c != 0 && blk[by * 256 + k] == 0 && open(i, j, n, by) {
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
fn sides(out: &mut Out, level: u32, lo: usize, hi: usize, dir: usize, p: usize) {
    unsafe {
        let blk = &*core::ptr::addr_of!(GEN_SCRATCH);
        let n = CWU >> level;
        let u = level - 1;
        let step: isize = [1, -1, 8, -8][dir];
        let (across, along) = if dir < 2 { (1, 8) } else { (8, 1) };
        let edge = if dir & 1 == 0 { n - 1 } else { 0 };
        let plane = ((p + 1 - (dir & 1)) << u) as u32;
        // The faces of this plane, a row of `n` colours a layer.
        let show = |y: usize, a: usize| -> u8 {
            let k = p * across + a * along;
            let c = blk[y * 256 + CELL_SIDE + k];
            if c == 0 {
                return 0;
            }
            if UNDER {
                // `bare` has looked.
                return if bare(y, dir, p) >> a & 1 != 0 { c } else { 0 };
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
        let mut growing = false;
        let mut y = lo;
        while y <= hi {
            let mut row = [0u8; 8];
            let nothing = UNDER && (y == hi || bare(y, dir, p) == 0);
            if nothing && !growing {
                y += 1;
                continue;
            }
            growing = !nothing;
            if y < hi && !nothing {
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
    }
}

/// The noise of the chunk being built, and where in its lattices each column
/// and row of cells lies: which corner, and how far on (smoothed), as `tsample`
/// would work it out for every cell again.
static mut TILES: ShapeTiles = ShapeTiles {
    cont: EMPTY_TILE,
    ero: EMPTY_TILE,
    hill: EMPTY_TILE,
    aux1: EMPTY_TILE,
    aux2: EMPTY_TILE,
    ridge: EMPTY_TILE,
    crest: EMPTY_TILE,
    rock: EMPTY_TILE,
    bio: [0; 8],
    ox: 0,
    oz: 0,
};
type Along = [[(u8, u8, i16); GRID_N]; 8];
static mut ACROSS: Along = [[(0, 0, 0); GRID_N]; 8];
static mut DOWN: Along = [[(0, 0, 0); GRID_N]; 8];
/// Lattice widths, in the order of `field`: V2's, then V1's.
const WIDTHS: [[u16; 8]; 2] = [[320, 192, 128, 40, 24, 192, 64, 160], [192, 112, 44, 170, 96, 1, 1, 1]];

#[inline]
unsafe fn field(i: usize) -> *const NoiseTile {
    unsafe {
        let t = &*core::ptr::addr_of!(TILES);
        [&t.cont, &t.ero, &t.hill, &t.aux1, &t.aux2, &t.ridge, &t.crest, &t.rock][i]
    }
}

#[inline(never)]
#[optimize(size)]
fn noise(ox: i32, oz: i32, level: u32) {
    if crate::mode::flat() || crate::mode::sky() {
        return;
    }
    let c = 1i32 << level;
    let n = (CWU >> level) + 2;
    let alpha = crate::mode::alpha();
    unsafe {
        let t = &mut *core::ptr::addr_of_mut!(TILES);
        shape_noise(t, ox - 4, oz - 4);
        t.ox = ox;
        t.oz = oz;
        if alpha {
            let mut k = 0;
            while k < 4 {
                let (a, b) = climate_alpha(ox + (k & 1) * 8, oz + (k >> 1) * 8);
                t.bio[k as usize * 2] = a;
                t.bio[k as usize * 2 + 1] = b;
                k += 1;
            }
        }
        let mut f = 0;
        while f < if alpha { 8 } else { 5 } {
            let w = WIDTHS[!alpha as usize][f] as i32;
            let t = &*field(f);
            let mut i = 0;
            while i < n {
                let off = (i as i32 - 1) * c + c / 2;
                let one = |v: i32, g0: i32| {
                    let d = v - g0 * w;
                    let k = d / w;
                    (k as u8, 0u8, smooth((d - k * w) * 256 / w) as i16)
                };
                ACROSS[f][i] = one(ox + off, t.gx0);
                DOWN[f][i] = one(oz + off, t.gz0);
                i += 1;
            }
            f += 1;
        }
    }
}

/// `tsample` of one of the noises at a cell.
#[inline(always)]
unsafe fn sample(f: usize, i: usize, j: usize) -> i32 {
    unsafe {
        let (ix, _, fx) = *(core::ptr::addr_of!(ACROSS) as *const (u8, u8, i16)).add(f * GRID_N + i);
        let (iz, _, fz) = *(core::ptr::addr_of!(DOWN) as *const (u8, u8, i16)).add(f * GRID_N + j);
        let h = (*field(f)).h.as_ptr().add(iz as usize * 3 + ix as usize);
        let (fx, fz) = (fx as i32, fz as i32);
        let (h00, h10) = (*h as i32, *h.add(1) as i32);
        let (h01, h11) = (*h.add(3) as i32, *h.add(4) as i32);
        let a = h00 + (h10 - h00) * fx / 256;
        let b = h01 + (h11 - h01) * fx / 256;
        a + (b - a) * fz / 256
    }
}

/// Heights and colours of a row of cells, from the generator's own noise.
#[inline(never)]
fn ground(ox: i32, oz: i32, level: u32, j: usize) {
    let c = 1i32 << level;
    let n = CWU >> level;
    let bare = crate::mode::flat() || crate::mode::sky();
    let alpha = crate::mode::alpha();
    unsafe {
        let t = &*core::ptr::addr_of!(TILES);
        let mut i = 0;
        while i < n + 2 {
            let wx = ox + (i as i32 - 1) * c + c / 2;
            let wz = oz + (j as i32 - 1) * c + c / 2;
            let k = j * GRID_N + i;
            let inside = i >= 1 && j >= 1 && i <= n && j <= n;
            let h = if bare {
                height_at(wx, wz)
            } else if alpha {
                shape_alpha(
                    sample(0, i, j),
                    sample(1, i, j),
                    sample(2, i, j),
                    sample(3, i, j),
                    sample(4, i, j),
                    sample(5, i, j),
                    sample(6, i, j),
                    sample(7, i, j),
                )
            } else {
                shape_from(sample(0, i, j), sample(1, i, j), sample(2, i, j), sample(3, i, j))
            };
            let bm = if bare || !inside {
                B_PLAINS
            } else if alpha {
                biome_at_tiled(t, wx, wz, h)
            } else {
                biome_from(sample(4, i, j), h)
            };
            let mut top = h;
            let (face, side) = if !bare && h < SEA {
                top = SEA;
                (tex::T_WATER, tex::T_WATER)
            } else {
                match bm {
                    B_DESERT | B_OCEAN => (tex::T_SAND, tex::T_SAND),
                    B_SNOW => (tex::T_SNOW_TOP, tex::T_SNOW_SIDE),
                    B_MOUNTAIN if h > rock_line() => {
                        if alpha && h <= summit_line() {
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
    }
}

/// The tops of a bare chunk's cells.
#[inline(never)]
fn bare_tops(out: &mut Out, level: u32) {
    let n = CWU >> level;
    // Cells to the two-block units a face word counts in.
    let u = level - 1;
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
    }
}

/// The sides of a bare chunk's cells that face one way, where the next cell over
/// is lower.
#[inline(never)]
fn bare_sides(out: &mut Out, level: u32, dir: usize) {
    let n = CWU >> level;
    let u = level - 1;
    unsafe {
        {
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
        }
    }
}

/// The generator's trees (`maybe_tree`) on two rows of a chunk, a word each.
#[inline(never)]
#[optimize(size)]
fn trees(level: u32, ox: i32, oz: i32, part: usize, put: &mut dyn FnMut(u32)) {
    if crate::mode::flat() {
        return;
    }
    let green = unsafe { tile_colour(tex::T_GRASS_TOP) };
    let seed = seedx();
    let mut lz = 2 + part as i32 * 2;
    while lz <= 3 + part as i32 * 2 {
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
                            put(lx as u32 | (lz as u32) << 4 | (h as u32 + 1) << 8);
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
struct Pen<'a> {
    /// Where the next packet goes, and where this stretch of room ends.
    at: *mut u32,
    end: *mut u32,
    more: &'a [Spare],
    ot: *mut psx_gpu::ot::OrderingTable<OT_LEN>,
    n: usize,
    leaf: [u32; 3],
    bark: u32,
    /// Half a crown's width along the screen, in the world's x and z.
    turn: (i32, i32),
}

/// Build the far view's packets. Call with the camera's rotation in the GTE; it
/// leaves the translation zero again.
#[inline(never)]
pub fn draw(cam: &Camera, rows: &[[i32; 3]; 3], arena: usize, haze: (u8, u8, u8), limit: u32, room: &[Spare]) {
    if !ON {
        return;
    }
    #[cfg(feature = "perf-bench")]
    let since = crate::slack::used();
    unsafe {
        scene::set_average_z_weights(0x555, ZSF4 as i16);
        scene::load_far_color(Vec3I32::new(
            (haze.0 as i32) << 4,
            (haze.1 as i32) << 4,
            (haze.2 as i32) << 4,
        ));
        let leaf = LEAF as usize;
        let mut pen = Pen {
            at: core::ptr::null_mut(),
            end: core::ptr::null_mut(),
            more: room,
            ot: core::ptr::addr_of_mut!(OT[arena]),
            n: 0,
            leaf: [LIT[0][leaf], LIT[1][leaf], LIT[2][leaf]],
            bark: LIT[1][BARK as usize],
            turn: (cam.cy * CROWN >> 12, -cam.sy * CROWN >> 12),
        };
        let (px, pz) = (floor_div(floor_div(cam.x, BLOCK), CW), floor_div(floor_div(cam.z, BLOCK), CW));
        let n = SIDE as i32;
        let base = if RINGS == 1 { 0 } else { crate::duo::seat() * SLOTS };
        // The middle of the eye's own chunk, in view space, and a chunk's step.
        let (mx, mz) = ((px * CW + CW / 2) * BLOCK - cam.x, (pz * CW + CW / 2) * BLOCK - cam.z);
        let (z0, x0) = ((mx * cam.sy + mz * cam.cy) >> 12, (mx * cam.cy - mz * cam.sy) >> 12);
        LOOK = (cam.sy, cam.cy);
        let (sy, cy) = (cam.sy * (CW * BLOCK) >> 12, cam.cy * (CW * BLOCK) >> 12);
        let (px_n, pz_n) = (px.rem_euclid(n), pz.rem_euclid(n));
        // There is little to draw underground.
        let least = if UNDER { REACH_MIN + 1 } else { REACH_MIN };
        if UNDER {
            REACH = REACH.clamp(least, DEEP);
        }
        // The clock above does not see everything: a frame waits for the last
        // one's picture before it draws, so a busy GPU takes from it too. So a
        // late frame, whatever made it so, takes time from the building, and
        // several of them when that does not help, from the distance.
        if crate::slack::period() > PERIOD {
            EASE = (EASE + EASE_STEP).min(EASE_MOST);
            if EASE > EASE_MOST / 2 {
                LATE += 24;
                if LATE > 60 {
                    LATE = 0;
                    if REACH > least {
                        shrink();
                        EASE -= EASE_STEP;
                    }
                    ROOMY = 0;
                    PAUSE = PAUSE_FRAMES;
                }
            }
        } else {
            EASE = EASE.saturating_sub(EASE_STEP / 64);
            LATE = LATE.saturating_sub(1);
            PAUSE = PAUSE.saturating_sub(1);
        }
        let hungry = ROOFED && HUNGRY && !SETTLED && JOB.phase != IDLE;
        if hungry && WAITED >= PATIENCE && REACH > HUNGRY_REACH.max(least) {
            REACH -= 1;
            ROOMY = 0;
        }
        let mut at = 0;
        let mut d = 0;
        let mut last_ring = 0;
        // Nothing far off: the near world covers the eye's own chunk.
        if REACH == 0 {
            at = SLOTS;
        }
        while CAP != 0 && at < SLOTS {
            let (i, j) = *(&raw const NEAREST as *const (i8, i8)).add(at);
            at += 1;
            let (i, j) = (i as i32, j as i32);
            let far = i.abs().max(j.abs());
            if far > d {
                d = far;
                // Nearest first. Out of time, the view loses its last ring, and
                // one more next frame: a single slow frame hardly shows.
                if far > REACH {
                    break;
                }
                if far == REACH {
                    last_ring = crate::slack::busy();
                    if far > least && last_ring > limit && too_long(last_ring - limit) {
                        shrink();
                        last_ring = 0;
                        break;
                    }
                }
            }
            let zc = z0 + i * sy + j * cy;
            let xc = x0 + i * cy - j * sy;
            // Level, most of what is behind or aside goes without a look at it.
            if cam.sp.abs() < 256 && (zc + HALF < 0 || xc.abs() - 2 * HALF > wide(zc) + 2 * HALF) {
                continue;
            }
            let (mut x, mut z) = (px_n + i, pz_n + j);
            if x < 0 {
                x += n;
            } else if x >= n {
                x -= n;
            }
            if z < 0 {
                z += n;
            } else if z >= n {
                z -= n;
            }
            let s = &*(&raw const (*STORE).ring as *const Slot).add(base + (z * n + x) as usize);
            if s.level == NONE || s.cx as i32 != px + i || s.cz as i32 != pz + j {
                continue;
            }
            // How far ahead its nearest and farthest corners can be: a camera
            // that looks up or down turns height into distance.
            let (foot, head) = (-cam.y * cam.sp, (s.top as i32 * BLOCK - cam.y) * cam.sp);
            let far = (zc + HALF) * cam.cp + foot.max(head) >> 12;
            let near = (zc - HALF) * cam.cp + foot.min(head) >> 12;
            // Off to a side: a little wider than the view (PROJ_H to 160).
            if far < SKIP || xc.abs() - HALF > wide(far) + HALF || !chunk_seen(cam, zc, xc) {
                continue;
            }
            chunk(cam, rows, s, near < CLOSE, &mut pen);
        }
        let now = crate::slack::busy();
        if STEADY {
            if now <= limit {
                OVER = 0;
            }
            if last_ring != 0 {
                RING_COST = now - last_ring;
            }
            GREW = GREW.saturating_add(1);
            if GREW == LASTED {
                CALM = (CALM / 2).max(CALM_LEAST);
            }
        }
        // Farther again after a while with time for it.
        let ring = if STEADY { RING_TICKS.max(RING_COST + RING_COST / 2) } else { RING_TICKS };
        if REACH < if hungry { HUNGRY_REACH.min(R) } else { R } && PAUSE == 0 && now + ring < limit {
            // With plenty of time it need not wait so long.
            ROOMY += if STEADY && now + 4 * ring < limit { 4 } else { 1 };
            if ROOMY > if STEADY { CALM } else { 4 } {
                ROOMY = 0;
                REACH += 1;
                GREW = 0;
            }
        } else if STEADY {
            ROOMY = ROOMY.saturating_sub(4);
        }
        DRAWN = pen.n;
        #[cfg(feature = "perf-bench")]
        tell(d, since);
        scene::load_translation(Vec3I32::new(0, 0, 0));
    }
}

/// Half the view's width so far ahead, or more: PROJ_H to 160.
#[inline(always)]
fn wide(z: i32) -> i32 {
    if crate::duo::ON { z + (z >> 2) } else { z }
}

/// Every hundredth frame: the most faces a frame drew and the arena held, the
/// chunks built, the rings drawn least, the colours.
#[cfg(feature = "perf-bench")]
fn tell(rings: i32, since: u32) {
    static mut P: [u32; 9 + PHASES] = [0; 9 + PHASES];
    let took = crate::slack::used() - since;
    unsafe {
        P[0] += 1;
        P[1] = P[1].max(DRAWN as u32);
        P[2] = P[2].max(USED as u32);
        P[6] += took;
        P[7] += SEEN;
        P[8] += DRAWN as u32;
        SEEN = 0;
        P[3] = BUILT;
        P[4] = P[4].max((R + 1 - rings).max(0) as u32);
        P[5] = NCOL as u32;
        let mut i = 0;
        while i < PHASES {
            P[9 + i] = P[9 + i].max(COST[i]);
            COST[i] = 0;
            i += 1;
        }
        if P[0] % 100 == 0 {
            let mut b = *b"LOD 0000 0000 0000 0000 0000 0000 0000 0000 0000 0000 0000 0000 0000 0000 0000 0000 0000 0000 0000 0000 0000 0000 0000 0000 0000";
            for k in 0..9 + PHASES {
                let v = if (6..9).contains(&k) { P[k] / 100 } else { P[k] };
                for d in 0..4 {
                    b[4 + k * 5 + d] = b"0123456789abcdef"[(v >> (12 - d * 4) & 15) as usize];
                }
            }
            crate::telemetry::debug_log(core::str::from_utf8_unchecked(&b));
            P[1] = 0;
            P[4] = 0;
            P[6..].fill(0);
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

/// Chunks drawn each way: fewer than `R` while the frames are full.
static mut REACH: i32 = R;
const REACH_MIN: i32 = if R < MIN { R } else { MIN };
const MIN: i32 = num(option_env!("VOXIDE_LOD_MIN"), if crate::duo::ON { 0 } else { 2 }) as i32;
/// In splitscreen a ring that comes back and has to go again was seen as a
/// flicker (a new world has just about time for one, or not), so there it goes
/// only after a few frames over the limit in a row and each time it does not
/// last, the next try waits twice as long.
const STEADY: bool = crate::duo::ON;
static mut ROOMY: u16 = 0;
/// Frames with room before the next ring, frames since the last one came.
static mut CALM: u16 = CALM_LEAST;
static mut GREW: u16 = u16::MAX;
const CALM_LEAST: u16 = 12;
const CALM_MOST: u16 = 200;
/// Frames a ring has to stay to have been worth it: ten seconds.
const LASTED: u16 = 200;
/// Frames in a row over the limit, and what the last ring took to draw.
static mut OVER: u8 = 0;
static mut RING_COST: u32 = 0;
/// Clock ticks over the limit that wait for a second look.
const GRACE: u32 = 6_000;

/// The distance comes in by a ring.
#[inline(never)]
#[optimize(size)]
fn shrink() {
    unsafe {
        REACH -= 1;
        ROOMY = 0;
        if STEADY {
            OVER = 0;
            if GREW < LASTED {
                CALM = (CALM * 2).min(CALM_MOST);
            }
            GREW = u16::MAX;
        }
    }
}

/// Whether a frame so far over its time loses its last ring now.
#[inline(always)]
fn too_long(by: u32) -> bool {
    if !STEADY {
        return true;
    }
    unsafe {
        OVER += 1;
        by > GRACE * 4 || OVER > if by > GRACE { 1 } else { 2 }
    }
}
static mut LATE: u8 = 0;
/// Clock ticks of a frame the building gives up after late frames.
static mut EASE: u32 = 0;
const EASE_STEP: u32 = 16_000;
const EASE_MOST: u32 = num(option_env!("VOXIDE_LOD_EASE"), if crate::duo::ON { 96_000 } else { 64_000 }) as u32;
/// Frames on time before it reaches farther again after late ones.
static mut PAUSE: u8 = 0;
const PAUSE_FRAMES: u8 = 90;
/// About what another ring takes to draw, clock ticks.
const RING_TICKS: u32 = 5_000;

/// The ring's chunks, nearest first.
static NEAREST: [(i8, i8); SLOTS] = {
    let mut t = [(0i8, 0i8); SLOTS];
    let (mut n, mut d) = (0, 0);
    while n < SLOTS {
        let mut j = -d;
        while j <= d {
            let mut i = -d;
            while i <= d {
                if i == d || i == -d || j == d || j == -d {
                    t[n] = (i as i8, j as i8);
                    n += 1;
                }
                i += 1;
            }
            j += 1;
        }
        d += 1;
    }
    t
};

#[inline(never)]
fn chunk(cam: &Camera, rows: &[[i32; 3]; 3], s: &Slot, near: bool, pen: &mut Pen) {
    unsafe {
        let (cx, cz) = (s.cx as i32, s.cz as i32);
        let (ox, oz) = (cx * CW * BLOCK - cam.x, cz * CW * BLOCK - cam.z);
        let oy = -cam.y;
        let mut t = [0i32; 3];
        let mut k = 0;
        while k < 3 {
            t[k] = (rows[k][0] * ox + rows[k][1] * oy + rows[k][2] * oz) >> 12;
            k += 1;
        }
        scene::load_translation(Vec3I32::new(t[0], t[1], t[2]));
        let f = (FACES as *const u32).add(s.start as usize);
        let eye = (-ox, cam.y, -oz);
        if near {
            // The height that is farthest ahead, for all of them.
            let at = (t[2] << 12) + (rows[2][1] * s.top as i32 * BLOCK).max(0);
            hidden(0, at, rows[2][0], rows[2][2]);
            hidden(1, at, rows[2][2], rows[2][0]);
            chunk_faces::<true>(f, s, eye, pen);
        } else {
            chunk_faces::<false>(f, s, eye, pen);
        }
    }
}

/// Which sides of a near chunk are wholly nearer than SKIP, by the sides' axis:
/// bit p of entry e for the ones in plane p that reach no farther ahead than cell
/// e. Half of what a near chunk has is, and this is a fifth of a projection.
static mut HIDDEN: [[u16; 16]; 2] = [[0; 16]; 2];
/// The end of a side that is farther ahead: its last cell (7) or its first (0).
static mut FAR_END: [u32; 2] = [0; 2];

/// Fill in HIDDEN for one axis. `at` is the depth of the chunk's corner, `out` and
/// `along` what a unit across the planes and along them adds, all times 4096.
#[inline(never)]
#[optimize(speed)]
fn hidden(axis: usize, at: i32, out: i32, along: i32) {
    const PLANES: u32 = 9;
    // The faces lap over by LAP, and the GTE rounds on its own.
    const LIMIT: i32 = (SKIP - 16) << 12;
    let last = along > 0;
    let mut v = at + if last { along * (128 + LAP as i32) } else { 0 };
    if out < 0 {
        v += out * 128 * (PLANES as i32 - 1);
    }
    let (step, on) = (out.abs() << 7, along << 7);
    // `n` planes are too near, counted from the nearest; `v` is the next one's depth.
    let (mut n, mut e) = (0, 0);
    while e < 8 {
        while n < PLANES && v < LIMIT {
            v += step;
            n += 1;
        }
        while n > 0 && v - step >= LIMIT {
            v -= step;
            n -= 1;
        }
        let m = (1u32 << n) - 1;
        unsafe { HIDDEN[axis][e] = if out < 0 { m << (PLANES - n) } else { m } as u16 };
        v += on;
        e += 1;
    }
    unsafe { FAR_END[axis] = if last { 7 } else { 0 } };
}

/// A chunk's faces. `eye` is the camera in the chunk's own units; NEAR when some
/// can be too close to draw.
#[inline(never)]
#[optimize(speed)]
fn chunk_faces<const NEAR: bool>(f: *const u32, s: &Slot, eye: (i32, i32, i32), pen: &mut Pen) {
    unsafe {
        let mut f = f;
        let mut kind = 0;
        let ey = eye.1;
        let lit = core::ptr::addr_of!(LIT[0]) as *const u32;
        #[cfg(feature = "perf-bench")]
        {
            SEEN += count(s) as u32;
        }
        flats::<NEAR>(f, s.n[0] as usize, lit, false, ey, pen);
        f = f.add(s.n[0] as usize);
        while kind < 4 {
            let n = s.n[1 + kind] as usize;
            let (e, plus) = (if kind < 2 { eye.0 } else { eye.2 }, kind & 1 == 0);
            // They all face away from an eye that is past the chunk's far side.
            if n == 0 || if plus { e <= 0 } else { e >= CW * BLOCK } {
                f = f.add(n);
                kind += 1;
                continue;
            }
            let lit = core::ptr::addr_of!(LIT[1 + (kind >> 1)]) as *const u32;
            let end = f.add(n);
            let hid = core::ptr::addr_of!(HIDDEN[kind >> 1]) as *const u16;
            let far_end = FAR_END[kind >> 1];
            while f < end {
                let w = *f;
                f = f.add(1);
                if NEAR && *hid.add(((w >> 4 & 7) + (w >> 7 & far_end)) as usize) >> (w & 15) & 1 != 0 {
                    continue;
                }
                let p = (w & 15) << 7;
                if (e > p as i32) != plus {
                    continue;
                }
                let a0 = (w & 0x70) << 3;
                let a1 = a0 + (w & 0x380) + 128 + LAP;
                let y0 = (w >> 10 & 127) << 22;
                let y1 = y0 + ((w >> 17 & 127) << 22);
                let y0 = y0.wrapping_sub(LAP << 16);
                let c = *lit.add((w >> 24) as usize);
                let (xy, z) = if kind < 2 {
                    ([y1 | p, y1 | p, y0 | p, y0 | p], [a0, a1, a0, a1])
                } else {
                    ([y1 | a0, y1 | a1, y0 | a0, y0 | a1], [p, p, p, p])
                };
                if !NEAR && w >> 17 & 127 > TALL {
                    close(&xy, &z, c, pen);
                } else if !project::<NEAR>(&xy, &z, c, pen) {
                    // `close` in place: most of a town's near faces are walls.
                    cut(&xy, &z, c, pen);
                }
            }
            kind += 1;
        }
        let n = s.n[5] as usize;
        if n != 0 {
            stand::<NEAR>(f, n, s.level, eye, pen);
        }
        let lit = core::ptr::addr_of!(LIT[1]) as *const u32;
        // From the open a roof's underside is eaves at the most.
        if ROOFED {
            flats::<NEAR>(f.add(n), s.n[6] as usize, lit, true, ey, pen);
        }
    }
}

/// Floors, or roofs: `n` of a chunk's level faces.
#[inline(never)]
#[optimize(speed)]
unsafe fn flats<const NEAR: bool>(f: *const u32, n: usize, lit: *const u32, roof: bool, ey: i32, pen: &mut Pen) {
    unsafe {
        let (mut f, end) = (f, f.add(n));
        while f < end {
            let w = *f;
            f = f.add(1);
            let y = (w >> 6 & 0x3FC0) as i32;
            if (y >= ey) != roof {
                continue;
            }
            let (x0, z0) = ((w & 7) << 7, (w & 56) << 4);
            let x1 = x0 + ((w & 0x1C0) << 1) + 128 + LAP;
            let z1 = z0 + ((w & 0xE00) >> 2) + 128 + LAP;
            let y = (y as u32) << 16;
            let c = *lit.add((w >> 20) as usize);
            emit::<NEAR>([y | x0, y | x1, y | x0, y | x1], [z0, z0, z1, z1], c, pen);
        }
    }
}

/// Half a crown's width.
const CROWN: i32 = 2 * BLOCK + BLOCK / 8;

/// Trees: the crown as a box, or far off turned to the eye, and near enough to tell a trunk turned to the eye.
#[inline(never)]
fn stand<const NEAR: bool>(f: *const u32, n: usize, level: u8, eye: (i32, i32, i32), pen: &mut Pen) {
    const HALF: i32 = CROWN;
    // A crown reaches over its chunk's edge by a little, so x is signed.
    let sx = |v: i32| v as u32 & 0xFFFF;
    let mut i = 0;
    while i < n {
        let w = unsafe { *f.add(i) };
        i += 1;
        let x = ((w & 15) << 6) as i32 + BLOCK / 2;
        let z = ((w >> 4 & 15) << 6) as i32 + BLOCK / 2;
        let y = (w >> 8 & 0xFF) << 6;
        if w & LAMP != 0 {
            // A block's middle, turned to the eye, and a little over its size so
            // that the post or the wall it is in does not hide it.
            let (h, k) = (pen.turn.0 * 5 / 16, pen.turn.1 * 5 / 16);
            let (y0, y1) = (y << 16, (y + 68) << 16);
            let shine = unsafe { LIT[0][0] };
            let (l, r, m, q) = (sx(x - h), sx(x + h), sx(z - k), sx(z + k));
            emit::<NEAR>([y1 | l, y1 | r, y0 | l, y0 | r], [m, q, m, q], shine, pen);
            continue;
        }
        let (y0, y1) = ((y + 3 * 64) << 16, (y + 5 * 64 + 40) << 16);
        let (x0, x1, z0, z1) = (sx(x - HALF), sx(x + HALF), (z - HALF) as u32, (z + HALF) as u32);
        let (leaf, bark) = (pen.leaf, pen.bark);
        if ((y1 >> 16) as i32) < eye.1 {
            emit::<NEAR>([y1 | x0, y1 | x1, y1 | x0, y1 | x1], [z0, z0, z1, z1], leaf[0], pen);
        }
        if level > 1 {
            let (h, k) = pen.turn;
            let (l, r) = (sx(x - h), sx(x + h));
            let (m, q) = (sx(z - k), sx(z + k));
            emit::<NEAR>([y1 | l, y1 | r, y0 | l, y0 | r], [m, q, m, q], leaf[1], pen);
            continue;
        }
        if (y0 >> 16) as i32 > eye.1 {
            emit::<NEAR>([y0 | x0, y0 | x1, y0 | x0, y0 | x1], [z0, z0, z1, z1], leaf[2], pen);
        }
        let (dx, dz) = (eye.0 - x, eye.2 - z);
        if dx.abs() > HALF {
            let v = if dx > 0 { x1 } else { x0 };
            emit::<NEAR>([y1 | v, y1 | v, y0 | v, y0 | v], [z0, z1, z0, z1], leaf[1], pen);
        }
        if dz.abs() > HALF {
            let v = if dz > 0 { z1 } else { z0 };
            emit::<NEAR>([y1 | x0, y1 | x1, y0 | x0, y0 | x1], [v, v, v, v], leaf[2], pen);
        }
        {
            let (yb, b) = (y << 16, 40);
            let (l, r, m, q) = if dx.abs() > dz.abs() {
                (x as u32, x as u32, (z - b) as u32, (z + b) as u32)
            } else {
                ((x - b) as u32, (x + b) as u32, z as u32, z as u32)
            };
            emit::<NEAR>([y0 | l, y0 | r, yb | l, yb | r], [m, q, m, q], bark, pen);
        }
    }
}

/// Right and bottom edge of the screen, packed as the GTE packs a corner.
const EDGE: u32 = 239 << 16 | 319;

/// One face, corners 0 1 over 2 3, y and x in one word as the GTE takes them.
#[inline(always)]
fn emit<const NEAR: bool>(xy: [u32; 4], z: [u32; 4], colour: u32, pen: &mut Pen) {
    if NEAR {
        close(&xy, &z, colour, pen);
    } else {
        project::<false>(&xy, &z, colour, pen);
    }
}

/// The nearest a corner of the face may be before it has to be cut up.
#[inline(never)]
fn close(xy: &[u32; 4], z: &[u32; 4], colour: u32, pen: &mut Pen) {
    if !project::<true>(xy, z, colour, pen) {
        cut(xy, z, colour, pen);
    }
}

/// False if a corner is nearer than `CUT` and nothing was drawn.
#[inline(always)]
fn project<const NEAR: bool>(xy: &[u32; 4], z: &[u32; 4], colour: u32, pen: &mut Pen) -> bool {
    unsafe {
        write_data!(0, xy[0]);
        write_data!(1, z[0]);
        write_data!(2, xy[1]);
        write_data!(3, z[1]);
        write_data!(4, xy[2]);
        write_data!(5, z[2]);
        psx_gte::ops::project_triple();
        // This read waits for the three. A write does not wait: the last corner
        // written before it took the first one's place on the console, and every
        // face was half of one there (no emulator shows it).
        let a = read_data!(12);
        write_data!(0, xy[3]);
        write_data!(1, z[3]);
        psx_gte::ops::project_single();
        let (b, c, d) = (read_data!(12), read_data!(13), read_data!(14));
        if NEAR {
            let (z0, z1) = (read_data!(16), read_data!(17));
            let (z2, z3) = (read_data!(18), read_data!(19));
            if z0.max(z1).max(z2.max(z3)) < SKIP as u32 {
                return true;
            }
            if z0.min(z1).min(z2.min(z3)) < CUT as u32 {
                return false;
            }
        }
        // All four off the same edge of the screen.
        let past = EDGE.wrapping_sub(a) & EDGE.wrapping_sub(b) & EDGE.wrapping_sub(c) & EDGE.wrapping_sub(d);
        if (a & b & c & d | past) & 0x8000_8000 != 0 {
            return true;
        }
        if NEAR && bent(&[a, b, c, d]) {
            return false;
        }
        psx_gte::ops::average_z4();
        let mut p = pen.at;
        if p >= pen.end {
            p = next_room(pen);
            if p.is_null() {
                return true;
            }
        }
        pen.at = p.add(PACKET);
        pen.n += 1;
        p.add(2).write(a);
        p.add(3).write(b);
        p.add(4).write(c);
        p.add(5).write(d);
        let z = (read_data!(7) as usize).min(OT_LEN - 1);
        write_data!(8, *(core::ptr::addr_of!(HAZE) as *const u16).add(z) as u32);
        write_data!(6, colour);
        psx_gte::ops::depth_cue_single();
        (*pen.ot).insert_unchecked(z, p, QuadFlat::WORDS);
        p.add(1).write(read_data!(22));
        true
    }
}
/// Is a corner past what the GTE can say (it stops at -1024 and 1023, which
/// bends the face), or is the face over the GPU's 1023 by 511?
#[inline(always)]
fn bent(p: &[u32; 4]) -> bool {
    // Hardly ever, and never while all of it is within 512 across and 256 up.
    let (mut x, mut y) = (0, 0);
    for &v in p {
        x |= v.wrapping_add(512);
        y |= v.wrapping_add(256 << 16);
    }
    x & 0xFC00 | y & 0xFE00_0000 != 0 && too_big(p)
}

#[inline(never)]
fn too_big(p: &[u32; 4]) -> bool {
    let (mut x0, mut x1, mut y0, mut y1) = (i32::MAX, i32::MIN, i32::MAX, i32::MIN);
    for &v in p {
        let (x, y) = (v as i16 as i32, v as i32 >> 16);
        x0 = x0.min(x);
        x1 = x1.max(x);
        y0 = y0.min(y);
        y1 = y1.max(y);
    }
    x0 <= -1024 || y0 <= -1024 || x1 >= 1023 || y1 >= 1023 || x1 - x0 > 1023 || y1 - y0 > 511
}
/// How far a face reaches past its edges, so that no sky shows between two that
/// only nearly meet once they are rounded to pixels.
const LAP: u32 = 5;
/// Words a packet takes, its tag with it.
const PACKET: usize = QuadFlat::WORDS as usize + 1;

#[inline(never)]
#[cold]
fn next_room(pen: &mut Pen) -> *mut u32 {
    while let Some((s, rest)) = pen.more.split_first() {
        pen.more = rest;
        // A whole number of packets, so that `at` meets `end`.
        let n = (s.end as usize).saturating_sub(s.at as usize) / (PACKET * 4);
        if n > 0 {
            pen.at = s.at;
            pen.end = unsafe { s.at.add(n * PACKET) };
            return s.at;
        }
    }
    core::ptr::null_mut()
}

/// A face that comes too near the eye to project: in pieces of up to four
/// blocks, of which the near ones are left out (`SKIP`) or too near to draw.
#[inline(never)]
#[optimize(speed)]
fn cut(xy: &[u32; 4], z: &[u32; 4], colour: u32, pen: &mut Pen) {
    // Signed: a side that starts at the floor reaches `LAP` under it.
    let c = |i: usize| [xy[i] as i16 as i32, xy[i] as i32 >> 16, z[i] as i16 as i32];
    let (o, a, b) = (c(0), c(1), c(2));
    let across = [a[0] - o[0], a[1] - o[1], a[2] - o[2]];
    let down = [b[0] - o[0], b[1] - o[1], b[2] - o[2]];
    let steps = |v: &[i32; 3]| ((v[0].abs() + v[1].abs() + v[2].abs() + 4 * BLOCK - 1 - LAP as i32) / (4 * BLOCK)).max(1);
    let (n, m) = (steps(&across), steps(&down));
    if n * m == 1 {
        return;
    }
    let at = #[inline(always)]
    |i: i32, j: i32| {
        let p = #[inline(always)]
        |k: usize| o[k] + across[k] * i / n + down[k] * j / m;
        ((p(1) as u32) << 16 | p(0) as u32 & 0xFFFF, p(2) as u32)
    };
    let mut j = 0;
    while j < m {
        let mut i = 0;
        while i < n {
            let (p, q, r, s) = (at(i, j), at(i + 1, j), at(i, j + 1), at(i + 1, j + 1));
            project::<true>(&[p.0, q.0, r.0, s.0], &[p.1, q.1, r.1, s.1], colour, pen);
            i += 1;
        }
        j += 1;
    }
}
