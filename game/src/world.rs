//! Chunked, streamed voxel world.
//!
//! A GRID x GRID ring of 16x16x128 chunks is kept loaded around the player and
//! recentred (toroidally) as they move, so the world is effectively infinite
//! while only ~25 chunks live in RAM. Terrain is seeded fixed-point value noise
//! -> biome -> height + caves + ores + lava + trees. Each chunk caches its
//! visible-face mesh (rebuilt on gen/edit, never per frame); the renderer walks
//! only chunks that pass a cheap distance + horizontal-frustum cull.

use crate::far;
use crate::flame;
use crate::light;
use crate::{
    floor_div, Camera, AIR, BLOCK, CACTUS, CLAY, COAL_ORE, DIAMOND_ORE, DIRS, DIRT, FLOWER_R, FLOWER_Y, GOLD_ORE, GRASS, IRON_ORE, LAVA, LEAVES, PROJ_H,
    SAND, SAPLING, SNOW, STONE, TALL_GRASS, WATER, WHEAT, WHEAT_RIPE, WOOD,
};
use crate::{
    is_flammable, CINDERSTONE, EMBER_CAP, FIRE, LUMISTONE, OBSIDIAN, PORTAL, SINK_SAND, SUGAR_CANE,
    TORCH, VOID_PORTAL, VOID_STONE,
};
use crate::{
    is_lava, is_small_block, is_water, lava_level, lava_of_level, water_level, water_of_level,
    COBBLE, GLASS, LAVA_MAX_RUN, WATER_MAX_RUN,
};
use psx_gte::math::Vec3I16;
use psx_gte::scene;
use psx_math::int32::isqrt_i32;

mod rle;
pub mod lod;
mod torchlight;
use rle::{rget, rset};

/// A 128-bit set with the same shape as `psx_math::Mask64`: one bit per chunk
/// row (`ly`), so the column occupancy, per-plane row bitmaps and the greedy
/// merge spans all work on whole rows with a handful of word operations. The
/// SDK's mask stops at 64 bits; the world is 128 tall, so this is the local
/// four-word twin rather than a change to the shared crate.
#[derive(Copy, Clone, PartialEq, Eq)]
struct Mask128([u32; 4]);

impl Mask128 {
    const EMPTY: Mask128 = Mask128([0; 4]);

    #[inline(always)]
    fn set(&mut self, bit: usize) {
        self.0[bit >> 5] |= 1 << (bit & 31);
    }

    #[inline(always)]
    fn clear(&mut self, bit: usize) {
        self.0[bit >> 5] &= !(1 << (bit & 31));
    }

    /// Is `bit` set? A bit past 127 is not.
    #[inline(always)]
    fn test(self, bit: usize) -> bool {
        bit < 128 && self.0[bit >> 5] >> (bit & 31) & 1 != 0
    }

    /// The set holding only `bit` (empty for a bit past 127).
    #[inline(always)]
    const fn bit(bit: usize) -> Mask128 {
        if bit >= 128 {
            Mask128::EMPTY
        } else {
            let mut w = [0u32; 4];
            w[bit >> 5] = 1 << (bit & 31);
            Mask128(w)
        }
    }

    /// The set of the lowest `count` bits (all 128 for a count of 128 or more).
    #[inline(always)]
    const fn first(count: usize) -> Mask128 {
        let mut w = [0u32; 4];
        let full = count / 32;
        let rem = count % 32;
        let mut i = 0;
        while i < full && i < 4 {
            w[i] = u32::MAX;
            i += 1;
        }
        if rem != 0 && full < 4 {
            w[full] = (1u32 << rem) - 1;
        }
        Mask128(w)
    }

    /// The set of bits `lo..hi` (`hi` exclusive); empty when `lo >= hi`.
    #[inline(always)]
    #[must_use]
    const fn range(lo: usize, hi: usize) -> Mask128 {
        Mask128::first(hi).and_not(Mask128::first(lo))
    }

    /// Every bit moved up by `n` (taken modulo 128); bits past 127 drop.
    #[inline(always)]
    #[must_use]
    const fn shl_by(self, n: u32) -> Mask128 {
        let k = (n & 31) as usize;
        let ws = ((n >> 5) & 3) as usize;
        let mut out = [0u32; 4];
        let mut i = ws;
        while i < 4 {
            let j = i - ws;
            // Word j shifted up by k, plus the top k bits of word j-1.
            let mut v = self.0[j] << k;
            if j > 0 {
                v |= (self.0[j - 1] >> 1) >> (31 - k as u32);
            }
            out[i] = v;
            i += 1;
        }
        Mask128(out)
    }

    /// Every bit moved down by `n` (taken modulo 128); bits below 0 drop.
    #[inline(always)]
    #[must_use]
    const fn shr_by(self, n: u32) -> Mask128 {
        let k = (n & 31) as usize;
        let ws = ((n >> 5) & 3) as usize;
        let mut out = [0u32; 4];
        let mut i = 0;
        while i + ws < 4 {
            let j = i + ws;
            // Word j shifted down by k, plus the low k bits of word j+1.
            let mut v = self.0[j] >> k;
            if j + 1 < 4 {
                v |= (self.0[j + 1] << 1) << (31 - k as u32);
            }
            out[i] = v;
            i += 1;
        }
        Mask128(out)
    }

    /// The number of zero bits below the lowest set bit; 128 for the empty set.
    #[inline(always)]
    #[must_use]
    const fn trailing_zeros(self) -> u32 {
        let mut i = 0;
        while i < 4 {
            if self.0[i] != 0 {
                return (i as u32) * 32 + self.0[i].trailing_zeros();
            }
            i += 1;
        }
        128
    }

    /// The number of zero bits above the highest set bit; 128 for the empty set.
    #[inline(always)]
    #[must_use]
    const fn leading_zeros(self) -> u32 {
        let mut i = 3;
        loop {
            if self.0[i] != 0 {
                return (3 - i as u32) * 32 + self.0[i].leading_zeros();
            }
            if i == 0 {
                return 128;
            }
            i -= 1;
        }
    }

    /// The number of set bits.
    #[inline(always)]
    #[must_use]
    const fn count_ones(self) -> u32 {
        self.0[0].count_ones()
            + self.0[1].count_ones()
            + self.0[2].count_ones()
            + self.0[3].count_ones()
    }

    /// Is no bit set?
    #[inline(always)]
    #[must_use]
    const fn is_empty(self) -> bool {
        self.0[0] | self.0[1] | self.0[2] | self.0[3] == 0
    }

    #[inline(always)]
    #[must_use]
    const fn or(self, o: Mask128) -> Mask128 {
        Mask128([
            self.0[0] | o.0[0],
            self.0[1] | o.0[1],
            self.0[2] | o.0[2],
            self.0[3] | o.0[3],
        ])
    }

    #[inline(always)]
    #[must_use]
    const fn and(self, o: Mask128) -> Mask128 {
        Mask128([
            self.0[0] & o.0[0],
            self.0[1] & o.0[1],
            self.0[2] & o.0[2],
            self.0[3] & o.0[3],
        ])
    }

    #[inline(always)]
    #[must_use]
    const fn and_not(self, o: Mask128) -> Mask128 {
        Mask128([
            self.0[0] & !o.0[0],
            self.0[1] & !o.0[1],
            self.0[2] & !o.0[2],
            self.0[3] & !o.0[3],
        ])
    }
}

/// A cross-sprite plant (wheat/sapling/flower/tall grass): rendered as an
/// X-billboard, never as a meshed cube. `face_here` treats these as see-through
/// so they neither emit cube faces nor hide the block behind them; `commit_mesh`
/// records their cells into the chunk's plant list for the render pass.
/// Portal sheets ride the same list, walk-through and unmeshed, but draw as a
/// blended pane (main::emit_portal).
#[inline]
pub fn is_cross_plant(b: u8) -> bool {
    b == WHEAT
        || b == WHEAT_RIPE
        || b == SAPLING
        || b == FLOWER_R
        || b == FLOWER_Y
        || b == TALL_GRASS
        || b == FIRE
        || b == PORTAL
        || b == VOID_PORTAL
        || b == EMBER_CAP
        || b == SUGAR_CANE
}

pub const CW: i32 = 16;
pub const CH: i32 = 128;
const CWU: usize = 16;
const CHU: usize = 128;
const CHUNK_VOL: usize = CWU * CWU * CHU; // 32768
/// The widest the loaded square gets, in chunks (far.rs): 3x3 on the
/// PlayStation, ~48 blocks; the render ring is all of it.
pub const GRID_MAX: i32 = 2 * ((far::MAX_BLOCKS + 15) / 16) + 1;
/// Room for chunks, and how many of the slots are in use.
const NCHUNKS: usize = if !cfg!(target_arch = "mips") {
    340
} else if crate::duo::ON {
    12
} else {
    (GRID_MAX * GRID_MAX) as usize // 9
};
#[inline(always)]
fn chunks() -> usize {
    if cfg!(target_arch = "mips") {
        NCHUNKS
    } else if !crate::duo::ON {
        (far::grid() * far::grid()) as usize
    } else if far::blocks() == crate::DRAW_BLOCKS {
        12
    } else {
        NCHUNKS
    }
}
#[inline(always)]
fn pool() -> usize {
    chunks() + 1
}
/// A set of chunk slots.
#[derive(Clone, Copy)]
struct Slots([u32; (NCHUNKS + 31) / 32]);
impl Slots {
    const NONE: Slots = Slots([0; (NCHUNKS + 31) / 32]);
    #[inline(always)]
    fn put(&mut self, s: usize) {
        self.0[s >> 5] |= 1 << (s & 31);
    }
    #[inline(always)]
    fn drop(&mut self, s: usize) {
        self.0[s >> 5] &= !(1 << (s & 31));
    }
    #[inline(always)]
    fn has(&self, s: usize) -> bool {
        self.0[s >> 5] >> (s & 31) & 1 != 0
    }
    #[inline(always)]
    fn none(&self) -> bool {
        self.0.iter().all(|w| *w == 0)
    }
    /// Take the lowest slot out.
    #[inline(always)]
    fn pop(&mut self) -> Option<usize> {
        let i = self.0.iter().position(|w| *w != 0)?;
        let b = self.0[i].trailing_zeros() as usize;
        self.0[i] &= self.0[i] - 1;
        Some(i << 5 | b)
    }
}
/// An index into the shared face storage.
#[cfg(target_arch = "mips")]
type Ix = u16;
#[cfg(not(target_arch = "mips"))]
type Ix = u32;
/// Headroom: meshing the sea floor (faces vs water) adds faces/chunk, and what does not fit
/// is a hole: a chunk of towers has over 3200, and lost every wall of the direction that is
/// meshed last.
const MAX_FACES: usize = if crate::duo::ON && cfg!(target_arch = "mips") { 3000 } else { 4800 };

// Blocks are stored as per-column runs (world/rle.rs). They were 7-bit packed,
// 14,337 bytes a chunk whatever it held.
#[allow(dead_code)]
const BLOCK_BITS: usize = 7;

// Unpacked u8 scratch for terrain gen (gen_column/maybe_tree fill it; finish_chunk
// packs it into the chunk). Only one chunk generates at a time, so one is enough.
static mut GEN_SCRATCH: [u8; CHUNK_VOL] = [AIR; CHUNK_VOL];
// Per-column height/biome cache for the in-progress chunk: gen_column fills it,
// finish_chunk's tree/decoration pass reuses it instead of recomputing height_at
// (3x vnoise) and biome_at a second and third time per column. Only one chunk
// generates at a time, so a single 256-entry cache is enough.
static mut GEN_H: [i16; CHUNK_AREA] = [0; CHUNK_AREA];
static mut GEN_BM: [u8; CHUNK_AREA] = [0; CHUNK_AREA];

// Unpacked u8 copy of the chunk currently being MESHED. Decoded once when a mesh
// starts, so the ~96K per-chunk block reads in greedy_plane hit a flat u8 array
// instead of paying the 5-bit unpack each time. Distinct from GEN_SCRATCH so a
// gen and a mesh (different chunks) can run the same frame.
static mut MESH_SCRATCH: [u8; CHUNK_VOL] = [AIR; CHUNK_VOL];
// The decoded block cache remains valid after a mesh commits. Block edits patch
// it in place, so repeated mining/placement in one chunk does not pay another
// 16K packed-block decode on every hit.
static mut MESH_SCRATCH_OWNER: usize = usize::MAX;

/// Unpack chunk `s`'s block runs into MESH_SCRATCH for fast meshing.
fn decode_to_mesh_scratch(s: usize) {
    unsafe {
        if MESH_SCRATCH_OWNER == s {
            return;
        }
        let mut top = 0usize;
        col_masks_reset();
        decode_blocks::<false>(s, 0, CHUNK_VOL, &mut top);
        // Highest ly holding anything but air. Nothing above it can emit a face
        // (a face needs a MESHABLE cell, and every cell up there is air), so the
        // mesher clips its y range to this -- see dir_dims.
        MESH_YHI = top / (CWU * CWU);
        MESH_SCRATCH_OWNER = s;
    }
}

// Highest non-air ly in MESH_SCRATCH, set by decode_to_mesh_scratch.
static mut MESH_YHI: usize = CHU as usize - 1;

const SEA: i32 = 28; // sea level (block y)
/// Highest the V2 shape climbs. The 1.2 spline keeps `CH - 4`: a world that
/// was saved as V1 must keep generating exactly the terrain it was built
/// on. V2 stops at 100, which is as tall as a 20-block draw distance can
/// present anyway, and the massifs that used to run to 124 now end in table-top
/// summits instead of towering out of view.
const SHAPE_TOP: i32 = 100;
const LAVA_Y: i32 = 9; // cave air below this fills with lava
const SEED: i32 = 0x5D2C;
// Extra seed entropy for "NEW WORLD" (title-screen timing); 0 = the classic
// default world, so headless captures stay deterministic.
static mut SEED_XTRA: i32 = 0;

#[inline]
fn seedx() -> i32 {
    SEED ^ unsafe { SEED_XTRA }
}

/// The NEW WORLD seed in use (0 = the default world), for the save.
pub fn seed_extra() -> i32 {
    unsafe { SEED_XTRA }
}

/// Rebuild the ring for `dim` around (bx, bz) on the seed `extra`, even when
/// the dimension and seed are the ones loaded: a load replaces the world, and
/// the old early return in set_dimension kept every chunk holding the
/// session's edits, so blocks placed after a save survived its load (an item
/// duplication), and a NEW WORLD save replayed onto the default terrain.
pub fn reload<F: FnMut(usize, usize)>(dim: u8, extra: i32, bx: i32, bz: i32, mut progress: F) {
    prepare_new_world(extra);
    unsafe { DIM = dim };
    sync_init(bx, bz, &mut progress);
}

/// Reset every chunk/pool/stream static so `init` can regenerate a fresh world
/// with `extra` mixed into the seed (the "NEW WORLD" path).
#[optimize(size)]
pub fn prepare_new_world(extra: i32) {
    #[cfg(not(target_arch = "mips"))]
    far::settle();
    fluid_reset();
    duo_forget();
    unsafe {
        SEED_XTRA = extra;
        FULL.0 = 0;
        let mut s = 0;
        while s < chunks() {
            CHUNKS[s].loaded = false;
            CHUNKS[s].dirty = false;
            CHUNKS[s].face_slot = NO_SLOT;
            CHUNK_SRC_N[s] = 0;
            rle::free(s);
            s += 1;
        }
        let mut p = 0;
        while p < pool() {
            POOL_OWNER[p] = usize::MAX;
            POOL_NFACE[p] = 0;
            POOL_NPLANT[p] = 0;
            p += 1;
        }
        GEN_S = usize::MAX;
        EARLY = false;
        MESH_S = usize::MAX;
        EDIT_MESH_S = usize::MAX;
        MESH_SCRATCH_OWNER = usize::MAX;
        GRASS_CURSOR = 0;
    }
}

struct Chunk {
    cx: i32,
    cz: i32,
    loaded: bool,
    dirty: bool,    // mesh out of date (block edit or a neighbour appeared)
    face_slot: u16, // index into FACE_POOL, or NO_SLOT if this chunk has no mesh
    face_lod: u8,   // LOD level the current mesh was built at (0 near, 1 far)
                    // blocks: world/rle.rs, indexed by slot
}

const EMPTY_CHUNK: Chunk = Chunk {
    cx: 0,
    cz: 0,
    loaded: false,
    dirty: false,
    // 0, NOT the real NO_SLOT default: an all-zero initializer keeps the
    // 350 KiB CHUNKS array in .bss instead of shipping it as baked bytes in
    // the EXE. boot_prepare stamps NO_SLOT before anything reads it.
    face_slot: 0,
    face_lod: 0,
};

static mut CHUNKS: [Chunk; NCHUNKS] = [EMPTY_CHUNK; NCHUNKS];

// --- face pool ---
//
// The cached face mesh (8.8KB/chunk) lives here, NOT inline in every Chunk, so
// face RAM is bounded by how many chunks can be ON SCREEN at once, not by GRID^2.
// Only chunks within render range carry a slot; a chunk that leaves range frees
// its slot (and re-meshes if it comes back). This is what lets GRID grow large.
// Sized from RENDER_R rather than by hand: every in-range chunk owns one slot,
// plus the one a streaming commit reserves while the chunk's old mesh stays on
// screen (reserve_stream_slot). Slots only ever go to in-range chunks -- recenter
// frees the rest and alloc/reserve evict any stragglers -- so nothing beyond this
// is ever touched. It was 28, a leftover from the 5x5 mesh ring, which left 18
// slots (~350 KB) that only a RENDER_R of 2 could reach.
const POOL: usize = NCHUNKS + 1;
const NO_SLOT: u16 = u16::MAX;
/// Face storage for every pool slot, shared. A slot's faces live contiguously
/// at ARENA_F[POOL_BASE[p]..][..POOL_CAP[p]], so RAM follows the faces meshes
/// actually have rather than POOL x MAX_FACES: a fixed 3000-face slot averaged
/// ~20% full (48-chunk survey: mean 643 faces, p90 993, max 1219).
///
/// ARENA_PER_SLOT is a budget, not a per-chunk cap: one chunk may still use up
/// to MAX_FACES as long as the ring's total fits. At 1224 a ring where every
/// chunk hit the survey maximum (and the streaming reserve slot is live too)
/// still fits. Past that, arena_alloc compacts and then truncates the mesh (the
/// same failure the fixed slots have at MAX_FACES).
const ARENA_PER_SLOT: usize = if cfg!(feature = "ram-stress") {
    500
} else if crate::duo::ON {
    1100 // more chunks to share it: one crowded chunk weighs less, and `duo_shed`
} else {
    // Land needs 1150. The rest is for cities: halls and farms to the top of the world take
    // 24,700 faces, towers wall to wall 34,000.
    3500
};
const ARENA_FACES: usize = POOL * ARENA_PER_SLOT;
static mut ARENA_F: [u32; ARENA_FACES] = [0; ARENA_FACES];
/// Start and capacity of each slot's region in ARENA_F/ARENA_S. A region is
/// held while POOL_CAP > 0; one whose owner has gone (POOL_OWNER == MAX) is
/// dropped the next time anything allocates.
static mut POOL_BASE: [Ix; POOL] = [0; POOL];
static mut POOL_CAP: [Ix; POOL] = [0; POOL];
/// Meshes cut short because the arena was full even after compacting.
static mut ARENA_SHORT: u32 = 0;
/// Compactions run (arena_alloc found no gap).
static mut ARENA_COMPACTS: u32 = 0;
/// ram-stress builds only: invariant violations found after an allocation.
#[cfg(feature = "ram-stress")]
static mut ARENA_BAD: u32 = 0;
/// Per-face vertex ambient occlusion, ONE BYTE beside each packed face word:
/// two bits per corner in emit_face's v0..v3 order, 3 = fully lit, 0 = darkest.
/// It rides alongside rather than inside the face word because that word is
/// exactly full (4+6+4+3+7+4+3+1 = 32) and the only bits left to steal are the
/// greedy merge run caps, which measured 50% of the frame (see `pack`).
/// Per-face side-band, one entry per face, parallel to ARENA_F.
///   bits 0-7   ambient-occlusion, 2 bits per corner
///   bits 8-10  skylight level, 0..LIGHT_BUCKETS-1
/// Light lives here rather than in the packed face word because that word is
/// exactly full -- it had light in bit 31, so any value above 1 shifted off the
/// end and corrupted the face. This array is already read for every surviving
/// face to get AO, so carrying light in the spare byte is a 16-bit load instead
/// of an 8-bit one and costs no extra cache miss.
// Zero-initialized (.bss) rather than the AO_LIT fill it semantically wants:
// the fill shipped 164 KiB of repeated bytes in the EXE. boot_prepare stamps
// the real default.
static mut ARENA_S: [u16; ARENA_FACES] = [0; ARENA_FACES];
static mut POOL_DIR_START: [[u16; 7]; POOL] = [[0; 7]; POOL];
static mut POOL_NFACE: [u16; POOL] = [0; POOL];
/// Largest mesh this session committed, in faces. Host builds only: the PC
/// port's agent publishes it as `world.faces_peak`, which is how the 1.3 cave
/// chambers were priced against MAX_FACES/ARENA_PER_SLOT (AUDIT.md). A console
/// build has nobody to report to, so it costs no RAM or code there.
#[cfg(not(target_arch = "mips"))]
static mut FACES_PEAK: u32 = 0;
// Optional per-plane rectangle bounds. The face start/end range remains the
// authority for emptiness; a zero bound falls back to per-face culling.
static mut POOL_PLANE_BOUNDS: [[u32; PL_TOTAL]; POOL] = [[0; PL_TOTAL]; POOL];
// Cross-sprite plant cells and small shaped blocks recorded per meshed chunk
// (see is_cross_plant/is_small_block). Each entry packs local coords + block:
// lx | ly<<4 | lz<<10 | blk<<14. Scanned once per mesh in commit_mesh,
// iterated by for_plants. Shapes are listed first so a dense farm cannot
// starve a fence or door. 192/chunk holds the Greenvale fields (104 ripe wheat
// plus ~26 fence/torch entries in the busiest chunk) with headroom; a player
// tiling a whole 16x16 chunk with 256 plants still hits the ceiling.
const MAX_PLANTS: usize = 192;
static mut POOL_PLANTS: [[u32; MAX_PLANTS]; POOL] = [[0; MAX_PLANTS]; POOL];
static mut POOL_NPLANT: [u16; POOL] = [0; POOL];
static mut MESH_PLANTS: [u32; MAX_PLANTS] = [0; MAX_PLANTS];
static mut MESH_NPLANT: usize = 0;

// Per-plane face ranges within each dir's span. greedy_plane meshes planes in
// ascending order, so a dir's faces are already plane-sorted; recording where
// each plane starts lets the renderer iterate ONLY the camera-facing plane
// sub-range (the per-face backface test depends only on the plane coordinate,
// so a range cut is exact) instead of testing every face. Layout per slot:
// dir0 planes at [0..=16], dir1 [17..=33], dir2 [34..=98], dir3 [99..=163],
// dir4 [164..=180], dir5 [181..=197] (each dir has plane_count+1 boundaries).
const PL_OFF: [usize; 6] = [0, 17, 34, 163, 292, 309];
const PL_N: [usize; 6] = [16, 16, 128, 128, 16, 16];
const PL_TOTAL: usize = 326;
/// Entries are ABSOLUTE arena indices (the slot's POOL_BASE already added), so
/// the renderer indexes ARENA_F directly and never needs the slot's base: a
/// per-slot base pointer cost chunk_faces a register it spilled around the
/// empty-plane skip. Moving a region (arena_alloc) rebases its table.
static mut POOL_PLANE_START: [[Ix; PL_TOTAL]; POOL] = [[0; PL_TOTAL]; POOL];
const _: () = assert!(ARENA_FACES <= Ix::MAX as usize);
static mut POOL_OWNER: [usize; POOL] = [usize::MAX; POOL]; // chunk slot owning each, or MAX

// Player chunk, refreshed by recenter() each frame; stream_tick uses it to mesh
// only chunks within render range.
static mut PLAYER_CX: i32 = 0;
static mut PLAYER_CZ: i32 = 0;
// The player's block column as of the last recenter: streaming priority and
// urgency are judged by how far a chunk is from where he stands.
static mut PLAYER_BX: i32 = 0;
static mut PLAYER_BZ: i32 = 0;
// Chunk-radius that gets meshed (covers the draw distance in any facing). POOL
// follows it.
// Mesh ring: 3x3 around the player up to a 16-block draw. A chunk entering it
// is 16+ blocks out -- past the far plane -- so it meshes before it can be
// seen. The old 5x5 ring meshed 25 chunks per boundary cross; that streaming
// load, not face count, was what kept walking frames off the 30fps quantum
// below ~17-block draws. A longer draw (main::DRAW_BLOCKS) needs the 5x5 ring,
// which is the whole loaded GRID: its outer chunks mesh as they load, inside
// the view.
// (far::ring.)

/// Find a free pool slot for chunk `s`, or reuse its current one. Evicts a slot
/// owned by an out-of-render-range chunk if the pool is full. Returns NO_SLOT if
/// every slot is held by an in-range chunk (POOL too small -- shouldn't happen).
fn alloc_slot(s: usize) -> u16 {
    unsafe {
        if CHUNKS[s].face_slot != NO_SLOT {
            return CHUNKS[s].face_slot;
        }
        let mut p = 0;
        while p < pool() {
            if POOL_OWNER[p] == usize::MAX {
                POOL_OWNER[p] = s;
                CHUNKS[s].face_slot = p as u16;
                return p as u16;
            }
            p += 1;
        }
        // Full: evict a slot whose owner is now out of render range.
        let mut p = 0;
        while p < pool() {
            let o = POOL_OWNER[p];
            if o != usize::MAX && !in_render_range(o) {
                CHUNKS[o].face_slot = NO_SLOT;
                CHUNKS[o].dirty = true; // re-mesh if it returns to view
                POOL_OWNER[p] = s;
                CHUNKS[s].face_slot = p as u16;
                return p as u16;
            }
            p += 1;
        }
        NO_SLOT
    }
}

/// Reserve a pool slot without publishing it through CHUNKS[s].face_slot.
/// Streaming copies into this hidden slot over several frames, then swaps it in
/// atomically so rendering never observes a partial mesh.
fn reserve_stream_slot(s: usize) -> u16 {
    unsafe {
        let old = CHUNKS[s].face_slot;
        let mut p = 0usize;
        while p < pool() {
            if POOL_OWNER[p] == usize::MAX {
                POOL_OWNER[p] = s;
                return p as u16;
            }
            p += 1;
        }
        p = 0;
        while p < pool() {
            if p as u16 != old {
                let o = POOL_OWNER[p];
                if o != usize::MAX && !in_render_range(o) {
                    CHUNKS[o].face_slot = NO_SLOT;
                    CHUNKS[o].dirty = true;
                    POOL_OWNER[p] = s;
                    return p as u16;
                }
            }
            p += 1;
        }
        NO_SLOT
    }
}

/// Is loaded chunk slot `s` within RENDER_R chunks of the player (in any facing)?
fn in_render_range(s: usize) -> bool {
    unsafe {
        if !CHUNKS[s].loaded {
            return false;
        }
        if crate::duo::ON {
            // A chunk nobody wants keeps its mesh until its slot is claimed: a
            // player who turns back finds it there. There is a pool slot for each.
            return true;
        }
        (CHUNKS[s].cx - PLAYER_CX).abs() <= far::ring() && (CHUNKS[s].cz - PLAYER_CZ).abs() <= far::ring()
    }
}

/// LOD level for chunk `s`: 0 (near, fine mesh) or 1 (far, coarse mesh).
#[inline(always)]
fn chunk_lod(s: usize) -> u8 {
    unsafe {
        let d = (CHUNKS[s].cx - PLAYER_CX)
            .abs()
            .max((CHUNKS[s].cz - PLAYER_CZ).abs());
        if d > LOD_R {
            1
        } else {
            0
        }
    }
}

/// Set the merge cap + record the LOD for the chunk about to be meshed.
fn set_mesh_lod(s: usize) {
    let lod = chunk_lod(s);
    unsafe {
        MESH_CAP = if lod == 1 { MAX_MERGE_FAR } else { MAX_MERGE };
        CHUNKS[s].face_lod = lod;
    }
}

// Scratch face mask for 2D greedy meshing (largest plane is CHU*CWU = 1024).
// Face mask cells are u16, not u8: the low 7 bits are the block and the top
// bits are a SKYLIGHT bucket, so the greedy merge's single equality test also
// refuses to merge across a light step. That is the whole cost of block light
// in the mesher -- no second array, no second compare.
static mut FMASK: [u16; CHU as usize * CWU] = [0; CHU as usize * CWU];
/// Rows of FMASK (the plane's b axis) that hold at least one face cell after
/// `build_mask`; the greedy seed scan skips the others. All ones on the
/// dense border path.
static mut FMASK_ROWS: Mask128 = Mask128::EMPTY;
/// Per row of FMASK, one bit per cell that holds a face (bit a of row b).
/// The greedy seed scan jumps between set bits instead of reading every
/// cell of a non-empty row; the merge clears the bits of the cells it
/// consumes as it zeroes them.
static mut FMASK_BITS: [Mask128; CHU as usize] = [Mask128::EMPTY; CHU as usize];
/// The +Y or -Y candidate cells of every y-plane, bucketed by plane: bit lx
/// of `Y_COLS[ly][lz]` is set when column (lx, lz) has a meshable cell at ly
/// whose neighbour along the normal can be seen through. One pass over the
/// 256 column masks fills it for a direction, so a y-plane's mask build
/// visits its candidate cells instead of testing all 256 columns. `Y_ANY` is
/// the OR over columns (bit ly: plane ly has a candidate at all). Rebuilt
/// when the direction or the column masks change (decode or edit), tracked
/// by the key below.
static mut Y_COLS: [[u16; CWU]; CHU as usize] = [[0; CWU]; CHU as usize];
static mut Y_ANY: Mask128 = Mask128::EMPTY;
static mut Y_COLS_KEY: (usize, u32) = (usize::MAX, 0);
static mut COL_MASKS_EPOCH: u32 = 0;
/// Per-column occupancy of the chunk in MESH_SCRATCH, one bit per ly: which
/// cells are meshable (CLS_MESH) and which can be seen through (CLS_SEE).
/// Built alongside every scratch decode and kept in step by the edit
/// writers, so `build_mask` can find a plane's face cells with a few
/// 128-bit ANDs per column instead of visiting every cell. Index is
/// lx + lz * CWU.
static mut COL_MESH: [Mask128; CWU * CWU] = [Mask128::EMPTY; CWU * CWU];
static mut COL_SEE: [Mask128; CWU * CWU] = [Mask128::EMPTY; CWU * CWU];
/// One bit per column of the chunk in MESH_SCRATCH: it holds (or once held,
/// after an edit) a light source. A superset is fine; build_sky_top walks the
/// flagged columns only.
static mut LIGHT_COLS: [u32; CWU * CWU / 32] = [0; CWU * CWU / 32];

#[inline(always)]
fn col_masks_reset() {
    unsafe {
        // Zero in place: 16 KB of column masks as a stack temporary would blow
        // the scratchpad stack the mesher runs on.
        core::ptr::write_bytes(core::ptr::addr_of_mut!(COL_MESH), 0, 1);
        core::ptr::write_bytes(core::ptr::addr_of_mut!(COL_SEE), 0, 1);
        LIGHT_COLS = [0; CWU * CWU / 32];
        COL_MASKS_EPOCH = COL_MASKS_EPOCH.wrapping_add(1);
    }
}

/// Note block `b` at scratch index `i` during a decode (bits only ever set).
/// Decode blocks `i0..i1` (multiples of 256, i.e. whole layers) of a packed
/// store into MESH_SCRATCH, noting the column masks. `top` tracks the highest
/// non-air index. With FULL the stream mesher's extras are recorded as well:
/// per-column sky top, light sources and plants.
#[inline(always)]
fn decode_blocks<const FULL: bool>(s: usize, i0: usize, i1: usize, top: &mut usize) {
    // Batches stay in cell units (multiples of 4096) so the stream and edit
    // cursors are unchanged; one column is CHU cells.
    rle::decode_cols::<FULL>(s, i0 / CHU, i1 / CHU, top);
}

/// Rewrite the bits of scratch index `i` after an edit stored block `b`.
#[inline(always)]
fn col_masks_set(i: usize, b: u8) {
    let cls = unsafe { BCLASS[b as usize] };
    let col = i & (CWU * CWU - 1);
    let bit = Mask128::bit(i >> 8);
    unsafe {
        COL_MASKS_EPOCH = COL_MASKS_EPOCH.wrapping_add(1);
        if cls & CLS_SPECIAL != 0 {
            rle::SPEC[i >> 8][col >> 5] |= 1 << (col & 31);
            if is_light_source(b) {
                LIGHT_COLS[col >> 5] |= 1 << (col & 31);
            }
        }
        if cls & CLS_MESH != 0 {
            COL_MESH[col] = COL_MESH[col].or(bit);
        } else {
            COL_MESH[col] = COL_MESH[col].and_not(bit);
        }
        if cls & CLS_SEE != 0 {
            COL_SEE[col] = COL_SEE[col].or(bit);
        } else {
            COL_SEE[col] = COL_SEE[col].and_not(bit);
        }
    }
}
/// Height of the first sky-blocking block in each column of the chunk being
/// meshed, rebuilt per mesh. Skylight is derived from depth below it.
static mut SKY_TOP: [u8; CWU * CWU] = [0; CWU * CWU];
/// Two buckets, against Java's sixteen. This is the largest remaining visual
/// gap after the overworld's colour, and it is MEASURED rather than assumed --
/// I previously claimed more levels would cost too much in merge breaks, which
/// was reasoning, not a number, and the number turned out smaller than I said.
///
/// Two experiments, on the profile scene:
///   1. Raising this constant alone changes NOTHING (1,644,351 vs 1,644,332
///      cycles). sky_bucket only ever answers 0 or LIGHT_BUCKETS-1, so more
///      buckets create no intermediate values and therefore no new merge breaks.
///   2. Grading sky_bucket by depth -- one step per two blocks of cover, which is
///      what actually produces intermediate levels -- costs:
///         2 buckets   loop body 1,628,117   face loop 1,431,300
///         4 buckets   loop body 1,716,662   face loop 1,504,800   (+88,545, +5.4%)
///         8 buckets   loop body 1,783,148   face loop 1,570,999   (+155,031, +9.5%)
///
/// So 4-level smooth lighting costs about 5%. What blocks it is STORAGE, not
/// cost: `pack` puts light in bit 31, so any value above 1 shifts off the word
/// and corrupts it. The fix has a precedent already in the tree -- POOL_AO is a
/// parallel per-face byte array that is already read for every surviving face,
/// so widening it to u16 and carrying the light level in the spare byte costs a
/// 16-bit load instead of an 8-bit one and no extra cache miss. Then SKY_LEVELS
/// and SKY_SCALE in main.rs grow to match (the table is rebuilt once a frame, so
/// per-face cost stays one index).
/// Levels of skylight. FOUR, live since 2026-07-30: the graded sky_bucket
/// below, the u16 side-band that carries the value, and SKY_SCALE in main.rs
/// together. It shipped at TWO for a while because the ~90K (+5.4%) work cost
/// tipped the then-tree over a vsync quantum; the current tree absorbs it
/// (see the commit for the re-measurement). Change this constant with
/// SKY_LEVELS/SKY_SCALE together.
const LIGHT_BUCKETS: u16 = 4;
/// Blocks of cover before a cell counts as shadowed. Two, not more: a house
/// interior and a cave ceiling should both read as indoors, and at two buckets
/// the cutoff has to sit where cover starts rather than where it gets deep.
const LIGHT_DEPTH: i32 = 2;

/// The block-light tiers of the chunk being meshed (light.rs): lit by a torch, lava, fire or
/// lumistone. Rebuilt per mesh alongside SKY_TOP. This is what makes point lights affordable
/// without the 200KB per-block light array a real propagation needs: the sources are found in
/// one pass (the same pass that builds SKY_TOP), each floods three bitmaps a row at a time, and
/// the mask build pays three bit reads per face cell, or none while no source reached the chunk.
static mut LIGHT_MAPS: light::Cols = [[[0; 4]; light::COLS]; light::TIERS];
/// Something in LIGHT_MAPS is set (so a chunk without light costs no clear and no read).
static mut LIGHT_ANY: bool = false;
/// Emitters other than torches (lava, fire, lumistone) considered per chunk. A lava lake is
/// hundreds of cells and its glow looks the same from six of them.
const MAX_SOURCES: usize = 6;
/// Torches considered per chunk, those standing in it and those in the eight around it whose
/// light reaches in. A room of forty torches is lit by thirty-two (those found first, those in the chunk before those of its neighbours). Torches are kept apart from the
/// other emitters so a lava pocket in the same chunk cannot use up their places, which it used to
/// (the cap was six cells of any kind, and lava is found first).
const MAX_TORCHES: usize = 32;
/// Torches found for the chunk being meshed, chunk-local; x and z reach outside 0..=15 for a
/// torch in a neighbouring chunk.
static mut MESH_TORCH_SRC: [(i32, i32, i32); MAX_TORCHES] = [(0, 0, 0); MAX_TORCHES];
static mut MESH_NTORCH: usize = 0;

#[inline]
fn is_light_source(b: u8) -> bool {
    crate::kind_of(b) == TORCH || b == LUMISTONE || b == FIRE || is_lava(b)
}

/// Block-light tier (0..=3) of a chunk-local cell, in the two bits above the sky bucket.
#[inline(always)]
fn light_tier(lx: i32, ly: i32, lz: i32) -> u16 {
    unsafe { light::tier(&*core::ptr::addr_of!(LIGHT_MAPS), lx, ly, lz) }
}

/// Light value for the face of the chunk-local cell (`lx`, `ly`, `lz`) looking along `d`: the sky
/// bucket of the cell (bits 0..=1) and the block-light tier of the cell in front of the face
/// (bits 2..=3), where the light is: a block is solid and holds none. The renderer lights the face
/// by the brighter of the two. `lit` is whether any tier is set (LIGHT_ANY): the mask build reads
/// it once for a plane and not once for each cell it asks about, where it costs a load from main
/// RAM on every face of every mesh.
#[inline(always)]
fn sky_bucket(lit: bool, lx: usize, ly: usize, lz: usize, d: (i32, i32, i32)) -> u16 {
    let top = unsafe { SKY_TOP[lz * CWU + lx] } as i32;
    let depth = top - ly as i32;
    let tier = if lit {
        light_tier(lx as i32 + d.0, ly as i32 + d.1, lz as i32 + d.2) << 2
    } else {
        0
    };
    if depth < LIGHT_DEPTH {
        return (LIGHT_BUCKETS - 1) | tier;
    }
    // GRADED falloff under cover, one step per two blocks of depth, instead of a
    // cliff straight to black. This is what actually produces intermediate
    // levels: raising LIGHT_BUCKETS alone changed nothing measurable, because
    // this function only ever answered 0 or max.
    let steps = (LIGHT_BUCKETS - 1) as i32;
    let d = (depth - LIGHT_DEPTH) / 2;
    (steps - d.min(steps)).max(0) as u16 | tier
}

/// Forget the light of the last chunk meshed.
#[inline]
fn clear_light() {
    unsafe {
        if LIGHT_ANY {
            // Zero in place: an array literal of this size (3 tiers x 324
            // columns x 4 words) would sit on the stack as a temporary first.
            core::ptr::write_bytes(core::ptr::addr_of_mut!(LIGHT_MAPS), 0, 1);
            LIGHT_ANY = false;
        }
        MESH_NTORCH = 0;
        MESH_LIGHT_STALE = false;
    }
}

/// The chunk whose torches are being listed (set where the list is cleared).
static mut LIGHT_ORIGIN: (i32, i32) = (0, 0);

/// Add a torch at chunk-local (x, y, z) to the list for the mesh in flight. When the list is
/// full the torch farthest from the player (by horizontal taxicab distance) is the one left out,
/// so the torches beside the player are always lit.
#[inline]
fn add_torch(x: i32, y: i32, z: i32) {
    unsafe {
        if MESH_NTORCH < MAX_TORCHES {
            MESH_TORCH_SRC[MESH_NTORCH] = (x, y, z);
            MESH_NTORCH += 1;
            return;
        }
        let px = PLAYER_BX - LIGHT_ORIGIN.0 * CW;
        let pz = PLAYER_BZ - LIGHT_ORIGIN.1 * CW;
        let far = |t: (i32, i32, i32)| (t.0 - px).abs() + (t.2 - pz).abs();
        let mut worst = 0;
        let mut i = 1;
        while i < MAX_TORCHES {
            if far(MESH_TORCH_SRC[i]) > far(MESH_TORCH_SRC[worst]) {
                worst = i;
            }
            i += 1;
        }
        if far((x, y, z)) < far(MESH_TORCH_SRC[worst]) {
            MESH_TORCH_SRC[worst] = (x, y, z);
        }
    }
}

/// Add the torches the player placed in the eight chunks around (cx, cz) whose light reaches
/// into it. They are read from the edit store, which holds every placed torch (a chunk that is
/// not loaded, or not meshed yet, has no scratch to look in). Costs nothing while the world has
/// no torch.
fn collect_neighbour_torches(cx: i32, cz: i32) {
    if unsafe { crate::TORCH_N } == 0 {
        return;
    }
    let mut dz = -1;
    while dz <= 1 {
        let mut dx = -1;
        while dx <= 1 {
            if dx != 0 || dz != 0 {
                collect_torches_of(cx + dx, cz + dz, dx, dz);
            }
            dx += 1;
        }
        dz += 1;
    }
}

/// The torches of the chunk (`cx`, `cz`), `dx` and `dz` chunks from the one being meshed, whose
/// light reaches into it. One copy of the walk over the edit store, not eight.
#[inline(never)]
#[optimize(speed)]
fn collect_torches_of(cx: i32, cz: i32, dx: i32, dz: i32) {
    // A chunk that is not loaded has no blocks for its torches' light to go through: it does not
    // light this one until it is (torchlight::chunk_loaded).
    if !column_loaded(cx * CW, cz * CW) {
        return;
    }
    unsafe {
        let (dim, tcx) = true_cx(cx);
        crate::EDITS.for_held_chunk(dim, tcx, cz, |b| crate::kind_of(b) == TORCH, |lx, ly, lz, _| {
            let x = lx as i32 + dx * CW;
            let z = lz as i32 + dz * CW;
            if light::reaches_chunk(x, z, &light::TORCH_REACH) {
                add_torch(x, ly as i32, z);
            }
        });
    }
}

/// Whether `light_step` may work a torch's light out when it has not been.
#[derive(Copy, Clone, PartialEq)]
enum Reflow {
    /// Work it out now (a mesh that reads the light the moment it is done).
    Now,
    /// Leave it: the entry is marked, and the frame's tick works it out and remeshes.
    Later,
}

/// One step of the light work of source `k` of the mesh in flight: the torch at index `k` of
/// MESH_TORCH_SRC (its remembered light is or-ed in; with `Reflow::Now` an entry that is not
/// worked out yet takes this step to be) or the emitter `k - MESH_NTORCH` of MESH_LIGHT_SOURCES.
/// Returns true when the source is done.
fn light_step(k: usize, reflow: Reflow) -> bool {
    unsafe {
        let maps = &mut *core::ptr::addr_of_mut!(LIGHT_MAPS);
        if k >= MESH_NTORCH {
            let e = MESH_LIGHT_SOURCES[k - MESH_NTORCH];
            if light::flood(maps, e.0 as i32, e.1 as i32, e.2 as i32, &light::BRIGHT_REACH) {
                LIGHT_ANY = true;
            }
            return true;
        }
        let t = MESH_TORCH_SRC[k];
        let (cx, cz) = LIGHT_ORIGIN;
        let Some(i) = torchlight::ensure(cx * CW + t.0, t.1, cz * CW + t.2) else {
            return true;
        };
        if !torchlight::ready(i) {
            if reflow == Reflow::Now {
                // False when the torch is not there (the entry is dropped): nothing to light.
                return !torchlight::reflow(i, LIGHT_ORIGIN);
            }
            // Not worked out yet, and this mesh will not wait for it. Mesh with the
            // light we already have for the torch rather than with none: skipping it
            // is what turned a block break in a torch-lit room into a dark chunk
            // until the reflow's remesh landed -- or, when the reflow found the same
            // flood as before, until a reload. A fresh entry carries no light yet,
            // so this is only ever an improvement.
            if torchlight::apply(maps, i, cx, cz) {
                LIGHT_ANY = true;
            }
            MESH_LIGHT_STALE = true;
            return true;
        }
        #[cfg(feature = "torch-lab")]
        let probe = crate::torchlab::clock();
        if torchlight::apply(maps, i, cx, cz) {
            LIGHT_ANY = true;
        }
        #[cfg(feature = "torch-lab")]
        {
            crate::torchlab::APPLY_ACC += crate::torchlab::clock().wrapping_sub(probe) as u32;
        }
        true
    }
}

/// The tier (0 to 3) the placed torches' light gives a world cell, walls stopping it, for the
/// faces the greedy mesh does not carry.
pub fn torch_tier_at(x: i32, y: i32, z: i32) -> u16 {
    torchlight::tier_at(x, y, z)
}

/// Highest meshable (sky-blocking) y of a resident column, or 0 when the
/// column is not resident. Matches the mesh's SKY_TOP so close-range shell faces
/// get the same skylight bucket as the greedy mesh beside them.
#[inline(never)]
#[optimize(size)]
pub fn mesh_sky_top_at(wx: i32, wz: i32) -> u8 {
    let cx = floor_div(wx, CW);
    let cz = floor_div(wz, CW);
    let s = slot(cx, cz);
    unsafe {
        if CHUNKS[s].loaded && CHUNKS[s].cx == cx && CHUNKS[s].cz == cz {
            let col = (wz - cz * CW) as usize * CWU + (wx - cx * CW) as usize;
            rle::col_mesh_top(s, col)
        } else {
            0
        }
    }
}

/// Non-torch emitter tier (0..=3) at world cell (`fx`, `fy`, `fz`) from the
/// emitter list of the chunk owning block column (`bx`, `bz`), using the same
/// taxicab reach as light::flood and the mesh's cached source list. Returns 0
/// when the chunk has none.
#[inline(never)]
#[optimize(size)]
pub fn emitter_tier_at(bx: i32, bz: i32, fx: i32, fy: i32, fz: i32) -> u16 {
    let cx = floor_div(bx, CW);
    let cz = floor_div(bz, CW);
    let s = slot(cx, cz);
    unsafe {
        if !(CHUNKS[s].loaded && CHUNKS[s].cx == cx && CHUNKS[s].cz == cz) {
            return 0;
        }
        let n = (CHUNK_SRC_N[s] as usize).min(MAX_SOURCES);
        // The nearest source decides the tier.
        let (lx, lz) = (fx - cx * CW, fz - cz * CW);
        let mut near = i32::MAX;
        let mut i = 0;
        while i < n {
            let v = CHUNK_SRC[s][i] as i32;
            let d = (fy - ((v >> 4) & 127)).abs();
            if d < near {
                let d = d + (lx - (v & 15)).abs() + (lz - ((v >> 11) & 15)).abs();
                if d < near {
                    near = d;
                }
            }
            i += 1;
        }
        if near <= light::BRIGHT_REACH[0] {
            3
        } else if near <= light::BRIGHT_REACH[1] {
            2
        } else if near <= light::BRIGHT_REACH[2] {
            1
        } else {
            0
        }
    }
}

/// Rebuild SKY_TOP and the light tiers from MESH_SCRATCH. The highest sky-blocking
/// block of a column is the highest set bit of its COL_MESH word (bit 0, the
/// floor layer, never counts), and only the columns LIGHT_COLS flags can hold a
/// light source, so the 16,000-cell scan the old version made per mesh is a
/// few hundred word reads plus a walk down the rare lit columns.
fn build_sky_top(s: usize, reflow: Reflow) {
    #[cfg(feature = "torch-lab")]
    let probe = {
        // SAFETY: one thread.
        unsafe { crate::torchlab::APPLY_ACC = 0 };
        crate::torchlab::clock()
    };
    build_sky_top_inner(s, reflow);
    #[cfg(feature = "torch-lab")]
    {
        crate::torchlab::note(0, probe);
        crate::torchlab::end_setup();
    }
}

fn build_sky_top_inner(s: usize, reflow: Reflow) {
    clear_light();
    unsafe { LIGHT_ORIGIN = (CHUNKS[s].cx, CHUNKS[s].cz) };
    unsafe { MESH_NLIGHT = 0 };
    let mut col = 0usize;
    while col < CWU * CWU {
        let m = unsafe { COL_MESH[col] }.and_not(Mask128::bit(0));
        let top = if m.is_empty() {
            0
        } else {
            CHU - 1 - m.leading_zeros() as usize
        };
        unsafe { SKY_TOP[col] = top as u8 };
        if unsafe { LIGHT_COLS[col >> 5] } & (1 << (col & 31)) != 0 {
            let (lx, lz) = (col & (CWU - 1), col >> 4);
            let mut ly = CHU - 1;
            while ly > 0 {
                let b = unsafe { MESH_SCRATCH[lidx(lx, ly, lz)] };
                if is_light_source(b) {
                    if crate::kind_of(b) == TORCH {
                        add_torch(lx as i32, ly as i32, lz as i32);
                    } else if unsafe { MESH_NLIGHT } < MAX_SOURCES {
                        unsafe {
                            MESH_LIGHT_SOURCES[MESH_NLIGHT] = (lx, ly, lz);
                            MESH_NLIGHT += 1;
                        }
                    }
                }
                ly -= 1;
            }
        }
        col += 1;
    }
    // Far-LOD faces are all skylit: no torch light to work out for them.
    if FAR_LOD && unsafe { CHUNKS[s].face_lod } == 1 {
        unsafe {
            MESH_NTORCH = 0;
            MESH_NLIGHT = 0;
            CHUNK_SRC_N[s] = 0;
        }
        return;
    }
    save_chunk_sources(s);
    let (cx, cz) = unsafe { (CHUNKS[s].cx, CHUNKS[s].cz) };
    collect_neighbour_torches(cx, cz);
    let mut k = 0;
    while k < unsafe { MESH_NTORCH + MESH_NLIGHT } {
        if light_step(k, reflow) {
            k += 1;
        }
    }
}

/// Refresh the one skylight column touched by an ordinary block edit. Emitted
/// face lighting only consults SKY_TOP for its own column, so rescanning all 256
/// columns here was pure edit-time cost.
fn build_sky_column(lx: usize, lz: usize) {
    let mut ly = CHU - 1;
    let mut top = 0u8;
    while ly > 0 {
        let b = unsafe { MESH_SCRATCH[lidx(lx, ly, lz)] };
        if unsafe { BCLASS[b as usize] } & CLS_MESH != 0 {
            top = ly as u8;
            break;
        }
        ly -= 1;
    }
    unsafe { SKY_TOP[lz * CWU + lx] = top };
}

// Meshing scratch: a chunk is meshed into MESH_FACES/MESH_DIR_START, then copied
// into the chunk in one shot. The amortized streaming path (stream_tick) fills it
// over a cell budget so no gameplay frame does a whole chunk's mesh; the
// synchronous mesh_chunk is reserved for boot/load transitions. Only one mesh
// is ever in flight, so a single shared scratch is safe.
static mut MESH_FACES: [u32; MAX_FACES] = [0; MAX_FACES];
static mut MESH_AO: [u16; MAX_FACES] = [0; MAX_FACES]; // stamped in boot_prepare
static mut MESH_DIR_START: [u16; 7] = [0; 7];
static mut MESH_PLANE_START: [u16; PL_TOTAL] = [0; PL_TOTAL];
static mut MESH_PLANE_BOUNDS: [u32; PL_TOTAL] = [0; PL_TOTAL];
static mut MESH_S: usize = usize::MAX; // chunk slot being amortized-meshed (MAX = none)
static mut MESH_DIR: usize = 0; // face-direction currently being meshed for MESH_S
static mut MESH_PLANE: usize = 0; // next plane index within MESH_DIR
static mut MESH_N: usize = 0; // faces written into the scratch so far
static mut MESH_PREP: u8 = 0; // 0 decode, 1 lighting, 2 plane meshing, 3 commit
static mut MESH_DECODE: usize = 0;
static mut MESH_DECODE_TOP: usize = 0;
static mut MESH_COMMIT_SLOT: u16 = NO_SLOT;
static mut MESH_COMMIT_I: usize = 0;
static mut MESH_LIGHT_SOURCES: [(usize, usize, usize); MAX_SOURCES] = [(0, 0, 0); MAX_SOURCES];
static mut MESH_NLIGHT: usize = 0;
static mut MESH_LIGHT_I: usize = 0;
/// A torch whose flood was owed when this mesh was lit, so the mesh carries that
/// torch's PREVIOUS flood. The chunk must be meshed again once the reflow lands:
/// the reflow only re-meshes the chunks it reaches when the flood came out
/// different, and "different" is not guaranteed (a conservative mark can find the
/// same light again), which left the mesh dark until an unrelated rebuild.
static mut MESH_LIGHT_STALE: bool = false;
/// Non-torch emitters (lava, fire, lumistone) of each chunk's last mesh:
/// packed local x(4) | y(7)<<4 | z(4)<<11. Kept so the close-range shell can
/// take the same emitter light as the greedy mesh (including its 6-source cap
/// and which sources won), and so its faces never come out darker than the
/// mesh beside them.
static mut CHUNK_SRC: [[u16; MAX_SOURCES]; NCHUNKS] = [[0; MAX_SOURCES]; NCHUNKS];
static mut CHUNK_SRC_N: [u8; NCHUNKS] = [0; NCHUNKS];

/// Remember the mesh-in-flight chunk's non-torch emitter list for slot `s`.
#[inline(never)]
#[optimize(size)]
fn save_chunk_sources(s: usize) {
    unsafe {
        let n = MESH_NLIGHT.min(MAX_SOURCES);
        let mut i = 0;
        while i < n {
            let (lx, ly, lz) = MESH_LIGHT_SOURCES[i];
            CHUNK_SRC[s][i] = (lx as u16) | ((ly as u16) << 4) | ((lz as u16) << 11);
            i += 1;
        }
        CHUNK_SRC_N[s] = n as u8;
    }
}
/// The neighbouring chunks' torches are in MESH_TORCH_SRC (stream path).
static mut MESH_NB_DONE: bool = false;
const STREAM_DECODE_BATCH: usize = 2048;
const STREAM_COMMIT_BATCH: usize = 512;

fn abort_stream_mesh() {
    unsafe {
        if MESH_S != usize::MAX {
            CHUNKS[MESH_S].dirty = true;
            // A decode cut short leaves the scratch half this chunk's and half
            // the last owner's: nobody may trust it as either.
            if MESH_PREP == 0 && MESH_DECODE > 0 {
                MESH_SCRATCH_OWNER = usize::MAX;
            }
        }
        if MESH_COMMIT_SLOT != NO_SLOT {
            POOL_OWNER[MESH_COMMIT_SLOT as usize] = usize::MAX;
            MESH_COMMIT_SLOT = NO_SLOT;
        }
        MESH_S = usize::MAX;
    }
}

/// The mesh scratch for a moment's use by somebody else. What was being meshed
/// begins again.
#[inline(never)]
#[optimize(size)]
pub(crate) fn lend_mesh_scratch() -> &'static mut [u8] {
    abort_stream_mesh();
    unsafe {
        MESH_SCRATCH_OWNER = usize::MAX;
        EDIT_MESH_PHASE = 0;
        EDIT_MESH_DECODE = 0;
        &mut *core::ptr::addr_of_mut!(MESH_SCRATCH)
    }
}

// A player edit is rebuilt atomically into the same mesh scratch, but one
// direction per rendered frame. The committed pool remains visible until the
// replacement is complete, avoiding a CPU hitch without exposing half a mesh.
static mut EDIT_MESH_S: usize = usize::MAX;
/// The chunk that was in it when the edit began, and its mesh.
static mut EDIT_MESH_OF: (i32, i32, u16) = (0, 0, 0);
static mut EDIT_MESH_LX: usize = 0;
static mut EDIT_MESH_LY: usize = 0;
static mut EDIT_MESH_LZ: usize = 0;
static mut EDIT_MESH_PHASE: u8 = 0; // 0 decode, 1 lighting/setup, 2 dirs, 3 commit
static mut EDIT_MESH_DECODE: usize = 0;
static mut EDIT_MESH_TOP: usize = 0;
static mut EDIT_MESH_DIR: usize = 0;
static mut EDIT_MESH_N: usize = 0;
static mut EDIT_MESH_POOL: usize = 0;
static mut EDIT_LIGHT_CHANGED: bool = false;
static mut EDIT_PLANTS_CHANGED: bool = false;
// The chunk already owed a full rebuild when this edit queued; the partial
// commit must re-set dirty instead of clearing it (see queue_mesh_edit).
static mut EDIT_PENDING_FULL: bool = false;
// The edit moved the column's skylight top, so light changed in cells far
// outside the ±1-plane rebuild window; a full remesh follows the partial.
static mut EDIT_SKY_CHANGED: bool = false;
const EDIT_DECODE_BATCH: usize = 4096;
// Plane-cells meshed per stream slice. Sized against movement speed, not just
// hitch avoidance: a full chunk mesh scans ~90K plane cells (~75 slices at the
// old 1280), a walk crosses a chunk boundary every ~76 frames and needs five
// fresh meshes inside it, so the budget must sustain ~6K cells/frame while the
// heavy-frame tier caps slices at 4 -- 1280 could not (5.1K), and the frontier
// slowly outran the mesher. 2048 puts the heavy tier at 8.2K cells/frame,
// covering a sprint (~7.9K) with the slice count unchanged. Decode, lighting
// and atomic pool publication are separately staged and batch-bounded, so the
// worst frame still cannot swallow a whole-chunk lump.
// 1024 since the frame clock gates streaming (main::advance_streaming): at 2048 a
// plane-meshing slice cost up to 340K cycles (30% of a frame, p90 228K), too
// coarse for a clock that decides slice by slice whether one more fits. The
// decode and pack batches below were halved for the same reason.
const MESH_CELL_BUDGET: usize = 1024;

// Amortized generation: a streamed-in chunk is filled GEN_BATCH columns per
// streaming tick (kept loaded=false -> reads as air, unrendered -- until
// complete) so a boundary cross never does a whole chunk's gen in one frame.
const CHUNK_AREA: usize = CWU * CWU; // 256 columns
                                     // Columns per streaming TICK. A chunk is 256 columns and main runs at most
                                     // STREAM_TICKS_MAX ticks a frame, so this sets how many FRAMES a chunk takes.
                                     // Crossing a chunk boundary needs five new chunks inside the ~57 frames it takes
                                     // to walk 16 blocks; much slower and generation cannot keep up in a straight
                                     // line, which is exactly what the too-fine publish split below caused.
const GEN_BATCH: usize = 8;
// The decorate + pack phases only ever totalled ~2 vblanks. Split them just
// finely enough that no single frame swallows the lump (2 and 4 ticks), NOT as
// finely as possible -- at 16 ticks each they doubled chunk latency.
const DECORATE_BATCH: usize = 128;
const PACK_BATCH: usize = 2048;
static mut GEN_S: usize = usize::MAX; // slot being incrementally generated (MAX = none)
static mut GEN_CX: i32 = 0;
static mut GEN_CZ: i32 = 0;
static mut GEN_COL: usize = 0; // progress cursor within the current GEN_PHASE
/// The chunk in `GEN_SCRATCH` is one ahead of the ring, made before it is wanted
/// (`early_start`): it has no slot, and stops before its decoration and edits.
static mut EARLY: bool = false;
/// Live play with one player may make one, and no hole near him wants the time.
static mut EARLY_MAY: (bool, bool) = (false, false);
/// The player's block at the last `recenter`, and how many he has stood there.
static mut EARLY_STILL: (i32, i32, u8) = (0, 0, 0);
static mut GEN_PHASE: u8 = 0; // 0 = columns, 1 = caves, 4 = chambers, 2 = decorate, 3 = pack

// Per-face camera-space view-frustum cull before the costly projection in
// emit(). Measured worth 1.78x render throughput (A/B at the shipped config:
// 15fps with it off, 30fps on).
const FRUSTUM_CULL: bool = true;

#[inline]
fn lidx(lx: usize, ly: usize, lz: usize) -> usize {
    (ly * CWU + lz) * CWU + lx
}

#[inline(always)]
fn slot(cx: i32, cz: i32) -> usize {
    if crate::duo::ON {
        return duo_slot(cx, cz);
    }
    let sx = cx.rem_euclid(far::grid()) as usize;
    let sz = cz.rem_euclid(far::grid()) as usize;
    sz * far::grid() as usize + sx
}

// ---- The duo build's ring (duo.rs): the chunks that matter most to the two players.
//
// Two rings of nine do not fit in RAM. The 2x2 of chunks nearest a player always
// reaches 8 blocks past him; those eight are always wanted. The slots left over (four,
// or more when the two are close together) go to the players in turn, for the chunks
// inside the draw distance that lie the way each is looking. A chunk has no fixed
// slot here; `slot` looks for it.

/// Lowest chunk of each seat's 2x2, and the block column he stands in.
static mut CORNER: [(i32, i32); crate::duo::MAX] = [(0, 0); crate::duo::MAX];
static mut STAND: [(i32, i32); crate::duo::MAX] = [(0, 0); crate::duo::MAX];
/// Where each (cx & 7, cz & 7) was put last: `slot`'s first guess.
const HINT_BITS: u32 = if cfg!(target_arch = "mips") { 3 } else { 5 };
#[cfg(target_arch = "mips")]
type Hint = u8;
#[cfg(not(target_arch = "mips"))]
type Hint = u16;
static mut SLOT_HINT: [Hint; 1 << (2 * HINT_BITS)] = [0; 1 << (2 * HINT_BITS)];
#[inline(always)]
fn hint(cx: i32, cz: i32) -> usize {
    const M: i32 = (1 << HINT_BITS) - 1;
    (cx & M | (cz & M) << HINT_BITS) as usize
}
/// How far past the point where another pair of chunks is nearer the old pair
/// is kept, in blocks: pacing over that point must not make chunks each time.
const CORNER_KEEP: i32 = 2;

fn corner_of(old: i32, b: i32) -> i32 {
    let from = old * CW + CW / 2;
    if b >= from - CORNER_KEEP && b < from + CW + CORNER_KEEP {
        old
    } else {
        floor_div(b - CW / 2, CW)
    }
}

pub fn stand(seat: usize, bx: i32, bz: i32) {
    unsafe {
        let c = CORNER[seat];
        CORNER[seat] = (corner_of(c.0, bx), corner_of(c.1, bz));
        if CORNER[seat] != c {
            WANT_MAX = NCHUNKS;
            mesh_cut_again();
        }
        STAND[seat] = (bx, bz);
    }
}

/// All players are at (bx, bz): a world opening, a journey.
pub fn gather(bx: i32, bz: i32) {
    if crate::duo::ON {
        for s in 0..crate::duo::seats() {
            stand(s, bx, bz);
        }
        duo_choose();
    }
}

/// The chunks wanted, the first `WANT_N` of them; and which way each seat looks (Q12
/// sine and cosine of the yaw).
static mut WANT: [(i32, i32); NCHUNKS] = [(0, 0); NCHUNKS];
static mut WANT_N: usize = 0;
/// The first of them that are no extras, and how many may be wanted at present:
/// fewer after `duo_shed` until a player gets somewhere else.
static mut WANT_BASE: usize = 0;
static mut WANT_MAX: usize = NCHUNKS;
static mut LOOKS: [(i32, i32); crate::duo::MAX] = [(0, 4096); crate::duo::MAX];

#[inline(always)]
fn duo_wanted(cx: i32, cz: i32) -> bool {
    let mut k = 0;
    while k < unsafe { WANT_N } {
        if unsafe { WANT[k] } == (cx, cz) {
            return true;
        }
        k += 1;
    }
    false
}

/// Work out `WANT` from where the players stand and look.
#[inline(never)]
fn duo_choose() {
    unsafe {
        let old = WANT;
        let old_n = WANT_N;
        WANT_N = 0;
        let mut k = 0;
        while k < 4 * crate::duo::seats() {
            let c = CORNER[k >> 2];
            let at = (c.0 + (k & 1) as i32, c.1 + (k >> 1 & 1) as i32);
            if !duo_wanted(at.0, at.1) {
                WANT[WANT_N] = at;
                WANT_N += 1;
            }
            k += 1;
        }
        WANT_BASE = WANT_N;
        let mut seat = 0;
        let mut none = 0;
        while WANT_N < WANT_MAX && none < crate::duo::seats() {
            let (bx, bz) = STAND[seat];
            let (sy, cy) = LOOKS[seat];
            let (pcx, pcz) = (floor_div(bx, CW), floor_div(bz, CW));
            let (mut best, mut best_v) = ((0, 0), i32::MIN);
            let mut i = 0;
            let (r, side) = (far::ring(), far::grid());
            while i < side * side {
                let at = (pcx + i % side - r, pcz + i / side - r);
                i += 1;
                if duo_wanted(at.0, at.1) {
                    continue;
                }
                let (mx, mz) = (at.0 * CW + CW / 2 - bx, at.1 * CW + CW / 2 - bz);
                let gap = (mx.abs().max(mz.abs()) - CW / 2).max(0);
                if gap >= crate::DRAW_BLOCKS {
                    continue;
                }
                // How far ahead of him it is, less how far off; and one already
                // here is kept over one a little better.
                let mut v = ((mx * sy + mz * cy) >> 12) - gap;
                let mut k = 0;
                while k < old_n {
                    if old[k] == at {
                        v += 6;
                    }
                    k += 1;
                }
                if v > best_v {
                    best_v = v;
                    best = at;
                }
            }
            if best_v == i32::MIN {
                none += 1;
            } else {
                none = 0;
                WANT[WANT_N] = best;
                WANT_N += 1;
            }
            seat = (seat + 1) % crate::duo::seats();
        }
    }
}

#[inline(always)]
fn resident(cx: i32, cz: i32) -> bool {
    let s = slot(cx, cz);
    unsafe { CHUNKS[s].loaded && CHUNKS[s].cx == cx && CHUNKS[s].cz == cz }
}

#[inline(always)]
fn duo_slot(cx: i32, cz: i32) -> usize {
    let s = unsafe { SLOT_HINT[hint(cx, cz)] } as usize;
    if unsafe { CHUNKS[s].cx == cx && CHUNKS[s].cz == cz } {
        s
    } else {
        duo_find(cx, cz)
    }
}

/// The slot chunk (cx, cz) is in, or slot 0 -- which then holds another chunk,
/// and every caller checks.
#[inline(never)]
fn duo_find(cx: i32, cz: i32) -> usize {
    let mut s = 0;
    while s < chunks() {
        if unsafe { CHUNKS[s].cx == cx && CHUNKS[s].cz == cz } {
            unsafe { SLOT_HINT[hint(cx, cz)] = s as Hint };
            return s;
        }
        s += 1;
    }
    0
}

/// The slot to make chunk (cx, cz) in: its own if it has one, else the unwanted
/// chunk farthest from both players. There is always one: no more are wanted than
/// there are slots, and this one is wanted and has none.
#[inline(never)]
fn duo_claim(cx: i32, cz: i32) -> usize {
    let (mut best, mut best_d) = (0, -1);
    let mut s = 0;
    unsafe {
        while s < chunks() {
            let c = &CHUNKS[s];
            if c.cx == cx && c.cz == cz {
                best = s;
                break;
            }
            let d = if !c.loaded {
                i32::MAX
            } else if duo_wanted(c.cx, c.cz) {
                -1
            } else {
                chunk_gap(c.cx, c.cz)
            };
            if d > best_d {
                best = s;
                best_d = d;
            }
            s += 1;
        }
        SLOT_HINT[hint(cx, cz)] = best as Hint;
        // Marked now, so no other lookup finds the chunk that was here.
        CHUNKS[best].cx = cx;
        CHUNKS[best].cz = cz;
    }
    best
}

/// The faces or the blocks of chunk `keep` have no room left: throw out a chunk, one
/// nobody wants or else the last extra. Losing the far end of a view beats holes in
/// the ground near by. False if there is none to spare.
#[inline(never)]
#[optimize(size)]
fn duo_shed(keep: usize) -> bool {
    unsafe {
        let busy = |s: usize| s == keep || s == MESH_S || s == EDIT_MESH_S || s == GEN_S;
        let mut v = usize::MAX;
        let mut s = 0;
        while s < chunks() {
            if CHUNKS[s].loaded && !busy(s) && !duo_wanted(CHUNKS[s].cx, CHUNKS[s].cz) {
                v = s;
            }
            s += 1;
        }
        if v == usize::MAX {
            if WANT_N <= WANT_BASE {
                return false;
            }
            WANT_N -= 1;
            WANT_MAX = WANT_N;
            let (cx, cz) = WANT[WANT_N];
            v = slot(cx, cz);
            if !resident(cx, cz) || busy(v) {
                return false;
            }
        }
        evict(v);
        true
    }
}

fn evict(v: usize) {
    unsafe {
        if MESH_SCRATCH_OWNER == v {
            MESH_SCRATCH_OWNER = usize::MAX;
        }
        if CHUNKS[v].face_slot != NO_SLOT {
            POOL_OWNER[CHUNKS[v].face_slot as usize] = usize::MAX;
            CHUNKS[v].face_slot = NO_SLOT;
        }
        CHUNKS[v].loaded = false;
        CHUNKS[v].dirty = false;
        CHUNKS[v].cx = i32::MIN + v as i32;
        CHUNKS[v].cz = i32::MIN;
        CHUNK_SRC_N[v] = 0;
        rle::free(v);
    }
}

/// There is no block memory left for chunk `keep`: throw something out. First a
/// chunk still being packed, which holds more than it will need; then, with one
/// player, the farthest chunk if it is farther than `keep`. False if there is
/// nothing to spare.
#[inline(never)]
#[optimize(size)]
fn shed(keep: usize) -> bool {
    unsafe {
        let g = GEN_S;
        if g != usize::MAX && g != keep && !CHUNKS[g].loaded && rle::held(g) {
            rle::free(g);
            (GEN_S, GEN_PHASE, GEN_COL) = (usize::MAX, 0, 0);
            return true;
        }
        if crate::duo::ON {
            return duo_shed(keep);
        }
        let (mut v, mut far) = (usize::MAX, chunk_gap(CHUNKS[keep].cx, CHUNKS[keep].cz));
        let mut s = 0;
        while s < chunks() {
            if CHUNKS[s].loaded && s != MESH_S && s != EDIT_MESH_S {
                let d = chunk_gap(CHUNKS[s].cx, CHUNKS[s].cz);
                if d > far {
                    (v, far) = (s, d);
                }
            }
            s += 1;
        }
        if v != usize::MAX {
            evict(v);
        }
        v != usize::MAX
    }
}

/// Chunks this far away do not fit beside the nearer ones, seen from the four by
/// four blocks at `.1`: `recenter` leaves them out until the player moves on. It
/// would make the same one over and over, and never any other.
static mut FULL: (i32, (i32, i32)) = (0, (0, 0));

/// How far away the first such chunk is at present.
fn full_from() -> i32 {
    match unsafe { FULL } {
        (d, at) if d != 0 && !crate::duo::ON && at == unsafe { (PLAYER_BX >> 2, PLAYER_BZ >> 2) } => d,
        _ => i32::MAX,
    }
}

fn gen_give_up() {
    unsafe { FULL = (chunk_gap(GEN_CX, GEN_CZ), (PLAYER_BX >> 2, PLAYER_BZ >> 2)) };
}

/// No slot holds a chunk any more: give each a place no lookup asks for.
fn duo_forget() {
    if crate::duo::ON {
        let mut s = 0;
        while s < chunks() {
            unsafe {
                CHUNKS[s].cx = i32::MIN + s as i32;
                CHUNKS[s].cz = i32::MIN;
            }
            s += 1;
        }
    }
}

/// Every chunk the loaded ring should have, `f(cx, cz)` until it returns false.
fn ring(mut f: impl FnMut(i32, i32) -> bool) {
    let mut k = 0;
    while k < unsafe { WANT_N } {
        let (cx, cz) = unsafe { WANT[k] };
        if !f(cx, cz) {
            return;
        }
        k += 1;
    }
}

// --- fixed-point value noise ---

#[inline(always)]
fn hash2(x: i32, z: i32, seed: i32) -> i32 {
    let mut h = (x
        .wrapping_mul(73856093)
        .wrapping_add(z.wrapping_mul(19349663))
        .wrapping_add(seed.wrapping_mul(83492791))) as u32;
    h ^= h >> 13;
    h = h.wrapping_mul(1274126177);
    h ^= h >> 16;
    (h & 0xFF) as i32
}

/// Smoothstep on a 0..256 (q8) input, returns 0..256.
#[inline]
fn smooth(t: i32) -> i32 {
    (t * t * (768 - 2 * t)) / 65536
}

/// Bilinear value noise sampled on a `scale`-block lattice. Returns 0..255.
// `S` (the lattice spacing) is a const generic so every division by it -- in
// floor_div and the *256/S below -- folds to a multiply+shift at each call site.
// The R3000 has no hardware divide, and gen does thousands of these per chunk.
fn vnoise<const S: i32>(x: i32, z: i32, seed: i32) -> i32 {
    let gx = floor_div(x, S);
    let gz = floor_div(z, S);
    let fx = smooth((x - gx * S) * 256 / S);
    let fz = smooth((z - gz * S) * 256 / S);
    let h00 = hash2(gx, gz, seed);
    let h10 = hash2(gx + 1, gz, seed);
    let h01 = hash2(gx, gz + 1, seed);
    let h11 = hash2(gx + 1, gz + 1, seed);
    let a = h00 + (h10 - h00) * fx / 256;
    let b = h01 + (h11 - h01) * fx / 256;
    a + (b - a) * fz / 256
}

/// Nine lattice-corner hashes covering one chunk for spacing `S`.
///
/// Every shape noise uses S >= 44 and a chunk is 16 blocks wide, so a chunk
/// spans at most two lattice cells per axis: nine corners always suffice. The
/// old code re-hashed all four corners for EVERY column, i.e. 4 hashes x 256
/// columns x 5 noises per chunk, when 9 per noise is the whole truth.
#[derive(Clone, Copy)]
struct NoiseTile {
    gx0: i32,
    gz0: i32,
    /// Corner values are `hash2`'s 0..=255, so a byte holds them exactly and
    /// eight tiles fit in the gen stack where five i32 tiles used to.
    h: [u8; 9],
}

const EMPTY_TILE: NoiseTile = NoiseTile {
    gx0: 0,
    gz0: 0,
    h: [0; 9],
};

fn tile<const S: i32>(ox: i32, oz: i32, seed: i32) -> NoiseTile {
    let gx0 = floor_div(ox, S);
    let gz0 = floor_div(oz, S);
    let mut h = [0u8; 9];
    let mut j = 0;
    while j < 3 {
        let mut i = 0;
        while i < 3 {
            h[j * 3 + i] = hash2(gx0 + i as i32, gz0 + j as i32, seed) as u8;
            i += 1;
        }
        j += 1;
    }
    NoiseTile { gx0, gz0, h }
}

/// Same bilinear value noise as `vnoise`, but reading corners from a prebuilt
/// tile instead of hashing them. Identical output.
#[inline]
fn tsample<const S: i32>(t: &NoiseTile, x: i32, z: i32) -> i32 {
    let gx = floor_div(x, S);
    let gz = floor_div(z, S);
    let ix = (gx - t.gx0) as usize;
    let iz = (gz - t.gz0) as usize;
    let fx = smooth((x - gx * S) * 256 / S);
    let fz = smooth((z - gz * S) * 256 / S);
    let r0 = iz * 3 + ix;
    let r1 = r0 + 3;
    let h00 = t.h[r0] as i32;
    let h10 = t.h[r0 + 1] as i32;
    let h01 = t.h[r1] as i32;
    let h11 = t.h[r1 + 1] as i32;
    let a = h00 + (h10 - h00) * fx / 256;
    let b = h01 + (h11 - h01) * fx / 256;
    a + (b - a) * fz / 256
}

/// The per-column shape noises for one chunk, hashed once.
///
/// The two generator rows use different lattices, so each tile is built with
/// whichever row is active: `aux1`/`aux2` are the classic mountain and
/// temperature fields, or the V2 detail and fine octaves; `ridge`, `crest`
/// and `rock` are V2-only (built anyway -- nine hashes apiece is nothing).
/// `bio` holds the V2 climate for the four 8-block cells of the chunk.
#[derive(Clone, Copy)]
struct ShapeTiles {
    cont: NoiseTile,
    ero: NoiseTile,
    hill: NoiseTile,
    aux1: NoiseTile,
    aux2: NoiseTile,
    ridge: NoiseTile,
    crest: NoiseTile,
    rock: NoiseTile,
    bio: [i32; 8],
    ox: i32,
    oz: i32,
}

/// Filled in place: the gen stack is 1 KB, and a 200-byte tile set returned by
/// value was enough to push `gen_columns` over it.
static mut GEN_TILES: ShapeTiles = ShapeTiles {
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

fn shape_tiles(t: &mut ShapeTiles, ox: i32, oz: i32) {
    shape_noise(t, ox, oz);
    t.ox = ox;
    t.oz = oz;
    let mut bio = [0i32; 8];
    if crate::mode::alpha() {
        let mut j = 0;
        while j < 2 {
            let mut i = 0;
            while i < 2 {
                let (tq, hq) = climate_alpha(ox + i as i32 * 8, oz + j as i32 * 8);
                bio[j * 4 + i * 2] = tq;
                bio[j * 4 + i * 2 + 1] = hq;
                i += 1;
            }
            j += 1;
        }
    }
    t.bio = bio;
}

/// The height noises alone, for columns from (ox, oz) on: a chunk and up to
/// seven more, the 24-block lattice reaching no further.
fn shape_noise(t: &mut ShapeTiles, ox: i32, oz: i32) {
    let s = seedx();
    if crate::mode::alpha() {
        t.cont = tile::<320>(ox, oz, s);
        t.ero = tile::<192>(ox, oz, s + 31);
        t.hill = tile::<128>(ox, oz, s + 11);
        t.aux1 = tile::<40>(ox, oz, s + 91);
        t.aux2 = tile::<24>(ox, oz, s + 97);
    } else {
        t.cont = tile::<192>(ox, oz, s);
        t.ero = tile::<112>(ox, oz, s + 31);
        t.hill = tile::<44>(ox, oz, s + 11);
        t.aux1 = tile::<170>(ox, oz, s + 23);
        t.aux2 = tile::<96>(ox, oz, s + 50);
    }
    t.ridge = tile::<192>(ox, oz, s + 57);
    t.crest = tile::<64>(ox, oz, s + 83);
    t.rock = tile::<160>(ox, oz, s + 211);
}

// --- caves ---
//
// Alpha 1.1.2_01 carves caves as wanders, not as a noise band. A seeded mouth
// walks about a hundred block steps, its cross-section swelling to a sine peak
// halfway and shrinking again, and the tunnel only eats stone, dirt and grass:
// meeting water ends it, and what it carves below LAVA_Y becomes lava. The
// tiled value noise this replaces was seamless and cheap, but it carved the
// iso-shells of a sheared field -- broad, blobby and repetitive, with no dead
// ends and no forks.
//
// A wander cannot leave the chunk it was seeded in (each chunk generates in its
// own scratch, and the neighbour may not even be resident), so every border
// tunnel is seeded from the *line* two chunks share rather than from one
// chunk's own edge: both sides hash the same line, pick the same mouth cell and
// start the same tunnel there, one heading each way. The halves meet at the
// seam, so caves still run from chunk to chunk. A wander that walks into a
// border cell the neighbour never seeded simply stops, which is what a cave
// dead end looks like anyway.
const CAVE_EDGE: i32 = 2; // wanderers seeded on each edge, from the shared line
const CAVE_INNER: i32 = 2; // wanderers wholly inside the chunk
const CAVE_TOTAL: i32 = CAVE_EDGE * 4 + CAVE_INNER;
/// Steps along one wander (`MIN + 0..VAR`) and the block step of the walk.
const CAVE_STEPS_MIN: i32 = 72;
const CAVE_STEPS_VAR: i32 = 64;
/// Peak half-width in blocks (1..=3); the half-height is half that.
const CAVE_PEAK: i32 = 2;
/// Lowest a wander's mouth may sit. The top of the range is the mouth column's
/// own ground less `CAVE_COVER`, so mouths spread through whatever stone the
/// column actually has: a plain keeps its caves at 5..27 and the inside of a
/// 90-block mountain gets them at 30..84, which is the whole point.
const CAVE_Y0: i32 = 5;
/// Blocks of the mouth column's ground a wander may never eat into. Three is
/// what `cave_disc` enforces while carving; six leaves the mouth itself buried.
const CAVE_COVER: i32 = 6;
/// 1.2's mouth band (`Y0..Y1`) and climb ceiling (`TOP`). V1 keeps these
/// byte for byte, and so does the PC port's own copy of the generator: the caves
/// under a world saved as V1 are part of the ground it was built on, and
/// moving them moves the surface light over someone's base. V2 replaces both
/// with the mouth column's own ground (`CAVE_COVER` below it).
const CAVE_Y1: i32 = 26;
const CAVE_TOP: i32 = 40;
/// Steps carved per gen tick, so a chunk's caves spread over frames.
const CAVE_BATCH: i32 = 128;

/// sin(pi * i / 16) * 256: one wander's swell from mouth to tip.
const CAVE_SWELL: [i32; 17] = [
    0, 50, 98, 142, 181, 213, 236, 251, 256, 251, 236, 213, 181, 142, 98, 50, 0,
];

/// The in-flight wander: which one, how far along, where it is and which way it
/// is going. Statics so the carve can resume next frame, like the column and
/// decorate passes.
static mut CAVE_I: i32 = 0;
static mut CAVE_T: i32 = -1; // -1 = start `CAVE_I` on the next step
static mut CAVE_LX: i32 = 0;
static mut CAVE_LY: i32 = 0;
static mut CAVE_LZ: i32 = 0;
static mut CAVE_DIR: u8 = 0; // 0 +x, 1 -x, 2 +z, 3 -z
static mut CAVE_LEN: i32 = 0;
static mut CAVE_R: i32 = 0; // the wander's peak half-width
static mut CAVE_HI: i32 = 0; // highest y this wander may climb to

/// Place wander `i`'s mouth for the chunk at (cx, cz).
fn cave_begin(cx: i32, cz: i32, i: i32) {
    let seed = seedx() + 0xCA7E;
    let lx;
    let lz;
    let hy;
    let dir;
    let len;
    let peak;
    if i < CAVE_EDGE * 4 {
        let edge = i / CAVE_EDGE;
        let k = i % CAVE_EDGE;
        // The line the two chunks share, not this chunk's own edge, so both
        // sides of the seam pick the same mouth.
        let (kx, kz, kind) = match edge {
            0 => (cx, cz - 1, 0),
            1 => (cx, cz, 0),
            2 => (cx - 1, cz, 1),
            _ => (cx, cz, 1),
        };
        let h = hash2(kx * 4 + kind, kz * 4 + kind * 8 + k, seed);
        let t = h * CWU as i32 / 256;
        hy = hash2(kx * 4 + kind, kz * 4 + kind * 8 + k, seed + 0x51);
        let (mlx, mlz, mdir) = match edge {
            0 => (t, 0, 2),
            1 => (t, CWU as i32 - 1, 3),
            2 => (0, t, 0),
            _ => (CWU as i32 - 1, t, 1),
        };
        lx = mlx;
        lz = mlz;
        dir = mdir;
        len = CAVE_STEPS_MIN + h * CAVE_STEPS_VAR / 256;
        peak = 1 + (h & 1);
    } else {
        // Inside the chunk, clear of the seams: the short branches that give a
        // cave network its forks.
        let j = i - CAVE_EDGE * 4;
        let h = hash2(cx * 8 + j, cz * 8, seed + 0x77);
        let h2 = hash2(cx * 8 + j, cz * 8, seed + 0x78);
        hy = hash2(cx * 8, cz * 8 + j, seed + 0x79);
        lx = 3 + h * 10 / 256;
        lz = 3 + h2 * 10 / 256;
        dir = (h2 & 3) as u8;
        len = 40 + h * 56 / 256;
        peak = 1;
    }
    // Alpha: the mouth column's own surface decides both where the mouth sits
    // and how high the wander may climb, so a cave is born inside the hill it
    // belongs to instead of in a fixed y band with the mountain above it solid.
    // V1 keeps 1.2's fixed band and ceiling (above): a world saved as
    // V1 must generate the caves it was saved with, or its ground -- and
    // the light reaching through it -- moves under the player's build.
    let (mouth_hi, hi) = if crate::mode::alpha() {
        let top = unsafe { GEN_H[lz as usize * CWU + lx as usize] } as i32;
        let hi = (top - CAVE_COVER).max(CAVE_Y0 + 2);
        (hi, hi)
    } else {
        (CAVE_Y1, CAVE_TOP)
    };
    unsafe {
        CAVE_LX = lx;
        CAVE_LY = CAVE_Y0 + hy * (mouth_hi - CAVE_Y0) / 256;
        CAVE_LZ = lz;
        CAVE_DIR = dir;
        CAVE_LEN = len;
        CAVE_R = peak;
        CAVE_HI = hi;
        CAVE_T = 0;
    }
}

/// Carve one vertical cross-section of the tunnel: `hw` blocks either side and
/// `vh` up and down, corners cut. Stone, dirt and grass become air (lava below
/// LAVA_Y); water ends the wander. A column keeps two blocks of its own ground:
/// a hole into the sky is not a cave mouth.
#[inline]
fn cave_disc(blk: &mut [u8; CHUNK_VOL], lx: i32, ly: i32, lz: i32, dir: u8, hw: i32, vh: i32) -> bool {
    let mut dv = -vh;
    while dv <= vh {
        let y = ly + dv;
        if y > 0 && y < CH {
            let mut dh = -hw;
            while dh <= hw {
                // Cut the four corners so the section reads round, without a
                // multiply.
                let corner = (dh == -hw || dh == hw) && (dv == -vh || dv == vh);
                if !corner {
                    let (cx, cz) = if dir < 2 { (lx, lz + dh) } else { (lx + dh, lz) };
                    if cx >= 0 && cx < CWU as i32 && cz >= 0 && cz < CWU as i32 {
                        let top = unsafe { GEN_H[cz as usize * CWU + cx as usize] } as i32;
                        if y < top - 2 {
                            let i = lidx(cx as usize, y as usize, cz as usize);
                            let b = unsafe { *blk.get_unchecked(i) };
                            if is_water(b) {
                                return false;
                            }
                            if b == STONE || b == DIRT || b == GRASS {
                                unsafe {
                                    *blk.get_unchecked_mut(i) = if y < LAVA_Y { LAVA } else { AIR };
                                }
                            }
                        }
                    }
                }
                dh += 1;
            }
        }
        dv += 1;
    }
    true
}

/// Carve one block of the in-flight wander. Returns false when it has ended.
fn cave_step(blk: &mut [u8; CHUNK_VOL]) -> bool {
    unsafe {
        if CAVE_T >= CAVE_LEN {
            return false;
        }
        let s = CAVE_SWELL[(CAVE_T * 16 / CAVE_LEN) as usize];
        let hw = 1 + CAVE_R * s / 256;
        let vh = 1 + CAVE_R * s / 512;
        if !cave_disc(blk, CAVE_LX, CAVE_LY, CAVE_LZ, CAVE_DIR, hw, vh) {
            return false;
        }
        // Straight for a while, then a right-angle elbow, and now and then a
        // step up or down: Alpha swings its heading a little every step, and at
        // block resolution the same look comes from runs of eight or so blocks
        // and the odd turn.
        let h = hash2(CAVE_I * 251 + CAVE_T, CAVE_T * 7 - CAVE_I, seedx() + 0xCAFE);
        let mut dir = CAVE_DIR;
        if h < 32 {
            // Turn a right angle, keeping the y of the tunnel.
            let east_west = dir < 2;
            let forward = (h >> 1) & 1 == 0;
            dir = match (east_west, forward) {
                (true, true) => 2,
                (true, false) => 3,
                (false, true) => 0,
                (false, false) => 1,
            };
        } else if h < 56 {
            if h & 1 == 0 {
                if CAVE_LY + 1 < CAVE_HI {
                    CAVE_LY += 1;
                }
            } else if CAVE_LY > 2 {
                CAVE_LY -= 1;
            }
        }
        CAVE_DIR = dir;
        match dir {
            0 => CAVE_LX += 1,
            1 => CAVE_LX -= 1,
            2 => CAVE_LZ += 1,
            _ => CAVE_LZ -= 1,
        }
        CAVE_T += 1;
        CAVE_LX >= 0 && CAVE_LX < CWU as i32 && CAVE_LZ >= 0 && CAVE_LZ < CWU as i32
    }
}

/// Carve up to `budget` steps of the in-flight chunk's cave network. Returns
/// true when every wanderer has finished.
#[inline(never)]
fn cave_tick(cx: i32, cz: i32, budget: i32) -> bool {
    let blk: &mut [u8; CHUNK_VOL] = unsafe { &mut GEN_SCRATCH };
    let mut n = budget;
    loop {
        unsafe {
            if CAVE_I >= CAVE_TOTAL {
                return true;
            }
            if CAVE_T < 0 {
                cave_begin(cx, cz, CAVE_I);
            }
            if !cave_step(blk) {
                CAVE_I += 1;
                CAVE_T = -1;
                continue; // a dead wander costs no budget
            }
        }
        n -= 1;
        if n <= 0 {
            return false;
        }
    }
}

/// Carve a chunk's whole cave network now (boot and teleport paths).
fn carve_caves(cx: i32, cz: i32) {
    unsafe {
        CAVE_I = 0;
        CAVE_T = -1;
    }
    cave_tick(cx, cz, i32::MAX);
}

// --- 1.18-style chambers ---
//
// Alpha's wanders give tunnels; 1.18 adds the *rooms*, the wide open caverns a
// tunnel opens into. A per-chunk 3D noise lattice (the roadmap's sketch) would
// cost more than the ten wanders put together and needs a scratch lattice
// besides. One room per coarse 2D lattice cell gets the same read for a few
// hashes: a jittered centre, an ellipsoid with a wide horizontal radius and a
// flatter vertical one, carved over the chunk's columns. Neighbouring cells are
// close enough that rooms overlap and read as one cavern system, and the
// wanderers still cut their tunnels through them.
//
// The lattice is 32 blocks (two chunks), so the candidate search per chunk is
// 2x2..3x3 cells and the carve is column-major: a column only needs its
// horizontal distance to decide the vertical span. Rooms are placed under the
// column's own surface and every carved column keeps three blocks of its own
// ground (the same guard the tunnel disc uses), so a room can never open a hole
// to the sky -- a mouth still comes from a wander, as in Alpha. One cell in four
// is empty, which is what stops the underground reading as a layer of bubbles.
//
// Only the V2 row carves them: a V1 world must regenerate the 1.2
// underground it was saved with, byte for byte. `pc/src/terrain.rs` repeats
// this exactly.
const CHAMBER_CELL: i32 = 32;
/// Largest horizontal radius a room can have; the per-chunk search widens by it.
const CHAMBER_MAX_R: i32 = 13;
/// Columns carved per gen tick, so a chamber never lands a whole cavern on one
/// frame (`GEN_PHASE` 4).
const CHAMBER_BATCH: i32 = 64;

static mut CH_GX: i32 = 0; // lattice cell being carved
static mut CH_GZ: i32 = 0;
static mut CH_GX1: i32 = 0; // last cell this chunk can touch (inclusive)
static mut CH_GZ1: i32 = 0;
static mut CH_COL: i32 = 0; // column cursor inside the current cell's overlap

/// The room in lattice cell (gx, gz): centre, horizontal radius and vertical
/// radius, or None for the empty cell. Height comes from the column's own
/// surface so rooms sit inside their hill, and the ceiling is held below it.
fn chamber_at(gx: i32, gz: i32) -> Option<(i32, i32, i32, i32, i32)> {
    let seed = seedx() + 0x1CA7;
    let h0 = hash2(gx, gz, seed);
    if h0 < 64 {
        return None; // one cell in four is solid rock
    }
    let jx = hash2(gx, gz, seed + 1) * (CHAMBER_CELL - 16) / 256 + 8;
    let jz = hash2(gx, gz, seed + 2) * (CHAMBER_CELL - 16) / 256 + 8;
    let rx = 8 + hash2(gx, gz, seed + 3) * 6 / 256; // 8..13
    let ry = 4 + hash2(gx, gz, seed + 4) * 4 / 256; // 4..7
    let wx = gx * CHAMBER_CELL + jx;
    let wz = gz * CHAMBER_CELL + jz;
    let top = height_at(wx, wz);
    // Ceiling at least three blocks under the surface (the per-column guard
    // repeats this), floor clear of the lava sea.
    let hi = (top - 3 - ry).max(12 + ry);
    let y = 12 + hash2(gx, gz, seed + 5) * (hi - 12).max(1) / 256;
    Some((wx, y, wz, rx, ry))
}

/// Carve one column of a room: the vertical span of the ellipsoid at this
/// column, never above the column's own ground. Water is left standing (a room
/// that reaches the sea reads as an aquifer wall rather than draining the sea).
#[inline]
fn chamber_column(
    blk: &mut [u8; CHUNK_VOL],
    lx: usize,
    lz: usize,
    dx: i32,
    dz: i32,
    cy: i32,
    rx: i32,
    ry: i32,
) {
    let d2 = dx * dx + dz * dz;
    let rr = rx * rx;
    if d2 >= rr {
        return;
    }
    let vh = ry * psx_math::int32::isqrt_i32(rr - d2) / rx;
    let top = unsafe { GEN_H[lz * CWU + lx] } as i32;
    let hi = (cy + vh).min(top - 3);
    let mut y = cy - vh;
    while y <= hi {
        if y > 0 && y < CH {
            let i = lidx(lx, y as usize, lz);
            let b = unsafe { *blk.get_unchecked(i) };
            if is_water(b) {
                return;
            }
            if b == STONE || b == DIRT || b == GRASS {
                unsafe {
                    *blk.get_unchecked_mut(i) = if y < LAVA_Y { LAVA } else { AIR };
                }
            }
        }
        y += 1;
    }
}

/// Point the chamber pass at the lattice cells around chunk (cx, cz).
fn chamber_init(cx: i32, cz: i32) {
    unsafe {
        CH_GX = floor_div(cx * CW - CHAMBER_MAX_R, CHAMBER_CELL);
        CH_GZ = floor_div(cz * CW - CHAMBER_MAX_R, CHAMBER_CELL);
        CH_GX1 = floor_div(cx * CW + CW - 1 + CHAMBER_MAX_R, CHAMBER_CELL);
        CH_GZ1 = floor_div(cz * CW + CW - 1 + CHAMBER_MAX_R, CHAMBER_CELL);
        CH_COL = 0;
    }
}

/// Carve up to `budget` columns of the in-flight chunk's rooms. Returns true
/// when every candidate cell has been visited.
#[inline(never)]
fn chamber_tick(cx: i32, cz: i32, budget: i32) -> bool {
    let blk: &mut [u8; CHUNK_VOL] = unsafe { &mut GEN_SCRATCH };
    let (x0, z0) = (cx * CW, cz * CW);
    let mut left = budget;
    loop {
        unsafe {
            if CH_GX > CH_GX1 {
                return true;
            }
            let (gx, gz) = (CH_GX, CH_GZ);
            if let Some((ccx, ccy, ccz, rx, ry)) = chamber_at(gx, gz) {
                let wx0 = (ccx - rx).max(x0);
                let wx1 = (ccx + rx).min(x0 + CW - 1);
                let wz0 = (ccz - rx).max(z0);
                let wz1 = (ccz + rx).min(z0 + CW - 1);
                if wx0 <= wx1 && wz0 <= wz1 {
                    let w = wx1 - wx0 + 1;
                    let n = w * (wz1 - wz0 + 1);
                    while CH_COL < n {
                        let i = CH_COL;
                        let wx = wx0 + i % w;
                        let wz = wz0 + i / w;
                        chamber_column(
                            blk,
                            (wx - x0) as usize,
                            (wz - z0) as usize,
                            wx - ccx,
                            wz - ccz,
                            ccy,
                            rx,
                            ry,
                        );
                        CH_COL += 1;
                        left -= 1;
                        if left <= 0 {
                            return false;
                        }
                    }
                }
            }
            CH_COL = 0;
            CH_GZ += 1;
            if CH_GZ > CH_GZ1 {
                CH_GZ = floor_div(cz * CW - CHAMBER_MAX_R, CHAMBER_CELL);
                CH_GX += 1;
            }
        }
    }
}

/// Carve a chunk's rooms now (boot and teleport paths).
fn carve_chambers(cx: i32, cz: i32) {
    chamber_init(cx, cz);
    chamber_tick(cx, cz, i32::MAX);
}

// --- terrain shape ---

// Biomes.
pub const B_OCEAN: u8 = 0;
pub const B_PLAINS: u8 = 1;
pub const B_DESERT: u8 = 2;
pub const B_MOUNTAIN: u8 = 3;
pub const B_SNOW: u8 = 4;

/// Continentalness -> base height, as a piecewise-linear spline.
///
/// Minecraft maps continentalness through a spline rather than scaling it
/// linearly, which is what lets mid-range noise produce ocean basins and a
/// sharp coastline instead of relying on rare noise extremes. The old code
/// here was `SEA + 8 + (cont-128)/7 + (hill-128)*5/16`, so the 44-block hill
/// term (+-40) dominated the 128-block continent term (+-18): oceans came out
/// as hill-sized ponds and the world had no flat ground anywhere.
///
/// x is 0..255 (the raw noise), y is the block height. The steep run between
/// 72 and 92 is the coastline.
const CONT_SPLINE: [(i32, i32); 7] = [
    (0, 8),
    (42, 15),
    (72, 23),
    (92, 32),
    (128, 38),
    (190, 43),
    (255, 50),
];

fn spline(x: i32, pts: &[(i32, i32)]) -> i32 {
    if x <= pts[0].0 {
        return pts[0].1;
    }
    let mut i = 0;
    while i + 1 < pts.len() {
        let (x0, y0) = pts[i];
        let (x1, y1) = pts[i + 1];
        if x <= x1 {
            return y0 + (y1 - y0) * (x - x0) / (x1 - x0);
        }
        i += 1;
    }
    pts[pts.len() - 1].1
}

/// Turn the four shape noises into a block height. Shared by the general and
/// the tiled samplers so the terrain formula lives in exactly one place.
fn shape_from(cont: i32, ero: i32, hill: i32, mtn: i32) -> i32 {
    let base = spline(cont, &CONT_SPLINE);
    // Erosion, squared so most of the world lands at the flat end: this is what
    // turns "every step is a step up or down" into real plains.
    let e = ero * ero / 255;
    let mut amp = 2 + e * 18 / 255;
    if base < SEA {
        // Sea beds stay flat: relief down there is never seen through the water
        // and only costs faces.
        amp /= 3;
    }
    let mut h = base + (hill - 128) * amp / 64;
    // Peaks only on land, rarer but taller, so mountains are an event.
    if mtn > 180 && base >= SEA {
        let m = mtn - 180;
        h += m * m / 95;
    }
    h.clamp(2, CH - 4)
}

/// 1.3's coastline spline: real inland relief instead of one shallow plate.
const CALM_SPLINE: [(i32, i32); 7] = [
    (0, 12),
    (42, 20),
    (72, 28),
    (92, 36),
    (128, 43),
    (190, 49),
    (255, 57),
];

/// The 1.3 "V2" shape, from the `crags` row on the bench: 1.2's noise
/// machinery with the landforms moved to longer wavelengths, a detail octave
/// and stone mesas lifted out of a slow field. Must match
/// `pc/src/terrain.rs`'s `crags` row byte for byte; the spawn-parity test is
/// the guard.
fn shape_alpha(
    cont: i32,
    ero: i32,
    hill: i32,
    detail: i32,
    fine: i32,
    ridge: i32,
    crest: i32,
    rock: i32,
) -> i32 {
    let base = spline(cont, &CALM_SPLINE);
    let e = ero * ero / 255;
    let mut amp = 3 + e * 27 / 255;
    if base < SEA {
        // Sea beds stay flat: relief under the water is never seen.
        amp /= 2;
    }
    let mut h = base + (hill - 128) * amp / 130;
    h += (detail - 128) * amp / 500;
    h += (fine - 128) * amp / 1600;
    // Mountains and mesas fade in with the coast instead of switching on at a
    // contour. `base >= SEA` is a per-column test on a smooth field, so the
    // column just inside the line got the whole ridge (or mesa) and the one
    // beside it got none: a one-column fin running along every coastline.
    let land = ((base - (SEA - 10)) * 25).clamp(0, 255);
    // Broad massifs, with a wobble on the crest so they are not domes.
    let r = ridge - 150;
    if r > 0 {
        h += (r * r / 120 + (crest - 128) * r / 300) * land / 255;
    }
    // Flat-topped rock: the landmark a 20-block fog wall can still show.
    let o = rock - 190;
    if o > 0 {
        h += o * o / 52 * land / 255;
    }
    h.clamp(2, SHAPE_TOP)
}

/// Where exposed rock starts, and where a mountain keeps a snow cap.
/// V1 keeps 1.2's `SEA + 22` (and snow on it). V2 keeps grass well up
/// the hills and shows stone only near the tops: at `SEA + 34` whole 70-block
/// hillsides came out grey, which reads as rubble rather than as a mountain.
#[inline]
fn rock_line() -> i32 {
    if crate::mode::alpha() {
        SEA + 46
    } else {
        SEA + 22
    }
}

/// Above this a mountain keeps a snow cap even in a warm region.
///
/// V2 tops out at `SHAPE_TOP` (100) and that ceiling is exactly where its
/// mesas end, so an altitude cap inside the range would white-cap every mesa.
/// The cap sits above the ceiling and V2's snow comes from the cold regions
/// instead, the way a snow cap belongs to a climate and not to a contour.
#[inline]
fn summit_line() -> i32 {
    SHAPE_TOP + 2
}

/// V2 climate for one 8-block cell: `(temperature, humidity)`, with the
/// lookup point warped so region borders wander. Quantising to the cell is
/// what keeps three extra noise samples per column off the gen budget.
fn climate_alpha(wx: i32, wz: i32) -> (i32, i32) {
    let qx = wx & !7;
    let qz = wz & !7;
    let s = seedx();
    let wx2 = qx + (vnoise::<288>(qx, qz, s + 101) - 128) * 2;
    let wz2 = qz + (vnoise::<256>(qx, qz, s + 202) - 128) * 2;
    (
        vnoise::<448>(wx2, wz2, s + 50),
        vnoise::<384>(wx2, wz2, s + 67),
    )
}

fn biome_alpha(wx: i32, wz: i32, h: i32) -> u8 {
    if h < SEA - 2 {
        return B_OCEAN;
    }
    let (temp, hum) = climate_alpha(wx, wz);
    if temp < 50 {
        B_SNOW
    } else if temp > 198 && hum < 158 {
        B_DESERT
    } else if h > rock_line() {
        B_MOUNTAIN
    } else {
        B_PLAINS
    }
}

/// Sky Islands world type: a column returns `(surface y, bottom y)` for a
/// floating island, or None for open sky. Pure noise, so generation, spawn
/// search and unloaded-column queries agree.
const SKY_SALT: i32 = 0x3D42;
#[inline(never)]
#[optimize(size)]
fn sky_column(wx: i32, wz: i32) -> Option<(i32, i32)> {
    let s = seedx() + SKY_SALT;
    let cont = vnoise::<96>(wx, wz, s);
    let edge = vnoise::<24>(wx, wz, s + 17);
    let gap = vnoise::<96>(wx, wz, s + 71);
    let shape = cont + (edge - 128) / 2 + (gap - 128) / 4;
    if shape < 140 {
        return None;
    }
    let depth = (shape - 140) / 4;
    let alt = vnoise::<192>(wx, wz, s + 37);
    let top = (24 + alt * 24 / 255 + (edge - 128) / 24).clamp(18, 56);
    let thick = 3 + depth.min(8);
    let bottom = (top - thick).max(2);
    Some((top, bottom))
}

pub fn height_at(wx: i32, wz: i32) -> i32 {
    if crate::mode::flat() {
        return 3;
    }
    if crate::mode::sky() {
        return match sky_column(wx, wz) {
            Some((top, _)) => top,
            None => 1,
        };
    }
    if crate::mode::alpha() {
        let s = seedx();
        return shape_alpha(
            vnoise::<320>(wx, wz, s),
            vnoise::<192>(wx, wz, s + 31),
            vnoise::<128>(wx, wz, s + 11),
            vnoise::<40>(wx, wz, s + 91),
            vnoise::<24>(wx, wz, s + 97),
            vnoise::<192>(wx, wz, s + 57),
            vnoise::<64>(wx, wz, s + 83),
            vnoise::<160>(wx, wz, s + 211),
        );
    }
    shape_from(
        vnoise::<192>(wx, wz, seedx()),
        vnoise::<112>(wx, wz, seedx() + 31),
        vnoise::<44>(wx, wz, seedx() + 11),
        vnoise::<170>(wx, wz, seedx() + 23),
    )
}

#[inline]
fn height_at_tiled(t: &ShapeTiles, wx: i32, wz: i32) -> i32 {
    if crate::mode::alpha() {
        return shape_alpha(
            tsample::<320>(&t.cont, wx, wz),
            tsample::<192>(&t.ero, wx, wz),
            tsample::<128>(&t.hill, wx, wz),
            tsample::<40>(&t.aux1, wx, wz),
            tsample::<24>(&t.aux2, wx, wz),
            tsample::<192>(&t.ridge, wx, wz),
            tsample::<64>(&t.crest, wx, wz),
            tsample::<160>(&t.rock, wx, wz),
        );
    }
    shape_from(
        tsample::<192>(&t.cont, wx, wz),
        tsample::<112>(&t.ero, wx, wz),
        tsample::<44>(&t.hill, wx, wz),
        tsample::<170>(&t.aux1, wx, wz),
    )
}

fn biome_from(temp: i32, h: i32) -> u8 {
    if h < SEA - 2 {
        return B_OCEAN;
    }
    if h > SEA + 16 {
        B_MOUNTAIN
    } else if temp < 74 {
        B_SNOW
    } else if temp > 190 {
        B_DESERT
    } else {
        B_PLAINS
    }
}

pub fn biome_at(wx: i32, wz: i32, h: i32) -> u8 {
    if crate::mode::flat() {
        return B_PLAINS;
    }
    if crate::mode::sky() {
        return if sky_column(wx, wz).is_some() { B_PLAINS } else { B_MOUNTAIN };
    }
    if crate::mode::alpha() {
        return biome_alpha(wx, wz, h);
    }
    biome_from(vnoise::<96>(wx, wz, seedx() + 50), h)
}

/// What a column gets when it rains, Java's precipitation rule (minecraft.wiki
/// /w/Rain, /w/Snowfall): nothing in dry biomes (the desert), snow where it
/// is cold (the snowy biome, frozen ocean, and high ground above the
/// generator's snow line, Java's temperature falling with height), rain
/// elsewhere. Off the overworld nothing falls.
pub const PRECIP_NONE: u8 = 0;
pub const PRECIP_RAIN: u8 = 1;
pub const PRECIP_SNOW: u8 = 2;
#[inline(never)]
pub fn precipitation(wx: i32, wz: i32) -> u8 {
    if dim_of(wx) != DIM_OVERWORLD {
        return PRECIP_NONE;
    }
    if crate::mode::flat() || crate::mode::sky() {
        return PRECIP_RAIN;
    }
    let h = height_at(wx, wz);
    let temp = vnoise::<96>(wx, wz, seedx() + 50);
    let b = biome_from(temp, h);
    if b == B_DESERT {
        PRECIP_NONE
    } else if b == B_SNOW || h > SEA + 22 || (b == B_OCEAN && temp < 74) {
        PRECIP_SNOW
    } else {
        PRECIP_RAIN
    }
}

/// Pick a world spawn on GRASS, the way Minecraft picks a spawn biome rather
/// than a coordinate.
///
/// The old spawn was the hardcoded block (8, 8), and for the shipping seed that
/// lands on temperature 211 -- desert starts at 191 -- with the whole
/// neighbourhood out to ~32 blocks between 180 and 211. So every screenshot ever
/// taken of this game was beige, and a visual audit called the world "a beige
/// staircase quarry". Measured over 184,041 samples of the real field, the world
/// is 65.2% plains, 19.0% snow and 15.8% desert: the fixed point simply landed
/// in one of the desert patches.
///
/// This runs BEFORE any chunk is generated, which it can because height and
/// temperature are both pure noise -- no terrain needed. It walks outward in
/// rings and takes the first cell that is plains at a sensible altitude, so it
/// follows a new seed instead of being re-tuned for one.
#[inline(never)]
#[optimize(size)]
fn sky_spawn_good(wx: i32, wz: i32) -> bool {
    let Some((top, _)) = sky_column(wx, wz) else {
        return false;
    };
    if !(30..=40).contains(&top) || vnoise::<24>(wx, wz, seedx() + 200) > 150 {
        return false;
    }
    let mut n = 0;
    let mut dz = -1;
    while dz <= 1 {
        let mut dx = -1;
        while dx <= 1 {
            if let Some((t, _)) = sky_column(wx + dx, wz + dz) {
                if (t - top).abs() <= 2 {
                    n += 1;
                }
            }
            dx += 1;
        }
        dz += 1;
    }
    n >= 8
}

#[optimize(size)] // boot-time, once: its bytes are worth more than its cycles
pub fn pick_spawn(bx: i32, bz: i32) -> (i32, i32) {
    if crate::mode::flat() {
        return (bx, bz);
    }
    let sky = crate::mode::sky();
    /// Open plains at an altitude worth looking at: above the waterline, below
    /// the point where the surface turns to mountain snow and stone.
    fn open_plains(wx: i32, wz: i32) -> bool {
        let h = height_at(wx, wz);
        if !(SEA + 2..=SEA + 14).contains(&h) || biome_at(wx, wz, h) != B_PLAINS {
            return false;
        }
        // ...and OPEN, not deep forest. maybe_tree gates on this same field:
        // above 168 a column plants a tree 1 in 13, below it 1 in 48. Spawning
        // in a dense patch put the camera in wall-to-wall canopy at 15.8 fps
        // standing and 10.7 walking. Meadow at spawn, forest to walk into.
        if vnoise::<24>(wx, wz, seedx() + 200) > 150 {
            return false;
        }
        true
    }

    /// Local terrain relief over a 17-block cross. Face count tracks relief, and
    /// the old desert spawn was cheap mainly because it was FLAT (measured 3).
    /// A green spawn with more relief cost 30fps -> 20fps, and it was the relief
    /// doing that rather than the greenery.
    ///
    /// Deliberately NOT part of open_plains: that runs nine times per candidate
    /// for the neighbourhood test, and folding four extra height_at calls into
    /// it put ~180 noise evaluations on every candidate. Boot then ate the whole
    /// profiling budget -- 7 frames at 96,035,372 cycles each. Checked once, on
    /// a candidate that has already passed everything cheaper.
    fn relief(wx: i32, wz: i32) -> i32 {
        let h = height_at(wx, wz);
        let (mut lo, mut hi) = (h, h);
        let mut i = 0;
        while i < 4 {
            let (dx, dz) = match i {
                0 => (8, 0),
                1 => (-8, 0),
                2 => (0, 8),
                _ => (0, -8),
            };
            let n = height_at(wx + dx, wz + dz);
            if n < lo {
                lo = n;
            }
            if n > hi {
                hi = n;
            }
            i += 1;
        }
        hi - lo
    }
    // Sampling a candidate's NEIGHBOURHOOD, not just the cell. The first version
    // took the first plains cell it found and landed 12 blocks from the old
    // spawn, in a one-cell plains pocket inside the desert -- less than a chunk
    // away, so the view did not change at all. Eight of these nine must be
    // plains, which finds a plains REGION.
    const RING: [(i32, i32); 9] = [
        (0, 0),
        (24, 0),
        (-24, 0),
        (0, 24),
        (0, -24),
        (17, 17),
        (-17, 17),
        (17, -17),
        (-17, -17),
    ];
    let mut r: i32 = 0;
    let rmax = if sky { 512 } else { 256 };
    while r <= rmax {
        let step = if r > 64 { 8 } else { 4 };
        let mut dz = -r;
        while dz <= r {
            let mut dx = -r;
            while dx <= r {
                // Ring, not disc: only cells at exactly radius r are new.
                if dx.abs().max(dz.abs()) == r {
                    let (cx, cz) = (bx + dx, bz + dz);
                    if sky {
                        if sky_spawn_good(cx, cz) {
                            return (cx, cz);
                        }
                    } else if open_plains(cx, cz) {
                        let mut n = 0;
                        let mut i = 0;
                        while i < RING.len() {
                            if open_plains(cx + RING[i].0, cz + RING[i].1) {
                                n += 1;
                            }
                            i += 1;
                        }
                        if n >= 8 && relief(cx, cz) <= 3 {
                            return (cx, cz);
                        }
                    }
                }
                dx += step;
            }
            dz += step;
        }
        r += step;
    }
    (bx, bz) // nothing found: keep the caller's guess rather than hunt forever
}

#[inline]
fn biome_at_tiled(t: &ShapeTiles, wx: i32, wz: i32, h: i32) -> u8 {
    if crate::mode::alpha() {
        if h < SEA - 2 {
            return B_OCEAN;
        }
        let k = ((((wz - t.oz) >> 3) * 2 + ((wx - t.ox) >> 3)) * 2) as usize;
        let temp = t.bio[k];
        let hum = t.bio[k + 1];
        return if temp < 50 {
            B_SNOW
        } else if temp > 198 && hum < 158 {
            B_DESERT
        } else if h > rock_line() {
            B_MOUNTAIN
        } else {
            B_PLAINS
        };
    }
    biome_from(tsample::<96>(&t.aux2, wx, wz), h)
}

/// Ore blobs, scattered per chunk the way Minecraft does it: a fixed number of
/// attempts per ore type, each seeding a short random walk through stone.
///
/// This replaces a per-block roll that ran `hash2` on EVERY stone block --
/// roughly 30 hashes per column, about a third of the whole generator's cost --
/// and produced salt-and-pepper single blocks rather than veins you can follow.
/// Now it is ~34 walks per chunk in normal worlds.
///
/// (kind, tries per chunk, max y / max depth, walk length)
const ORE_VEINS: [(u8, i32, i32, i32); 4] = [
    (COAL_ORE, 18, 58, 9),
    (IRON_ORE, 8, 46, 7),
    (GOLD_ORE, 5, 26, 5),
    (DIAMOND_ORE, 3, 13, 4),
];

/// Sky islands are thin floating slabs around y=18..56 with stone only a few
/// layers thick, so the normal low-biased y bands miss them. Seed veins
/// relative to the island top instead: `span` is the number of stone layers
/// below the dirt cap a vein can start in (0 = top stone layer).
const SKY_ORE_VEINS: [(u8, i32, i32, i32); 4] = [
    (COAL_ORE, 12, 8, 9),
    (IRON_ORE, 6, 8, 7),
    (GOLD_ORE, 3, 8, 5),
    (DIAMOND_ORE, 2, 8, 4),
];

/// Deterministic per-chunk scatter: everything derives from (cx, cz) and the
/// seed, so a chunk that streams out and back generates identically.
fn scatter_ores(blk: &mut [u8; CHUNK_VOL], cx: i32, cz: i32) {
    let sky = crate::mode::sky();
    let veins = if sky { &SKY_ORE_VEINS } else { &ORE_VEINS };
    let mut t = 0usize;
    while t < veins.len() {
        let (kind, tries, span, walk) = veins[t];
        let mut i = 0;
        while i < tries {
            // Three independent hashes give the seed cell; salt by ore and try.
            let salt = seedx() + 91 + t as i32 * 17 + i * 131;
            let a = hash2(cx, cz, salt);
            let b = hash2(cx + 31, cz - 17, salt);
            let c = hash2(cx - 13, cz + 41, salt);
            let mut lx = (a as usize) & 15;
            let mut lz = (b as usize) & 15;
            let mut ly = (c * c / 255 * (span - 2) / 255 + 1) as usize;
            if sky {
                // Most of a sky chunk is open air; step to a land column.
                let mut n = 0;
                while n < 4 && unsafe { GEN_H[lz * CWU + lx] } == 0 {
                    lx = (lx + 1) & 15;
                    lz = (lz + 3) & 15;
                    n += 1;
                }
                let top = unsafe { GEN_H[lz * CWU + lx] } as i32;
                if top == 0 {
                    i += 1;
                    continue;
                }
                // Stone starts 3 blocks below the top (grass + 2 dirt);
                // spread the vein start down `span` stone layers.
                ly = (top - 3 - c * span / 255).max(1) as usize;
            }
            let mut step = 0;
            while step < walk {
                if ly < CHU && blk[lidx(lx, ly, lz)] == STONE {
                    blk[lidx(lx, ly, lz)] = kind;
                }
                // Wander one cell; the hash of the step keeps it deterministic.
                let d = hash2(step + i * 7, t as i32, salt);
                match d & 7 {
                    0 => lx = (lx + 1) & 15,
                    1 => lx = (lx + 15) & 15,
                    2 => lz = (lz + 1) & 15,
                    3 => lz = (lz + 15) & 15,
                    4 => ly = if ly + 1 < CHU { ly + 1 } else { ly },
                    5 => ly = if ly > 1 { ly - 1 } else { ly },
                    6 => lx = (lx + 1) & 15,
                    _ => lz = (lz + 1) & 15,
                }
                step += 1;
            }
            i += 1;
        }
        t += 1;
    }
}

fn gen_column(blk: &mut [u8; CHUNK_VOL], t: &ShapeTiles, lx: usize, lz: usize, wx: i32, wz: i32) {
    let h = height_at_tiled(t, wx, wz);
    let bm = biome_at_tiled(t, wx, wz, h);
    // Cache height+biome for finish_chunk's decoration pass (see GEN_H/GEN_BM).
    unsafe {
        GEN_H[lz * CWU + lx] = h as i16;
        GEN_BM[lz * CWU + lx] = bm;
    }

    // Fill the column as RUNS rather than deciding per block. A column is only
    // ever five bands -- bedrock, stone, subsoil, surface, then water or air --
    // and the old loop re-evaluated that whole if/else chain 64 times per column
    // at ~43 cycles a block, nearly all of it branching. `lidx` steps by
    // CWU*CWU per y, so each run is a strided store loop with no decisions in it.
    let sub = if bm == B_DESERT || bm == B_OCEAN {
        SAND
    } else {
        DIRT
    };
    let top = match bm {
        B_DESERT | B_OCEAN => SAND,
        B_SNOW => SNOW,
        // V2 shows stone on the mountain approach and caps only the summit;
        // V1 keeps 1.2's white-capped hills exactly as they were saved.
        B_MOUNTAIN if crate::mode::alpha() && h > summit_line() => SNOW,
        B_MOUNTAIN if h > rock_line() => {
            if crate::mode::alpha() {
                STONE
            } else {
                SNOW
            }
        }
        _ => GRASS,
    };
    let base = lidx(lx, 0, lz);
    const STRIDE: usize = CWU * CWU;
    let mut put_run = #[inline(always)]
    |y0: i32, y1: i32, b: u8| {
        // half-open [y0, y1), clamped to the column
        let lo = if y0 < 0 { 0 } else { y0 };
        let hi = if y1 > CH { CH } else { y1 };
        let mut y = lo;
        let mut i = base + lo as usize * STRIDE;
        while y < hi {
            // i < base + CH*STRIDE = CHUNK_VOL for every clamped y.
            unsafe { *blk.get_unchecked_mut(i) = b };
            i += STRIDE;
            y += 1;
        }
    };
    put_run(0, 1, STONE); // bedrock (unbreakable: main guards by == 0)
    put_run(1, h - 4, STONE); // ore blobs are scattered later by scatter_ores
    put_run(if h - 4 < 1 { 1 } else { h - 4 }, h, sub);
    put_run(h, h + 1, top);
    put_run(h + 1, SEA + 1, WATER); // oceans and lakes
                                    // The air above is already there: gen_columns clears the scratch to AIR
                                    // once per chunk (one memset beats 256 strided store loops).
    // Caves are carved over the finished chunk (cave_tick), not per column:
    // a wander walks the scratch, so it needs every column in place first.
}

fn maybe_tree(blk: &mut [u8; CHUNK_VOL], lx: usize, lz: usize, wx: i32, wz: i32, h: i32, bm: u8) {
    // Keep the 5x5 canopy inside the chunk to avoid cross-chunk writes.
    if lx < 2 || lx > 13 || lz < 2 || lz > 13 {
        return;
    }
    // h + bm arrive cached from gen_column (see GEN_H/GEN_BM), not recomputed.
    // Deserts sprout sparse cacti instead of trees (1-3 tall on sand).
    if bm == B_DESERT {
        if blk[lidx(lx, h as usize, lz)] == SAND
            && hash2(wx, wz, seedx() + 400) % 97 == 0
            && (h + 3) < CH as i32
        {
            let tall = 1 + (hash2(wx, wz, seedx() + 401) % 3) as i32;
            let mut t = 1;
            while t <= tall {
                blk[lidx(lx, (h + t) as usize, lz)] = CACTUS;
                t += 1;
            }
        }
        return;
    }
    // Shallow sea floor seeds clay patches (smelts into brick).
    if h < SEA - 1 && h >= SEA - 4 && hash2(wx, wz, seedx() + 402) % 11 == 0 {
        if blk[lidx(lx, h as usize, lz)] == SAND || blk[lidx(lx, h as usize, lz)] == DIRT {
            blk[lidx(lx, h as usize, lz)] = CLAY;
        }
        return;
    }
    if bm != B_PLAINS && bm != B_MOUNTAIN {
        return;
    }
    if blk[lidx(lx, h as usize, lz)] != GRASS {
        return;
    }
    // Forest density: a hash gate, denser where a low-freq field is high. Plains
    // are mostly OPEN grassland (so the meadow decorations read and the leaf
    // overdraw stays cheap); only the higher-density patches thicken into a
    // walkable forest -- never the wall-to-wall canopy the old 1/7 gate made.
    let dens = vnoise::<24>(wx, wz, seedx() + 200);
    let gate = if dens > 168 { 13 } else { 48 };
    if hash2(wx, wz, seedx() + 300) % gate != 0 {
        return;
    }
    let base = h + 1;
    if base + 6 >= CH {
        return;
    }
    let mut t = 0;
    while t < 4 {
        blk[lidx(lx, (base + t) as usize, lz)] = WOOD;
        t += 1;
    }
    let mut dz = -2i32;
    while dz <= 2 {
        let mut dx = -2i32;
        while dx <= 2 {
            let dist = dx * dx + dz * dz;
            let y0 = base + 3;
            let y1 = base + if dist <= 2 { 5 } else { 4 };
            let mut ly = y0;
            while ly <= y1 {
                if dist <= 4 && !(dx == 0 && dz == 0 && ly < base + 5) {
                    let cx = (lx as i32 + dx) as usize;
                    let cz = (lz as i32 + dz) as usize;
                    blk[lidx(cx, ly as usize, cz)] = LEAVES;
                }
                ly += 1;
            }
            dx += 1;
        }
        dz += 1;
    }
}

/// Scatter a decorative cross-sprite plant (tall grass or a flower) on a grass
/// surface. Runs for every column (no tree-canopy margin) but only where the
/// cell above the grass is still AIR, so it never buries a tree trunk. Common
/// tall grass, rarer flowers -- a meadow look with no per-frame cost (they mesh
/// into the plant list like any cross plant).
fn maybe_decoration(blk: &mut [u8; CHUNK_VOL], lx: usize, lz: usize, wx: i32, wz: i32, h: i32) {
    // h arrives cached from gen_column (see GEN_H), not recomputed.
    if h < 0 || h + 1 >= CH as i32 {
        return;
    }
    if blk[lidx(lx, h as usize, lz)] != GRASS {
        return; // grass only -> plains/mountain surfaces, never sand/snow/water
    }
    let top = (h + 1) as usize;
    if blk[lidx(lx, top, lz)] != AIR {
        return; // a tree trunk (or anything) already occupies this cell
    }
    // Keep meadows light: clearing ground breaks the foliage too, and every
    // popped plant is an AIR edit in the save. About one column in eight
    // (9% tall grass, 2% red flowers, 1% yellow) is plenty of decoration.
    let plant = match hash2(wx, wz, seedx() + 500) % 100 {
        0..=8 => TALL_GRASS,
        9..=10 => FLOWER_R,
        11 => FLOWER_Y,
        _ => return,
    };
    blk[lidx(lx, top, lz)] = plant;
}

/// Generate columns [from, from+count) into the unpacked GEN_SCRATCH (origin
/// ox,oz). Columns are indexed col = lz*CWU + lx; finish_chunk packs the scratch
/// into the chunk's 5-bit store once all columns are done. Returns next column.
// ---- Dimensions -------------------------------------------------------------
//
// The Inferno was recorded as descoped on RAM, on the assumption it needed a
// second chunk ring. It does not: a dimension is a GENERATOR SWITCH over the
// same ring. Travelling regenerates the loaded chunks with the other generator,
// which costs the usual worldgen time and no extra memory at all.
pub const DIM_OVERWORLD: u8 = 0;
pub const DIM_INFERNO: u8 = 1;
pub const DIM_VOID: u8 = 2;
static mut DIM: u8 = DIM_OVERWORLD;

/// The dimension of whoever this is asked for: in splitscreen, the pass's player.
pub fn dimension() -> u8 {
    unsafe { DIM }
}

// In splitscreen the players may be in two dimensions at once. All of RAM is then
// one space: the Inferno lies `STRIP` blocks east of the Overworld and the Void as
// far west, so that blocks, mobs, fluids and the rest stay apart by being far
// apart. Coordinates are "placed" while the game runs and true in what is kept:
// the edit store, the save, and what the player reads. An i16 holds a placed
// column. In the one-player build the two are the same.
const STRIP: i32 = 24_576;
/// Half the room of the Inferno and the Void there, less the view's reach; and
/// of the Overworld, whose neighbours are theirs.
const STRIP_HALF: i32 = 8_192 - 32;
const MAIN_HALF: i32 = 16_384 - 32;
/// The world's border in every dimension: the columns -EDGE..EDGE, which are the
/// ones the edit store can hold.
const EDGE: i32 = 16_384;

/// What to add to a true block column x of dimension `dim` to place it.
#[inline(always)]
pub fn off(dim: u8) -> i32 {
    if !crate::duo::ON || dim == DIM_OVERWORLD {
        0
    } else if dim == DIM_INFERNO {
        STRIP
    } else {
        -STRIP
    }
}

/// The dimension the placed block column x is in.
#[inline(always)]
pub fn dim_of(bx: i32) -> u8 {
    if !crate::duo::ON {
        unsafe { DIM }
    } else if bx >= STRIP - 8_192 {
        DIM_INFERNO
    } else if bx < 8_192 - STRIP {
        DIM_VOID
    } else {
        DIM_OVERWORLD
    }
}

/// The dimension of placed column x, and its true x.
#[inline(always)]
pub fn true_x(bx: i32) -> (u8, i32) {
    let d = dim_of(bx);
    (d, bx - off(d))
}

/// `true_x` for a chunk.
#[inline(always)]
pub fn true_cx(cx: i32) -> (u8, i32) {
    let d = dim_of(cx * CW);
    (d, cx - off(d) / CW)
}

/// Is a thing kept with dimension `d` in RAM's world now?
#[inline(always)]
pub fn in_ram(d: u8) -> bool {
    crate::duo::ON || d == unsafe { DIM }
}

/// The pass's player stands in placed column x.
pub fn sit(bx: i32) {
    if crate::duo::ON {
        unsafe { DIM = dim_of(bx) };
    }
}

/// The first and last placed column x of dimension `dim` a player may stand in.
/// Splitscreen's dimensions lie side by side, so there the room is less.
#[inline]
pub fn room_x(dim: u8) -> (i32, i32) {
    let h = if !crate::duo::ON {
        EDGE
    } else if dim == DIM_OVERWORLD {
        MAIN_HALF
    } else {
        STRIP_HALF
    };
    (off(dim) - h, off(dim) + h - 1)
}

/// The same for z, which no other dimension shares.
pub const ROOM_Z: (i32, i32) = (-EDGE, EDGE - 1);

/// The nearest placed column to (x, z) in dimension `dim`'s room with `margin`
/// columns to spare.
pub fn keep_in(dim: u8, x: i32, z: i32, margin: i32) -> (i32, i32) {
    let (x0, x1) = room_x(dim);
    (
        x.clamp(x0 + margin, x1 - margin),
        z.clamp(ROOM_Z.0 + margin, ROOM_Z.1 - margin),
    )
}

/// Is placed column (x, z) past the world's border?
pub fn past_edge(x: i32, z: i32) -> bool {
    let x = true_x(x).1;
    x < -EDGE || x >= EDGE || z < -EDGE || z >= EDGE
}

/// Switch dimensions and rebuild the ring around `(bx, bz)`. The caller moves
/// the player; this only owns the world.
///
/// It regenerates the ring SYNCHRONOUSLY, through the same path boot uses, and
/// reports progress so the caller can put a loading screen up. Streaming it in
/// instead would return with no chunks loaded, and everything the caller then
/// writes -- the return portal above all -- would land in an unloaded slot and
/// be silently dropped, leaving the player in the Inferno with no way home.
pub fn set_dimension<F: FnMut(usize, usize)>(dim: u8, bx: i32, bz: i32, mut progress: F) {
    if crate::duo::ON {
        // The other player's chunks stay; main's `duo_fill` makes this one's.
        unsafe { DIM = dim };
        recenter(bx, bz);
        return;
    }
    unsafe {
        if DIM == dim {
            return;
        }
        DIM = dim;
    }
    fluid_reset();
    // Drop every chunk: they hold the OTHER dimension's terrain.
    unsafe {
        FULL.0 = 0;
        let mut s = 0;
        while s < chunks() {
            CHUNKS[s].loaded = false;
            CHUNKS[s].dirty = false;
            CHUNKS[s].face_slot = NO_SLOT;
            CHUNK_SRC_N[s] = 0;
            rle::free(s);
            s += 1;
        }
        let mut p = 0;
        while p < pool() {
            POOL_OWNER[p] = usize::MAX;
            p += 1;
        }
    }
    sync_init(bx, bz, &mut progress);
}

/// Synchronous gen + mesh of the whole ring, behind a progress bar. Only
/// DIMENSION TRAVEL uses this now (a loading screen there is what Minecraft
/// does too); boot goes through boot_prepare + the menu's amortized pump
/// instead.
///
/// The progress callback is `dyn` so every caller shares one copy of the
/// generator: a generic parameter linked a copy per closure type.
fn sync_init(wx: i32, wz: i32, progress: &mut dyn FnMut(usize, usize)) {
    init_block_class();
    let pcx = floor_div(wx, CW);
    let pcz = floor_div(wz, CW);
    unsafe {
        PLAYER_CX = pcx;
        PLAYER_CZ = pcz;
    }
    let total = chunks() * 2; // gen ticks + mesh ticks (upper bound)
    let mut done = 0usize;
    if crate::duo::ON {
        // A chunk half made or half meshed belongs to the world left behind.
        unsafe {
            GEN_S = usize::MAX;
            MESH_S = usize::MAX;
            EDIT_MESH_S = usize::MAX;
            MESH_SCRATCH_OWNER = usize::MAX;
        }
        duo_forget();
        gather(wx, wz);
        ring(|cx, cz| {
            gen_chunk(duo_claim(cx, cz), cx, cz);
            done += 1;
            progress(done, total);
            true
        });
    }
    let boot_r = if crate::duo::ON { -1 } else { far::grid() / 2 };
    let mut j = -boot_r;
    while j <= boot_r {
        let mut i = -boot_r;
        while i <= boot_r {
            let cx = pcx + i;
            let cz = pcz + j;
            gen_chunk(slot(cx, cz), cx, cz);
            done += 1;
            progress(done, total);
            i += 1;
        }
        j += 1;
    }
    let mut s = 0;
    while s < chunks() {
        if unsafe { CHUNKS[s].loaded } && in_render_range(s) {
            mesh_chunk(s);
        }
        done += 1;
        progress(done, total);
        s += 1;
    }
}

/// Inferno column: a cinderstone shell with a lava sea in the floor, an open
/// middle, and a solid roof. Same five-run shape as the overworld generator, so
/// it costs the same per column.
fn gen_nether_column(blk: &mut [u8; CHUNK_VOL], lx: usize, lz: usize, wx: i32, wz: i32) {
    const LAVA_SEA: i32 = 10;
    const ROOF: i32 = CH - 6;
    // Rolling floor and roof from the same cheap hash noise the overworld uses.
    let f = (hash2(wx >> 2, wz >> 2, 0x5EA) & 7) + (hash2(wx >> 4, wz >> 4, 0x11) & 7);
    let floor = 6 + f; // 6..20
    let c = hash2(wx >> 3, wz >> 3, 0xC0FF) & 5;
    let roof = ROOF - c;
    unsafe {
        GEN_H[lz * CWU + lx] = floor as i16;
        GEN_BM[lz * CWU + lx] = B_MOUNTAIN; // unused down here; keeps the array valid
    }
    let base = lidx(lx, 0, lz);
    const STRIDE: usize = CWU * CWU;
    let mut put_run = #[inline(always)]
    |y0: i32, y1: i32, b: u8| {
        let lo = if y0 < 0 { 0 } else { y0 };
        let hi = if y1 > CH { CH } else { y1 };
        let mut y = lo;
        let mut i = base + lo as usize * STRIDE;
        while y < hi {
            blk[i] = b;
            i += STRIDE;
            y += 1;
        }
    };
    put_run(0, 1, STONE); // bedrock floor
    put_run(1, floor, CINDERSTONE);
    // Where the floor sits below sea level the hollow fills with lava, which is
    // what makes the Inferno's lava oceans.
    if floor <= LAVA_SEA {
        put_run(floor, LAVA_SEA + 1, LAVA);
        put_run(LAVA_SEA + 1, roof, AIR);
    } else {
        put_run(floor, roof, AIR);
    }
    put_run(roof, CH - 1, CINDERSTONE);
    put_run(CH - 1, CH, STONE); // bedrock roof
                                // Sink sand patches on dry floor, lumistone blotches under the roof.
    if floor > LAVA_SEA && (hash2(wx, wz, 0x503) & 15) < 3 {
        blk[base + (floor as usize - 1) * STRIDE] = SINK_SAND;
        // ember cap grows on sink sand. It is the base of every potion, so
        // without a source down here the whole brewing chain is unreachable.
        if (hash2(wx, wz, 0x7A27) & 7) < 2 {
            blk[base + floor as usize * STRIDE] = EMBER_CAP;
        }
    }
    if (hash2(wx, wz, 0x61A) & 31) < 2 {
        blk[base + roof as usize * STRIDE] = LUMISTONE;
    }
}

/// End column: one floating island of void stone over the void, with obsidian
/// pillars around the rim. Outside the island radius the column is pure air --
/// that emptiness IS the Void, and it is also why this generator is the cheapest
/// of the three.
fn gen_end_column(blk: &mut [u8; CHUNK_VOL], lx: usize, lz: usize, wx: i32, wz: i32) {
    const ISLAND_R: i32 = 44; // blocks from the origin
    const DECK: i32 = 32; // island surface height
    let d2 = wx * wx + wz * wz;
    let base = lidx(lx, 0, lz);
    const STRIDE: usize = CWU * CWU;
    let mut put_run = #[inline(always)]
    |y0: i32, y1: i32, b: u8| {
        let lo = if y0 < 0 { 0 } else { y0 };
        let hi = if y1 > CH { CH } else { y1 };
        let mut y = lo;
        let mut i = base + lo as usize * STRIDE;
        while y < hi {
            blk[i] = b;
            i += STRIDE;
            y += 1;
        }
    };
    unsafe {
        GEN_H[lz * CWU + lx] = DECK as i16;
        GEN_BM[lz * CWU + lx] = B_MOUNTAIN;
    }
    if d2 > ISLAND_R * ISLAND_R {
        put_run(0, CH, AIR); // the void
        return;
    }
    // The island thins toward the rim, as Java's does.
    let r = isqrt_i32(d2);
    let thick = 4 + (ISLAND_R - r) / 4;
    put_run(0, DECK - thick, AIR);
    put_run(DECK - thick, DECK + 1, VOID_STONE);
    put_run(DECK + 1, CH, AIR);
    // Obsidian pillars on a ring, the dragon's perches.
    if r > ISLAND_R / 2 && r < ISLAND_R - 6 {
        let a = (hash2(wx / 6, wz / 6, 0xE4D) & 15) as i32;
        if a == 0 {
            let top = DECK + 6 + (hash2(wx / 6, wz / 6, 0x91) & 7);
            put_run(DECK + 1, top, OBSIDIAN);
        }
    }
}

fn gen_columns(ox: i32, oz: i32, from: usize, count: usize) -> usize {
    if from == 0 {
        lod::scratch_taken();
    }
    let blk: &mut [u8; CHUNK_VOL] = unsafe { &mut GEN_SCRATCH };
    let end = (from + count).min(CHUNK_AREA);
    let (dim, ox) = true_x(ox);
    if dim == DIM_VOID {
        let mut col = from;
        while col < end {
            let lx = col % CWU;
            let lz = col / CWU;
            gen_end_column(blk, lx, lz, ox + lx as i32, oz + lz as i32);
            col += 1;
        }
        return col;
    }
    if dim == DIM_INFERNO {
        let mut col = from;
        while col < end {
            let lx = col % CWU;
            let lz = col / CWU;
            gen_nether_column(blk, lx, lz, ox + lx as i32, oz + lz as i32);
            col += 1;
        }
        return col;
    }
    // Hash each shape noise's lattice ONCE for the chunk (45 hashes) instead of
    // per column (5120). Streaming calls this several times per chunk with the
    // same origin, so the rebuild is amortised anyway.
    if crate::mode::flat() {
        if from == 0 {
            blk.fill(AIR);
        }
        let mut col = from;
        while col < end {
            let lx = col % CWU;
            let lz = col / CWU;
            gen_flat_column(blk, lx, lz);
            col += 1;
        }
        return col;
    }
    if crate::mode::sky() {
        if from == 0 {
            blk.fill(AIR);
        }
        let mut col = from;
        while col < end {
            let lx = col % CWU;
            let lz = col / CWU;
            let wx = ox + lx as i32;
            let wz = oz + lz as i32;
            if let Some((top, bottom)) = sky_column(wx, wz) {
                let base = lidx(lx, 0, lz);
                const STRIDE: usize = CWU * CWU;
                let mut y = bottom;
                while y <= top {
                    let b = if y == top {
                        GRASS
                    } else if y + 2 >= top {
                        DIRT
                    } else {
                        STONE
                    };
                    unsafe { *blk.get_unchecked_mut(base + y as usize * STRIDE) = b };
                    y += 1;
                }
                unsafe {
                    GEN_H[lz * CWU + lx] = top as i16;
                    GEN_BM[lz * CWU + lx] = B_PLAINS;
                }
            } else {
                unsafe {
                    GEN_H[lz * CWU + lx] = 0;
                    GEN_BM[lz * CWU + lx] = B_MOUNTAIN;
                }
            }
            col += 1;
        }
        return col;
    }
    // One tile set at a time (the stream is single-threaded), kept out of the
    // 1 KB gen stack.
    let t: &ShapeTiles = unsafe {
        shape_tiles(&mut GEN_TILES, ox, oz);
        &GEN_TILES
    };
    if from == 0 {
        blk.fill(AIR);
    }
    let mut col = from;
    while col < end {
        let lx = col % CWU;
        let lz = col / CWU;
        gen_column(blk, &t, lx, lz, ox + lx as i32, oz + lz as i32);
        col += 1;
    }
    col
}

/// A superflat overworld column: grass (y3) over two dirt layers over
/// unbreakable stone (y0), air above. Every column is identical.
fn gen_flat_column(blk: &mut [u8; CHUNK_VOL], lx: usize, lz: usize) {
    const STRIDE: usize = CWU * CWU;
    let base = lidx(lx, 0, lz);
    unsafe {
        GEN_H[lz * CWU + lx] = 3;
        GEN_BM[lz * CWU + lx] = B_PLAINS;
    }
    blk[base] = STONE;
    blk[base + STRIDE] = DIRT;
    blk[base + 2 * STRIDE] = DIRT;
    blk[base + 3 * STRIDE] = GRASS;
}

/// Scatter trees over the finished scratch, pack it into slot `s`'s 5-bit store,
/// then publish: mark loaded + dirty (so it meshes) and dirty its neighbours
/// (their border faces now resolve against real blocks instead of "air").
/// Decorate a range of columns (trees, flowers) into the gen scratch.
/// Sugar cane: on sand with water beside it, one to three tall (Java).
fn place_cane(blk: &mut [u8; CHUNK_VOL], lx: usize, lz: usize, wx: i32, wz: i32, h: i32) {
    if h < 1 || h + 3 >= CH {
        return;
    }
    let base = lidx(lx, 0, lz);
    const STRIDE: usize = CWU * CWU;
    if blk[base + h as usize * STRIDE] != SAND {
        return;
    }
    let wet = is_water(get(wx + 1, h, wz))
        || is_water(get(wx - 1, h, wz))
        || is_water(get(wx, h, wz + 1))
        || is_water(get(wx, h, wz - 1));
    if !wet || (hash2(wx, wz, 0x5CA9) & 7) != 0 {
        return;
    }
    let tall = 1 + (hash2(wx, wz, 0x11E) & 3).min(2);
    let mut k = 0;
    while k < tall {
        blk[base + (h + 1 + k) as usize * STRIDE] = SUGAR_CANE;
        k += 1;
    }
}

#[optimize(size)]
fn decorate_columns(cx: i32, cz: i32, from: usize, count: usize) -> usize {
    let ox = cx * CW;
    let oz = cz * CW;
    let blk: &mut [u8; CHUNK_VOL] = unsafe { &mut GEN_SCRATCH };
    let end = (from + count).min(CHUNK_AREA);
    if dim_of(ox) != DIM_OVERWORLD {
        return end; // no trees, flowers or grass off-world
    }
    let mut col = from;
    while col < end {
        let lx = col % CWU;
        let lz = col / CWU;
        let (h, bm) = unsafe { (GEN_H[lz * CWU + lx] as i32, GEN_BM[lz * CWU + lx]) };
        maybe_tree(blk, lx, lz, ox + lx as i32, oz + lz as i32, h, bm);
        maybe_decoration(blk, lx, lz, ox + lx as i32, oz + lz as i32, h);
        place_cane(blk, lx, lz, ox + lx as i32, oz + lz as i32, h);
        col += 1;
    }
    end
}

/// Pack scratch blocks `from..from+count` (cell units, multiples of 4096 so
/// the gen cursor is unchanged: CHU cells are one column) into slot `s`'s
/// run store. Returns the new cursor, or usize::MAX if the block arena had no
/// room for the chunk (see rle::BLK_SHORT).
fn pack_blocks(s: usize, from: usize, count: usize) -> usize {
    let from = if from % CHU != 0 || from > CHUNK_VOL {
        psx_rt::tty::println("pack_blocks: misaligned cursor, realigned");
        (from & !(CHU - 1)).min(CHUNK_VOL)
    } else {
        from
    };
    let end = (from + count).min(CHUNK_VOL);
    if !rle::pack_cols(s, from / CHU, end / CHU) {
        return usize::MAX;
    }
    end
}

/// Publish a fully generated + packed chunk and queue its own mesh.
///
/// Existing neighbours may retain solid boundary faces that were built while
/// this chunk was absent. Once the new solid neighbour appears those faces are
/// internal and cannot be seen; rebuilding four complete neighbours merely to
/// delete them doubled streaming demand. A later edit/LOD transition naturally
/// refreshes those ranges.
#[optimize(size)]
fn publish_chunk(s: usize, cx: i32, cz: i32) {
    unsafe {
        CHUNKS[s].loaded = true;
        CHUNKS[s].dirty = true;
        CHUNK_SRC_N[s] = 0;
        // Its circuits, now that a redstone tick finds them loaded. They used to
        // be registered as the edits were replayed, some frames earlier, and a
        // tick in between struck them off again: dust, buttons and repeaters you
        // walked up to were dead until something beside them changed.
        if GEN_CIRCUITS {
            GEN_CIRCUITS = false;
            let (dim, tcx) = true_cx(cx);
            crate::EDITS.for_chunk(dim, tcx, cz, |lx, ly, lz, b| {
                let b = crate::bstate::migrate(b);
                if crate::redstone::emits(crate::kind_of(b)) {
                    crate::redstone::note(cx * CW + lx as i32, ly as i32, cz * CW + lz as i32, b);
                }
            });
        }
    }
    torchlight::chunk_loaded(cx, cz);
}

/// The chunk being generated has circuits among its edits (`publish_chunk`).
static mut GEN_CIRCUITS: bool = false;

/// Stamp the player's block edits back onto a chunk that has just been
/// generated from the seed.
///
/// A chunk that leaves the 5x5 ring is thrown away, not stored, so coming back
/// re-derives it from noise -- and everything built there was gone. Walk far
/// enough that one side of a build leaves the ring, come back, and half of it
/// has reverted to terrain, which is exactly what an itch player reported
/// happening to their house. The edit store already existed for the memory
/// card; this makes it authoritative for streaming too.
///
/// Reads that chunk's edits only (edits.rs keeps them per chunk), not the whole
/// world's.
///
/// It runs on `GEN_SCRATCH`, the unpacked chunk, *before* it is packed. It used
/// to run on the packed slot after publishing, and `rset` per cell unpacks and
/// repacks the whole 128-block RLE column, so a chunk carrying a few thousand
/// edits spent up to 0.8 s in one `gen_tick` (measured: 9.6 s of a 111 s lab
/// run, every stall at the crater's edge as chunks re-streamed). One array
/// store per cell now, and the pack that follows builds the runs once.
///
/// Room at which the store starts reconciling a chunk's saved edits with the
/// terrain it just generated: it only buys room, so it waits while the store
/// has spare, and then runs on one chunk in four (see `replay_edits`).
const SYNC_ROOM: usize = 2048;

/// Called when generation reaches the pack phase, and by `finish_chunk` before
/// its whole-chunk pack.
fn replay_edits(cx: i32, cz: i32) {
    let (dim, tcx) = true_cx(cx);
    let (x0, z0) = (cx * CW, cz * CW);
    let blk: &mut [u8; CHUNK_VOL] = unsafe { &mut GEN_SCRATCH };
    unsafe {
        GEN_CIRCUITS = false;
        // Compare saved edits with the freshly generated chunk before applying
        // them: drop any that already match the terrain, and remember the base
        // block for the rest so editing it back can free the slot.
        //
        // That reconciliation shifts the record store once per record it drops
        // or splits, and a chunk of a dug-out mine can hold a few hundred
        // records: the frame that generated it spent seconds in the store
        // (measured at 125 M cycles on the mine demo). It only buys room, so it
        // runs when room is short -- and then on one chunk in four, so a nearly
        // full store cannot put the whole spike back -- and waits while the
        // store has room to spare.
        if crate::EDITS.room() < SYNC_ROOM && (cx ^ cz) & 3 == 0 {
            crate::EDITS.sync_chunk(dim, tcx, cz, |cell, b| {
                crate::bstate::migrate(b) != blk[cell as usize]
            });
        }
        crate::EDITS.for_chunk(dim, tcx, cz, |lx, ly, lz, b| {
            let b = crate::bstate::migrate(b);
            blk[lidx(lx, ly, lz)] = b;
            GEN_CIRCUITS |= crate::redstone::emits(crate::kind_of(b));
            if crate::kind_of(b) == crate::TORCH {
                crate::torch_note(x0 + lx as i32, ly as i32, z0 + lz as i32, dim);
            }
        });
    }
}

fn decorate_chunk(cx: i32, cz: i32) {
    let blk: &mut [u8; CHUNK_VOL] = unsafe { &mut GEN_SCRATCH };
    if dim_of(cx * CW) == DIM_OVERWORLD && !crate::mode::flat() {
        carve_caves(cx, cz);
        // Rooms are overworld terrain: a Sky Islands world is thin floating
        // columns, and a room there would hollow the island rather than sit in
        // stone.
        if crate::mode::alpha() && !crate::mode::sky() {
            carve_chambers(cx, cz);
        }
        scatter_ores(blk, cx, cz); // no overworld ores down there
        decorate_columns(cx, cz, 0, CHUNK_AREA);
    }
}

fn finish_chunk(s: usize, cx: i32, cz: i32) {
    decorate_chunk(cx, cz);
    replay_edits(cx, cz);
    if pack_blocks(s, 0, CHUNK_VOL) == usize::MAX {
        return; // no block RAM: stays unloaded (rle::BLK_SHORT counts it)
    }
    publish_chunk(s, cx, cz);
}

/// Synchronous full chunk gen (boot/init only). Streaming uses the amortized
/// recenter + gen_tick path so it never gens a whole chunk in one frame.
fn gen_chunk(s: usize, cx: i32, cz: i32) {
    unsafe {
        if MESH_S == s {
            abort_stream_mesh();
        }
        if MESH_SCRATCH_OWNER == s {
            MESH_SCRATCH_OWNER = usize::MAX;
        }
        // This slot may be recycled from a different chunk -- drop its stale faces.
        if CHUNKS[s].face_slot != NO_SLOT {
            POOL_OWNER[CHUNKS[s].face_slot as usize] = usize::MAX;
            CHUNKS[s].face_slot = NO_SLOT;
        }
        CHUNKS[s].cx = cx;
        CHUNKS[s].cz = cz;
    }
    gen_columns(cx * CW, cz * CW, 0, CHUNK_AREA);
    finish_chunk(s, cx, cz);
}

#[inline(never)]
fn set_dirty(cx: i32, cz: i32) {
    let s = slot(cx, cz);
    unsafe {
        if CHUNKS[s].loaded && CHUNKS[s].cx == cx && CHUNKS[s].cz == cz {
            CHUNKS[s].dirty = true;
            if EDIT_MESH_S == s {
                EDIT_PENDING_FULL = true; // the edit's commit would clear it
            }
        }
    }
}

// --- public block access ---

/// Is the chunk containing this column resident?
///
/// Collision needs to tell "there is nothing here" apart from "we have not
/// generated here yet". `get` answers AIR for both, which is why walking off the
/// edge of the loaded ring dropped you through the floor: the ground under your
/// feet had simply not been generated, read as AIR, and nothing stopped the
/// fall.
pub fn column_loaded(wx: i32, wz: i32) -> bool {
    let cx = floor_div(wx, CW);
    let cz = floor_div(wz, CW);
    let s = slot(cx, cz);
    unsafe { CHUNKS[s].loaded && CHUNKS[s].cx == cx && CHUNKS[s].cz == cz }
}

pub fn get(wx: i32, wy: i32, wz: i32) -> u8 {
    if wy < 0 || wy >= CH {
        return AIR;
    }
    let cx = floor_div(wx, CW);
    let cz = floor_div(wz, CW);
    let s = slot(cx, cz);
    unsafe {
        if CHUNKS[s].loaded && CHUNKS[s].cx == cx && CHUNKS[s].cz == cz {
            let lx = (wx - cx * CW) as usize;
            let lz = (wz - cz * CW) as usize;
            rget(s, lidx(lx, wy as usize, lz))
        } else {
            AIR
        }
    }
}

/// Grass/snow spreading: one pass over the loaded chunk slots takes about a
/// minute (25 * 32,768 / 114 = 7,186 sim ticks at 60 Hz). Every dirt cell is
/// visited once per pass and rolls 5/20 to become grass when any of its six
/// neighbours is grass, or snow when one is snow. Leaves decay on the same pass.
const GRASS_CELLS_PER_TICK: u32 = 114;
#[inline(always)]
fn grass_sweep() -> u32 {
    (chunks() * CHUNK_VOL) as u32
}
static mut GRASS_CURSOR: u32 = 0;

/// What bare soil turns into beside the cells around it: grass before snow, or AIR
/// for neither. One walk down each column: cell by cell, twice, it was 10% of
/// a frame among stacked farms.
#[inline(never)]
fn soil_turns(wx: i32, wy: i32, wz: i32) -> u8 {
    let mut to = AIR;
    let mut k = 0;
    while k < 9 {
        let grass = column_any(wx + k % 3 - 1, wz + k / 3 - 1, wy - 1, wy + 1, |b, _| {
            if b == SNOW {
                to = SNOW;
            }
            b == GRASS
        });
        if grass {
            return GRASS;
        }
        k += 1;
    }
    to
}

/// Does a leaf cell still belong to a tree? The trunk (WOOD) sits within two
/// blocks horizontally and a few cells below the canopy. A small scan only
/// runs on the rare decay roll, so it costs next to nothing.
#[inline(never)]
#[optimize(size)]
fn has_wood_nearby(wx: i32, wy: i32, wz: i32) -> bool {
    let mut dy = -5;
    while dy <= 1 {
        let mut dz = -2;
        while dz <= 2 {
            let mut dx = -2;
            while dx <= 2 {
                if get(wx + dx, wy + dy, wz + dz) == WOOD {
                    return true;
                }
                dx += 1;
            }
            dz += 1;
        }
        dy += 1;
    }
    false
}

/// Grass, snow and leaf decay: GRASS_CELLS_PER_TICK cells a tick, in sweep
/// order. A layer with nothing to act on is skipped whole (rle::grass_layer);
/// in the others rle::find_either finds the candidates (DIRT or LEAVES), and
/// each goes through `grass_cell` in the same order and with the same random
/// draws as a cell-by-cell loop. Buried dirt draws nothing and changes nothing.
#[inline(never)]
pub fn grass_tick() {
    unsafe {
        let mut left = GRASS_CELLS_PER_TICK as usize;
        while left > 0 {
            let pos = GRASS_CURSOR as usize;
            let s = pos / CHUNK_VOL;
            let idx = pos % CHUNK_VOL;
            // One layer at a time. grass_sweep() is whole layers, so a layer's
            // end never passes the wrap.
            let rest = CWU * CWU - idx % (CWU * CWU);
            let n = if left < rest { left } else { rest };
            let k = if CHUNKS[s].loaded && rle::grass_layer(s, idx / (CWU * CWU)) {
                rle::find_either(s, idx, n, DIRT, LEAVES)
            } else {
                n
            };
            let step = if k < n { k + 1 } else { n };
            let next = (pos + step) as u32;
            GRASS_CURSOR = if next >= grass_sweep() { 0 } else { next };
            left -= step;
            if k < n {
                grass_cell(s, idx + k);
            }
        }
    }
}

/// One DIRT or LEAVES cell of `grass_tick`.
#[inline(never)]
#[optimize(size)]
fn grass_cell(s: usize, idx: usize) {
    unsafe {
        let cur = rget(s, idx);
        let lx = (idx & 15) as i32;
        let lz = ((idx >> 4) & 15) as i32;
        let ly = (idx >> 8) as i32;
        let wx = CHUNKS[s].cx * CW + lx;
        let wz = CHUNKS[s].cz * CW + lz;
        if cur == LEAVES {
            // Leaves far from any trunk slowly decay once their tree is gone.
            // Never decide that from an unloaded chunk edge: its trunk is
            // there, just not resident, and decaying those leaves used to
            // fill the edit store with AIR edits as chunks streamed by.
            if crate::world_rand() % 20 == 0
                && column_loaded(wx - 2, wz - 2)
                && column_loaded(wx + 2, wz - 2)
                && column_loaded(wx - 2, wz + 2)
                && column_loaded(wx + 2, wz + 2)
                && !has_wood_nearby(wx, ly, wz)
            {
                if crate::record_edit(wx, ly, wz, AIR) {
                    set(wx, ly, wz, AIR);
                    // Decorating leaves drop a sapling 1 in 20 when they
                    // decay, like manually broken leaves (minecraft.wiki/w/Leaves).
                    if crate::world_rand() % 20 == 0 {
                        crate::give_drop(
                            wx * crate::BLOCK + crate::BLOCK / 2,
                            ly * crate::BLOCK + crate::BLOCK / 4,
                            wz * crate::BLOCK + crate::BLOCK / 2,
                            crate::SAPLING,
                            crate::world_rand(),
                        );
                    }
                }
            }
            return;
        }
        // Open ground only: buried dirt under solid blocks should not creep
        // through the terrain, but shade under leaves/overhangs is fine.
        let above = get(wx, ly + 1, wz);
        if above != AIR && !is_cross_plant(above) {
            return;
        }
        let to = soil_turns(wx, ly, wz);
        if to != AIR && crate::world_rand() % 20 < 5 {
            if crate::record_edit(wx, ly, wz, to) {
                set(wx, ly, wz, to);
            }
        }
    }
}

/// Is `hit` true for any block but AIR among the cells `y0..=y1` of one column?
/// It gets each block with its height, top down, off one walk of the column's
/// runs; cells `get` answers AIR for (outside 0..CH, chunk not loaded) are AIR.
#[inline(always)]
pub fn column_any(wx: i32, wz: i32, y0: i32, y1: i32, mut hit: impl FnMut(u8, i32) -> bool) -> bool {
    let (cx, cz) = (wx >> 4, wz >> 4);
    let s = slot(cx, cz);
    if !unsafe { CHUNKS[s].loaded && CHUNKS[s].cx == cx && CHUNKS[s].cz == cz } {
        return false;
    }
    let col = (wz & 15) as usize * CWU + (wx & 15) as usize;
    let mut p = rle::col_ptr(s, col);
    let floor = if y0 > 0 { y0 } else { 0 };
    let mut top = CH;
    while top > floor {
        // SAFETY: a resident column's runs add up to CH, so `top` reaches 0
        // before the walk leaves them.
        let (b, lo) = unsafe { (*p, top - *p.add(1) as i32) };
        if b != AIR && lo <= y1 {
            let mut y = if y1 < top - 1 { y1 } else { top - 1 };
            let end = if lo > floor { lo } else { floor };
            while y >= end {
                if hit(b, y) {
                    return true;
                }
                y -= 1;
            }
        }
        top = lo;
        p = if top == rle::CUT as i32 { rle::low_ptr(s, col) } else { unsafe { p.add(2) } };
    }
    false
}

/// `get` for the cells `wy0..wy0 + out.len()` of one column, walking the
/// column's runs once instead of once per cell.
pub fn get_span(wx: i32, wy0: i32, wz: i32, out: &mut [u8]) {
    let cx = floor_div(wx, CW);
    let cz = floor_div(wz, CW);
    let s = slot(cx, cz);
    if !unsafe { CHUNKS[s].loaded && CHUNKS[s].cx == cx && CHUNKS[s].cz == cz } {
        out.fill(AIR);
        return;
    }
    let col = (wz - cz * CW) as usize * CWU + (wx - cx * CW) as usize;
    rle::col_span(s, col, wy0, out);
}

#[inline(never)]
pub fn set(wx: i32, wy: i32, wz: i32, b: u8) {
    if wy < 0 || wy >= CH {
        return;
    }
    let cx = floor_div(wx, CW);
    let cz = floor_div(wz, CW);
    let s = slot(cx, cz);
    let (old, sky_changed) = unsafe {
        if !(CHUNKS[s].loaded && CHUNKS[s].cx == cx && CHUNKS[s].cz == cz) {
            return;
        }
        let lx = (wx - cx * CW) as usize;
        let lz = (wz - cz * CW) as usize;
        let i = lidx(lx, wy as usize, lz);
        let old = rget(s, i);
        // Does this edit move the column's skylight top? Find the current top
        // BEFORE the write (first sky-blocking cell from above, the same test
        // build_sky_column uses). The top rises if a blocking block lands
        // above it, and falls if the top block itself stops blocking. Light in
        // the whole column below then changes, which reaches planes far outside
        // the edit's local rebuild -- the commit uses this to queue a full
        // remesh behind the fast partial one.
        let col_top = rle::col_mesh_top(s, i % (CWU * CWU)) as i32;
        let old_blocks = BCLASS[old as usize] & CLS_MESH != 0;
        let new_blocks = BCLASS[b as usize] & CLS_MESH != 0;
        let sky_changed =
            (new_blocks && wy > col_top) || (old_blocks && !new_blocks && wy == col_top);
        rset(s, i, b);
        lod::touched(cx, cz);
        if MESH_SCRATCH_OWNER == s {
            MESH_SCRATCH[i] = b;
            col_masks_set(i, b);
            if b != AIR {
                MESH_YHI = MESH_YHI.max(wy as usize);
            }
        }
        if torchlight::active() {
            torchlight::block_changed(wx, wy, wz, old, b);
        }
        (old, sky_changed)
    };
    let lx = wx - cx * CW;
    let lz = wz - cz * CW;
    // A normal block break used to rebuild all ~198 mesh planes and cost about
    // 8.57M cycles (7.5 complete 30fps frame periods). Greedy merging never
    // crosses a plane, so only the planes touching the edited cell can change
    // topology or AO. Rebuild those and copy every unaffected plane from the
    // committed mesh; collision updates immediately and the mesh swaps in
    // atomically after its bounded rebuild.
    queue_mesh_edit(
        s,
        lx as usize,
        wy as usize,
        lz as usize,
        old,
        b,
        sky_changed,
    );
    if lx == 0 {
        set_dirty(cx - 1, cz);
    }
    if lx == CW - 1 {
        set_dirty(cx + 1, cz);
    }
    if lz == 0 {
        set_dirty(cx, cz - 1);
    }
    if lz == CW - 1 {
        set_dirty(cx, cz + 1);
    }
    // Only a torch's light crosses a chunk border (lava, fire and lumistone light their own chunk).
    if crate::kind_of(old) == TORCH || crate::kind_of(b) == TORCH {
        light_dirty_neighbours(cx, cz, lx, lz);
    }
}

/// A torch came or went at chunk-local (lx, lz): remesh each neighbouring chunk its light reaches
/// into (the edited chunk itself is remeshed by the edit).
#[inline(never)]
fn light_dirty_neighbours(cx: i32, cz: i32, lx: i32, lz: i32) {
    let reach = light::TORCH_REACH[light::TIERS - 1];
    // The chunks on each axis the reach crosses into: below 0, none, above 15.
    let (x0, x1) = (-((lx < reach) as i32), (lx > CW - 1 - reach) as i32);
    let (z0, z1) = (-((lz < reach) as i32), (lz > CW - 1 - reach) as i32);
    let mut dz = z0;
    while dz <= z1 {
        let mut dx = x0;
        while dx <= x1 {
            if (dx != 0 || dz != 0)
                && light::reaches_chunk(lx - dx * CW, lz - dz * CW, &light::TORCH_REACH)
            {
                set_dirty(cx + dx, cz + dz);
            }
            dx += 1;
        }
        dz += 1;
    }
}

// ---- Explosions ----------------------------------------------------------------
//
// Java's explosion (minecraft.wiki/w/Explosion), rules in blast.rs: 1,352 rays
// from the centre, each with a strength that blast resistance and distance wear
// down, every block a ray still has strength in breaks. A blast is a job, worked
// a little each frame so it is never a hitch: a queue of up to BLAST_Q centres,
// one worked at a time. The job copies the blocks around its centre (a
// snapshot, so every ray reads the world as it stood when the blast began, as
// Java's do), casts rays into a bit set of the cells to break, then breaks them a
// column at a time, each as far as the frame has spare time (slack.rs), then
// marks the chunks dirty so the remesh streams in. TNT the blast reaches is primed with Java's
// 10 to 29 game tick fuse instead of vanishing.
const BLAST_Q: usize = 8;
/// Rays cast between looks at the clock (about 12,000 cycles).
const BLAST_RAY_BATCH: u32 = 8;
/// Snapshot columns read between looks at the clock.
const BLAST_SNAP_BATCH: usize = 24;
/// Sim ticks the last step waits for a player-edit mesh to commit.
const BLAST_APPLY_WAIT: u16 = 120;

#[derive(Copy, Clone)]
struct BlastJob {
    cx: i32, // the centre's cell
    cy: i32,
    cz: i32,
    fx: i32, // where it sits in that cell, Q16 a block
    fy: i32,
    fz: i32,
    power: i32,
    seed: u32,
    /// Within the player's render range: the crater is on screen soon, so its
    /// work is urgent (slack.rs).
    near: bool,
}

const NO_BLAST: BlastJob = BlastJob {
    cx: 0,
    cy: 0,
    cz: 0,
    fx: 0,
    fy: 0,
    fz: 0,
    power: 0,
    seed: 0,
    near: false,
};
static mut BQ: [BlastJob; BLAST_Q] = [NO_BLAST; BLAST_Q];
static mut BQ_HEAD: usize = 0;
static mut BQ_LEN: usize = 0;
static mut BJ: BlastJob = NO_BLAST;
static mut BJ_LIVE: bool = false;
/// Completed block blast jobs in this world, including jobs with no breakable
/// cells. Reset with the queue on load or dimension travel.
static mut BLAST_DONE: u32 = 0;
/// The next column of the snapshot to read, 0..SIDE^2.
static mut BJ_SNAP: usize = 0;
/// The next grid point to cast a ray from, 0..GRID_POINTS.
static mut BJ_K: u32 = 0;
/// The next cube column to break, 0..SIDE^2.
static mut BJ_COL: usize = 0;
static mut BJ_WAIT: u16 = 0;
/// The cells either side of the centre this blast can reach (blast::reach_of),
/// the most steps one of its rays takes, and the heights at which anything but
/// air stands within that reach (blast::column_layers, ORed over the snapshot).
/// A ray that stays in heights of air only marks nothing and is not walked.
static mut BJ_RC: i32 = 0;
static mut BJ_STEPS: i32 = 0;
static mut BJ_LAYERS: u32 = 0;
/// Cells broken so far (the hash that picks which drop), and the box of
/// columns touched, for the remesh.
static mut BJ_N: u32 = 0;
static mut BJ_LO: (i32, i32) = (0, 0);
static mut BJ_HI: (i32, i32) = (0, 0);
static mut BJ_LOG: bool = false;
/// The finished crater's holes have been logged (once a blast).
static mut BJ_LOGGED: bool = false;
/// Runs a crater's hole log collects before merging them into the edit store
/// in one pass (see `Edits::record_runs`), 128 x 8 B. Runs span the columns a
/// blast broke alike, so a crate-sized crater logs tens of them, not hundreds,
/// and a big one a few dozen to a few hundred. A batch spanning home chunks is
/// still in store key order (the log walks them the way the store sorts), so a
/// pass no longer stops at a chunk border -- and since each pass re-writes the
/// store's tail, fewer passes is most of what a blast into a big world pays.
const BLAST_LOG_RUNS: usize = 128;
/// Which of a flush's runs touch a record already in the store (see
/// `edits::Edits::runs_overlap_flags`).
static mut BJ_OV: [bool; BLAST_LOG_RUNS] = [false; BLAST_LOG_RUNS];
static mut BJ_RUNS: [crate::edits::Run; BLAST_LOG_RUNS] = [crate::edits::Run {
    x: 0,
    z: 0,
    y0: 0,
    y1: 0,
    dz: 0,
}; BLAST_LOG_RUNS];
/// Cells blasts have broken, cumulative (the TNT lab's words).
#[cfg(feature = "fire-lab")]
static mut LAB_BROKEN: u32 = 0;
static mut BCUBE: crate::blast::Cube = crate::blast::Cube::new();
/// The blocks around the centre, as they were when the blast began: a ray
/// reads this, a byte a cell, not the world, which costs a run walk a block.
static mut BSNAP: [u8; crate::blast::CELLS] = [AIR; crate::blast::CELLS];
/// Blast resistance in hundredths by block id, NO_BLOCK for air, built once.
static mut BRES: [i32; 256] = [0; 256];
static mut BRES_READY: bool = false;
/// Stands for the cells below the world's floor in the snapshot: nothing
/// breaks them.
const SNAP_FLOOR: u8 = 255;

/// Queue a blast of `power` at a point in world units. False when the queue is
/// full (a chain reaction deeper than eight pending blasts).
pub fn explode(x: i32, y: i32, z: i32, power: i32, seed: u32) -> bool {
    if power <= 0 || power > crate::blast::MAX_POWER {
        return false;
    }
    unsafe {
        if BQ_LEN >= BLAST_Q {
            return false;
        }
        let (cx, cy, cz) = (
            floor_div(x, BLOCK),
            floor_div(y, BLOCK),
            floor_div(z, BLOCK),
        );
        // 64 world units to the block: Q16 is 1,024 a unit.
        let i = (BQ_HEAD + BQ_LEN) % BLAST_Q;
        BQ[i] = BlastJob {
            cx,
            cy,
            cz,
            fx: (x - cx * BLOCK) << 10,
            fy: (y - cy * BLOCK) << 10,
            fz: (z - cz * BLOCK) << 10,
            power,
            seed,
            near: if crate::duo::ON {
                duo_wanted(floor_div(cx, CW), floor_div(cz, CW))
            } else {
                (floor_div(cx, CW) - PLAYER_CX)
                    .abs()
                    .max((floor_div(cz, CW) - PLAYER_CZ).abs())
                    <= far::ring()
            },
        };
        BQ_LEN += 1;
    }
    true
}

/// Drop every queued blast (a new world, a load, a teleport).
pub fn blast_reset() {
    unsafe {
        BQ_HEAD = 0;
        BQ_LEN = 0;
        BJ_LIVE = false;
        BLAST_DONE = 0;
        BLAST_REMESH = Slots::NONE;
        BLAST_REMESH_AGE = 0;
        RUN_LEN = 0;
        RUN_LAST = 0;
        BURST_TICK = 0;
    }
}

/// Build the resistance table, the first time.
fn blast_res_table() {
    unsafe {
        if BRES_READY {
            return;
        }
        let mut b = 0;
        while b < 256 {
            BRES[b] = if b == AIR as usize {
                crate::blast::NO_BLOCK
            } else if b == SNAP_FLOOR as usize {
                1_000_000
            } else {
                crate::blast_resistance100(b as u8)
            };
            b += 1;
        }
        BRES_READY = true;
    }
}

/// Copy the next `count` columns of the blocks around the centre into BSNAP,
/// a column run walk each (529 of them in all, the ones inside the blast's
/// reach: no ray goes farther, so the rest are never read).
#[inline(never)]
#[optimize(size)]
fn blast_snapshot(job: &BlastJob, count: usize) {
    unsafe {
        let r = crate::blast::REACH_CELLS;
        let side = crate::blast::SIDE;
        let snap = &mut *(&raw mut BSNAP);
        let end = (BJ_SNAP + count).min(side * side);
        while BJ_SNAP < end {
            let col = BJ_SNAP;
            BJ_SNAP += 1;
            let (dz, dx) = ((col / side) as i32 - r, (col % side) as i32 - r);
            if dz.abs() > BJ_RC || dx.abs() > BJ_RC {
                continue;
            }
            let base = col * side;
            get_span(
                job.cx + dx,
                job.cy - r,
                job.cz + dz,
                &mut snap[base..base + side],
            );
            // Below the world's floor nothing breaks.
            let mut dy = -r;
            while dy < 1 - job.cy && dy <= r {
                snap[base + (dy + r) as usize] = SNAP_FLOOR;
                dy += 1;
            }
            BJ_LAYERS |= crate::blast::column_layers(&snap[base..base + side]);
        }
    }
}

/// One sim tick of the blast job: as much of it as the frame has time for
/// (slack.rs; the first unit of a frame always runs). A job is a snapshot of
/// the blocks around its centre, the rays, then breaking the cells they
/// reached a column at a time. A phase that finishes with time left hands over
/// to the next in the same call, and so does a finished blast to the next
/// queued one. Call it on the first tick of a frame; a catch-up frame's other
/// ticks have nothing to add.
#[inline(never)]
#[optimize(size)]
pub fn blast_tick() {
    unsafe {
        loop {
            if !BJ_LIVE {
                if BQ_LEN == 0 {
                    return;
                }
                BJ = BQ[BQ_HEAD];
                BQ_HEAD = (BQ_HEAD + 1) % BLAST_Q;
                BQ_LEN -= 1;
                BJ_LIVE = true;
                BJ_SNAP = 0;
                BJ_K = 0;
                BJ_COL = 0;
                BJ_WAIT = 0;
                BJ_N = 0;
                BJ_RC = crate::blast::reach_of(BJ.power);
                BJ_STEPS = crate::blast::max_steps(BJ.power);
                BJ_LAYERS = 0;
                BJ_LO = (i32::MAX, i32::MAX);
                BJ_HI = (i32::MIN, i32::MIN);
                BJ_LOG = false;
                BJ_LOGGED = false;
                (*(&raw mut BCUBE)).clear();
                blast_res_table();
            }
            let job = BJ;
            let side = crate::blast::SIDE;
            if BJ_SNAP < side * side {
                crate::telemetry::stage_begin(37);
                while BJ_SNAP < side * side && crate::slack::room() {
                    blast_snapshot(&job, BLAST_SNAP_BATCH);
                }
                crate::telemetry::stage_end(37);
                if BJ_SNAP < side * side {
                    return;
                }
            }
            if BJ_K < crate::blast::GRID_POINTS {
                let mut scene = crate::blast::Scene {
                    snap: &*(&raw const BSNAP),
                    res: &*(&raw const BRES),
                    cube: &mut *(&raw mut BCUBE),
                };
                crate::telemetry::stage_begin(36);
                while BJ_K < crate::blast::GRID_POINTS && crate::slack::room() {
                    let mut cast = 0;
                    while BJ_K < crate::blast::GRID_POINTS && cast < BLAST_RAY_BATCH {
                        let k = BJ_K;
                        let d = crate::blast::ray_dir(k);
                        BJ_K = crate::blast::next_ray(k + 1);
                        if crate::blast::band_is_air(BJ_LAYERS, job.fy, d.1, BJ_STEPS) {
                            continue;
                        }
                        cast += 1;
                        crate::blast::trace(
                            &mut scene,
                            (job.fx, job.fy, job.fz),
                            d,
                            crate::blast::ray_power(job.power, job.seed, k),
                        );
                    }
                }
                crate::telemetry::stage_end(36);
                if BJ_K < crate::blast::GRID_POINTS {
                    return;
                }
                // Log the holes only if all of them fit with room to spare: a
                // partly logged crater would come back half filled on a
                // reload, and a full log loses the player's own building.
                BJ_LOG = crate::edit_room() >= (*(&raw const BCUBE)).count() as usize + 128;
                if !BJ_LOG {
                    crate::edit_full_toast();
                }
            }
            crate::telemetry::stage_begin(38);
            let more = blast_break(&job);
            crate::telemetry::stage_end(38);
            if more {
                return;
            }
            // Every column is broken: log the holes as runs, in one pass over
            // the store (blast_column noted each cell's side effects as it
            // went). Demo recording/playback have deterministic streaming.
            if BJ_LOG && !BJ_LOGGED {
                BJ_LOGGED = true;
                blast_log(&job);
            }
            // Every column is broken. A player-edit mesh in flight snapshots its
            // chunk and would clear the dirty flag we set, so wait for it
            // (briefly) before marking the chunks. Demo recording/playback have
            // deterministic streaming, so finish on the same frame in both.
            if !crate::demo_run::input_semantic()
                && edit_backlog()
                && BJ_WAIT < BLAST_APPLY_WAIT
            {
                BJ_WAIT += 1;
                return;
            }
            blast_finish();
            BLAST_DONE = BLAST_DONE.wrapping_add(1);
            // A run of blasts: each within RUN_GAP ticks of the last.
            let now = crate::SIM_TICK;
            if now.wrapping_sub(RUN_LAST) > RUN_GAP {
                RUN_LEN = 0;
            }
            RUN_LEN = RUN_LEN.saturating_add(1);
            RUN_LAST = now;
            BJ_LIVE = false;
            // The next queued blast goes on in this frame if it has time left.
            if BQ_LEN == 0 || !crate::slack::room() {
                return;
            }
        }
    }
}

/// Records of a crater's log the join pass takes a frame: one, because a merge
/// probes the store's neighbourhood of a record (and re-inserts the union,
/// shifting the tail), so one is already tens of thousands of cycles. A crater
/// of a few dozen boxes is joined within a second, and the frame stays flat.
const EDIT_MERGE_PER_TICK: usize = 1;

/// Join the boxes a crater log left unjoined (see `edits::Edits::merge_pending`),
/// a couple of records a frame.
pub fn edit_merge_tick() {
    crate::edit_merge_pending(EDIT_MERGE_PER_TICK);
}

/// Blasts finished in the current run (each within `RUN_GAP` sim ticks, 3 s, of
/// the one before), and when the last one finished.
static mut RUN_LEN: u32 = 0;
static mut RUN_LAST: u32 = 0;
const RUN_GAP: u32 = 180;
/// A run this long is a chain: its craters are worth meshing quickly once the
/// last blast is done (slack.rs counts the chunks waiting as backlog).
const CHAIN_RUN: u32 = 4;

/// Chunks of a chain's craters the player can see that wait for their mesh;
/// 0 when the blasts were not a chain.
pub fn chain_remesh_waiting() -> u32 {
    unsafe {
        if RUN_LEN >= CHAIN_RUN && crate::SIM_TICK.wrapping_sub(RUN_LAST) <= RUN_GAP {
            blast_remesh_view().0.iter().map(|w| w.count_ones()).sum::<u32>()
        } else {
            0
        }
    }
}

/// A blast near the player is queued or being worked, or its chunks have not
/// been meshed yet: the frame spends its urgent share on it (slack.rs).
pub fn blast_busy() -> bool {
    unsafe {
        if blast_remesh_urgent(true) || (BJ_LIVE && BJ.near) {
            return true;
        }
        let mut i = 0;
        while i < BQ_LEN {
            if BQ[(BQ_HEAD + i) % BLAST_Q].near {
                return true;
            }
            i += 1;
        }
        false
    }
}

/// Break the next few columns of the cube. Fluids beside a hole are woken, TNT
/// is primed, containers lose their contents, a quarter of the blocks (1 /
/// power) drop themselves, and the holes are logged as edits. A column is
/// written once, whatever it loses (`rset_mask`), where a cell at a time cost
/// two to eight million cycles a blast. True while columns remain.
fn blast_break(job: &BlastJob) -> bool {
    let cube = unsafe { &*(&raw const BCUBE) };
    let r = crate::blast::REACH_CELLS;
    let side = crate::blast::SIDE;
    unsafe {
        while BJ_COL < side * side {
            let col = BJ_COL;
            let mask = cube.column_mask(col);
            if mask != 0 {
                if !crate::slack::room() {
                    break;
                }
                let (dz, dx) = ((col / side) as i32 - r, (col % side) as i32 - r);
                blast_column(job, job.cx + dx, job.cz + dz, mask);
            }
            BJ_COL += 1;
        }
        BJ_COL < side * side
    }
}

/// Forget a cube cell the break pass left standing, so the cube a finished
/// crater logs holds only the cells that changed (see `blast::Cube::unset`).
#[inline]
fn cube_unset(job: &BlastJob, x: i32, y: i32, z: i32) {
    unsafe {
        (*(&raw mut BCUBE)).unset(x - job.cx, y - job.cy, z - job.cz);
    }
}

/// Break the cells of one column named by `mask` (bit k is height cy - 11 +
/// k).
fn blast_column(job: &BlastJob, x: i32, z: i32, mask: u32) {
    let r = crate::blast::REACH_CELLS;
    let y0 = job.cy - r;
    let mut col = [AIR; crate::blast::SIDE];
    get_span(x, y0, z, &mut col);
    let mut clear = 0u32;
    let mut m = mask;
    while m != 0 {
        let k = m.trailing_zeros() as usize;
        m &= m - 1;
        let y = y0 + k as i32;
        if y < 1 || y >= CH {
            cube_unset(job, x, y, z);
            continue;
        }
        let b = col[k];
        if b == AIR {
            cube_unset(job, x, y, z);
            continue;
        }
        let n = unsafe { BJ_N + 1 };
        if b == crate::TNT
            && !crate::tnt::spawn(
                x,
                y,
                z,
                crate::units::java_ticks(crate::blast::chain_fuse_ticks(job.seed, n)),
            )
        {
            // Keep this TNT block in the world. Holding this blast job here
            // would deadlock a full blast queue and full TNT pool: neither
            // could drain while this column waited for a slot.
            cube_unset(job, x, y, z);
            continue;
        }
        unsafe { BJ_N = n };
        clear |= 1 << k;
        if unsafe { BJ_LOG } {
            // The record itself is logged once, for the whole crater, by
            // `blast_log` after the last column: a cell at a time shifted the
            // store once a cell, which a chain in a built-up world felt as a
            // freeze. Only the bookkeeping each broken block needs happens here.
            crate::edit_side_effects(x, y, z, AIR);
        }
        if b == crate::TNT {
            // The blast lights TNT instead of breaking it, with a short fuse.
            continue;
        }
        if b == crate::CHEST {
            crate::chest_remove(x, y, z);
        } else if b == crate::FURNACE {
            crate::furn_remove(x, y, z);
        }
        if crate::blast::drops(job.seed, n, job.power) {
            crate::spawn_drop(
                x * BLOCK + BLOCK / 2,
                y * BLOCK + BLOCK / 4,
                z * BLOCK + BLOCK / 2,
                b,
                job.seed ^ n,
            );
        }
        // Water or lava beside the hole runs in. The cells above and below
        // are in the column read; the four sides are looked up only for a
        // hole that touches a fluid at all (a cheap test first).
        let fluid_above_below =
            (k > 0 && is_fluid(col[k - 1])) || (k + 1 < crate::blast::SIDE && is_fluid(col[k + 1]));
        if is_fluid(b)
            || fluid_above_below
            || is_fluid(get(x + 1, y, z))
            || is_fluid(get(x - 1, y, z))
            || is_fluid(get(x, y, z + 1))
            || is_fluid(get(x, y, z - 1))
        {
            wake_fluid(x, y, z);
        }
    }
    if clear == 0 {
        return;
    }
    #[cfg(feature = "fire-lab")]
    unsafe {
        LAB_BROKEN += clear.count_ones();
    }
    // Chunk-local column and the height mask (the chunk is the world's full
    // height, so a cell's height is its y).
    let (cx, cz) = (floor_div(x, CW), floor_div(z, CW));
    let s = slot(cx, cz);
    unsafe {
        if !(CHUNKS[s].loaded && CHUNKS[s].cx == cx && CHUNKS[s].cz == cz) {
            return;
        }
        let (lx, lz) = ((x - cx * CW) as usize, (z - cz * CW) as usize);
        // The scratch keeps up when it holds this chunk's blocks. A mesh in
        // flight for another chunk is decoding into it (or already holds that
        // chunk), so it is left alone.
        if rle::rset_mask(s, lz * CWU + lx, y0, clear, AIR)
            && MESH_SCRATCH_OWNER == s
            && (MESH_S == usize::MAX || MESH_S == s)
        {
            let mut mm = clear;
            while mm != 0 {
                let y = y0 + mm.trailing_zeros() as i32;
                mm &= mm - 1;
                if y < 0 || y >= CH {
                    continue;
                }
                let i = lidx(lx, y as usize, lz);
                MESH_SCRATCH[i] = AIR;
                col_masks_set(i, AIR);
            }
        }
        BJ_LO = (BJ_LO.0.min(x), BJ_LO.1.min(z));
        BJ_HI = (BJ_HI.0.max(x), BJ_HI.1.max(z));
        if torchlight::active() {
            let (lo, hi) = (clear.trailing_zeros() as i32, 31 - clear.leading_zeros() as i32);
            torchlight::column_changed(x, z, y0 + lo, y0 + hi);
        }
    }
}

/// Log a finished crater's holes: one vertical run a column stretch, walked in
/// the edit store's order (home chunk, then x, then z, then y0), so a batch
/// merges into the store in one pass instead of one shift a cell
/// (`Edits::record_runs`). A batch the store will not take that way (a run
/// touching a record already there, or no room) is applied a cell at a time,
/// exactly as the break pass used to.
#[optimize(size)] // one pass over a crate-sized cube, not a gameplay path
fn blast_log(job: &BlastJob) {
    let r = crate::blast::REACH_CELLS;
    let side = crate::blast::SIDE as i32;
    let dim = dim_of(job.cx);
    let (lo_x, hi_x) = (job.cx - r, job.cx + r);
    let (lo_z, hi_z) = (job.cz - r, job.cz + r);
    let out = unsafe {
        core::slice::from_raw_parts_mut(
            &raw mut BJ_RUNS as *mut crate::edits::Run,
            BLAST_LOG_RUNS,
        )
    };
    let mut n = 0usize;
    let mut hcx = lo_x >> 4;
    let hcx1 = hi_x >> 4;
    while hcx <= hcx1 {
        let mut hcz = lo_z >> 4;
        let hcz1 = hi_z >> 4;
        while hcz <= hcz1 {
            let mut x = (hcx << 4).max(lo_x);
            let x1 = ((hcx << 4) | 15).min(hi_x);
            let z_lo = (hcz << 4).max(lo_z);
            let z_hi = ((hcz << 4) | 15).min(hi_z);
            while x <= x1 {
                // The rows already logged for each column of this chunk slice:
                // a stretch of rows a neighbouring column also lost was emitted
                // as one run spanning both, so it is not emitted again here.
                let mut claimed = [0u32; 16];
                let mut z = z_lo;
                while z <= z_hi {
                    let col = ((z - job.cz + r) * side + (x - job.cx + r)) as usize;
                    let mut mask = unsafe { (*(&raw const BCUBE)).column_mask(col) }
                        & !claimed[(z - z_lo) as usize];
                    while mask != 0 {
                        let k0 = mask.trailing_zeros();
                        let mut k1 = k0;
                        while k1 < 31 && (mask >> (k1 + 1)) & 1 != 0 {
                            k1 += 1;
                        }
                        let len = k1 - k0 + 1;
                        let band = (u32::MAX >> (32 - len)) << k0;
                        mask &= !band;
                        // Extend along z while the next column lost the same
                        // rows: the holes are one box, not a run a column.
                        let mut ze = z;
                        while ze < z_hi {
                            let next = ((ze + 1 - job.cz + r) * side + (x - job.cx + r)) as usize;
                            if unsafe { (*(&raw const BCUBE)).column_mask(next) } & band != band {
                                break;
                            }
                            ze += 1;
                        }
                        let mut zc = z;
                        while zc <= ze {
                            claimed[(zc - z_lo) as usize] |= band;
                            zc += 1;
                        }
                        // The rows this stretch covers; below the floor and
                        // above the sky nothing breaks (blast_column skips
                        // them), so they are not holes to log.
                        let mut y0 = job.cy - r + k0 as i32;
                        let mut y1 = job.cy - r + k1 as i32;
                        if y1 >= 1 && y0 < CH {
                            y0 = y0.max(1);
                            y1 = y1.min(CH - 1);
                            out[n] = crate::edits::Run {
                                x: (x - off(dim)) as i16,
                                z: z as i16,
                                y0: y0 as u8,
                                y1: y1 as u8,
                                dz: (ze - z) as u8,
                            };
                            n += 1;
                            if n == BLAST_LOG_RUNS {
                                blast_log_flush(dim, &out[..n]);
                                n = 0;
                            }
                        }
                    }
                    z += 1;
                }
                x += 1;
            }
            // A new home chunk: flush, so a batch never spans two (and the
            // next batch's keys all sort after this one's).
            if n > 0 {
                blast_log_flush(dim, &out[..n]);
                n = 0;
            }
            hcz += 1;
        }
        hcx += 1;
    }
}

/// One batch of a crater's runs: landed in the store in one pass, or applied a
/// cell at a time when the store cannot take the batch whole.
///
/// A run that crosses a record already in the store has to split it, and the
/// store cannot do that in a batch. That one run used to send the whole batch
/// down `record`'s cell-at-a-time path, which shifts the record array once per
/// cell: a crater into a wall standing beside a dug-out tunnel spent seconds of
/// the frame in the store for the sake of a handful of cells. The batch is now
/// split, and only the crossing runs take the slow path. The cube holds only the
/// cells the blast changed (`blast::Cube::unset`), so a crossing run means a
/// record that disagrees with the terrain -- rare, where holes the player dug
/// used to be common.
#[inline(never)]
#[optimize(size)]
fn blast_log_flush(dim: u8, runs: &[crate::edits::Run]) {
    // A batch has to be in store key order, so the crossing runs split it into
    // stretches of clean runs instead of being sorted out. Which runs cross, in
    // one pass: ask per run and each pays for a walk of the chunks a stored box
    // could reach it from.
    let ov = unsafe { &mut *(&raw mut BJ_OV) };
    let ov = &mut ov[..runs.len()];
    crate::edit_runs_overlap_flags(dim, runs, ov);
    let mut i = 0usize;
    while i < runs.len() {
        if ov[i] {
            blast_log_cells(dim, &runs[i..i + 1]);
            i += 1;
            continue;
        }
        let start = i;
        i += 1;
        while i < runs.len() && !ov[i] {
            i += 1;
        }
        let ok = crate::edit_log_runs(dim, &runs[start..i]);
        if !ok {
            // No room after all: this stretch has to go in a cell at a time.
            blast_log_cells(dim, &runs[start..i]);
        }
    }
}

/// Log runs a cell at a time, as `Edits::record` wants them (each cell may
/// split the record it lands in).
#[inline(never)]
#[optimize(size)]
fn blast_log_cells(dim: u8, runs: &[crate::edits::Run]) {
    let mut i = 0;
    while i < runs.len() {
        let r = runs[i];
        let mut z = r.z as i32;
        while z <= r.z as i32 + r.dz as i32 {
            let mut y = r.y0 as i32;
            while y <= r.y1 as i32 {
                crate::edit_log_cell_plain(r.x as i32 + off(dim), y, z, AIR);
                y += 1;
            }
            z += 1;
        }
        i += 1;
    }
}

/// The chunks a blast has marked for a remesh and not yet seen meshed, a bit
/// per chunk slot. The remesh of these is what the player is waiting to see.
static mut BLAST_REMESH: Slots = Slots::NONE;

/// Frames the marked chunks have waited (a chunk that cannot be meshed must
/// not hold the urgent share for good).
static mut BLAST_REMESH_AGE: u16 = 0;
/// The frames after which unmeshed chunks stop being urgent: 10 s at 30 fps.
const BLAST_REMESH_GIVE_UP: u16 = 300;
/// The camera, for the chunks of a crater the player can see.
static mut VIEW: (i32, i32, i32, i32) = (0, 0, 0, 4096);
/// While a mesh burst runs, the only chunks it may claim (a bit per slot).
static mut CLAIM_ONLY: Slots = Slots::NONE;

/// Note where the camera is and which way it faces (world units, Q12 sine and
/// cosine of the yaw), once a frame before the streaming.
pub fn set_view(x: i32, z: i32, sy: i32, cy: i32) {
    unsafe { VIEW = (x, z, sy, cy) };
    if crate::duo::ON {
        unsafe { LOOKS[crate::duo::seat()] = (sy, cy) };
    }
}

/// Could any of chunk (cx, cz) be on screen? The test the renderer applies to
/// a chunk before it walks its faces: in front of the camera or within a chunk
/// behind it, inside the draw distance, and not wholly past the side of the
/// view cone.
fn chunk_in_view(cx: i32, cz: i32) -> bool {
    let (vx, vz, sy, cy) = unsafe { VIEW };
    let chunk_r = 12 * BLOCK;
    let dx = (cx * CW + CW / 2) * BLOCK - vx;
    let dz = (cz * CW + CW / 2) * BLOCK - vz;
    let zc = (dx * sy + dz * cy) >> 12;
    let xc = (dx * cy - dz * sy) >> 12;
    zc >= -chunk_r
        && zc - chunk_r <= far::z()
        && (zc <= 0 || (xc.abs() - chunk_r) <= zc * crate::proj_cx() as i32 / crate::PROJ_H)
}

/// The marked chunks the player can see and that still wait for a new mesh,
/// a bit per slot. Drops the marks of chunks that are meshed, or outside the
/// render range (they mesh when they return).
fn blast_remesh_view() -> Slots {
    let mut seen = Slots::NONE;
    unsafe {
        let mut bits = BLAST_REMESH;
        while let Some(s) = bits.pop() {
            if !(CHUNKS[s].loaded && in_render_range(s) && (CHUNKS[s].dirty || MESH_S == s)) {
                BLAST_REMESH.drop(s);
            } else if chunk_in_view(CHUNKS[s].cx, CHUNKS[s].cz) {
                seen.put(s);
            }
        }
    }
    seen
}

/// Does a crater the player can see wait for its mesh? `frame` counts the
/// look as a frame's, so that a chunk which cannot be meshed stops being
/// urgent after a while.
pub fn blast_remesh_urgent(frame: bool) -> bool {
    unsafe {
        if blast_remesh_view().none() {
            BLAST_REMESH_AGE = 0;
            return false;
        }
        if frame {
            BLAST_REMESH_AGE += 1;
            if BLAST_REMESH_AGE > BLAST_REMESH_GIVE_UP {
                BLAST_REMESH = Slots::NONE;
                BLAST_REMESH_AGE = 0;
                return false;
            }
        }
        true
    }
}

/// The burst may claim only the craters in view; the rest of the marked
/// chunks mesh at the ordinary pace.
pub fn blast_remesh_begin() {
    unsafe { CLAIM_ONLY = blast_remesh_view() };
}

pub fn blast_remesh_end() {
    unsafe { CLAIM_ONLY = Slots::NONE };
}

/// The sim tick the last mesh burst began.
static mut BURST_TICK: u32 = 0;
/// How long a chain of blasts waits between mesh bursts, sim ticks (1 s): each
/// blast of a cluster dirties the same few chunks, and meshing them after
/// every one costs more than the blasts do.
const BURST_HOLD: u32 = 60;

/// May the marked chunks be meshed in a burst now? Yes when no blast is left
/// to work (its craters are all there is to show), and otherwise once a
/// second so a long chain shows its craters growing.
pub fn blast_remesh_due() -> bool {
    unsafe {
        let now = crate::SIM_TICK;
        if (!BJ_LIVE && BQ_LEN == 0 && crate::tnt::pending_count() == 0)
            || now.wrapping_sub(BURST_TICK) >= BURST_HOLD
        {
            BURST_TICK = now;
            return true;
        }
        false
    }
}

/// The last step of a blast: mark the chunks around the broken columns for a
/// remesh, which streams in over the next frames.
fn blast_finish() {
    unsafe {
        if BJ_LO.0 != i32::MAX {
            remesh_soon((BJ_LO.0 - 1, BJ_LO.1 - 1), (BJ_HI.0 + 1, BJ_HI.1 + 1));
        }
    }
}

/// Mesh the chunks between two columns over the next frames, the ones in view first.
fn remesh_soon(lo: (i32, i32), hi: (i32, i32)) {
    unsafe {
        // A chunk's mesh reads one cell into its neighbours (faces and AO), so
        // the chunks around the broken columns' box, one cell out, are redone.
        let (c0x, c1x) = (floor_div(lo.0, CW), floor_div(hi.0, CW));
        let (c0z, c1z) = (floor_div(lo.1, CW), floor_div(hi.1, CW));
        // A mesh in flight for one of these chunks is stale: start it over. One
        // for any other chunk goes on (a chain of blasts would otherwise
        // restart the mesh at every blast and never finish one).
        if MESH_S != usize::MAX {
            let (mx, mz) = (CHUNKS[MESH_S].cx, CHUNKS[MESH_S].cz);
            if mx >= c0x && mx <= c1x && mz >= c0z && mz <= c1z {
                abort_stream_mesh();
            }
        }
        let mut cz = c0z;
        while cz <= c1z {
            let mut cx = c0x;
            while cx <= c1x {
                set_dirty(cx, cz);
                let s = slot(cx, cz);
                if CHUNKS[s].loaded && CHUNKS[s].cx == cx && CHUNKS[s].cz == cz {
                    BLAST_REMESH.put(s);
                }
                cx += 1;
            }
            cz += 1;
        }
    }
}

#[inline]
fn is_fluid(b: u8) -> bool {
    is_water(b) || is_lava(b)
}

// ---- Flowing water --------------------------------------------------------
//
// Java's rules, with Java's storage: a source is level 0, and each block a flow
// travels away from it costs one level until it runs out at 7. Water falls
// first and only spreads sideways when it cannot; a flow with nothing feeding
// it (no water above, no lower-level neighbour) dries up.
//
// Nothing schedules itself: updates come only from player edits (`wake_fluid`)
// and from cells a flow just changed. That is also how Java behaves, and it is
// what keeps generated oceans inert -- otherwise every shoreline in the world
// would start draining into the nearest cave on the first frame.
const FLUID_Q: usize = 256;
static mut FQ_X: [i32; FLUID_Q] = [0; FLUID_Q];
static mut FQ_Y: [i32; FLUID_Q] = [0; FLUID_Q];
static mut FQ_Z: [i32; FLUID_Q] = [0; FLUID_Q];
static mut FQ_HEAD: usize = 0;
static mut FQ_LEN: usize = 0;
static mut FLUID_PHASE: u32 = 0;
/// Cells evaluated per fluid tick. Each one can set up to 4 blocks, so this is
/// also the frame's remesh footprint.
const FLUID_BUDGET: usize = 6;

fn fq_push(x: i32, y: i32, z: i32) {
    unsafe {
        if FQ_LEN >= FLUID_Q {
            return; // full: drop it. The flow stalls rather than the frame.
        }
        let i = (FQ_HEAD + FQ_LEN) % FLUID_Q;
        FQ_X[i] = x;
        FQ_Y[i] = y;
        FQ_Z[i] = z;
        FQ_LEN += 1;
    }
}

/// Schedule a cell and its six neighbours. Call after any player edit: placing
/// water, scooping it, or breaking the block that was holding it back.
pub fn wake_fluid(x: i32, y: i32, z: i32) {
    // A full flow queue can drop the neighbouring update. Check ignition at
    // the edit itself so lava placed beside TNT, or TNT placed beside lava,
    // does not wait for old flow work to drain.
    let b = get(x, y, z);
    if is_lava(b) {
        try_ignite(x + 1, y, z);
        try_ignite(x - 1, y, z);
        try_ignite(x, y + 1, z);
        try_ignite(x, y - 1, z);
        try_ignite(x, y, z + 1);
        try_ignite(x, y, z - 1);
    } else if is_flammable(b) {
        try_ignite(x, y, z);
    }
    fq_push(x, y, z);
    fq_push(x + 1, y, z);
    fq_push(x - 1, y, z);
    fq_push(x, y + 1, z);
    fq_push(x, y - 1, z);
    fq_push(x, y, z + 1);
    fq_push(x, y, z - 1);
}

/// Water washes these away rather than flowing around them (Java drops them as
/// items; we just delete them).
fn fluid_replaceable(b: u8) -> bool {
    b == AIR || is_cross_plant(b)
}

/// The lowest level among the four horizontal neighbours, i.e. how close the
/// nearest source is. `WATER_MAX_RUN + 1` means none of them is water.
fn lowest_neighbour_level(x: i32, y: i32, z: i32) -> u8 {
    let mut best = WATER_MAX_RUN + 1;
    let mut k = 0;
    while k < 4 {
        let (dx, dz) = [(1, 0), (-1, 0), (0, 1), (0, -1)][k];
        let l = water_level(get(x + dx, y, z + dz));
        if l < best {
            best = l;
        }
        k += 1;
    }
    best
}

/// How many of the four horizontal neighbours are full source blocks.
fn source_neighbours(x: i32, y: i32, z: i32) -> u8 {
    let mut n = 0;
    let mut k = 0;
    while k < 4 {
        let (dx, dz) = [(1, 0), (-1, 0), (0, 1), (0, -1)][k];
        if get(x + dx, y, z + dz) == WATER {
            n += 1;
        }
        k += 1;
    }
    n
}

fn fluid_put(x: i32, y: i32, z: i32, b: u8) {
    // Through `set`, the bounded partial rebuild a player edit gets: only the
    // planes touching the cell are re-meshed and the rest are copied from the
    // committed mesh. The whole-chunk remesh this used to queue per chunk per
    // fluid step cost ~8.6M cycles (see `set`), so a spreading flow held the
    // frame rate at 5 fps. `set` also dirties a neighbour chunk when the cell
    // sits on a border.
    set(x, y, z, b);
    // Only the cell that CHANGED wakes its neighbours; scheduling the whole
    // evaluated cell's surroundings every step floods the queue.
    wake_fluid(x, y, z);
}

fn fluid_step(x: i32, y: i32, z: i32) {
    if y <= 0 || y >= CH {
        return;
    }
    let b = get(x, y, z);
    if is_water(b) {
        water_step(x, y, z, water_level(b));
    } else if is_lava(b) {
        lava_step(x, y, z, lava_level(b));
    }
}

fn water_step(x: i32, y: i32, z: i32, level: u8) {
    if level > 0 {
        // Java: a flow with two or more SOURCE neighbours becomes a source
        // itself. That single rule is what makes a 2x2 hole an infinite water
        // supply, and it cannot run away -- a channel fed by one source never
        // has two source neighbours.
        if source_neighbours(x, y, z) >= 2 && !fluid_replaceable(get(x, y - 1, z)) {
            fluid_put(x, y, z, WATER);
            return;
        }
        // Flowing water needs a supply: water directly above, or a horizontal
        // neighbour nearer the source than it is.
        let fed = is_water(get(x, y + 1, z)) || lowest_neighbour_level(x, y, z) < level;
        if !fed {
            fluid_put(x, y, z, AIR);
            return;
        }
    }
    // Down first, and at full strength: a waterfall reaches the floor and only
    // then spreads out, which is what makes Java's fluids read as falling.
    let below = get(x, y - 1, z);
    if fluid_replaceable(below) {
        fluid_put(x, y - 1, z, water_of_level(1));
        return;
    }
    if is_lava(below) {
        let made = if below == LAVA { OBSIDIAN } else { COBBLE };
        fluid_put(x, y - 1, z, made);
        return;
    }
    if is_water(below) {
        return; // pooling, not spreading
    }
    let next = level + 1;
    if next > WATER_MAX_RUN {
        return; // out of reach of the source
    }
    let mut k = 0;
    while k < 4 {
        let (dx, dz) = [(1, 0), (-1, 0), (0, 1), (0, -1)][k];
        let (nx, nz) = (x + dx, z + dz);
        let nb = get(nx, y, nz);
        if is_lava(nb) {
            // Java: a lava SOURCE becomes obsidian, flowing lava becomes cobble.
            let made = if nb == LAVA { OBSIDIAN } else { COBBLE };
            fluid_put(nx, y, nz, made);
        } else {
            let nl = water_level(nb);
            if fluid_replaceable(nb) || (nl <= WATER_MAX_RUN && nl > next) {
                // Only air/plants or a weaker water flow can be fed; never a
                // solid block (water_level returns MAX+1 for those).
                fluid_put(nx, y, nz, water_of_level(next));
            }
        }
        k += 1;
    }
}

/// Same shape as `water_step`, three differences: the run is 3 blocks not 7,
/// there is no infinite-source rule (two lava sources never make a third), and
/// water in the path wins -- lava flowing into water becomes stone.
fn lava_step(x: i32, y: i32, z: i32, level: u8) {
    if level > 0 {
        let fed = is_lava(get(x, y + 1, z)) || lowest_lava_level(x, y, z) < level;
        if !fed {
            fluid_put(x, y, z, AIR);
            return;
        }
    }
    let below = get(x, y - 1, z);
    if fluid_replaceable(below) {
        fluid_put(x, y - 1, z, lava_of_level(1));
        return;
    }
    if is_water(below) {
        fluid_put(x, y - 1, z, STONE); // Java: lava onto water makes stone
        return;
    }
    if is_lava(below) {
        return;
    }
    let next = level + 1;
    if next > LAVA_MAX_RUN {
        return;
    }
    let mut k = 0;
    while k < 4 {
        let (dx, dz) = [(1, 0), (-1, 0), (0, 1), (0, -1)][k];
        let (nx, nz) = (x + dx, z + dz);
        let nb = get(nx, y, nz);
        if is_water(nb) {
            fluid_put(nx, y, nz, COBBLE);
        } else {
            let nl = lava_level(nb);
            if fluid_replaceable(nb) || (nl <= LAVA_MAX_RUN && nl > next) {
                fluid_put(nx, y, nz, lava_of_level(next));
            }
        }
        k += 1;
    }
}

fn lowest_lava_level(x: i32, y: i32, z: i32) -> u8 {
    let mut best = LAVA_MAX_RUN + 1;
    let mut k = 0;
    while k < 4 {
        let (dx, dz) = [(1, 0), (-1, 0), (0, 1), (0, -1)][k];
        let l = lava_level(get(x + dx, y, z + dz));
        if l < best {
            best = l;
        }
        k += 1;
    }
    best
}

/// Advance the fluid queue by one budget's worth. Call on an interval, not
/// every frame.
///
/// inline(never) is load-bearing: the gameplay loop is one enormous function
/// and inlining this into it pushes a conditional branch past MIPS's +/-128KB
/// PC16 range, which fails at link time ("out of range PC16 fixup"). It runs
/// a few times a second (main's FLUID_PERIOD), so the call ABI is free.
#[inline(never)]
#[optimize(size)]
pub fn fluid_tick() {
    // Java runs lava six times slower than water in the overworld and three
    // times slower in the Nether. Rather than a second queue, lava cells only
    // step on their turn and get put back otherwise -- capped, so a queue full
    // of lava cannot spin.
    // Lava every 6th step (Java's 30 game ticks) in the overworld, every 2nd
    // (the Nether's 10) in the Inferno (minecraft.wiki/w/Lava).
    let phase = unsafe { FLUID_PHASE };
    let turn = |x: i32| phase % if dim_of(x) == DIM_INFERNO { 2 } else { 6 } == 0;
    #[cfg(not(feature = "duo"))]
    let lava_turn = turn(0);
    unsafe { FLUID_PHASE = FLUID_PHASE.wrapping_add(1) };
    let mut n = 0usize;
    let mut deferred = 0usize;
    while n < FLUID_BUDGET {
        let have = unsafe { FQ_LEN } > 0;
        if !have {
            break;
        }
        let (x, y, z) = unsafe {
            let i = FQ_HEAD;
            FQ_HEAD = (FQ_HEAD + 1) % FLUID_Q;
            FQ_LEN -= 1;
            (FQ_X[i], FQ_Y[i], FQ_Z[i])
        };
        #[cfg(feature = "duo")]
        let lava_turn = turn(x);
        if !lava_turn && is_lava(get(x, y, z)) {
            fq_push(x, y, z);
            deferred += 1;
            if deferred > FLUID_BUDGET * 2 {
                break; // all lava this round; leave the rest for the lava tick
            }
            continue;
        }
        fluid_step(x, y, z);
        try_ignite(x, y, z);
        n += 1;
    }
}

// ---- Fire ------------------------------------------------------------------
//
// Java's fire (minecraft.wiki/w/Fire), rules in flame.rs, here the world side:
// a pool of live flames, each with its age and the sim ticks to its next
// scheduled tick (30 to 39 game ticks away, 90 to 117 here). A flame's tick
// can burn the blocks around it away, light flames beside fuel, prime TNT, and
// put itself out. The pool is the budget: spreading stops, and a flame is
// simply not lit, when it is full, and at most FIRE_PER_TICK flames tick in a
// sim tick however many fall due. The FIRE block is the picture; the age is
// only here, and flames are not saved.
const FIRE_CAP: usize = 48;
const FIRE_FREE: u8 = 0xFF;
/// Flame ticks run per sim tick at most. One costs a few hundred block reads.
const FIRE_PER_TICK: usize = 2;
/// What one flame's tick costs, system clocks, for the frame's spare time
/// (slack.rs). A flame that finds no room stays due and goes next tick.
const FLAME_COST: u32 = 40_000;
static mut FIRE_X: [i32; FIRE_CAP] = [0; FIRE_CAP];
static mut FIRE_Y: [i32; FIRE_CAP] = [0; FIRE_CAP];
static mut FIRE_Z: [i32; FIRE_CAP] = [0; FIRE_CAP];
static mut FIRE_AGE: [u8; FIRE_CAP] = [FIRE_FREE; FIRE_CAP];
/// Sim ticks until the flame's next tick.
static mut FIRE_DUE: [u16; FIRE_CAP] = [0; FIRE_CAP];
static mut FIRE_RNG: u32 = 0x2545_F491;
/// Live flames, so a mob's per-tick fire check is free when nothing burns.
static mut FIRE_N: u16 = 0;

/// Is any flame lit in the world?
pub fn fire_live() -> bool {
    unsafe { FIRE_N > 0 }
}

/// Flames lit right now, for the lab and the gates.
#[allow(dead_code)]
pub fn fire_count() -> i32 {
    unsafe { FIRE_N as i32 }
}

/// Cells waiting in the fluid queue, for the lab and the gates.
#[allow(dead_code)]
pub fn fluid_pending() -> i32 {
    unsafe { FQ_LEN as i32 }
}

/// Where the blast job in hand is: 0 none, 1 snapshot, 2 rays, 3 breaking,
/// 4 waiting to mark the chunks. The TNT lab's word.
#[cfg(feature = "fire-lab")]
pub fn lab_stage() -> i32 {
    unsafe {
        let side = crate::blast::SIDE;
        if !BJ_LIVE {
            0
        } else if BJ_SNAP < side * side {
            1
        } else if BJ_K < crate::blast::GRID_POINTS {
            2
        } else if BJ_COL < side * side {
            3
        } else {
            4
        }
    }
}

#[cfg(feature = "fire-lab")]
pub fn lab_broken() -> i32 {
    unsafe { LAB_BROKEN as i32 }
}

/// Resident in-range chunks whose mesh is out of date, plus one for a mesh in
/// flight and one for an edit mesh in flight.
#[cfg(feature = "fire-lab")]
pub fn lab_dirty() -> i32 {
    let mut n = 0;
    unsafe {
        let mut s = 0;
        while s < chunks() {
            if CHUNKS[s].loaded && CHUNKS[s].dirty && in_render_range(s) {
                n += 1;
            }
            s += 1;
        }
        if MESH_S != usize::MAX {
            n += 1;
        }
        if EDIT_MESH_S != usize::MAX {
            n += 1;
        }
    }
    n
}

/// Does the chunk at (cx, cz) wait for a mesh, or is one being built? The TNT
/// lab asks it of the chunks in view.
#[cfg(feature = "fire-lab")]
pub fn lab_chunk_pending(cx: i32, cz: i32) -> bool {
    let s = slot(cx, cz);
    unsafe {
        CHUNKS[s].loaded
            && CHUNKS[s].cx == cx
            && CHUNKS[s].cz == cz
            && (CHUNKS[s].dirty || MESH_S == s || EDIT_MESH_S == s)
    }
}

/// Blasts being worked or waiting, for the lab and the gates.
#[allow(dead_code)]
pub fn blasts_pending() -> i32 {
    unsafe { (BQ_LEN + BJ_LIVE as usize) as i32 }
}

/// Jobs fully applied since the most recent world-entity reset.
pub fn blasts_completed() -> u32 {
    unsafe { BLAST_DONE }
}

fn fire_free(i: usize) {
    unsafe {
        if FIRE_AGE[i] != FIRE_FREE {
            FIRE_AGE[i] = FIRE_FREE;
            FIRE_N -= 1;
        }
    }
}

fn fire_rand(n: u32) -> u32 {
    unsafe {
        let mut x = FIRE_RNG;
        x ^= x << 13;
        x ^= x >> 17;
        x ^= x << 5;
        FIRE_RNG = x;
        (x >> 8) % n
    }
}

/// Sim ticks to a flame's next tick: Java's 30 + 0..9 game ticks.
fn fire_delay() -> u16 {
    (crate::units::java_ticks(flame::tick_delay(fire_rand(10)) as i32)) as u16
}

/// Put a flame of `age` in a cell: the block and a pool slot. False when the
/// pool is full, in which case nothing changed.
fn kindle(x: i32, y: i32, z: i32, age: u8) -> bool {
    let mut i = 0;
    while i < FIRE_CAP {
        if unsafe { FIRE_AGE[i] } == FIRE_FREE {
            unsafe {
                FIRE_X[i] = x;
                FIRE_Y[i] = y;
                FIRE_Z[i] = z;
                FIRE_AGE[i] = age;
                FIRE_DUE[i] = fire_delay();
                FIRE_N += 1;
            }
            // Through `set`, the bounded partial rebuild a player edit gets,
            // not a whole-chunk remesh.
            set(x, y, z, FIRE);
            return true;
        }
        i += 1;
    }
    false
}

/// The world as a flame sees it.
struct FireEnv;

impl flame::Env for FireEnv {
    fn cell(&self, x: i32, y: i32, z: i32) -> flame::Cell {
        crate::fire_cell(get(x, y, z))
    }
    fn rand(&mut self, n: u32) -> u32 {
        fire_rand(n)
    }
    fn raining(&self) -> bool {
        unsafe { RAINING }
    }
    fn near_rain(&self, x: i32, y: i32, z: i32) -> bool {
        near_rain(x, y, z)
    }
    fn rain_at(&self, x: i32, y: i32, z: i32) -> bool {
        rained_on(x, y, z)
    }
    fn spawn_fire(&mut self, x: i32, y: i32, z: i32, age: u8) {
        kindle(x, y, z, age);
    }
    fn burn_to_fire(&mut self, x: i32, y: i32, z: i32, age: u8) {
        // The burnt block is gone for good, flame or not: log it as air so a
        // reload does not bring it back (the flame itself is not saved).
        crate::record_edit(x, y, z, AIR);
        if !kindle(x, y, z, age) {
            // Pool full: it burnt away without catching.
            set(x, y, z, AIR);
        }
    }
    fn burn_away(&mut self, x: i32, y: i32, z: i32) {
        crate::record_edit(x, y, z, AIR);
        set(x, y, z, AIR);
    }
    fn prime(&mut self, x: i32, y: i32, z: i32) -> bool {
        crate::tnt::prime(x, y, z, crate::tnt::FUSE_FULL)
    }
}

/// One sim tick of every flame: age the countdowns, tick up to FIRE_PER_TICK
/// that are due. Cheap when nothing burns (48 byte compares).
#[inline(never)]
#[optimize(size)]
pub fn fire_tick() {
    if unsafe { FIRE_N } == 0 {
        return;
    }
    let mut ran = 0;
    let mut i = 0;
    while i < FIRE_CAP {
        if unsafe { FIRE_AGE[i] } != FIRE_FREE {
            if unsafe { FIRE_DUE[i] } > 0 {
                unsafe { FIRE_DUE[i] -= 1 };
            } else if ran < FIRE_PER_TICK && crate::slack::room_for(FLAME_COST) {
                ran += 1;
                flame_step(i);
            }
        }
        i += 1;
    }
}

fn flame_step(i: usize) {
    let (x, y, z, age) = unsafe { (FIRE_X[i], FIRE_Y[i], FIRE_Z[i], FIRE_AGE[i]) };
    if get(x, y, z) != FIRE {
        fire_free(i); // put out by an edit, a flood or a blast
        return;
    }
    match flame::tick(&mut FireEnv, x, y, z, age) {
        Some(a) => unsafe {
            // The flame may already have been replaced (burnt TNT primed, a
            // neighbour pass); keep it only if it still stands.
            if FIRE_AGE[i] != FIRE_FREE && FIRE_X[i] == x && FIRE_Y[i] == y && FIRE_Z[i] == z {
                FIRE_AGE[i] = a;
                FIRE_DUE[i] = fire_delay();
            }
        },
        None => {
            fire_free(i);
            if get(x, y, z) == FIRE {
                set(x, y, z, AIR);
            }
        }
    }
}

/// Java's isRaining, set by the weather every tick, for fire to read.
static mut RAINING: bool = false;
pub fn set_raining(on: bool) {
    unsafe { RAINING = on };
}

/// Rain falls on this cell: open sky above it (Java's isRainingAt also
/// wants rain, not snow, in the biome).
#[inline(never)]
#[optimize(size)] // lightning and rain on fire: rare
fn rained_on(x: i32, y: i32, z: i32) -> bool {
    let mut yy = y + 1;
    while yy < CH {
        let b = get(x, yy, z);
        if b != AIR && !is_cross_plant(b) {
            return false;
        }
        yy += 1;
    }
    precipitation(x, z) == PRECIP_RAIN
}

/// A fire the rain reaches: on the cell or any of its four sides
/// (FireBlock.isNearRain).
#[inline(never)]
#[optimize(size)] // lightning and rain on fire: rare
fn near_rain(x: i32, y: i32, z: i32) -> bool {
    rained_on(x, y, z)
        || rained_on(x + 1, y, z)
        || rained_on(x - 1, y, z)
        || rained_on(x, y, z + 1)
        || rained_on(x, y, z - 1)
}

/// Fire lit by lightning (LightningBolt.spawnFire): only into air, and only
/// where fire can stand, on a block with a solid top or beside something
/// that burns (BaseFireBlock.canSurvive).
#[inline(never)]
#[optimize(size)] // lightning and rain on fire: rare
pub fn lightning_fire(x: i32, y: i32, z: i32) {
    if y < 1 || y >= CH || get(x, y, z) != AIR {
        return;
    }
    light_fire_at(x, y, z);
}

/// Public ignition, for flint and steel: light a flame in the (empty) cell
/// `(x, y, z)`, which is where the struck face points. Java places fire only
/// into air and only where it can stand (BaseFireBlock.canBePlacedAt); true
/// when a flame was lit.
pub fn light_fire_at(x: i32, y: i32, z: i32) -> bool {
    let here = get(x, y, z);
    // Air, or the grass and flowers a flame simply replaces.
    if y < 1
        || y >= CH
        || !(here == AIR || here == TALL_GRASS || here == FLOWER_R || here == FLOWER_Y)
    {
        return false;
    }
    if !flame::can_survive(&FireEnv, x, y, z) {
        return false;
    }
    kindle(x, y, z, 0)
}

/// Fuel next to lava catches, as Java's lava lights what is beside it, and
/// TNT beside lava is primed. Fluid ticks check queued cells; an edit also
/// checks its immediate contact before joining that bounded queue.
#[optimize(size)]
fn try_ignite(x: i32, y: i32, z: i32) {
    let b = get(x, y, z);
    if !is_flammable(b) {
        return;
    }
    let lava = is_lava(get(x + 1, y, z))
        || is_lava(get(x - 1, y, z))
        || is_lava(get(x, y, z + 1))
        || is_lava(get(x, y, z - 1))
        || is_lava(get(x, y + 1, z))
        || is_lava(get(x, y - 1, z));
    if !lava {
        return;
    }
    if b == crate::TNT {
        crate::tnt::prime(x, y, z, crate::tnt::FUSE_FULL);
    } else if get(x, y + 1, z) == AIR {
        // Fire sits in the air ABOVE what burns, as in Java.
        light_fire_at(x, y + 1, z);
    }
}

/// Drop every pending fluid update (new world / teleport): the queue holds
/// absolute block coordinates that mean nothing once the world changes.
/// Everything the world carries besides its chunks (`prepare_new_world` drops
/// those): the fluid, fire and blast queues, the queued and half-done edit
/// remeshes, the fire generator and the rain flag, back to a cold boot's values.
/// Quitting to the title (main.rs `reset_session`).
pub fn reset_session() {
    lod::forget();
    fluid_reset();
    unsafe {
        EDIT_Q_LEN = 0;
        EDIT_MESH_S = usize::MAX;
        EDIT_LIGHT_CHANGED = false;
        EDIT_PLANTS_CHANGED = false;
        EDIT_PENDING_FULL = false;
        EDIT_SKY_CHANGED = false;
        FIRE_RNG = 0x2545_F491;
        RAINING = false;
        GRASS_CURSOR = 0;
    }
}

pub fn fluid_reset() {
    unsafe {
        FQ_HEAD = 0;
        FQ_LEN = 0;
        FLUID_PHASE = 0;
        FIRE_AGE = [FIRE_FREE; FIRE_CAP];
        FIRE_N = 0;
    }
    blast_reset();
    torchlight::reset();
    // The redstone net is rebuilt from the replayed edits.
    crate::redstone::reset();
}

/// Set a block without remeshing (for bulk apply, e.g. loading a save).
pub fn set_raw_pub(wx: i32, wy: i32, wz: i32, b: u8) {
    raw_set(wx, wy, wz, b);
}

/// Diagnostic: (loaded, meshed, faces-of-chunk-at-wx/wz) for the demo HUD.
pub fn world_stats(wx: i32, wz: i32) -> (u16, u16, u16) {
    let mut loaded = 0;
    let mut meshed = 0;
    let mut s = 0;
    while s < chunks() {
        unsafe {
            if CHUNKS[s].loaded {
                loaded += 1;
                if CHUNKS[s].face_slot != NO_SLOT {
                    meshed += 1;
                }
            }
        }
        s += 1;
    }
    let _ = (wx, wz);
    let mut total: u32 = 0;
    let mut p = 0;
    while p < pool() {
        unsafe {
            if POOL_OWNER[p] != usize::MAX {
                total += POOL_NFACE[p] as u32;
            }
        }
        p += 1;
    }
    (loaded, meshed, (total / 10).min(999) as u16)
}

/// Grow a tree in place of a sapling at (wx, wy, wz): 4-block trunk + a leaf
/// blob, bulk raw-set, then the touched chunks meshed over the next frames as after a blast.
/// Every placed cell is also logged as an edit so the whole tree survives a
/// save/reload instead of coming back as a stump. False (nothing changed) when
/// the edit store cannot hold the tree.
pub fn grow_tree(wx: i32, wy: i32, wz: i32) -> bool {
    const TREE_EDIT_RESERVE: usize = 40;
    if crate::edit_room() < TREE_EDIT_RESERVE {
        return false;
    }
    let h = 4;
    let mut i = 0;
    while i < h {
        if !crate::record_edit(wx, wy + i, wz, WOOD) {
            return false;
        }
        raw_set(wx, wy + i, wz, WOOD);
        i += 1;
    }
    // Leaf blob: 3x3 at the two levels below the crown, plus a top cross.
    let mut ly = wy + h - 2;
    while ly < wy + h {
        let mut dz = -1;
        while dz <= 1 {
            let mut dx = -1;
            while dx <= 1 {
                if !(dx == 0 && dz == 0) && get(wx + dx, ly, wz + dz) == AIR {
                    if !crate::record_edit(wx + dx, ly, wz + dz, LEAVES) {
                        return false;
                    }
                    raw_set(wx + dx, ly, wz + dz, LEAVES);
                }
                dx += 1;
            }
            dz += 1;
        }
        ly += 1;
    }
    let mut top = [(0i32, 0i32); 5];
    top[0] = (0, 0);
    top[1] = (1, 0);
    top[2] = (-1, 0);
    top[3] = (0, 1);
    top[4] = (0, -1);
    let mut k = 0;
    while k < 5 {
        let (tx, tz) = top[k];
        if get(wx + tx, wy + h, wz + tz) == AIR {
            if !crate::record_edit(wx + tx, wy + h, wz + tz, LEAVES) {
                return false;
            }
            raw_set(wx + tx, wy + h, wz + tz, LEAVES);
        }
        k += 1;
    }
    // The crown reaches one block out, and a mesh one further. Meshing all nine
    // chunks around on the spot stood a dense farm still for two seconds.
    remesh_soon((wx - 2, wz - 2), (wx + 2, wz + 2));
    true
}

/// Has the world caught up with what changed: every chunk in range meshed, no edit mesh in flight
/// and no torch light waiting to be worked out. For the headless labs, which wait on it.
/// Torch light entries in use, worked out, waiting (the torch lab shows them).
#[cfg(feature = "torch-lab")]
pub fn torch_census() -> (u32, u32, u32) {
    torchlight::census()
}

pub fn idle() -> bool {
    let (near, far) = stream_backlog();
    near == 0 && far == 0 && !torchlight::pending()
}

/// Re-mesh loaded chunks after a bulk edit (e.g. loading a save). In-range chunks
/// mesh now; the rest are flagged dirty so they mesh when the player nears them.
#[inline(never)]
pub fn remesh_loaded() {
    let mut s = 0;
    while s < chunks() {
        unsafe {
            if CHUNKS[s].loaded {
                if in_render_range(s) {
                    mesh_chunk(s);
                } else {
                    CHUNKS[s].dirty = true;
                }
            }
        }
        s += 1;
    }
}

/// Flag every loaded chunk for a mesh after a bulk edit, instead of meshing
/// them here.
///
/// This used to mesh every in-range chunk on the spot, and the TNT lab builds
/// six stages: 80-170 M cycles (2.5-5 s) per call, about twenty seconds of
/// freeze across one lab run. The streaming mesher does the same cells a
/// budget at a time and catches up within the 300 sim ticks the lab leaves
/// before lighting each stage (`view_pending` reads the backlog it drains).
#[inline(never)]
pub fn dirty_loaded() {
    let mut s = 0;
    while s < chunks() {
        unsafe {
            if CHUNKS[s].loaded {
                CHUNKS[s].dirty = true;
            }
        }
        s += 1;
    }
}

/// Top ground block (surface + 1) at a column, for spawning. Skips fluids and
/// vegetation so a tree trunk never reads as the surface.
pub fn surface_y(wx: i32, wz: i32) -> i32 {
    if dim_of(wx) == DIM_INFERNO {
        // Scanning down from the roof would land you inside it. Walk UP from
        // the floor to the first open pair of blocks instead.
        let mut y = 1;
        while y < CH - 2 {
            if get(wx, y, wz) == AIR && get(wx, y + 1, wz) == AIR && get(wx, y - 1, wz) != AIR {
                return y;
            }
            y += 1;
        }
        return 1;
    }
    // An UNGENERATED column has no blocks, so the scan below would read AIR all
    // the way down and answer 1 -- the bottom of the world. That is the same
    // "AIR means two different things" bug that dropped the player through the
    // floor at the streaming edge, and here it is worse: surface_y feeds RESPAWN,
    // mob spawning and portal placement, so dying near an unloaded column put you
    // at bedrock or in the void. The noise field knows the terrain height without
    // needing the chunk, which is exactly what pick_spawn relies on.
    if !column_loaded(wx, wz) {
        return height_at(wx, wz) + 1;
    }
    // Down the column's runs, whose tops are the only blocks that can be the answer.
    let (cx, cz) = (floor_div(wx, CW), floor_div(wz, CW));
    let (s, col) = (slot(cx, cz), (wz - cz * CW) as usize * CWU + (wx - cx * CW) as usize);
    let mut run = rle::col_ptr(s, col);
    let mut top = CH;
    while top > 1 {
        let (b, n) = unsafe { (*run, *run.add(1)) };
        if b != AIR && !is_water(b) && b != LEAVES && b != WOOD {
            return top;
        }
        top -= n as i32;
        run = if top == rle::CUT as i32 { rle::low_ptr(s, col) } else { unsafe { run.add(2) } };
    }
    1
}

/// Write a block without remeshing (used during gen, before the mesh pass).
fn raw_set(wx: i32, wy: i32, wz: i32, b: u8) {
    if wy < 0 || wy >= CH {
        return;
    }
    let cx = floor_div(wx, CW);
    let cz = floor_div(wz, CW);
    let s = slot(cx, cz);
    unsafe {
        if CHUNKS[s].loaded && CHUNKS[s].cx == cx && CHUNKS[s].cz == cz {
            let lx = (wx - cx * CW) as usize;
            let lz = (wz - cz * CW) as usize;
            let i = lidx(lx, wy as usize, lz);
            if torchlight::active() {
                torchlight::block_changed(wx, wy, wz, rget(s, i), b);
            }
            rset(s, i, b);
            lod::touched(cx, cz);
            if MESH_SCRATCH_OWNER == s {
                MESH_SCRATCH[i] = b;
                col_masks_set(i, b);
                if b != AIR {
                    MESH_YHI = MESH_YHI.max(wy as usize);
                }
            }
        }
    }
}

// --- meshing ---

const MAX_MERGE: usize = 12; // w-axis cap (4-bit field)
/// h-axis cap: 3-bit field, so the skylight bit fits in the same word.
const MAX_MERGE_H: usize = 8;
const MAX_MERGE_FAR: usize = 15; // LOD: distant chunks merge harder -> far fewer faces to
                                 // iterate/project. Coarser/blockier, but small on screen.
                                 // 15*16=240 keeps UV in a u8 and (w-1) in 4 bits.
                                 // Current merge cap for the chunk being meshed; mesh_chunk/stream_tick set it per LOD.
static mut MESH_CAP: usize = MAX_MERGE;
// Chunks at a chunk-distance > LOD_R from the player mesh at the coarse (far) LOD.
/// LOD off. Note what the "LOD" here actually IS before reviving it: it only
/// swaps the greedy merge cap from MAX_MERGE (12) to MAX_MERGE_FAR (15) on
/// distant chunks. That is a merge-cap tweak, not a resolution LOD -- it does
/// not resample the chunk coarsely, so it cannot collapse a hill into fewer
/// faces the way a real LOD would.
///
/// Measured on the green spawn, which is the scene that needs it:
///     LOD off (as shipped)      world faces   959,953   18.8 fps
///     LOD_R = 1, occlusion off  world faces 1,001,583   18.4 fps
/// Slightly WORSE -- 12 to 15 is barely more merging and the per-chunk LOD
/// bookkeeping is not free. Also beware that enabling it silently switches on
/// chunk_occluded, whose gate is chunk_lod(s) == 1: with both on the same scene
/// measured 1,575,128 faces and 13.9 fps. My first run of this experiment was
/// confounded exactly that way.
///
/// Getting a green overworld to 30fps needs a REAL LOD -- coarse resampled
/// meshes for distant chunks -- which is `mesh_lod_tops`: with a draw longer
/// than 16 blocks the outer ring of the 5x5 (chunk distance 2, 16 to 48
/// blocks out) meshes tops and skirts from the column heightfield at
/// two-block cells. At 16 blocks or less the ring is 3x3 and nothing is far.
const LOD_R: i32 = if cfg!(target_arch = "mips") && far::MAX_BLOCKS > 16 { 1 } else { 99 };
/// Compile-time: no chunk can be far at a short draw, so its code drops out.
const FAR_LOD: bool = LOD_R < 99;

#[inline]
fn pack(lx: usize, ly: usize, lz: usize, dir: usize, block: u8, w: usize, h: usize) -> u32 {
    // ly is 7 bits: the chunk is 128 tall. Bit 31 used to carry a one-bit
    // skylight value that moved to the side-band word long ago, so it is the
    // spare bit the seventh y bit needs.
    (lx as u32)
        | ((ly as u32) << 4)
        | ((lz as u32) << 11)
        | ((dir as u32) << 15)
        | ((block as u32) << 18) // 7 bits, matching BLOCK_BITS (lava levels mesh)
        // w keeps 4 bits; h keeps 3 (cap 8). Taking another bit from w --
        // capping BOTH axes at 8 -- measured 1,712,429 cycles against
        // 1,141,820: more faces, and the face loop is half the frame.
        | (((w - 1) as u32) << 25)
        | (((h - 1) as u32) << 29)
}

/// Per-block mesh classification, built once by `init`. Replaces the compare
/// chains that ran on every one of the ~98K plane-cells per chunk mesh
/// (`is_cross_plant` alone was six comparisons a cell).
///   bit 0 MESHABLE  -- this block emits faces at all
///   bit 1 SEE_THRU  -- a neighbour of this kind leaves the face behind it visible
static mut BCLASS: [u8; 256] = [0; 256];
const CLS_MESH: u8 = 1;
const CLS_SEE: u8 = 2;
/// Light source, cross plant or small block: the decode records these per
/// cell, so the compare chains only run on blocks that carry this bit.
const CLS_SPECIAL: u8 = 4;
/// Lets light through: what can be seen through, leaves and glass.
const CLS_LIGHT: u8 = 8;

#[inline(never)]
fn init_block_class() {
    unsafe {
        let mut i = 0usize;
        while i < 256 {
            let b = i as u8;
            // A cell no palette entry names (a corrupt save) is air.
            let air = crate::kind_of(b) == AIR;
            // Cross-sprite plants and shaped blocks (doors, beds, slabs, torches)
            // render in the plant pass, never as cube faces.
            let meshable = !air && !is_cross_plant(b) && !is_small_block(b);
            // A face shows against a SEE-THROUGH neighbour, not just air, so the
            // sea floor under water gets meshed and the ground under a plant
            // still draws.
            let see = air || is_water(b) || is_cross_plant(b) || is_small_block(b);
            let special = is_light_source(b) || is_cross_plant(b) || is_small_block(b);
            let light_passes = see || crate::kind_of(b) == LEAVES || b == GLASS;
            BCLASS[i] = (meshable as u8)
                | ((see as u8) << 1)
                | ((special as u8) << 2)
                | ((light_passes as u8) << 3);
            i += 1;
        }
    }
}

// MESH_SCRATCH index deltas for the six face directions: lidx is
// ly*256 + lz*16 + lx, so each axis step is a constant stride.

/// Bucket every column's +Y (dir 2) or -Y (dir 3) candidate cells by plane
/// into Y_COLS: a cell is a candidate when it is meshable and its neighbour
/// along the normal can be seen through (the same 128-bit AND the per-plane
/// test did). Sets Y_ANY and the key.
#[inline(never)]
#[optimize(size)]
fn build_y_cols(dir: usize) {
    unsafe {
        // In place: a 2 KB temporary would not fit the scratchpad stack.
        core::ptr::write_bytes(core::ptr::addr_of_mut!(Y_COLS), 0, 1);
        let mut any = Mask128::EMPTY;
        let mut c = 0usize;
        while c < CWU * CWU {
            let see = COL_SEE[c];
            let m = COL_MESH[c].and(if dir == 2 {
                see.shr_by(1)
            } else {
                see.shl_by(1)
            });
            any = any.or(m);
            let bit = 1u16 << (c & (CWU - 1));
            let lz = c / CWU;
            let mut word = 0;
            while word < 4 {
                let mut w = m.0[word];
                while w != 0 {
                    let ly = 32 * word + w.trailing_zeros() as usize;
                    w &= w - 1;
                    Y_COLS[ly][lz] |= bit;
                }
                word += 1;
            }
            c += 1;
        }
        Y_ANY = any;
        Y_COLS_KEY = (dir, COL_MASKS_EPOCH);
    }
}

/// Fill FMASK for one `dir`-plane: FMASK[cell] = the block whose face shows
/// there, or AIR.
///
/// The neighbour offset runs along the plane's own normal, so a plane is either
/// ENTIRELY interior or ENTIRELY on a chunk border -- never mixed. The interior
/// case (186 of the 192 planes) is then a flat walk of two constant strides with
/// no per-cell coordinate rebuild, no CHUNKS[s] indexing (that struct is ~12KB,
/// so `CHUNKS[s].cx` was a multiply by a big constant on every cell) and no
/// cross-chunk `get()` (which costs a rem_euclid division).
fn build_mask(s: usize, dir: usize, plane: usize, a_dim: usize, b_dim: usize) -> bool {
    // Fixed while a plane is masked: the tier maps are built before any plane is.
    let lit = unsafe { LIGHT_ANY };
    let d = DIRS[dir];
    let (base, sa, sb) = match dir {
        0 | 1 => (plane, CWU * CWU, CWU),
        2 | 3 => (plane * CWU * CWU, 1, CWU),
        _ => (plane * CWU, 1, CWU * CWU),
    };
    let border = match dir {
        0 | 4 => plane == CWU - 1,
        2 => plane == CHU - 1,
        _ => plane == 0,
    };
    let mut any = false;
    if border {
        // The neighbour lives in the next chunk. Every cell of a border plane
        // reads the same neighbour chunk, so resolve it once here (what `get`
        // did per cell: floor_div, the slot hash and the residency test) and
        // read its runs directly. Past the top or bottom of the world, or
        // with the neighbour not resident, the neighbour is AIR, as `get`
        // answered. The dense fill writes every cell and builds the row
        // bitmaps as it goes.
        let (cx, cz) = unsafe { (CHUNKS[s].cx, CHUNKS[s].cz) };
        let d = DIRS[dir];
        let (ncx, ncz) = (cx + d.0, cz + d.2);
        let ns = slot(ncx, ncz);
        let nblocks = unsafe {
            if d.1 == 0 && CHUNKS[ns].loaded && CHUNKS[ns].cx == ncx && CHUNKS[ns].cz == ncz {
                Some(ns)
            } else {
                None
            }
        };
        let mut rows = Mask128::EMPTY;
        let mut b = 0;
        while b < b_dim {
            let mut bits = Mask128::EMPTY;
            let mut a = 0;
            while a < a_dim {
                let (lx, ly, lz) = cell_to_local(dir, plane, a, b);
                let blk = unsafe { MESH_SCRATCH[lidx(lx, ly, lz)] };
                let mut f = AIR;
                if unsafe { BCLASS[blk as usize] } & CLS_MESH != 0 {
                    let nb = match nblocks {
                        Some(nbk) => rget(
                            nbk,
                            lidx(
                                ((lx as i32 + d.0) & (CW - 1)) as usize,
                                ly,
                                ((lz as i32 + d.2) & (CW - 1)) as usize,
                            ),
                        ),
                        None => AIR,
                    };
                    if unsafe { BCLASS[nb as usize] } & CLS_SEE != 0 && nb != blk {
                        f = blk;
                    }
                }
                let cell = if f == AIR {
                    0
                } else {
                    bits.set(a);
                    f as u16 | (sky_bucket(lit, lx, ly, lz, d) << 7)
                };
                unsafe { FMASK[b * a_dim + a] = cell };
                a += 1;
            }
            unsafe { FMASK_BITS[b] = bits };
            if !bits.is_empty() {
                rows.set(b);
            }
            b += 1;
        }
        unsafe { FMASK_ROWS = rows };
        return !rows.is_empty();
    }
    let _ = (base, sa, sb);
    // Interior planes: a face cell is a meshable block whose neighbour along
    // the face normal can be seen through and is a different block. The
    // first two are one 128-bit AND of the column masks (COL_MESH of this
    // column against COL_SEE of the neighbour column), so only the surviving
    // bits are visited; the old code read two blocks and up to two class
    // bytes for every one of the plane's cells (about 90K cells a chunk).
    // The cell values written are identical to that scan's. Only face cells
    // are written: the greedy merge zeroes every cell it consumes and it
    // consumes every non-zero cell, so FMASK is all zero between planes (the
    // border path still writes every cell of its plane).
    let mut rows = Mask128::EMPTY;
    // Row cell bitmaps start empty for an interior plane (the previous plane's
    // merge consumed every set bit).
    match dir {
        2 | 3 => {
            // a = lx, b = lz, both 16: FMASK index is the column index.
            let nplane = if dir == 2 { plane + 1 } else { plane - 1 };
            unsafe {
                if Y_COLS_KEY != (dir, COL_MASKS_EPOCH) {
                    build_y_cols(dir);
                }
                if !Y_ANY.test(plane) {
                    FMASK_ROWS = Mask128::EMPTY;
                    return false;
                }
            }
            let row_cols = unsafe { &*core::ptr::addr_of!(Y_COLS[plane]) };
            let mut lz = 0usize;
            while lz < CWU {
                let mut cand = row_cols[lz] as u32;
                while cand != 0 {
                    let lx = cand.trailing_zeros() as usize;
                    cand &= cand - 1;
                    let col = lz * CWU + lx;
                    let blk = unsafe { MESH_SCRATCH[col + plane * CWU * CWU] };
                    let nb = unsafe { MESH_SCRATCH[col + nplane * CWU * CWU] };
                    if blk != nb {
                        unsafe {
                            FMASK[col] = blk as u16 | (sky_bucket(lit, lx, plane, lz, d) << 7);
                            FMASK_BITS[lz].set(lx);
                        }
                        rows.set(lz);
                        any = true;
                    }
                }
                lz += 1;
            }
        }
        0 | 1 => {
            // plane = lx; a = ly (a_dim = hy), b = lz.
            let nlx = if dir == 0 { plane + 1 } else { plane - 1 };
            let mut lz = 0usize;
            while lz < CWU {
                let mut cand = unsafe { COL_MESH[lz * CWU + plane].and(COL_SEE[lz * CWU + nlx]) };
                while !cand.is_empty() {
                    let ly = cand.trailing_zeros() as usize;
                    cand.clear(ly);
                    if ly >= a_dim {
                        break;
                    }
                    let blk = unsafe { MESH_SCRATCH[lidx(plane, ly, lz)] };
                    let nb = unsafe { MESH_SCRATCH[lidx(nlx, ly, lz)] };
                    if blk != nb {
                        unsafe {
                            FMASK[lz * a_dim + ly] = blk as u16 | (sky_bucket(lit, plane, ly, lz, d) << 7);
                            FMASK_BITS[lz].set(ly);
                        }
                        rows.set(lz);
                        any = true;
                    }
                }
                lz += 1;
            }
        }
        _ => {
            // plane = lz; a = lx (16), b = ly (b_dim = hy).
            let nlz = if dir == 4 { plane + 1 } else { plane - 1 };
            let mut lx = 0usize;
            while lx < CWU {
                let mut cand = unsafe { COL_MESH[plane * CWU + lx].and(COL_SEE[nlz * CWU + lx]) };
                while !cand.is_empty() {
                    let ly = cand.trailing_zeros() as usize;
                    cand.clear(ly);
                    if ly >= b_dim {
                        break;
                    }
                    let blk = unsafe { MESH_SCRATCH[lidx(lx, ly, plane)] };
                    let nb = unsafe { MESH_SCRATCH[lidx(lx, ly, nlz)] };
                    if blk != nb {
                        unsafe {
                            FMASK[ly * a_dim + lx] = blk as u16 | (sky_bucket(lit, lx, ly, plane, d) << 7);
                            FMASK_BITS[ly].set(lx);
                        }
                        rows.set(ly);
                        any = true;
                    }
                }
                lx += 1;
            }
        }
    }
    unsafe { FMASK_ROWS = rows };
    any
}

#[inline]
fn push_face(
    n: usize,
    lx: usize,
    ly: usize,
    lz: usize,
    dir: usize,
    blk: u8,
    w: usize,
    h: usize,
    light: u16,
    ao: u8,
) -> usize {
    if n < MAX_FACES {
        unsafe {
            MESH_FACES[n] = pack(lx, ly, lz, dir, blk, w, h);
            MESH_AO[n] = (ao as u16) | ((light & 15) << 8);
        }
        n + 1
    } else {
        n
    }
}

// ---------------------------------------------------------------- ambient occlusion
//
// Minecraft's classic vertex AO, computed HERE (mesh time) rather than per
// frame: chunk meshes are cached in the pool and only rebuilt on edit, so the
// cost amortizes to nothing, whereas a per-frame version would land in the face
// loop that is already half the frame.

/// All four corners fully lit -- the common case, and the renderer's fast path.
pub const AO_LIT: u8 = 0xFF;

/// Which (a, b) corner of the merged rectangle feeds each of emit_face's
/// v0..v3, per face direction. Corner index is `a_max as usize | (b_max as
/// usize) << 1`. Baking the permutation at mesh time keeps the renderer's
/// unpack to four shifts.
///
/// Derived from the `verts` table in main::emit_face together with the w/h axis
/// mapping there: for dir 0|1 (w -> y, h -> z) a is y and b is z; for dir 2|3
/// (w -> x, h -> z) a is x and b is z; for dir 4|5 (w -> x, h -> y) a is x and
/// b is y -- which is exactly cell_to_local's mapping.
const AO_VORDER: [[u8; 4]; 6] = [
    [1, 3, 0, 2], // +X: (a+,b-) (a+,b+) (a-,b-) (a-,b+)
    [3, 1, 2, 0], // -X
    [0, 1, 2, 3], // +Y
    [2, 3, 0, 1], // -Y
    [3, 2, 1, 0], // +Z
    [2, 3, 0, 1], // -Z
];

/// Vertex AO for one greedy-merged face rectangle.
///
/// `ob` is the MESH_SCRATCH index of cell (a=0, b=0) in the block plane JUST
/// OUTSIDE the face; `sa`/`sb` are that plane's a/b strides. For each of the
/// four corners of the MERGED rectangle we read the two edge-adjacent
/// neighbours and the diagonal one in that outside plane, then apply the
/// classic rule: two solid sides fully occlude the corner regardless of the
/// diagonal.
///
/// Cells outside the sampled plane's a/b range count as NON-occluding. Along
/// the y axis that is exact (the mesher clips a_dim/b_dim to MESH_YHI and
/// everything above it is air); along x/z it is a deliberate chunk-border
/// approximation, since reaching into the neighbour needs the rem_euclid
/// `get()` path on every corner. The seam it leaves is one vertex wide on a
/// chunk edge and reads as a very slight brightening.
#[inline]
fn face_ao(
    ob: usize,
    sa: usize,
    sb: usize,
    a_dim: usize,
    b_dim: usize,
    dir: usize,
    a0: usize,
    b0: usize,
    w: usize,
    h: usize,
) -> u8 {
    let occ = #[inline(always)]
    |a: i32, b: i32| -> u32 {
        if a < 0 || b < 0 || a as usize >= a_dim || b as usize >= b_dim {
            return 0;
        }
        let blk = unsafe { MESH_SCRATCH[ob + a as usize * sa + b as usize * sb] };
        // Same occlusion test the mesher uses: anything a face can be seen
        // THROUGH (air, water, plants, open doors) does not occlude.
        (unsafe { BCLASS[blk as usize] } & CLS_SEE == 0) as u32
    };
    let mut corner = [3u32; 4];
    let mut c = 0;
    while c < 4 {
        // Outward step and the rectangle-edge cell for this corner.
        let (ca, da) = if c & 1 != 0 {
            ((a0 + w - 1) as i32, 1)
        } else {
            (a0 as i32, -1)
        };
        let (cb, db) = if c & 2 != 0 {
            ((b0 + h - 1) as i32, 1)
        } else {
            (b0 as i32, -1)
        };
        let s1 = occ(ca + da, cb);
        let s2 = occ(ca, cb + db);
        corner[c] = if s1 != 0 && s2 != 0 {
            0
        } else {
            3 - (s1 + s2 + occ(ca + da, cb + db))
        };
        c += 1;
    }
    let o = &AO_VORDER[dir];
    (corner[o[0] as usize]
        | (corner[o[1] as usize] << 2)
        | (corner[o[2] as usize] << 4)
        | (corner[o[3] as usize] << 6)) as u8
}

/// Map a plane cell (a, b) to local block coords for the plane's direction.
#[inline]
fn cell_to_local(dir: usize, plane: usize, a: usize, b: usize) -> (usize, usize, usize) {
    match dir {
        0 | 1 => (plane, a, b), // x-plane: lx=plane, ly=a, lz=b
        2 | 3 => (a, plane, b), // y-plane: ly=plane, lx=a, lz=b
        _ => (a, b, plane),     // z-plane: lz=plane, lx=a, ly=b
    }
}

/// 2D greedy merge of one `dir`-plane into maximal rectangles (capped MAX_MERGE
/// per axis), appended to the MESH_FACES scratch. The packed (w,h) is
/// (a-extent, b-extent); cell_to_local + emit_face agree on the axis mapping.
#[optimize(speed)]
fn greedy_plane(
    s: usize,
    dir: usize,
    plane: usize,
    a_dim: usize,
    b_dim: usize,
    mut n: usize,
) -> usize {
    // Record where this plane's faces start (both mesh paths call planes in
    // ascending order, so this single hook keeps the ranges sorted).
    let bound_i = PL_OFF[dir] + plane;
    unsafe {
        MESH_PLANE_START[bound_i] = n as u16;
        MESH_PLANE_BOUNDS[bound_i] = 0;
    }
    // dir 3 is -Y and plane 0 is the world floor: it can never show a face, and
    // skipping it outright saves a whole 16x16 mask build per chunk.
    if dir == 3 && plane == 0 {
        return n;
    }
    // Most planes are entirely interior or entirely open and carry no faces at
    // all; the merge would otherwise scan every cell of them looking for a seed.
    if !build_mask(s, dir, plane, a_dim, b_dim) {
        return n;
    }
    // AO samples the block plane one step along the face normal. Resolve that
    // plane's MESH_SCRATCH base + a/b strides once here; if it falls outside the
    // chunk (a face on the outer shell) every corner is fully lit.
    //   dir 0|1 x-planes: a=ly (stride 256) b=lz (16), plane=lx (1)
    //   dir 2|3 y-planes: a=lx (1)          b=lz (16), plane=ly (256)
    //   dir 4|5 z-planes: a=lx (1)          b=ly (256), plane=lz (16)
    let (sa, sb, pstride, pdim) = match dir {
        0 | 1 => (CWU * CWU, CWU, 1, CWU),
        2 | 3 => (1, CWU, CWU * CWU, unsafe { MESH_YHI } + 1),
        _ => (1, CWU * CWU, CWU, CWU),
    };
    let po = plane as i32 + if dir & 1 == 0 { 1 } else { -1 };
    let ob = if po >= 0 && (po as usize) < pdim {
        (po as usize) * pstride
    } else {
        usize::MAX
    };
    let mut amin = 127usize;
    let mut amax = 0usize;
    let mut bmin = 127usize;
    let mut bmax = 0usize;
    // Only rows build_mask found a face cell in are visited, in ascending
    // order. A merge only clears rows at or below its seed row, so a listed
    // row it emptied reads as zero here and is skipped.
    let mut pending_rows = unsafe { FMASK_ROWS };
    while !pending_rows.is_empty() {
        let b0 = pending_rows.trailing_zeros() as usize;
        pending_rows.clear(b0);
        // Seeds come from the row's cell bitmap: the next set bit is the next
        // unconsumed face cell, so empty cells are never read.
        let mut row_bits = unsafe { FMASK_BITS[b0] };
        while !row_bits.is_empty() {
            let a0 = row_bits.trailing_zeros() as usize;
            let cell = unsafe { FMASK[b0 * a_dim + a0] };
            if cell == 0 {
                // Cannot happen (bits and cells are cleared together); stay
                // safe rather than spin.
                row_bits.clear(a0);
                continue;
            }
            let cap = unsafe { MESH_CAP };
            let mut w = 1;
            while w < cap && a0 + w < a_dim && unsafe { FMASK[b0 * a_dim + a0 + w] } == cell {
                w += 1;
            }
            let mut h = 1;
            let cap_h = if cap < MAX_MERGE_H { cap } else { MAX_MERGE_H };
            'grow: while h < cap_h && b0 + h < b_dim {
                let mut aa = 0;
                while aa < w {
                    if unsafe { FMASK[(b0 + h) * a_dim + a0 + aa] } != cell {
                        break 'grow;
                    }
                    aa += 1;
                }
                h += 1;
            }
            let span = Mask128::range(a0, a0 + w);
            let mut bb = 0;
            while bb < h {
                let mut aa = 0;
                while aa < w {
                    unsafe { FMASK[(b0 + bb) * a_dim + a0 + aa] = 0 };
                    aa += 1;
                }
                unsafe { FMASK_BITS[b0 + bb] = FMASK_BITS[b0 + bb].and_not(span) };
                bb += 1;
            }
            row_bits = row_bits.and_not(span);
            let ao = if ob == usize::MAX {
                AO_LIT
            } else {
                face_ao(ob, sa, sb, a_dim, b_dim, dir, a0, b0, w, h)
            };
            let (lx, ly, lz) = cell_to_local(dir, plane, a0, b0);
            n = push_face(n, lx, ly, lz, dir, (cell & 0x7F) as u8, w, h, cell >> 7, ao);
            amin = amin.min(a0);
            amax = amax.max(a0 + w);
            bmin = bmin.min(b0);
            bmax = bmax.max(b0 + h);
        }
    }
    unsafe {
        MESH_PLANE_BOUNDS[bound_i] =
            amin as u32 | ((amax as u32) << 8) | ((bmin as u32) << 16) | ((bmax as u32) << 24);
    }
    n
}

/// (plane a-dim, plane b-dim, number of planes) for a face direction. A plane
/// covers a_dim*b_dim cells; greedy_plane meshes one plane.
#[inline]
fn dir_dims(dir: usize) -> (usize, usize, usize) {
    // The y extent is clipped to the chunk's highest non-air layer: terrain tops
    // out well below CHU=128, and scanning the empty air above it was pure cost in
    // BOTH the mask build and the greedy merge. Whichever of a/b/plane maps to ly
    // for this direction is the one that shrinks.
    let hy = unsafe { MESH_YHI } + 1;
    match dir {
        0 | 1 => (hy, CWU, CWU), // x-planes: a=ly b=lz(16), 16 of them (lx)
        2 | 3 => (CWU, CWU, hy), // y-planes: a=lx(16) b=lz(16), hy of them (ly)
        _ => (CWU, hy, CWU),     // z-planes: a=lx(16) b=ly, 16 of them (lz)
    }
}

/// Fill the plane-start table for the planes a clipped `dir` never visits, so
/// the renderer's `POOL_PLANE_START[off + lo ..= off + hi + 1]` slicing stays
/// valid (they are all empty ranges at `n`).
fn pad_plane_starts(dir: usize, from: usize, n: usize) {
    // A completed-direction sentinel has no planes to pad. Keep this guard as a
    // last line of defence against corrupting or indexing past the range table.
    if dir >= PL_N.len() {
        #[cfg(feature = "emulator-telemetry")]
        crate::telemetry::debug_log("voxide: invalid mesh direction");
        return;
    }
    let mut p = from;
    let end = PL_N[dir];
    while p <= end {
        unsafe {
            MESH_PLANE_START[PL_OFF[dir] + p] = n as u16;
            if p < end {
                MESH_PLANE_BOUNDS[PL_OFF[dir] + p] = 0;
            }
        }
        p += 1;
    }
}

/// Derive bounds from the completed face ranges themselves. This is the
/// authoritative pass: incremental mesh cursors can leave a zero cache entry
/// for a non-empty copied/padded range, and treating that as empty caused whole
/// strips of title/game terrain to disappear.
fn rebuild_plane_bounds() {
    let mut dir = 0usize;
    while dir < 6 {
        let off = PL_OFF[dir];
        let mut plane = 0usize;
        while plane < PL_N[dir] {
            let start = unsafe { MESH_PLANE_START[off + plane] } as usize;
            let end = unsafe { MESH_PLANE_START[off + plane + 1] } as usize;
            if start == end {
                unsafe { MESH_PLANE_BOUNDS[off + plane] = 0 };
                plane += 1;
                continue;
            }
            let mut amin = 127usize;
            let mut amax = 0usize;
            let mut bmin = 127usize;
            let mut bmax = 0usize;
            let mut k = start;
            while k < end {
                let f = unsafe { MESH_FACES[k] };
                let lx = (f & 15) as usize;
                let ly = ((f >> 4) & 127) as usize;
                let lz = ((f >> 11) & 15) as usize;
                let w = ((f >> 25) & 15) as usize + 1;
                let h = ((f >> 29) & 7) as usize + 1;
                let (a, b) = match dir {
                    0 | 1 => (ly, lz),
                    2 | 3 => (lx, lz),
                    _ => (lx, ly),
                };
                amin = amin.min(a);
                amax = amax.max(a + w);
                bmin = bmin.min(b);
                bmax = bmax.max(b + h);
                k += 1;
            }
            unsafe {
                MESH_PLANE_BOUNDS[off + plane] = amin as u32
                    | ((amax as u32) << 8)
                    | ((bmin as u32) << 16)
                    | ((bmax as u32) << 24);
            }
            plane += 1;
        }
        dir += 1;
    }
}

/// Far LOD mesh: top faces only, at two-block cells, from the decoded chunk's
/// column heightfield (SKY_TOP, the highest meshable block per column).
///
/// Each 2x2 group of columns becomes one cell at the height of its tallest
/// column, carrying that column's top block; runs of equal (height, block)
/// along x merge into one face up to the ordinary merge cap. Faces are written
/// plane by plane (y ascending) so the renderer's per-plane ranges hold, the
/// five other directions get empty ranges, and every face is skylit with no
/// ambient occlusion. The result is a plain face list: the renderer draws it
/// exactly as it draws a near chunk's top faces.
#[optimize(size)]
fn mesh_lod_tops() -> usize {
    const CELLS: usize = CWU / 2;
    let mut cell_h = [0u8; CELLS * CELLS];
    let mut cell_b = [AIR; CELLS * CELLS];
    let mut j = 0;
    while j < CELLS {
        let mut i = 0;
        while i < CELLS {
            let mut best_h = 0u8;
            let mut best_col = 0usize;
            let mut dz = 0;
            while dz < 2 {
                let mut dx = 0;
                while dx < 2 {
                    let col = (j * 2 + dz) * CWU + (i * 2 + dx);
                    // Ground, not canopy: a tree's top at two-block cells is
                    // an unsupported plate that reads as a shard floating in
                    // the sky (the near ring draws trees whole; beyond it
                    // they end, as they did at FAR_SIDE_Z before).
                    let mut h = unsafe { SKY_TOP[col] };
                    while h > 0 {
                        let b = unsafe { MESH_SCRATCH[lidx(col % CWU, h as usize, col / CWU)] };
                        if b == LEAVES || b == WOOD {
                            h -= 1;
                        } else if unsafe { BCLASS[b as usize] } & CLS_MESH != 0 {
                            break;
                        } else {
                            h -= 1;
                        }
                    }
                    if h >= best_h {
                        best_h = h;
                        best_col = col;
                    }
                    dx += 1;
                }
                dz += 1;
            }
            cell_h[j * CELLS + i] = best_h;
            cell_b[j * CELLS + i] =
                unsafe { MESH_SCRATCH[lidx(best_col % CWU, best_h as usize, best_col / CWU)] };
            i += 1;
        }
        j += 1;
    }
    let mut n = 0usize;
    let top_light = LIGHT_BUCKETS - 1;
    // Skirts: where a cell's neighbour is lower, the wall between them is
    // visible from the low side, and without it a terraced hill reads as
    // plates floating over haze. One face per height step per neighbour,
    // stored in the plane order the renderer expects (x-faces by lx, z-faces
    // by lz). Chunk borders have no neighbour data and stay open.
    let cell_at = |i: usize, j: usize| -> (usize, u8) {
        (cell_h[j * CELLS + i] as usize, cell_b[j * CELLS + i])
    };
    // dir 0: +x wall of cell (i, j) faces the lower cell (i+1, j); lives on
    // plane lx = 2i+1. dir 1: -x wall faces (i-1, j); plane lx = 2i.
    let mut dir = 0usize;
    while dir < 2 {
        unsafe { MESH_DIR_START[dir] = n as u16 };
        let mut plane = 0usize;
        while plane < CWU {
            unsafe { MESH_PLANE_START[PL_OFF[dir] + plane] = n as u16 };
            let (i, ni) = if dir == 0 {
                (plane / 2, plane / 2 + 1)
            } else {
                (plane / 2, plane / 2)
            };
            let on_plane = if dir == 0 {
                plane & 1 == 1 && ni < CELLS
            } else {
                plane & 1 == 0 && i > 0
            };
            if on_plane {
                let mut j = 0;
                while j < CELLS {
                    let (h, b) = cell_at(i, j);
                    let (nh, _) = if dir == 0 {
                        cell_at(ni, j)
                    } else {
                        cell_at(i - 1, j)
                    };
                    if h > nh && n < MAX_FACES {
                        let step = (h - nh).min(MAX_MERGE);
                        unsafe {
                            MESH_FACES[n] = pack(plane, nh + 1, j * 2, dir, b, step, 2);
                            MESH_AO[n] = AO_LIT as u16 | (top_light << 8);
                        }
                        n += 1;
                    }
                    j += 1;
                }
            }
            plane += 1;
        }
        unsafe { MESH_PLANE_START[PL_OFF[dir] + CWU] = n as u16 };
        dir += 1;
    }
    unsafe { MESH_DIR_START[2] = n as u16 };
    // Tops: 2D greedy over the cell grid, one plane (height) at a time. A run
    // along x extends down z while the next row repeats it exactly.
    let mut used = [false; CELLS * CELLS];
    let mut plane = 0usize;
    while plane < CHU {
        unsafe { MESH_PLANE_START[PL_OFF[2] + plane] = n as u16 };
        let mut j = 0;
        while j < CELLS {
            let mut i = 0;
            while i < CELLS {
                let b = cell_b[j * CELLS + i];
                if used[j * CELLS + i]
                    || cell_h[j * CELLS + i] as usize != plane
                    || unsafe { BCLASS[b as usize] } & CLS_MESH == 0
                {
                    i += 1;
                    continue;
                }
                let mut run = 1;
                while i + run < CELLS
                    && !used[j * CELLS + i + run]
                    && cell_h[j * CELLS + i + run] as usize == plane
                    && cell_b[j * CELLS + i + run] == b
                    && run * 2 + 2 <= MAX_MERGE
                {
                    run += 1;
                }
                let mut rows = 1;
                'grow: while j + rows < CELLS && rows * 2 + 2 <= MAX_MERGE_H {
                    let mut k = 0;
                    while k < run {
                        let c = (j + rows) * CELLS + i + k;
                        if used[c] || cell_h[c] as usize != plane || cell_b[c] != b {
                            break 'grow;
                        }
                        k += 1;
                    }
                    rows += 1;
                }
                let mut r = 0;
                while r < rows {
                    let mut k = 0;
                    while k < run {
                        used[(j + r) * CELLS + i + k] = true;
                        k += 1;
                    }
                    r += 1;
                }
                if n < MAX_FACES {
                    unsafe {
                        // Skylight rides in the AO word, as push_face stores it.
                        MESH_FACES[n] = pack(i * 2, plane, j * 2, 2, b, run * 2, rows * 2);
                        MESH_AO[n] = AO_LIT as u16 | (top_light << 8);
                    }
                    n += 1;
                }
                i += run;
            }
            j += 1;
        }
        plane += 1;
    }
    unsafe { MESH_PLANE_START[PL_OFF[2] + CHU] = n as u16 };
    unsafe { MESH_DIR_START[3] = n as u16 };
    pad_plane_starts(3, 0, n);
    // dir 4: +z wall of cell (i, j) faces the lower (i, j+1); plane lz = 2j+1.
    // dir 5: -z wall faces (i, j-1); plane lz = 2j.
    let mut dir = 4usize;
    while dir < 6 {
        unsafe { MESH_DIR_START[dir] = n as u16 };
        let mut plane = 0usize;
        while plane < CWU {
            unsafe { MESH_PLANE_START[PL_OFF[dir] + plane] = n as u16 };
            let j = plane / 2;
            let on_plane = if dir == 4 {
                plane & 1 == 1 && j + 1 < CELLS
            } else {
                plane & 1 == 0 && j > 0
            };
            if on_plane {
                let mut i = 0;
                while i < CELLS {
                    let (h, b) = cell_at(i, j);
                    let (nh, _) = if dir == 4 {
                        cell_at(i, j + 1)
                    } else {
                        cell_at(i, j - 1)
                    };
                    if h > nh && n < MAX_FACES {
                        let step = (h - nh).min(MAX_MERGE_H);
                        unsafe {
                            MESH_FACES[n] = pack(i * 2, nh + 1, plane, dir, b, 2, step);
                            MESH_AO[n] = AO_LIT as u16 | (top_light << 8);
                        }
                        n += 1;
                    }
                    i += 1;
                }
            }
            plane += 1;
        }
        unsafe { MESH_PLANE_START[PL_OFF[dir] + CWU] = n as u16 };
        dir += 1;
    }
    unsafe { MESH_DIR_START[6] = n as u16 };
    rebuild_plane_bounds();
    n
}

/// 2D greedy-mesh ONE face direction of chunk `s` into the scratch, from index n.
fn mesh_dir(s: usize, dir: usize, mut n: usize) -> usize {
    let (a_dim, b_dim, num_planes) = dir_dims(dir);
    if dir < 2 {
        // x-planes: a=ly, b=lz (CWU)
        let mut lx = 0;
        while lx < num_planes {
            n = greedy_plane(s, dir, lx, a_dim, b_dim, n);
            lx += 1;
        }
    } else if dir < 4 {
        // y-planes: a=lx (CWU), b=lz (CWU)
        let mut ly = 0;
        while ly < num_planes {
            n = greedy_plane(s, dir, ly, a_dim, b_dim, n);
            ly += 1;
        }
    } else {
        // z-planes: a=lx (CWU), b=ly
        let mut lz = 0;
        while lz < num_planes {
            n = greedy_plane(s, dir, lz, a_dim, b_dim, n);
            lz += 1;
        }
    }
    n
}

/// Give slot `p` an arena region of at least `n` faces and return how many
/// faces it can hold (`n`, unless the arena is full even after compacting).
///
/// A region that already fits is kept, so an edit that changes a few faces
/// rewrites in place. Otherwise the slot's old region is dropped (its faces
/// were already copied into the mesh scratch) and a new one is found: first
/// the lowest gap between live regions, then, failing that, the live regions
/// are slid down to the bottom of the arena and the space above them is used.
/// Regions are only ever read through POOL_BASE, so moving one is invisible
/// to the renderer and to a streaming commit already part-way through its copy.
#[inline(never)]
fn arena_alloc(p: usize, n: usize) -> usize {
    let mut got = arena_alloc_inner(p, n);
    if crate::duo::ON {
        while got < n && duo_shed(unsafe { POOL_OWNER[p] }) {
            unsafe { POOL_CAP[p] = 0 };
            got = arena_alloc_inner(p, n);
        }
    }
    #[cfg(feature = "ram-stress")]
    arena_check(p, got);
    got
}

/// Every held region inside the arena and disjoint from the others, and every
/// published slot's plane table inside its own region.
#[cfg(feature = "ram-stress")]
fn arena_check(p: usize, got: usize) {
    unsafe {
        let mut bad = 0u32;
        if (POOL_CAP[p] as usize) < got {
            bad += 1;
        }
        let mut a = 0;
        while a < pool() {
            let (ba, ca) = (POOL_BASE[a] as usize, POOL_CAP[a] as usize);
            if ca != 0 {
                if ba + ca > ARENA_FACES {
                    bad += 1;
                }
                let mut b = a + 1;
                while b < pool() {
                    let (bb, cb) = (POOL_BASE[b] as usize, POOL_CAP[b] as usize);
                    if cb != 0 && ba < bb + cb && bb < ba + ca {
                        bad += 1;
                    }
                    b += 1;
                }
            }
            a += 1;
        }
        let mut s = 0;
        while s < chunks() {
            let q = CHUNKS[s].face_slot;
            if CHUNKS[s].loaded && q != NO_SLOT && q as usize != p {
                let q = q as usize;
                let (b0, c0) = (POOL_BASE[q] as usize, POOL_CAP[q] as usize);
                let mut e = 0;
                while e < PL_TOTAL {
                    let v = POOL_PLANE_START[q][e] as usize;
                    if v < b0 || v > b0 + c0 {
                        bad += 1;
                        break;
                    }
                    e += 1;
                }
            }
            s += 1;
        }
        ARENA_BAD += bad;
    }
}

#[inline(always)]
fn arena_alloc_inner(p: usize, n: usize) -> usize {
    unsafe {
        if POOL_CAP[p] as usize >= n {
            return n;
        }
        POOL_CAP[p] = 0;
        // Regions still held by released slots are free space now.
        let mut q = 0;
        while q < pool() {
            if POOL_OWNER[q] == usize::MAX {
                POOL_CAP[q] = 0;
            }
            q += 1;
        }
        // Small slack so the next edit of this chunk usually fits in place.
        let want = ((n + 32) & !15).min(ARENA_FACES);
        // Live regions in address order (at most POOL of them).
        let mut order = [0usize; POOL];
        let mut nl = 0;
        let mut q = 0;
        while q < pool() {
            if POOL_CAP[q] != 0 {
                let mut k = nl;
                while k > 0 && POOL_BASE[order[k - 1]] > POOL_BASE[q] {
                    order[k] = order[k - 1];
                    k -= 1;
                }
                order[k] = q;
                nl += 1;
            }
            q += 1;
        }
        // First fit.
        let mut cur = 0usize;
        let mut k = 0;
        while k <= nl {
            let next = if k < nl {
                POOL_BASE[order[k]] as usize
            } else {
                ARENA_FACES
            };
            if next - cur >= want {
                POOL_BASE[p] = cur as Ix;
                POOL_CAP[p] = want as Ix;
                return n;
            }
            if k < nl {
                cur = next + POOL_CAP[order[k]] as usize;
            }
            k += 1;
        }
        // Compact: slide every live region down, in address order, so the
        // copies never overwrite a region that has not moved yet.
        ARENA_COMPACTS += 1;
        // A region keeps the size of the biggest mesh it ever held, and a slot goes
        // from chunk to chunk with it: half the arena could be held for nothing,
        // and the next mesh was cut short, a chunk without its ground. Give back
        // what a mesh on show does not use. (One still being copied in has no
        // count yet.)
        let mut k = 0;
        while k < nl {
            let q = order[k];
            let o = POOL_OWNER[q];
            if o != usize::MAX && CHUNKS[o].face_slot as usize == q {
                POOL_CAP[q] = POOL_CAP[q].min((POOL_NFACE[q] as Ix + 32) & !15);
            }
            k += 1;
        }
        let mut cur = 0usize;
        let mut k = 0;
        while k < nl {
            let q = order[k];
            let b = POOL_BASE[q] as usize;
            let c = POOL_CAP[q] as usize;
            if b != cur {
                let mut i = 0;
                while i < c {
                    ARENA_F[cur + i] = ARENA_F[b + i];
                    ARENA_S[cur + i] = ARENA_S[b + i];
                    i += 1;
                }
                POOL_BASE[q] = cur as Ix;
                let delta = (b - cur) as Ix;
                let mut e = 0;
                while e < PL_TOTAL {
                    POOL_PLANE_START[q][e] = POOL_PLANE_START[q][e].wrapping_sub(delta);
                    e += 1;
                }
            }
            cur += c;
            k += 1;
        }
        let room = ARENA_FACES - cur;
        POOL_BASE[p] = cur as Ix;
        if room >= want {
            POOL_CAP[p] = want as Ix;
            return n;
        }
        POOL_CAP[p] = room as Ix;
        ARENA_SHORT += 1;
        room.min(n)
    }
}

/// Faces the arena had no room for, by chunk. Such a chunk is meshed again when
/// a player gets somewhere else, which frees some, or once there is room
/// (`cut_tick`).
static mut MESH_CUT: [u16; NCHUNKS] = [0; NCHUNKS];
/// Frames until `cut_tick` looks again.
static mut CUT_WAIT: u8 = 0;

/// Faces the arena could still take after compacting.
fn arena_spare() -> usize {
    unsafe {
        let mut used = 0;
        let mut q = 0;
        while q < pool() {
            let o = POOL_OWNER[q];
            if o != usize::MAX {
                // As compacting counts: a mesh on show keeps what it uses.
                let cap = POOL_CAP[q] as usize;
                used += if CHUNKS[o].face_slot as usize == q { cap.min((POOL_NFACE[q] as usize + 32) & !15) } else { cap };
            }
            q += 1;
        }
        ARENA_FACES.saturating_sub(used)
    }
}

/// Make good what was left out for want of room while the players stand still, too:
/// nothing else would do so before one of them walks off.
#[inline(never)]
#[optimize(size)]
fn cut_tick() {
    unsafe {
        CUT_WAIT = CUT_WAIT.wrapping_add(1);
        if CUT_WAIT % 64 != 0 || MESH_S != usize::MAX {
            return;
        }
        let spare = arena_spare();
        let mut s = 0;
        while s < chunks() {
            if MESH_CUT[s] != 0 && spare >= MESH_CUT[s] as usize + 32 {
                MESH_CUT[s] = 0;
                if CHUNKS[s].loaded {
                    CHUNKS[s].dirty = true;
                    return;
                }
            }
            s += 1;
        }
        // Splitscreen's extra chunks, one at a time and seldom.
        if crate::duo::ON && CUT_WAIT == 0 && WANT_MAX < NCHUNKS && spare >= 1500 && rle::spare() >= 2 * rle::BLK_BUDGET {
            WANT_MAX += 1;
        }
    }
}

fn mesh_cut_again() {
    unsafe {
        let mut s = 0;
        while s < chunks() {
            if MESH_CUT[s] != 0 {
                MESH_CUT[s] = 0;
                CHUNKS[s].dirty |= CHUNKS[s].loaded;
            }
            s += 1;
        }
    }
}

/// Clamp the scratch plane table to the `n` faces the arena could take (only
/// reached when arena_alloc had to cut a mesh short).
fn clamp_plane_starts(n: usize) {
    unsafe {
        let mut q = 0;
        while q < PL_TOTAL {
            if MESH_PLANE_START[q] as usize > n {
                MESH_PLANE_START[q] = n as u16;
            }
            q += 1;
        }
        let mut d = 0;
        while d < 7 {
            if MESH_DIR_START[d] as usize > n {
                MESH_DIR_START[d] = n as u16;
            }
            d += 1;
        }
    }
}

/// Which sides of each 16-block-high section of a meshed chunk are joined
/// through see-through cells (vis.rs), taken from the same decode as the mesh.
static mut POOL_CONN: [[crate::vis::Conn; crate::vis::SECTIONS]; POOL] =
    [[crate::vis::OPEN; crate::vis::SECTIONS]; POOL];
/// The visible sections of the chunks around the camera, and what they were
/// worked out for: the camera's chunk and section, and each chunk's slot.
static mut VIS_MASK: [u8; crate::vis::W * crate::vis::W] = [0xFF; crate::vis::W * crate::vis::W];
static mut VIS_KEY: (i32, i32, i32, [u8; crate::vis::W * crate::vis::W]) =
    (0, 0, -1, [255; crate::vis::W * crate::vis::W]);

#[inline(never)]
#[optimize(size)]
fn connect_sections(p: usize) {
    unsafe {
        let cols = core::ptr::addr_of!(COL_SEE) as *const [u32; 4];
        let mut i = 0;
        while i < crate::vis::SECTIONS {
            POOL_CONN[p][i] = crate::vis::connect(cols, i);
            i += 1;
        }
        VIS_KEY.2 = -1;
    }
}

/// Bring VIS_MASK up to date with the camera and the ring. Nearly free unless
/// the camera entered another section or a mesh was committed.
#[inline(never)]
#[optimize(size)]
fn update_vis(cam: &Camera) {
    use crate::vis::{R, W};
    let (cx, cz) = (floor_div(cam.x, CW * BLOCK), floor_div(cam.z, CW * BLOCK));
    let sec = (cam.y >> 10).clamp(0, crate::vis::SECTIONS as i32 - 1);
    let mut slots = [255u8; W * W];
    let mut s = 0;
    unsafe {
        while s < chunks() {
            let c = &CHUNKS[s];
            let (x, z) = (c.cx - cx + R as i32, c.cz - cz + R as i32);
            if c.loaded && c.face_slot != NO_SLOT && x as u32 <= 2 * R as u32 && z as u32 <= 2 * R as u32 {
                slots[z as usize * W + x as usize] = c.face_slot as u8;
            }
            s += 1;
        }
        if VIS_KEY.0 != cx || VIS_KEY.1 != cz || VIS_KEY.2 != sec || VIS_KEY.3 != slots {
            VIS_KEY = (cx, cz, sec, slots);
            crate::vis::walk(
                sec as usize,
                &slots,
                &*core::ptr::addr_of!(POOL_CONN),
                &mut *core::ptr::addr_of_mut!(VIS_MASK),
            );
        }
    }
}

/// The visible sections of chunk (cx, cz), a bit each; all of them for a chunk
/// too far from the camera to have been worked out.
fn vis_mask(cx: i32, cz: i32) -> u32 {
    use crate::vis::{R, W};
    unsafe {
        let (x, z) = (cx - VIS_KEY.0 + R as i32, cz - VIS_KEY.1 + R as i32);
        if !CAVE_CULL || x as u32 > 2 * R as u32 || z as u32 > 2 * R as u32 {
            return 0xFF;
        }
        VIS_MASK[z as usize * W + x as usize] as u32
    }
}

/// Lever: test faces against the view's rectangle on their plane (viewrect.rs)
/// before the exact test. VOXIDE_VIEW_RECTS=0 goes back to 1.4's plane test.
pub const VIEW_RECTS: bool = match option_env!("VOXIDE_VIEW_RECTS") {
    Some(v) => v.as_bytes()[0] != b'0',
    None => true,
};
static mut VIEW_TABLE: crate::viewrect::Table =
    [[crate::viewrect::EMPTY; crate::viewrect::LEN]; 3];

static mut VIEW_SPANS: crate::viewrect::Spans =
    [(-crate::viewrect::N, crate::viewrect::N); 3];

/// Work out this frame's view rectangles from the camera's matrix (q12 rows:
/// right, up or down, forward).
#[inline(never)]
#[optimize(size)]
pub fn update_view_rects(cam: &Camera, rows: [[i32; 3]; 3]) {
    use crate::viewrect::ONE;
    let sub = ONE / BLOCK;
    let eye = [
        (cam.x & (BLOCK - 1)) * sub,
        (cam.y & (BLOCK - 1)) * sub,
        (cam.z & (BLOCK - 1)) * sub,
    ];
    // Tangents of the half angles, with four pixels to spare for the seam seal,
    // and the far plane a block further than the farthest face centre drawn.
    let tx = (crate::proj_cx() as i32 + 4) * 256 / PROJ_H;
    let ty = (crate::mid_y() as i32 + 4) * 256 / PROJ_H;
    let far = far::blocks() + 1;
    let mut c = [[0i32; 3]; 4];
    let mut i = 0;
    while i < 4 {
        let x = if i == 1 || i == 2 { tx } else { -tx };
        let y = if i >= 2 { ty } else { -ty };
        let mut k = 0;
        while k < 3 {
            // q12 * q8 * blocks -> ONEths: >> 10.
            c[i][k] = eye[k]
                + (((rows[2][k] << 8) + rows[0][k] * x + rows[1][k] * y) * far >> 10);
            k += 1;
        }
        i += 1;
    }
    unsafe {
        crate::viewrect::build(
            &mut *core::ptr::addr_of_mut!(VIEW_TABLE),
            &mut *core::ptr::addr_of_mut!(VIEW_SPANS),
            eye,
            &c,
        );
    }
}

/// Lever: draw only the sections the camera can see into (vis.rs).
/// Off: with the view rectangles it wins 13-24K cycles over deep, separate caves
/// (CAVE3, OPEN) and loses about 10K everywhere else. VOXIDE_CAVE_CULL=1.
const CAVE_CULL: bool = match option_env!("VOXIDE_CAVE_CULL") {
    Some(v) => v.as_bytes()[0] != b'0',
    None => false,
};

/// Copy the finished scratch mesh into chunk `s`'s pool slot (allocating one).
#[inline(never)]
fn commit_mesh_inner(s: usize, n: usize, scan_plants: bool) {
    rebuild_plane_bounds();
    unsafe {
        let slot = alloc_slot(s);
        if slot == NO_SLOT {
            // No pool room (POOL >= the render window, so this shouldn't happen).
            // Re-dirty before bailing: stream_tick clears `dirty` when it STARTS a
            // mesh, so dropping out here silently would leave the chunk loaded,
            // in range, unmeshed and unqueued -- invisible forever, with collision
            // still working off its blocks.
            CHUNKS[s].dirty = true;
            return;
        }
        let p = slot as usize;
        let got = arena_alloc(p, n);
        MESH_CUT[s] = (n - got) as u16;
        if got < n {
            clamp_plane_starts(got);
        }
        let n = got;
        let base = POOL_BASE[p] as usize;
        let mut i = 0;
        while i < n {
            ARENA_F[base + i] = MESH_FACES[i];
            ARENA_S[base + i] = MESH_AO[i];
            i += 1;
        }
        let mut d = 0;
        while d < 7 {
            POOL_DIR_START[p][d] = MESH_DIR_START[d];
            d += 1;
        }
        let mut q = 0;
        while q < PL_TOTAL {
            POOL_PLANE_START[p][q] = MESH_PLANE_START[q] as Ix + base as Ix;
            POOL_PLANE_BOUNDS[p][q] = MESH_PLANE_BOUNDS[q];
            q += 1;
        }
        POOL_NFACE[p] = n as u16;
        if CAVE_CULL {
            connect_sections(p);
        }
        #[cfg(not(target_arch = "mips"))]
        if n as u32 > FACES_PEAK {
            FACES_PEAK = n as u32;
        }
        if FAR_LOD && CHUNKS[s].face_lod == 1 {
            POOL_NPLANT[p] = 0;
        } else if scan_plants {
            // Record cross-sprite plant cells from the decoded scratch. Ordinary
            // cube edits leave this list untouched; only plant/small-block edits
            // need the full scan.
            let mut np = 0usize;
            // The SPEC bitmap (layer-major, columns ascending) lists every
            // light, plant and small-block cell, kept in step by decodes and
            // edits, in the order the full cell scan found them. Shaped blocks
            // go in first, then plants, so a full list drops tufts, not doors.
            let mut pass = 0;
            while pass < 2 {
                let mut ly = 0usize;
                while ly < CHU && np < MAX_PLANTS {
                    let mut w = 0usize;
                    while w < 8 && np < MAX_PLANTS {
                        let mut m = rle::SPEC[ly][w];
                        while m != 0 && np < MAX_PLANTS {
                            let col = w * 32 + m.trailing_zeros() as usize;
                            m &= m - 1;
                            let b = MESH_SCRATCH[ly * CWU * CWU + col];
                            if if pass == 0 {
                                is_small_block(b)
                            } else {
                                is_cross_plant(b)
                            } {
                                let (lx, lz) = (col & (CWU - 1), col >> 4);
                                POOL_PLANTS[p][np] = (lx as u32)
                                    | ((ly as u32) << 4)
                                    | ((lz as u32) << 11)
                                    | ((b as u32) << 15);
                                np += 1;
                            }
                        }
                        w += 1;
                    }
                    ly += 1;
                }
                pass += 1;
            }
            POOL_NPLANT[p] = np as u16;
        }
    }
}

fn commit_mesh(s: usize, n: usize) {
    commit_mesh_inner(s, n, true);
}

fn begin_stream_commit(s: usize) -> bool {
    rebuild_plane_bounds();
    let slot = reserve_stream_slot(s);
    if slot == NO_SLOT {
        unsafe { CHUNKS[s].dirty = true };
        return false;
    }
    unsafe {
        // The old mesh is shown while the new one is copied in beside it. Without
        // room for both the new one takes the old one's place, all in this frame:
        // cut short, the chunk had holes for as long as nobody walked off.
        let (p, old) = (slot as usize, CHUNKS[s].face_slot);
        let mut swap = false;
        if old != NO_SLOT && (POOL_CAP[p] as usize) < MESH_N {
            POOL_CAP[p] = 0;
            if arena_spare() < (MESH_N + 32) & !15 {
                CHUNKS[s].face_slot = NO_SLOT;
                POOL_OWNER[old as usize] = usize::MAX;
                swap = true;
            }
        }
        let got = arena_alloc(p, MESH_N);
        MESH_CUT[s] = (MESH_N - got) as u16;
        if got < MESH_N {
            clamp_plane_starts(got);
            MESH_N = got;
        }
        MESH_COMMIT_SLOT = slot;
        MESH_COMMIT_I = 0;
        MESH_PREP = 3;
        while swap && MESH_COMMIT_SLOT != NO_SLOT {
            stream_commit_tick(s, MESH_N);
        }
    }
    true
}

fn stream_commit_tick(s: usize, n: usize) {
    unsafe {
        if MESH_COMMIT_SLOT == NO_SLOT
            || POOL_OWNER[MESH_COMMIT_SLOT as usize] != s
            || !in_render_range(s)
        {
            CHUNKS[s].dirty = in_render_range(s);
            abort_stream_mesh();
            return;
        }
        let p = MESH_COMMIT_SLOT as usize;
        let base = POOL_BASE[p] as usize;
        let end = (MESH_COMMIT_I + STREAM_COMMIT_BATCH).min(n);
        let mut i = MESH_COMMIT_I;
        while i < end {
            ARENA_F[base + i] = MESH_FACES[i];
            ARENA_S[base + i] = MESH_AO[i];
            i += 1;
        }
        MESH_COMMIT_I = end;
        if end < n {
            return;
        }

        let mut d = 0usize;
        while d < 7 {
            POOL_DIR_START[p][d] = MESH_DIR_START[d];
            d += 1;
        }
        let mut q = 0usize;
        while q < PL_TOTAL {
            POOL_PLANE_START[p][q] = MESH_PLANE_START[q] as Ix + base as Ix;
            POOL_PLANE_BOUNDS[p][q] = MESH_PLANE_BOUNDS[q];
            q += 1;
        }
        POOL_NFACE[p] = n as u16;
        if CAVE_CULL {
            connect_sections(p);
        }
        #[cfg(not(target_arch = "mips"))]
        if n as u32 > FACES_PEAK {
            FACES_PEAK = n as u32;
        }
        let mut np = 0usize;
        while np < MESH_NPLANT {
            POOL_PLANTS[p][np] = MESH_PLANTS[np];
            np += 1;
        }
        // Sprites past the near ring are a few pixels each; the far LOD
        // carries none.
        POOL_NPLANT[p] = if FAR_LOD && CHUNKS[s].face_lod == 1 {
            0
        } else {
            MESH_NPLANT as u16
        };

        let old = CHUNKS[s].face_slot;
        CHUNKS[s].face_slot = MESH_COMMIT_SLOT;
        POOL_OWNER[p] = s;
        if old != NO_SLOT && old != MESH_COMMIT_SLOT {
            POOL_OWNER[old as usize] = usize::MAX;
        }
        MESH_COMMIT_SLOT = NO_SLOT;
        MESH_S = usize::MAX;
    }
}

/// Synchronous full remesh of chunk `s` (edits + boot). Streaming uses the
/// amortized per-direction path in `stream_tick`. Aborts any in-flight amortized
/// mesh first (it shares the scratch) and re-queues that chunk.
fn mesh_chunk(s: usize) {
    if unsafe { MESH_S != usize::MAX } {
        abort_stream_mesh();
    }
    set_mesh_lod(s);
    decode_to_mesh_scratch(s);
    build_sky_top(s, Reflow::Now); // skylight depends on the whole column, so it precedes meshing
    if FAR_LOD && unsafe { CHUNKS[s].face_lod } == 1 {
        let n = mesh_lod_tops();
        commit_mesh(s, n);
        unsafe { CHUNKS[s].dirty = false };
        return;
    }
    let mut n = 0usize;
    let mut dir = 0;
    while dir < 6 {
        unsafe { MESH_DIR_START[dir] = n as u16 };
        n = mesh_dir(s, dir, n);
        pad_plane_starts(dir, dir_dims(dir).2, n);
        dir += 1;
    }
    unsafe {
        MESH_DIR_START[6] = n as u16;
    }
    commit_mesh(s, n);
    unsafe { CHUNKS[s].dirty = false };
}

/// Queue a fast edit remesh. The block/collision state changes immediately,
/// while `mesh_edit_tick` builds the replacement mesh over several frames.
// Player edits waiting behind the one being meshed: a short FIFO so rapid
// mining gets one fast partial rebuild per block. Each queued edit starts
// only after the previous commit, so its plane-local copy always reads a
// committed mesh that already contains the earlier edits -- the correctness
// problem that used to force a slow full-rebuild fallback. Overflow (five
// edits inside ~2 frames) still falls back.
const EDIT_QN: usize = 4;
static mut EDIT_Q: [(usize, usize, usize, usize, u8, u8, bool); EDIT_QN] =
    [(0, 0, 0, 0, 0, 0, false); EDIT_QN];
static mut EDIT_Q_LEN: usize = 0;

/// True while any player-edit mesh work is outstanding; the main loop runs
/// burst streaming slices until it drains, so an edit never idles at the
/// one-slice tier with a stale mesh on screen.
pub fn edit_backlog() -> bool {
    unsafe { EDIT_MESH_S != usize::MAX || EDIT_Q_LEN > 0 }
}

#[inline(never)]
fn queue_mesh_edit(s: usize, lx: usize, ly: usize, lz: usize, old: u8, new: u8, sky_changed: bool) {
    unsafe {
        // The edit owns the shared scratch until its atomic commit. Resume any
        // interrupted streaming chunk from its dirty flag afterwards.
        if MESH_S != usize::MAX {
            abort_stream_mesh();
        }
        if EDIT_MESH_S != usize::MAX {
            // One partial is in flight: queue this edit behind it.
            if EDIT_Q_LEN < EDIT_QN {
                EDIT_Q[EDIT_Q_LEN] = (s, lx, ly, lz, old, new, sky_changed);
                EDIT_Q_LEN += 1;
            } else {
                // Queue full: the old fallback, one amortized full rebuild.
                CHUNKS[s].dirty = true;
            }
            return;
        }
        begin_mesh_edit(s, lx, ly, lz, old, new, sky_changed);
    }
}

#[inline(never)]
fn begin_mesh_edit(s: usize, lx: usize, ly: usize, lz: usize, old: u8, new: u8, sky_changed: bool) {
    unsafe {
        // A far-LOD mesh has no planes to patch: rebuild it whole.
        if CHUNKS[s].face_slot == NO_SLOT || (FAR_LOD && CHUNKS[s].face_lod == 1) {
            CHUNKS[s].dirty = true;
            EDIT_MESH_S = usize::MAX;
            return;
        }
        // Snapshot a full rebuild already owed to this chunk (an earlier
        // rapid-edit fallback, an aborted stream mesh). The partial rebuild
        // below copies unaffected plane ranges from the committed pool, which
        // predates that owed work -- so its commit must put the dirty flag
        // BACK rather than clear it, or those edits stay invisible until some
        // unrelated event re-dirties the chunk.
        EDIT_PENDING_FULL = CHUNKS[s].dirty;
        EDIT_SKY_CHANGED = sky_changed;
        EDIT_MESH_S = s;
        EDIT_MESH_OF = (CHUNKS[s].cx, CHUNKS[s].cz, CHUNKS[s].face_slot);
        EDIT_MESH_LX = lx;
        EDIT_MESH_LY = ly;
        EDIT_MESH_LZ = lz;
        EDIT_MESH_PHASE = 0;
        EDIT_MESH_DECODE = 0;
        EDIT_MESH_TOP = 0;
        EDIT_LIGHT_CHANGED |= is_light_source(old) || is_light_source(new);
        EDIT_PLANTS_CHANGED |= is_cross_plant(old)
            || is_small_block(old)
            || is_cross_plant(new)
            || is_small_block(new);
    }
}

/// Advance a queued player edit by one bounded step. Greedy merging never
/// crosses a plane, so only the planes touching the edited cell can change
/// topology or AO. The other plane ranges are copied from the committed mesh.
#[inline(never)]
fn mesh_edit_tick() {
    unsafe {
        let s = EDIT_MESH_S;
        if s == usize::MAX {
            return;
        }
        // The player may have walked off meanwhile: the chunk is gone or has given
        // its mesh back, and the planes to copy with it.
        let c = &CHUNKS[s];
        if !c.loaded || (c.cx, c.cz, c.face_slot) != EDIT_MESH_OF {
            CHUNKS[s].dirty = CHUNKS[s].loaded;
            MESH_SCRATCH_OWNER = usize::MAX;
            mesh_edit_next();
            return;
        }

        if EDIT_MESH_PHASE == 0 {
            if MESH_SCRATCH_OWNER != s {
                let end = (EDIT_MESH_DECODE + EDIT_DECODE_BATCH).min(CHUNK_VOL);
                if EDIT_MESH_DECODE == 0 {
                    col_masks_reset();
                }
                let mut top = EDIT_MESH_TOP;
                decode_blocks::<false>(s, EDIT_MESH_DECODE, end, &mut top);
                EDIT_MESH_TOP = top;
                EDIT_MESH_DECODE = end;
                if end < CHUNK_VOL {
                    return;
                }
                MESH_YHI = EDIT_MESH_TOP / (CWU * CWU);
                MESH_SCRATCH_OWNER = s;
            }
            EDIT_MESH_PHASE = 1;
        }

        if EDIT_MESH_PHASE == 1 {
            set_mesh_lod(s);
            // If phase 0 re-decoded the scratch (another chunk owned it),
            // SKY_TOP and LIGHT_ROWS still describe THAT chunk -- shading the
            // rebuilt planes from a stranger's skylight heights is what made
            // whole sections go dark on an ordinary block edit. Rebuild them
            // for this chunk. Only when the scratch was already ours (and no
            // light source moved) is the single-column refresh enough.
            if EDIT_MESH_DECODE != 0 || EDIT_LIGHT_CHANGED {
                build_sky_top(s, Reflow::Later);
            } else {
                build_sky_column(EDIT_MESH_LX, EDIT_MESH_LZ);
            }
            EDIT_MESH_POOL = CHUNKS[s].face_slot as usize;
            EDIT_MESH_DIR = 0;
            EDIT_MESH_N = 0;
            EDIT_MESH_PHASE = 2;
            return;
        }

        if EDIT_MESH_PHASE == 2 {
            let dir = EDIT_MESH_DIR;
            let coords = [
                EDIT_MESH_LX,
                EDIT_MESH_LX,
                EDIT_MESH_LY,
                EDIT_MESH_LY,
                EDIT_MESH_LZ,
                EDIT_MESH_LZ,
            ];
            let mut n = EDIT_MESH_N;
            MESH_DIR_START[dir] = n as u16;
            let (a_dim, b_dim, num_planes) = dir_dims(dir);
            let off = PL_OFF[dir];
            let mut plane = 0usize;
            while plane < PL_N[dir] {
                MESH_PLANE_START[off + plane] = n as u16;
                MESH_PLANE_BOUNDS[off + plane] = 0;
                if plane < num_planes {
                    if plane.abs_diff(coords[dir]) <= 1 {
                        n = greedy_plane(s, dir, plane, a_dim, b_dim, n);
                    } else {
                        MESH_PLANE_BOUNDS[off + plane] =
                            POOL_PLANE_BOUNDS[EDIT_MESH_POOL][off + plane];
                        let old_start = POOL_PLANE_START[EDIT_MESH_POOL][off + plane] as usize;
                        let old_end = POOL_PLANE_START[EDIT_MESH_POOL][off + plane + 1] as usize;
                        let mut i = old_start;
                        while i < old_end && n < MAX_FACES {
                            MESH_FACES[n] = ARENA_F[i];
                            MESH_AO[n] = ARENA_S[i];
                            n += 1;
                            i += 1;
                        }
                    }
                }
                plane += 1;
            }
            MESH_PLANE_START[off + PL_N[dir]] = n as u16;
            EDIT_MESH_N = n;
            EDIT_MESH_DIR += 1;
            if EDIT_MESH_DIR >= 6 {
                MESH_DIR_START[6] = n as u16;
                EDIT_MESH_PHASE = 3;
            }
            return;
        }

        commit_mesh_inner(s, EDIT_MESH_N, EDIT_PLANTS_CHANGED);
        // Leave the chunk dirty -- queueing an amortized full remesh behind
        // this fast partial one -- when (a) a full rebuild was already owed
        // (the pool ranges we copied predate it), (b) the skylight column
        // moved (light changed below the edit, outside the rebuilt planes), or
        // (c) a light source changed (its radius spans many planes). The
        // partial gives instant feedback; the follow-up makes light exact.
        // (d) a torch was still being reflooded: the partial carries that
        // torch's previous light, and the reflow will not necessarily remesh
        // this chunk itself.
        CHUNKS[s].dirty =
            EDIT_PENDING_FULL || EDIT_SKY_CHANGED || EDIT_LIGHT_CHANGED || MESH_LIGHT_STALE;
        mesh_edit_next();
    }
}

/// The edit in flight is over: start on the next one that is waiting.
#[inline(never)]
fn mesh_edit_next() {
    unsafe {
        EDIT_MESH_S = usize::MAX;
        EDIT_LIGHT_CHANGED = false;
        EDIT_PLANTS_CHANGED = false;
        EDIT_PENDING_FULL = false;
        EDIT_SKY_CHANGED = false;
        MESH_LIGHT_STALE = false;
        // Chain the next queued edit; its plane copy reads the mesh this
        // commit just published.
        while EDIT_Q_LEN > 0 && EDIT_MESH_S == usize::MAX {
            let (qs, qlx, qly, qlz, qold, qnew, qsky) = EDIT_Q[0];
            let mut i = 1;
            while i < EDIT_Q_LEN {
                EDIT_Q[i - 1] = EDIT_Q[i];
                i += 1;
            }
            EDIT_Q_LEN -= 1;
            begin_mesh_edit(qs, qlx, qly, qlz, qold, qnew, qsky);
        }
    }
}

// --- streaming ---

/// Generate the initial grid centred on the chunk containing (wx, wz), then
/// mesh everything (neighbours are loaded so border faces are correct).
/// Generate + mesh the boot ring around (wx, wz). `progress(done, total)` is
/// called after every generated/meshed chunk so the caller can draw a loading
/// bar (boot was ~10 seconds of black screen without one).
/// Boot prep for the menu-driven world load: block classes + centre the
/// streaming ring on the spawn. There is NO synchronous boot gen pass any
/// more -- the main menu pumps the ordinary recenter/gen_tick/stream_tick
/// machinery every frame, so the world assembles behind the menu instead of
/// behind a blocking loading bar.
#[inline(never)]
#[cfg_attr(target_arch = "mips", link_section = ".text.boot_only.voxide_world.prepare")]
pub fn boot_prepare(wx: i32, wz: i32) {
    init_block_class();
    unsafe {
        // Stamp the non-zero defaults the statics above gave up so their
        // initializers could be all-zero (.bss) -- see EMPTY_CHUNK/ARENA_S.
        let mut i = 0;
        while i < CHUNKS.len() {
            CHUNKS[i].face_slot = NO_SLOT;
            i += 1;
        }
        let mut f = 0;
        while f < ARENA_FACES {
            ARENA_S[f] = AO_LIT as u16;
            f += 1;
        }
        let mut f = 0;
        while f < MAX_FACES {
            MESH_AO[f] = AO_LIT as u16;
            f += 1;
        }
        PLAYER_CX = floor_div(wx, CW);
        PLAYER_CZ = floor_div(wz, CW);
        duo_forget();
        gather(wx, wz);
    }
}

/// Ensure the grid is centred on the player's chunk; (re)generate + mesh any
/// slot now holding a different chunk. Cheap when the player hasn't crossed a
/// boundary (every slot already matches its target).
/// Release pool slots whose owner chunk has left render range (re-meshes if it
/// returns). This is what keeps face RAM at POOL slots, not GRID^2.
fn free_far_slots() {
    unsafe {
        let mut p = 0;
        while p < pool() {
            let o = POOL_OWNER[p];
            if o != usize::MAX {
                if !in_render_range(o) {
                    CHUNKS[o].face_slot = NO_SLOT;
                    CHUNKS[o].dirty = true; // re-mesh on return to range
                    POOL_OWNER[p] = usize::MAX;
                } else if chunk_lod(o) != CHUNKS[o].face_lod {
                    CHUNKS[o].dirty = true; // crossed the near/far band -> re-mesh at new LOD
                }
            }
            p += 1;
        }
    }
}

/// The block column the loaded ring is around.
#[inline]
pub fn centre() -> (i32, i32) {
    unsafe { (PLAYER_BX, PLAYER_BZ) }
}

/// COMPILER BARRIER: every public entry point of the streaming state
/// machines is #[inline(never)]. Twice now, fat LTO has inlined one of these
/// into a caller's hot loop and cached the static-mut state in registers
/// across iterations -- the menu pump froze the gen state machine on
/// 2026-07-30, and the shipped build packed chunks from a garbage GEN_COL
/// (an out-of-bounds panic that froze the console seconds after boot). A
/// real call boundary forces the state to memory around every entry.
#[inline(never)]
pub fn recenter(wx: i32, wz: i32) {
    let pcx = floor_div(wx, CW);
    let pcz = floor_div(wz, CW);
    unsafe {
        // Two players take turns here, each in a chunk of their own: `stand` sees
        // which of them moved.
        if !crate::duo::ON && (PLAYER_CX, PLAYER_CZ) != (pcx, pcz) {
            mesh_cut_again();
        }
        PLAYER_CX = pcx;
        PLAYER_CZ = pcz;
        PLAYER_BX = wx;
        PLAYER_BZ = wz;
    }
    if crate::duo::ON {
        stand(crate::duo::seat(), wx, wz);
        duo_choose();
    }
    free_far_slots(); // give back slots of chunks now out of view
                      // Start the amortized gen of at most ONE missing chunk (gen_tick fills it over
                      // ~8 frames, then it meshes; all beyond the far plane, so it loads before it's
                      // seen). Only one gen runs at a time. Cheap when nothing is missing.
    unsafe {
        if GEN_S != usize::MAX {
            return; // a gen is already in flight; finish it first
        }
    }
    // Pick the NEAREST missing chunk so the chunks the player is about to see are
    // generated before the ones at the far edge of the ring.
    let half = if crate::duo::ON { -1 } else { far::grid() / 2 };
    let none = full_from();
    let mut best_d = none;
    let (mut best_cx, mut best_cz) = (0, 0);
    if crate::duo::ON {
        ring(|cx, cz| {
            if !resident(cx, cz) && chunk_gap(cx, cz) < best_d {
                best_d = chunk_gap(cx, cz);
                (best_cx, best_cz) = (cx, cz);
            }
            true
        });
    }
    let mut j = -half;
    while j <= half {
        let mut i = -half;
        while i <= half {
            let cx = pcx + i;
            let cz = pcz + j;
            let s = slot(cx, cz);
            let ok = unsafe { CHUNKS[s].loaded && CHUNKS[s].cx == cx && CHUNKS[s].cz == cz };
            if !ok {
                let mut d = chunk_gap(cx, cz);
                // A demo has to get its land in the order it had.
                if d < none && unsafe { EARLY_MAY.0 } {
                    d = d * 2 + behind(cx, cz) as i32 - none;
                }
                if d < best_d {
                    best_d = d;
                    best_cx = cx;
                    best_cz = cz;
                }
            }
            i += 1;
        }
        j += 1;
    }
    if best_d == i32::MAX {
        unsafe { early_start() };
    }
    if best_d != none {
        // The one made ahead goes first: most of it is done.
        let early = unsafe { EARLY && (GEN_CX - pcx).abs() <= half && (GEN_CZ - pcz).abs() <= half && !resident(GEN_CX, GEN_CZ) };
        if early {
            (best_cx, best_cz) = unsafe { (GEN_CX, GEN_CZ) };
        }
        // Start amortized gen of the nearest missing chunk (gen_tick fills it a
        // column-batch per frame). With RENDER_R one ring wider than the draw
        // distance, this chunk is beyond the far plane and finishes (gen + mesh)
        // before the player can see it -- smooth AND complete.
        let s = if crate::duo::ON {
            duo_claim(best_cx, best_cz)
        } else {
            slot(best_cx, best_cz)
        };
        unsafe {
            if MESH_S == s {
                abort_stream_mesh();
            }
            if MESH_SCRATCH_OWNER == s {
                MESH_SCRATCH_OWNER = usize::MAX;
            }
            if CHUNKS[s].face_slot != NO_SLOT {
                POOL_OWNER[CHUNKS[s].face_slot as usize] = usize::MAX;
                CHUNKS[s].face_slot = NO_SLOT;
            }
            CHUNKS[s].loaded = false; // air / unrendered until gen completes
            rle::free(s);
            CHUNKS[s].cx = best_cx;
            CHUNKS[s].cz = best_cz;
            CHUNK_SRC_N[s] = 0;
            GEN_S = s;
            EARLY = false;
            if !early {
                GEN_CX = best_cx;
                GEN_CZ = best_cz;
                GEN_COL = 0;
                GEN_PHASE = 0;
            }
        }
    }
    // Last, so no line above moves: the PGO profile is keyed by line offsets.
    #[cfg(feature = "ram-stress-blk")]
    rle::self_test_once();
}

/// Nothing is missing: begin the chunk straight ahead, which is the first the player
/// will want once he is over the line. It takes no memory, being made in the
/// generator's own; the far view builds there too, so not for one who stands still.
#[inline(never)]
#[optimize(size)]
unsafe fn early_start() {
    if crate::duo::ON || !cfg!(target_arch = "mips") {
        return;
    }
    let (x, z, still) = EARLY_STILL;
    EARLY_STILL = (PLAYER_BX, PLAYER_BZ, if (x, z) == (PLAYER_BX, PLAYER_BZ) { still.saturating_add(1) } else { 0 });
    if !EARLY_MAY.0 || still > 30 {
        EARLY = false;
        return;
    }
    let (_, _, sy, cy) = VIEW;
    let (dx, dz) = if sy.abs() > cy.abs() { (sy.signum(), 0) } else { (0, if cy < 0 { -1 } else { 1 }) };
    let (cx, cz) = (PLAYER_CX + 2 * dx, PLAYER_CZ + 2 * dz);
    if EARLY && (GEN_CX, GEN_CZ) == (cx, cz) {
        return;
    }
    // Its near side is 32 blocks off at the most, and 17 at the line.
    EARLY = chunk_gap(cx, cz) <= EARLY_GAP;
    (GEN_CX, GEN_CZ) = (cx, cz);
    (GEN_COL, GEN_PHASE) = (0, 0);
}
const EARLY_GAP: i32 = 28;

/// Whether chunks may be made ahead of the ring, and whether to go on with one now.
pub fn early_may(may: bool, now: bool) {
    unsafe { EARLY_MAY = (may, now) };
}

/// Is there work left on the chunk ahead?
#[inline]
pub fn early_work() -> bool {
    unsafe { EARLY && EARLY_MAY.1 && GEN_PHASE != 2 }
}

/// Does the generator need its memory? The far view may have it otherwise.
#[inline]
fn gen_busy() -> bool {
    unsafe { GEN_S != usize::MAX || EARLY }
}

/// Recentre on (bx, bz) and finish the chunk under it before returning.
///
/// `recenter` only STARTS one amortized gen, so anything that TELEPORTS the
/// player -- respawning at a bed on the far side of the ring -- returns with
/// the destination column still ungenerated. Everything that then reads the
/// terrain there gets AIR: `surface_y` falls back to the noise height, gravity
/// finds no floor, and the chunk finally generates around a player who has
/// been falling for a second. Blocking here costs the frame a normal chunk gen
/// (~38 ticks) and only ever happens on a teleport.
#[inline(never)]
pub fn ensure_loaded(bx: i32, bz: i32) {
    // Generous: a chunk is ~38 gen ticks, and the centre chunk is the nearest
    // missing one so recenter always picks it first.
    let mut guard = 0;
    while !column_loaded(bx, bz) && guard < 4096 {
        recenter(bx, bz);
        gen_tick();
        guard += 1;
    }
}

/// Advance the in-flight chunk gen by GEN_BATCH columns; finish + publish it when
/// all columns are done. Paired with recenter, this streams terrain in without
/// ever doing a whole chunk's gen in a single frame.
#[inline(never)]
pub fn gen_tick() {
    unsafe {
        if GEN_S == usize::MAX && !early_work() {
            return;
        }
        let s = GEN_S;
        // Four phases (columns, caves, chambers, decorate), each resumable, so a
        // chunk never lands as one lump in a single frame. Publishing used to do
        // the decoration pass AND pack all 16K blocks in one go, measured at 2
        // vblanks -- a visible share of the hitch when a chunk completed while
        // you were walking. Phase 3 is the pack; 4 is the V2 chamber pass
        // between the wanderers and the ores.
        match GEN_PHASE {
            0 => {
                let (ox, oz, from) = (GEN_CX * CW, GEN_CZ * CW, GEN_COL);
                GEN_COL = StreamStack::run(|| gen_columns(ox, oz, from, GEN_BATCH));
                if GEN_COL >= CHUNK_AREA {
                    // Caves need every column in place, and ores come after them
                    // so a vein can show in a cave wall (as in Alpha).
                    GEN_PHASE = if dim_of(GEN_CX * CW) == DIM_OVERWORLD && !crate::mode::flat() {
                        CAVE_I = 0;
                        CAVE_T = -1;
                        1
                    } else {
                        2
                    };
                    GEN_COL = 0;
                }
            }
            1 => {
                if cave_tick(GEN_CX, GEN_CZ, CAVE_BATCH) {
                    if crate::mode::alpha() && !crate::mode::sky() {
                        // Rooms after the tunnels, before the ores, so a vein
                        // can show in a chamber wall. Its own phase keeps a
                        // cavern off the frame that finished the wanderers.
                        chamber_init(GEN_CX, GEN_CZ);
                        GEN_PHASE = 4;
                    } else {
                        scatter_ores(&mut GEN_SCRATCH, GEN_CX, GEN_CZ);
                        GEN_PHASE = 2;
                    }
                }
            }
            4 => {
                if chamber_tick(GEN_CX, GEN_CZ, CHAMBER_BATCH) {
                    scatter_ores(&mut GEN_SCRATCH, GEN_CX, GEN_CZ);
                    GEN_PHASE = 2;
                }
            }
            2 => {
                let (cx, cz, from) = (GEN_CX, GEN_CZ, GEN_COL);
                if crate::mode::flat() && dim_of(GEN_CX * CW) == DIM_OVERWORLD {
                    GEN_COL = CHUNK_AREA;
                } else {
                    GEN_COL = StreamStack::run(|| decorate_columns(cx, cz, from, DECORATE_BATCH));
                }
                if GEN_COL >= CHUNK_AREA {
                    // Saved edits go onto the unpacked chunk, before the pack
                    // builds its runs (see replay_edits).
                    replay_edits(GEN_CX, GEN_CZ);
                    GEN_PHASE = 3;
                    GEN_COL = 0;
                }
            }
            _ => {
                // Multiple of 4 blocks: see pack_blocks.
                GEN_COL = pack_blocks(s, GEN_COL, PACK_BATCH);
                if GEN_COL == usize::MAX {
                    // No block RAM (rle::BLK_SHORT): drop the chunk; recenter
                    // starts it again.
                    GEN_S = usize::MAX;
                    GEN_PHASE = 0;
                    GEN_COL = 0;
                } else if GEN_COL >= CHUNK_VOL {
                    publish_chunk(s, GEN_CX, GEN_CZ);
                    GEN_S = usize::MAX;
                    GEN_PHASE = 0;
                    GEN_COL = 0;
                }
            }
        }
    }
}

/// Kinds of streaming slice (`next_slice`).
pub const SLICES: usize = 16;
pub const GEN_IDLE: usize = 0;
pub const MESH_IDLE: usize = 10;

/// What the next `gen_tick` or, with `mesh`, the next `stream_tick` will do: they
/// take from nothing to some milliseconds, and the frame has to know which.
#[inline(never)]
#[optimize(size)]
pub fn next_slice(mesh: bool) -> usize {
    unsafe {
        if !mesh {
            return if GEN_S == usize::MAX && !early_work() {
                GEN_IDLE
            } else if GEN_PHASE == 0 && GEN_COL == 0 {
                1
            } else {
                2 + GEN_PHASE as usize
            };
        }
        if torchlight::pending() {
            8
        } else if EDIT_MESH_S != usize::MAX {
            9
        } else if MESH_S == usize::MAX {
            let mut s = 0;
            while s < chunks() {
                if CHUNKS[s].loaded && CHUNKS[s].dirty && in_render_range(s) {
                    return 11;
                }
                s += 1;
            }
            MESH_IDLE
        } else if MESH_PREP == 0 {
            11
        } else if MESH_PREP == 1 {
            12
        } else if MESH_PREP == 3 {
            13
        } else if MESH_DIR == 2 || MESH_DIR == 3 {
            15
        } else {
            14
        }
    }
}

/// Is a chunk being made while the only meshes to do are ones out of date? They can
/// wait for it when it is a hole near the player: they are on screen as they are.
#[inline(never)]
#[optimize(size)]
pub fn only_stale() -> bool {
    unsafe {
        if crate::duo::ON || GEN_S == usize::MAX || MESH_S != usize::MAX || EDIT_MESH_S != usize::MAX {
            return false;
        }
        let mut s = 0;
        while s < chunks() {
            if CHUNKS[s].loaded && CHUNKS[s].dirty && CHUNKS[s].face_slot == NO_SLOT && in_render_range(s) {
                return false;
            }
            s += 1;
        }
        true
    }
}

/// Amortized streaming mesh: advance the in-flight chunk's mesh by a cell budget
/// per call, or claim the next dirty in-RANGE chunk. RENDER_R covers a ring 1
/// chunk WIDER than the draw distance, so a chunk meshes while it's still beyond
/// the far plane (lead time) -- the player never sees it half-built, and the cost
/// spreads over frames instead of freezing on a boundary cross.
/// `allow_claim` gates the costlier decode/light/commit stages to the first
/// slice of a frame. Plane meshing may use a second slice when the renderer's
/// measured quad load leaves room.
#[inline(never)]
pub fn stream_tick_claim(allow_claim: bool) {
    unsafe {
        ALLOW_CLAIM = allow_claim;
        if allow_claim {
            cut_tick();
        }
        StreamStack::run(stream_tick);
    }
}

/// The stack the generator and mesher run on: the whole scratchpad.
///
/// Streaming runs from the main loop after the frame's world pass and from the
/// title's world pump, never inside a render pass, so the scratchpad's other
/// users (the near clipper's polygon buffers and the face batch, see
/// main.rs) are dead while it runs. Their loops spill heavily, and a
/// scratchpad reload is one cycle where a main-RAM one stalls for about six.
/// The pack phase stays on the RAM stack: its misaligned-cursor guard prints
/// through the BIOS, which pushes onto whatever stack it is called on.
/// tools/stack_guard.py proves each call tree fits after every link.
type StreamStack = psx_rt::scratchpad::ScratchpadStack<0, 1024>;

/// Pending streaming work, split by urgency: `near` is work within one chunk of
/// the player (inside the ~21-block fog radius, so its absence is visible pop-in)
/// plus any in-flight player-edit remesh; `far` is the rest of the ring. Main
/// scales its per-frame slice count by these, so the machine spends peak budget
/// only when missing terrain could actually be seen, fills the outer ring at a
/// cheaper tier, and idles when caught up.
#[inline(never)]
pub fn stream_backlog() -> (u32, u32) {
    let mut near = 0u32;
    let mut far = 0u32;
    unsafe {
        // An in-flight edit rebuild rides the CHEAP tier: its chunk still
        // displays the pre-edit mesh, so nothing is visibly missing while the
        // partial completes -- at three slices that is ~4 frames from break to
        // visible hole, hidden behind the break animation. Charging the
        // 6-slice tier here was what pushed mining frames over the 30fps
        // quantum.
        if EDIT_MESH_S != usize::MAX {
            far += 1;
        }
        let mesh_s = MESH_S;
        if crate::duo::ON {
            ring(|cx, cz| {
                let s = slot(cx, cz);
                let there = resident(cx, cz);
                let holed = !there || CHUNKS[s].face_slot == NO_SLOT;
                if holed || mesh_s == s || CHUNKS[s].dirty {
                    // The ring ends where the view does: it is a hole he could
                    // see as soon as he is a few blocks nearer.
                    if holed && chunk_gap(cx, cz) < far::see() {
                        near += 1;
                    } else {
                        far += 1;
                    }
                }
                true
            });
            return (near, far);
        }
        let half = far::grid() / 2;
        let full = full_from();
        let mut j = -half;
        while j <= half {
            let mut i = -half;
            while i <= half {
                let cx = PLAYER_CX + i;
                let cz = PLAYER_CZ + j;
                let s = slot(cx, cz);
                let resident = CHUNKS[s].loaded && CHUNKS[s].cx == cx && CHUNKS[s].cz == cz;
                // A re-mesh in flight (MESH_S) keeps its old face_slot visible
                // and clears dirty at claim; count it so it cannot stall at the
                // idle tier mid-build.
                let pending = (!resident && chunk_gap(cx, cz) < full)
                    || mesh_s == s
                    || (resident && in_render_range(s) && (CHUNKS[s].dirty || CHUNKS[s].face_slot == NO_SLOT));
                if pending {
                    // URGENT means a hole the player could see: no mesh at all
                    // within one chunk. A re-dirty that still displays its old
                    // mesh (an edit's follow-up rebuild, an LOD flip) shows
                    // nothing wrong on screen while it waits, so it rides the
                    // cheap tier -- this is what keeps the 6-slice burst out of
                    // mining frames that are already paying for the edit.
                    let holed = !resident || CHUNKS[s].face_slot == NO_SLOT;
                    if holed && i.abs().max(j.abs()) <= 1 && chunk_gap(cx, cz) < far::see() {
                        near += 1;
                    } else {
                        far += 1;
                    }
                }
                i += 1;
            }
            j += 1;
        }
    }
    (near, far)
}

/// What a world that is loading is waiting on, for the loading screen.
#[derive(Copy, Clone, PartialEq, Eq)]
pub enum LoadStage {
    /// Some chunk of the ring is not generated yet.
    Terrain,
    /// Every chunk exists; the meshes are still being built.
    Meshes,
}

/// The stage of the ring around the player, from its real state: terrain until
/// every chunk of the ring is resident, meshes after that.
#[inline(never)]
#[optimize(size)] // a load, not a gameplay frame: its bytes are worth more than its cycles
pub fn load_stage() -> LoadStage {
    if crate::duo::ON {
        let mut all = true;
        ring(|cx, cz| {
            all = resident(cx, cz);
            all
        });
        return if all { LoadStage::Meshes } else { LoadStage::Terrain };
    }
    unsafe {
        let half = far::grid() / 2;
        let mut j = -half;
        while j <= half {
            let mut i = -half;
            while i <= half {
                let (cx, cz) = (PLAYER_CX + i, PLAYER_CZ + j);
                let s = slot(cx, cz);
                if !(CHUNKS[s].loaded && CHUNKS[s].cx == cx && CHUNKS[s].cz == cz) {
                    return LoadStage::Terrain;
                }
                i += 1;
            }
            j += 1;
        }
    }
    LoadStage::Meshes
}

/// How near to the player a missing chunk has to start before it is a hole he
/// could see, in blocks. The draw ends at DRAW_BLOCKS and its last two blocks are
/// solid fog, so terrain that appears there arrives as haze. The ring's new row
/// meets the player at exactly the far plane on every chunk crossing: on a
/// recorded walk 58 of the 65 frames with a hole open had it 14 to 16 blocks out,
/// and none had it nearer than 12.
// (far::see.)

/// Distance in blocks from the player's column to the nearest block of chunk
/// (cx, cz), by the larger of the two axes.
#[inline(always)]
fn chunk_gap(cx: i32, cz: i32) -> i32 {
    let gap = |(bx, bz): (i32, i32)| {
        let dx = (cx * CW - bx).max(bx - (cx * CW + CW - 1)).max(0);
        let dz = (cz * CW - bz).max(bz - (cz * CW + CW - 1)).max(0);
        dx.max(dz)
    };
    if crate::duo::ON {
        return (0..crate::duo::seats()).map(|s| gap(unsafe { STAND[s] })).min().unwrap_or(0);
    }
    gap(unsafe { (PLAYER_BX, PLAYER_BZ) })
}

/// Is most of a chunk behind the player? Of two that are as near, the one he looks at
/// goes first.
fn behind(cx: i32, cz: i32) -> bool {
    let (x, z, sy, cy) = unsafe { VIEW };
    let (dx, dz) = (cx * CW + CW / 2 - floor_div(x, BLOCK), cz * CW + CW / 2 - floor_div(z, BLOCK));
    dx * sy + dz * cy < 0
}

static mut ALLOW_CLAIM: bool = true;

#[inline(never)]
pub fn stream_tick() {
    unsafe {
        // A torch's light that a block change has made stale is worked out first, one a frame: the
        // picture is wrong for as short a time as the frame allows.
        if ALLOW_CLAIM && torchlight::pending() && torchlight::tick() {
            return;
        }
        if EDIT_MESH_S != usize::MAX {
            // Main can call stream_tick once per simulation catch-up tick.
            // Advance player-visible edit work only on the first call so a slow
            // frame cannot multiply its own mesh cost.
            if ALLOW_CLAIM {
                mesh_edit_tick();
            }
            return;
        }
        if MESH_S == usize::MAX {
            if !ALLOW_CLAIM {
                return;
            }
            // Claim the NEAREST dirty chunk, not the first in slot order: `slot`
            // is a toroidal hash of the chunk coords, so scan order has nothing
            // to do with distance and the chunk behind you could be meshed ahead
            // of the one you are walking into.
            let mut best = usize::MAX;
            let mut best_d = i32::MAX;
            let mut s = 0;
            while s < chunks() {
                if CHUNKS[s].loaded
                    && CHUNKS[s].dirty
                    && in_render_range(s)
                    && (CLAIM_ONLY.none() || CLAIM_ONLY.has(s))
                {
                    let mut d = chunk_gap(CHUNKS[s].cx, CHUNKS[s].cz);
                    // A hole goes before any mesh that is only out of date. Lava
                    // flowing beside one player kept his chunk dirty and nearest, and
                    // the land before the other was never meshed.
                    // A demo keeps the order it had: how many steps a frame gets goes
                    // by which meshes are missing.
                    if CHUNKS[s].face_slot != NO_SLOT && (crate::duo::ON || EARLY_MAY.0) {
                        d += 1 << 16;
                    }
                    if EARLY_MAY.0 && !crate::duo::ON {
                        d = d * 2 + behind(CHUNKS[s].cx, CHUNKS[s].cz) as i32;
                    }
                    if d < best_d {
                        best_d = d;
                        best = s;
                    }
                }
                s += 1;
            }
            if best == usize::MAX {
                return;
            }
            MESH_S = best;
            MESH_DIR = 0;
            MESH_PLANE = 0;
            MESH_N = 0;
            MESH_PREP = 0;
            MESH_DECODE = 0;
            MESH_DECODE_TOP = 0;
            MESH_COMMIT_SLOT = NO_SLOT;
            MESH_COMMIT_I = 0;
            MESH_NPLANT = 0;
            MESH_NLIGHT = 0;
            MESH_LIGHT_I = 0;
            SKY_TOP = [0; CWU * CWU];
            clear_light();
            LIGHT_ORIGIN = (CHUNKS[best].cx, CHUNKS[best].cz);
            MESH_NB_DONE = false;
            MESH_DIR_START[0] = 0;
            CHUNKS[best].dirty = false;
            set_mesh_lod(best);
        }
        let s = MESH_S;
        if MESH_PREP == 0 {
            if !ALLOW_CLAIM {
                return;
            }
            let end = (MESH_DECODE + STREAM_DECODE_BATCH).min(CHUNK_VOL);
            if MESH_DECODE == 0 {
                col_masks_reset();
            }
            let mut top = MESH_DECODE_TOP;
            decode_blocks::<true>(s, MESH_DECODE, end, &mut top);
            MESH_DECODE_TOP = top;
            MESH_DECODE = end;
            if end < CHUNK_VOL {
                return;
            }
            MESH_YHI = MESH_DECODE_TOP / (CWU * CWU);
            MESH_SCRATCH_OWNER = s;
            MESH_PREP = 1;
            return;
        }
        if MESH_PREP == 1 {
            if !ALLOW_CLAIM {
                return;
            }
            if !MESH_NB_DONE {
                if FAR_LOD && CHUNKS[s].face_lod == 1 {
                    CHUNK_SRC_N[s] = 0;
                } else {
                    save_chunk_sources(s);
                }
            }
            // Far-LOD faces are all skylit: no torch light to flood.
            if !(FAR_LOD && CHUNKS[s].face_lod == 1) {
                if !MESH_NB_DONE {
                    MESH_NB_DONE = true;
                    collect_neighbour_torches(CHUNKS[s].cx, CHUNKS[s].cz);
                    return;
                }
                if MESH_LIGHT_I < MESH_NTORCH + MESH_NLIGHT {
                    if light_step(MESH_LIGHT_I, Reflow::Now) {
                        MESH_LIGHT_I += 1;
                    }
                    return;
                }
            }
            MESH_PREP = 2;
            return;
        }
        if MESH_PREP == 3 {
            if ALLOW_CLAIM {
                stream_commit_tick(s, MESH_N);
            }
            return;
        }
        // Work on local cursors and publish them once. Mutating the static
        // cursors throughout the loop let the completed-direction sentinel (6)
        // leak into the next padding call on MIPS after direction 5 finished,
        // indexing PL_N[6] and panicking the guest during traversal.
        let mut mesh_dir = MESH_DIR;
        let mut mesh_plane = MESH_PLANE;
        let mut mesh_n = MESH_N;
        let mut budget = MESH_CELL_BUDGET as i32;
        if FAR_LOD && CHUNKS[s].face_lod == 1 && mesh_dir == 0 && mesh_plane == 0 {
            // The far LOD is one heightfield pass: finish it in this slice.
            mesh_n = mesh_lod_tops();
            mesh_dir = 6;
        }
        while mesh_dir < 6 && budget > 0 {
            let (a_dim, b_dim, num_planes) = dir_dims(mesh_dir);
            mesh_n = greedy_plane(s, mesh_dir, mesh_plane, a_dim, b_dim, mesh_n);
            budget -= (a_dim * b_dim) as i32;
            mesh_plane += 1;
            if mesh_plane >= num_planes {
                pad_plane_starts(mesh_dir, num_planes, mesh_n);
                mesh_dir += 1;
                mesh_plane = 0;
                if mesh_dir < 6 {
                    MESH_DIR_START[mesh_dir] = mesh_n as u16;
                }
            }
        }
        MESH_DIR = mesh_dir;
        MESH_PLANE = mesh_plane;
        MESH_N = mesh_n;
        if mesh_dir >= 6 {
            MESH_DIR_START[6] = mesh_n as u16;
            if !begin_stream_commit(s) {
                MESH_S = usize::MAX;
            }
        }
    }
}

// --- occlusion culling ---

/// Skip far chunks hidden behind nearer terrain.
///
/// NOTE this is currently DEAD: the call site gates on `chunk_lod(s) == 1`, and
/// LOD_R is 99, so chunk_lod never returns 1 and chunk_occluded never runs.
///
/// Do not "fix" that by widening the gate. Measured on the green spawn, which is
/// the heaviest scene we have: running chunk_occluded on every ring took world
/// faces from 971,303 to 1,807,009 and the frame from 18.6 fps to 12.7. It casts
/// five rays per chunk through surface_y, and at this draw distance that costs
/// far more than the chunks it manages to reject. It would need a much cheaper
/// occluder (a horizon/height-span test rather than ray casts) to pay for
/// itself.
// Off: it wakes with the far LOD (chunk_lod == 1) and was measured harmful.
const OCCLUSION_CULL: bool = false;

/// Solid enough to hide what's behind it. Air/water/lava/leaves see through.
#[inline]
fn occluder(b: u8) -> bool {
    b != AIR && !is_water(b) && b != LAVA && b != LEAVES
}

/// March the voxel grid from world-unit point (sx,sy,sz) toward (tx,ty,tz); true
/// if an opaque block sits between them (so the target is hidden). Skips the ends
/// (the eye's own block and the target chunk itself).
fn ray_hits_solid(sx: i32, sy: i32, sz: i32, tx: i32, ty: i32, tz: i32) -> bool {
    let dx = tx - sx;
    let dy = ty - sy;
    let dz = tz - sz;
    let span = dx.abs().max(dy.abs()).max(dz.abs());
    let steps = span / 48; // ~0.75-block sample spacing
    if steps < 3 {
        return false;
    }
    let mut i = 2;
    let lim = steps - 2;
    while i < lim {
        let x = sx + dx * i / steps;
        let y = sy + dy * i / steps;
        let z = sz + dz * i / steps;
        if occluder(get(
            floor_div(x, BLOCK),
            floor_div(y, BLOCK),
            floor_div(z, BLOCK),
        )) {
            return true;
        }
        i += 1;
    }
    false
}

/// Is chunk (cx,cz) fully hidden behind nearer terrain? Casts a ray from the eye
/// to the chunk surface at its centre + 4 corners; occluded only if EVERY ray is
/// blocked (conservative -- a single poking-out corner keeps the chunk drawn).
fn chunk_occluded(cam: &Camera, cx: i32, cz: i32) -> bool {
    let ox = cx * CW;
    let oz = cz * CW;
    let cols = [
        (ox + CW / 2, oz + CW / 2),
        (ox + 1, oz + 1),
        (ox + CW - 2, oz + 1),
        (ox + 1, oz + CW - 2),
        (ox + CW - 2, oz + CW - 2),
    ];
    let mut k = 0;
    while k < cols.len() {
        let (bx, bz) = cols[k];
        let sy = surface_y(bx, bz);
        let tx = bx * BLOCK + BLOCK / 2;
        let ty = sy * BLOCK + BLOCK / 2;
        let tz = bz * BLOCK + BLOCK / 2;
        if !ray_hits_solid(cam.x, cam.y, cam.z, tx, ty, tz) {
            return false; // this point is visible
        }
        k += 1;
    }
    true
}

// --- culled face iteration for the renderer ---

#[inline(never)]
#[export_name = "voxide_plane_in_frustum"] // placed by game/hot-text.order
fn plane_in_frustum(
    bx0: i32,
    by0: i32,
    bz0: i32,
    dir: usize,
    plane: usize,
    bounds: u32,
    far_lim: i32,
) -> u8 {
    // Four 8-bit fields: an axis clipped to the 128-tall chunk reaches 128.
    let amin = (bounds & 255) as i32;
    let amax = ((bounds >> 8) & 255) as i32;
    let bmin = ((bounds >> 16) & 255) as i32;
    let bmax = ((bounds >> 24) & 255) as i32;
    let ac = (amin + amax) * (BLOCK / 2);
    let bc = (bmin + bmax) * (BLOCK / 2);
    let normal = (plane as i32 + ((dir & 1 == 0) as i32)) * BLOCK;
    let (x, y, z) = match dir {
        0 | 1 => (normal, ac, bc),
        2 | 3 => (ac, normal, bc),
        _ => (ac, bc, normal),
    };
    let ha = (amax - amin) * (BLOCK / 2);
    let hb = (bmax - bmin) * (BLOCK / 2);
    let long = ha.max(hb);
    let short = ha.min(hb);
    let r = long + (short * 27 + 63) / 64;
    let c = scene::transform_vertex_scheduled(Vec3I16::new(
        (bx0 + x) as i16,
        (by0 + y) as i16,
        (bz0 + z) as i16,
    ));
    if c.z + r < 0 || c.z - r > far_lim {
        return 0;
    }
    // Wholly OUTSIDE the screen cone: the same conservative sphere-vs-cone
    // test the per-face cull applies, lifted to the plane's bounding sphere
    // (nearest possible lateral offset |c|-r against the farthest possible
    // depth c.z+r). An earlier aggregate test was disabled after it rejected
    // planes with visible faces; it used a different construction. This is
    // BYTE-FOR-BYTE the per-face form, so a plane it rejects could not have
    // yielded a surviving face -- and it turns the dominant cost of the face
    // loop (iterating faces the per-face cull then discards, ~85% of all
    // iterated faces at a 28-block draw) into one MVMVA per plane.
    let zf = c.z + r;
    if (c.y.abs() - r) * PROJ_H > zf * crate::cull_y() {
        return 0;
    }
    if (c.x.abs() - r) * PROJ_H > zf * crate::proj_cx() as i32 {
        return 0;
    }
    let zn = c.z - r;
    if zn > 0
        && c.z + r <= far_lim
        && (c.y.abs() + r) * PROJ_H <= zn * crate::cull_y()
        && (c.x.abs() + r) * PROJ_H <= zn * crate::proj_cx() as i32
    {
        2
    } else {
        1
    }
}

/// Survivors of the per-face cull wait here, in main RAM, across planes and
/// directions, and `crate::emit_faces` takes them in one call per SURV_CAP
/// faces. A call per plane meant a call per
/// 1.7 survivors on a recorded walk, and the cull loop (with plane_in_frustum)
/// and the packet builder together are bigger than the instruction cache, so
/// every call refilled both. Each entry's side word carries the face's
/// direction in bits SURV_DIR_SHIFT.. (the AO and light bits are below it: AO in
/// bits 0..=7, sky bucket and block-light tier in bits 8..=11).
///
/// One chunk's worth: 1.4 had room for a whole mesh (3,000 faces), but a frame
/// draws at most MAX_QUADS (512) and the busiest bench frame kept under 700 of
/// all nine chunks'. A chunk that would overflow stops at a plane's end. On the
/// PC, looking down on a far chunk shows more than that, and all are drawn.
const SURV_CAP: usize = if cfg!(target_arch = "mips") { 512 } else { MAX_FACES };
pub const SURV_DIR_SHIFT: u32 = 12;
static mut SURV_F: [u32; SURV_CAP] = [0; SURV_CAP];
static mut SURV_S: [u16; SURV_CAP] = [0; SURV_CAP];

/// The stack the per-chunk face pass (chunk_faces, emit_faces and the
/// near-cell clipper under it) and the plant pass run on: the whole
/// scratchpad (the survivors list is in main RAM, see SURV_CAP). Those loops
/// are register-starved; their spill reloads were the largest main-RAM stall
/// in the frame (about 110K cycles on the train route). The stack guard proves
/// each tree fits after every link.
pub type FaceStack = psx_rt::scratchpad::ScratchpadStack<0, 1024>;

/// Bench counters: frames, planes tested, faces tested, faces kept whole-plane,
/// faces kept, faces above/below the view's height range, behind the near
/// distance, past the far one, off the sides, chunks.
#[cfg(feature = "face-count")]
pub static mut FC: [u32; 10] = [0; 10];
pub static mut SURV_PEAK: u32 = 0;
macro_rules! fc {
    ($i:expr, $n:expr) => {
        #[cfg(feature = "face-count")]
        unsafe {
            if $i == 9 { FC[$i] += $n as u32 }
        }
    };
}
#[cfg(feature = "face-count")]
fn fc_flush() {
    unsafe {
        FC[0] += 1;
        if FC[0] % 100 == 0 {
            let mut b = *b"FC 00000000 00000000 00000000 00000000 00000000 00000000 00000000 00000000 00000000 00000000";
            for i in 0..10 {
                for d in 0..8 {
                    b[3 + i * 9 + d] = b"0123456789abcdef"[(FC[i] >> (28 - d * 4) & 15) as usize];
                }
            }
            crate::telemetry::debug_log(core::str::from_utf8_unchecked(&b));
        }
    }
}

/// viewrect::chunk_seen for this camera and screen.
#[inline(always)]
fn chunk_seen(cam: &Camera, zc: i32, xc: i32) -> bool {
    crate::viewrect::chunk_seen(
        (zc, xc),
        (cam.y, CH * BLOCK - cam.y),
        (cam.sp, cam.cp),
        (crate::proj_cx() as i32, PROJ_H),
        BLOCK,
    )
}

/// Emit every cached face of every loaded chunk that passes a cheap distance
/// + frustum cull, in mesh order, through `crate::emit_faces` (see
/// chunk_faces). Returns the number of faces iterated.
pub fn for_visible_faces(cam: &Camera, count: &mut usize) -> usize {
    let mut face_work = 0usize;
    let chunk_r = 12 * BLOCK; // horizontal half-extent of a chunk, world units
    if CAVE_CULL {
        update_vis(cam);
    }
    let mut s = 0;
    while s < chunks() {
        let fslot = unsafe { CHUNKS[s].face_slot };
        // Only chunks with a meshed pool slot can draw (loaded-but-unmeshed and
        // out-of-range chunks have none).
        if unsafe { CHUNKS[s].loaded } && fslot != NO_SLOT {
            let p = fslot as usize;
            let cx = unsafe { CHUNKS[s].cx };
            let cz = unsafe { CHUNKS[s].cz };
            if !crate::regions::chunk_shown(cx, cz) {
                s += 1;
                continue;
            }
            let ccx = (cx * CW + CW / 2) * BLOCK;
            let ccz = (cz * CW + CW / 2) * BLOCK;
            let dxb = ccx - cam.x;
            let dzb = ccz - cam.z;
            let zc = ((dxb * cam.sy) + (dzb * cam.cy)) >> 12; // forward
            let xc = ((dxb * cam.cy) - (dzb * cam.sy)) >> 12; // right
            let visible = zc - chunk_r <= far::z() && chunk_seen(cam, zc, xc);
            // A far-LOD chunk holds only its top plates and the skirts between
            // height steps: few faces, and the skirts ARE its silhouette, so
            // they draw to the far plane. A near chunk's terrain sides stop at
            // FAR_SIDE_Z, its trees' sides at FAR_TREE_SIDE_Z.
            let far_lod = FAR_LOD && unsafe { CHUNKS[s].face_lod } == 1;
            let plain_lim = if far_lod { far::z() } else { far::side_z() };
            let side_lim = if far_lod { far::z() } else { far::z() };
            // Far-ring chunks: skip entirely if a ray to their surface is blocked
            // by nearer terrain (don't iterate/project a hill that's hidden behind
            // another hill). Near chunks always draw -- the ray would be too short.
            let occluded = OCCLUSION_CULL && chunk_lod(s) == 1 && chunk_occluded(cam, cx, cz);
            let secs = vis_mask(cx, cz);
            if visible && !occluded && secs != 0 {
                // Keep the frame clock inside its 16-bit counter's range.
                crate::slack::mark();
                fc!(9, 1);
                let oxw = cx * CW * BLOCK;
                let ozw = cz * CW * BLOCK;
                let (work, survivors) = unsafe {
                    FaceStack::run(|| chunk_faces(cam, p, oxw, ozw, plain_lim, side_lim, secs))
                };
                face_work += work;
                // The cull's stack frame is gone before the packet builder
                // runs: the two together overflowed the scratchpad.
                #[cfg(feature = "face-count")]
                unsafe {
                    SURV_PEAK = SURV_PEAK.max(survivors as u32);
                }
                if survivors != 0 {
                    unsafe {
                        FaceStack::run(|| {
                            crate::emit_faces(
                                core::ptr::addr_of!(SURV_F) as *const u32,
                                core::ptr::addr_of!(SURV_S) as *const u16,
                                survivors,
                                count,
                            )
                        })
                    };
                }
            }
        }
        s += 1;
    }
    #[cfg(feature = "face-count")]
    fc_flush();
    face_work
}

/// One visible chunk's faces: the plane-range and per-face frustum cull, with
/// the survivors handed to `crate::emit_faces` a batch at a time. Face
/// coordinates are CHUNK-LOCAL: gte_begin_chunk notes the chunk's
/// camera-relative origin so emit_face feeds corners to COP2 as tiny i16s.
/// The per-face frustum cull runs ON THE GTE: one MVMVA of the face's bounding
/// sphere centre returns camera-space (x, -y, z) in MAC1..3.
///
/// This, plane_in_frustum and emit_faces are the per-frame hot path.
/// game/hot-text.order links them first and adjacent (hence the stable export
/// names), so their I-cache sets no longer depend on where the rest of the
/// link happens to put them.
#[inline(never)]
#[export_name = "voxide_chunk_faces"]
fn chunk_faces(
    cam: &Camera,
    p: usize,
    oxw: i32,
    ozw: i32,
    plain_lim: i32,
    side_lim: i32,
    secs: u32,
) -> (usize, usize) {
    let mut face_work = 0usize;
    // Survivors waiting for emit_faces (see SURV_CAP).
    let mut n = 0usize;
    let (surv_f, surv_s) = unsafe {
        (
            core::ptr::addr_of_mut!(SURV_F) as *mut u32,
            core::ptr::addr_of_mut!(SURV_S) as *mut u16,
        )
    };
    // Note this chunk's camera-relative origin for emit_face.
    crate::gte_begin_chunk(cam, oxw, ozw);
    // Camera-relative anchor-centre base for the MVMVA cull (the GTE
    // translation is zero; see gte_begin_chunk's crack note).
    let ccx0 = oxw + BLOCK / 2 - cam.x;
    let ccy0 = BLOCK / 2 - cam.y;
    let ccz0 = ozw + BLOCK / 2 - cam.z;
    // SAFETY: p < POOL (a meshed slot); plane ranges are absolute arena
    // indices inside this slot's region (see POOL_PLANE_START).
    let (starts, bounds_row, fp, sp) = unsafe {
        (
            POOL_PLANE_START[p].as_ptr(),
            POOL_PLANE_BOUNDS[p].as_ptr(),
            ARENA_F.as_ptr(),
            ARENA_S.as_ptr(),
        )
    };
    // The camera's block, counted from the chunk's corner, and the heights of the
    // lowest and highest visible sections.
    let cam_l = (
        floor_div(cam.x - oxw, BLOCK),
        floor_div(cam.y, BLOCK),
        floor_div(cam.z - ozw, BLOCK),
    );
    let sec_lo = secs.trailing_zeros() as i32 * 16;
    let sec_hi = (31 - secs.leading_zeros() as i32) * 16 + 15;
    let mut dir = 0;
    while dir < 6 {
        // Sides and bottoms stop at `side_lim` (a tree's, or the far plane for a
        // far-LOD chunk), and past `plain_lim` only trees keep them; tops carry
        // the silhouette out to FAR_Z.
        let far_lim = if dir == 2 { far::z() } else { side_lim };
        let plain_lim = if dir == 2 { far_lim } else { plain_lim };
        // Visible plane sub-range for this dir: the old per-face
        // backface test compared the camera to the face's PLANE
        // coordinate only, so cutting the (plane-sorted) range is
        // exact -- and skips iterating back-facing faces at all.
        let rel = match dir {
            0 | 1 => cam.x - oxw,
            2 | 3 => cam.y,
            _ => cam.z - ozw,
        };
        let npl = PL_N[dir] as i32;
        // dir even (+axis): planes 0..=hi with hi from `cam > plane_centre`;
        // dir odd (-axis): planes lo..=npl-1 with lo from `cam < plane_centre`.
        let (lo, hi) = if dir & 1 == 0 {
            (0, floor_div(rel - BLOCK / 2 - 1, BLOCK).min(npl - 1))
        } else {
            ((floor_div(rel - BLOCK / 2, BLOCK) + 1).max(0), npl - 1)
        };
        let (lo, hi) = if VIEW_RECTS {
            // Only planes the view meets, and y-planes in visible sections.
            let axis = dir >> 1;
            let cam_k = match axis {
                0 => cam_l.0,
                1 => cam_l.1,
                _ => cam_l.2,
            };
            let (first, last) = unsafe { VIEW_SPANS[axis] };
            let side = ((dir & 1) ^ 1) as i32;
            let (mut lo, mut hi) = (lo.max(first + cam_k - side), hi.min(last + cam_k - side));
            if axis == 1 {
                lo = lo.max(sec_lo);
                hi = hi.min(sec_hi);
            }
            (lo, hi)
        } else {
            (lo, hi)
        };
        if lo > hi {
            dir += 1;
            continue;
        }
        // Per-dir pieces of the cull sphere's centre, hoisted out of
        // the face loop: the normal axis takes +-BLOCK/2, and the
        // face's w / h half-extents land on the axes the greedy merge
        // spans (x-faces: w->y, h->z; y-faces: w->x, h->z; z-faces:
        // w->x, h->y). Masks instead of a per-face match on dir.
        let (nx, ny, nz) = match dir {
            0 => (BLOCK / 2, 0, 0),
            1 => (-BLOCK / 2, 0, 0),
            2 => (0, BLOCK / 2, 0),
            3 => (0, -BLOCK / 2, 0),
            4 => (0, 0, BLOCK / 2),
            _ => (0, 0, -BLOCK / 2),
        };
        let bx = ccx0 + nx;
        let by = ccy0 + ny;
        let bz = ccz0 + nz;
        // Opaque to LLVM, which would otherwise turn each `hw & mask` below
        // into a branch on `dir` per face (the R3000 has no conditional move).
        let x_w = crate::opaque(if dir >= 2 { !0u32 } else { 0 }) as i32;
        let y_w = !x_w;
        let y_h = crate::opaque(if dir >= 4 { !0u32 } else { 0 }) as i32;
        let z_h = !y_h;
        let off = PL_OFF[dir];
        // Where this direction's faces keep their two in-plane coordinates, and
        // the camera's block in them (see viewrect.rs).
        let (a_shift, a_mask, b_shift, b_mask) = match dir >> 1 {
            0 => (4, 127, 11, 15),
            1 => (0, 15, 11, 15),
            _ => (0, 15, 4, 127),
        };
        let (cam_a, cam_b, cam_k) = match dir >> 1 {
            0 => (cam_l.1, cam_l.2, cam_l.0),
            1 => (cam_l.0, cam_l.2, cam_l.1),
            _ => (cam_l.0, cam_l.1, cam_l.2),
        };
        let rects = unsafe {
            (core::ptr::addr_of!(VIEW_TABLE) as *const crate::viewrect::Rect)
                .add((dir >> 1) * crate::viewrect::LEN)
        };
        let mut plane = lo as usize;
        // A plane's faces start where the last one's end: one load a plane.
        let mut end = unsafe { *starts.add(off + plane) } as usize;
        while plane <= hi as usize {
            let start = end;
            end = unsafe { *starts.add(off + plane + 1) } as usize;
            // A y-plane lies in one section: a hidden one goes whole.
            if start == end || (dir & 6 == 2 && secs >> (plane >> 4) & 1 == 0) {
                plane += 1;
                continue;
            }
            fc!(1, 1);
            let bounds = unsafe { *bounds_row.add(off + plane) };
            // The view's rectangle on this plane, cut to the plane's own faces
            // and the visible sections; every face tested below meets it.
            let (mut a0, mut a1, mut b0, mut b1) = (0i32, 127i32, 0i32, 127i32);
            if VIEW_RECTS {
                let k = plane as i32 + ((dir & 1) ^ 1) as i32 - cam_k + crate::viewrect::N;
                // SAFETY: `lo..=hi` was cut to VIEW_SPANS, inside the table.
                let v = unsafe { *rects.add(k as usize) };
                a0 = v.a0 as i32 + cam_a;
                a1 = v.a1 as i32 + cam_a;
                b0 = v.b0 as i32 + cam_b;
                b1 = v.b1 as i32 + cam_b;
                if dir < 2 {
                    a0 = a0.max(sec_lo);
                    a1 = a1.min(sec_hi);
                } else if dir >= 4 {
                    b0 = b0.max(sec_lo);
                    b1 = b1.min(sec_hi);
                }
                if a0 > a1
                    || b0 > b1
                    || (bounds != 0
                        && (a1 < (bounds & 255) as i32
                            || a0 >= (bounds >> 8 & 255) as i32
                            || b1 < (bounds >> 16 & 255) as i32
                            || b0 >= (bounds >> 24) as i32))
                {
                    plane += 1;
                    continue;
                }
            }
            let mut plane_vis = if VIEW_RECTS || bounds == 0 {
                // The face range, not this optional cache, decides
                // whether a plane is empty.
                1
            } else {
                plane_in_frustum(
                    oxw - cam.x,
                    -cam.y,
                    ozw - cam.z,
                    dir,
                    plane,
                    bounds,
                    far_lim,
                )
            };
            // A plane that lies wholly inside the far limit but reaches past the
            // plain one still has faces to test: only its trees go on.
            if plane_vis == 2
                && plain_lim < far_lim
                && plane_in_frustum(
                    oxw - cam.x,
                    -cam.y,
                    ozw - cam.z,
                    dir,
                    plane,
                    bounds,
                    plain_lim,
                ) != 2
            {
                plane_vis = 1;
            }
            if plane_vis == 0 {
                plane += 1;
                continue;
            }
            face_work += end - start;
            // Light and AO come from the side-band word beside the
            // face. Bit 31 of the packed word used to hold light,
            // which capped it at ONE bit.
            // A side plane runs the chunk's whole height: its faces in hidden
            // sections go one by one, below.
            let tall = !VIEW_RECTS && dir & 6 != 2 && secs != 0xFF;
            if !FRUSTUM_CULL || (plane_vis == 2 && !tall) {
                // The whole plane is inside the view: every face
                // survives, straight from the pool.
                let mut k = start;
                while k < end {
                    // More than one chunk's faces ever were, and as many as
                    // the quad pool holds: the rest would not be drawn anyway.
                    if n == SURV_CAP {
                        return (face_work, n);
                    }
                    unsafe {
                        *surv_f.add(n) = *fp.add(k);
                        *surv_s.add(n) = *sp.add(k) | ((dir as u16) << SURV_DIR_SHIFT);
                    }
                    n += 1;
                    fc!(3, 1);
                    k += 1;
                }
                plane += 1;
                continue;
            }
            let mut k = start;
            while k < end {
                let f = unsafe { *fp.add(k) };
                if VIEW_RECTS {
                    // A plane's faces are in ascending order of b.
                    let b = (f >> b_shift) as i32 & b_mask;
                    if b > b1 {
                        break;
                    }
                    let a = (f >> a_shift) as i32 & a_mask;
                    if b + (f >> 29) as i32 >= b0 && a <= a1 && a + (f >> 25 & 15) as i32 >= a0 {
                    } else {
                        k += 1;
                        continue;
                    }
                }
                if tall {
                    let y = f >> 4 & 127;
                    let top = y + if dir < 2 { f >> 25 & 15 } else { f >> 29 };
                    if (secs >> (y >> 4) | secs >> (top >> 4)) & 1 == 0 {
                        k += 1;
                        continue;
                    }
                }
                // View-frustum cull in camera space, BEFORE the costly
                // 4-corner perspective projection in crate::emit_faces(): drop faces
                // behind the camera, beyond far, above/below, or outside
                // the FOV cone.
                //
                // Bounding sphere of the whole merged plate, NOT its
                // min corner: a greedy face spans up to 12x12 blocks,
                // so sampling the anchor and comparing it against an
                // anchor-depth cone dropped plates whose corner sat
                // behind/beside the eye while most of the plate was
                // dead ahead -- the ground vanished from under the
                // player in terraced terrain.
                //   centre = anchor + half the face extent
                //   r      = conservative half-diagonal. For
                //            0<=short<=long, long+27/64*short bounds
                //            sqrt(long²+short²), closely following the
                //            chord to sqrt(2) without a runtime sqrt.
                let lx = (f & 15) as i32;
                let wy = ((f >> 4) & 127) as i32;
                let lz = ((f >> 11) & 15) as i32;
                let hw = ((f >> 25) & 15) as i32 * (BLOCK / 2);
                let hh = ((f >> 29) & 7) as i32 * (BLOCK / 2);
                let rw = hw + BLOCK / 2;
                let rh = hh + BLOCK / 2;
                let long = rw.max(rh);
                let short = rw.min(rh);
                let r = long + (short * 27 + 63) / 64;
                // ONE GTE MVMVA gives the sphere centre in camera
                // space exactly: c.x = screen-right, c.y = negated
                // height (the loaded Y row is negated), c.z = true
                // pitch-tilted depth.
                let c = scene::transform_vertex_scheduled(Vec3I16::new(
                    (bx + lx * BLOCK + (hw & x_w)) as i16,
                    (by + wy * BLOCK + (hw & y_w) + (hh & y_h)) as i16,
                    (bz + lz * BLOCK + (hh & z_h)) as i16,
                ));
                k += 1;
                let z2 = c.z;
                fc!(2, 1);
                // Far cull on the sphere CENTRE, not its near point.
                // emit_face throws a face away after full GTE
                // projection when the average of its four projected
                // corner depths reaches FAR_Z -- and that average is
                // this same centre depth. Culling on `z2 - r` was
                // looser than the test the face would face anyway, so
                // every face in that band paid a full projection to be
                // discarded. A profiling pass counted 77 of 393 faces
                // a frame dying exactly there.
                if z2 + r < 0 || z2 > far_lim {
                    fc!(if z2 > far_lim { 7 } else { 6 }, 1);
                    continue;
                }
                // Past the plain limit only a tree's sides are drawn.
                if z2 > plain_lim {
                    let block = ((f >> 18) & 127) as u8;
                    if block != LEAVES && block != WOOD {
                        continue;
                    }
                }
                // Cone tests against the sphere: compare the nearest
                // possible screen offset (|c| - r) with the FARTHEST
                // possible depth (z2 + r). Half-height 120 + the emit
                // bbox's +-80 margin = 200; half-width 160.
                // No near-exemption needed: the sphere bound is exact
                // enough that close off-axis plates survive on their
                // own (the old +-3-block escape hatch existed only to
                // paper over the min-corner sampling above).
                let zs = z2 + r;
                if zs > 0 {
                    if (c.y.abs() - r) * PROJ_H > zs * crate::cull_y() {
                        fc!(5, 1);
                        continue;
                    }
                    if (c.x.abs() - r) * PROJ_H > zs * crate::proj_cx() as i32 {
                        fc!(8, 1);
                        continue;
                    }
                }
                // The side-band word is read only for faces that
                // SURVIVED the cull: it is a second uncached array,
                // so paying it per iterated face would cost on the
                // ones we throw away.
                if n == SURV_CAP {
                    return (face_work, n);
                }
                unsafe {
                    *surv_f.add(n) = f;
                    *surv_s.add(n) = *sp.add(k - 1) | ((dir as u16) << SURV_DIR_SHIFT);
                }
                n += 1;
                fc!(4, 1);
            }
            plane += 1;
        }
        dir += 1;
    }
    (face_work, n)
}

/// Current adaptive far radius for cross-sprite plants (main updates it when
/// the shared quad pool nears the cross-plant budget). Built shapes ignore it.
pub(crate) static mut PLANT_SPRITE_FAR_LIMIT: i32 = 11 * BLOCK;

/// The cells `for_plants` looks at, first and last on each axis: the box around
/// the view (viewrect.rs), so that what is outside it goes before the caller's
/// transforms, and for the near shapes only those. Not on the stack: under
/// `render_plants` that is the scratchpad, and full.
static mut PLANT_BOX: ([i32; 3], [i32; 3]) = ([0; 3], [0; 3]);

#[inline(never)]
#[optimize(size)]
fn plant_box(cam: &Camera, near: bool) {
    let eye = [cam.x, cam.y, cam.z];
    let mut axis = 0;
    while axis < 3 {
        let (mut lo, mut hi) = (i32::MIN / 2, i32::MAX / 2);
        if VIEW_RECTS {
            let (at, span) = (floor_div(eye[axis], BLOCK), unsafe { VIEW_SPANS[axis] });
            lo = at + span.0 - 1;
            hi = at + span.1;
        }
        if near {
            // Most chunks have none of those.
            lo = lo.max(floor_div(eye[axis] - crate::NEAR_SHAPE, BLOCK) - 1);
            hi = hi.min(floor_div(eye[axis] + crate::NEAR_SHAPE, BLOCK));
        }
        unsafe {
            PLANT_BOX.0[axis] = lo;
            PLANT_BOX.1[axis] = hi;
        }
        axis += 1;
    }
}

/// Iterate visible cross-sprite plants near the camera, calling
/// `emit(block, world_x, world_y, world_z)` at each cell's min corner. Plants
/// are tiny on screen, so only chunks whose centre is within PLANT_FAR are
/// considered; the caller (render_plants) builds the X-billboard and depth-sorts
/// it into the OT. Reuses the per-chunk plant list recorded at mesh time.
///
/// `shapes` stops at each chunk's first plant: built shapes are listed first.
pub fn for_plants<F: FnMut(u8, i32, i32, i32)>(cam: &Camera, shapes: bool, mut emit: F) {
    plant_box(cam, shapes);
    let (lo, hi) = unsafe { (&*core::ptr::addr_of!(PLANT_BOX.0), &*core::ptr::addr_of!(PLANT_BOX.1)) };
    let (y0, y1) = (lo[1], hi[1]);
    let sprite_far = unsafe { PLANT_SPRITE_FAR_LIMIT };
    // Built shapes (slabs, fences) have to survive as far as the terrain does;
    // cross sprites do not, and main drops those per block past PLANT_SPRITE_FAR.
    #[cfg(target_arch = "mips")]
    const PLANT_FAR: i32 = 20 * BLOCK;
    #[cfg(not(target_arch = "mips"))]
    #[allow(non_snake_case)]
    let PLANT_FAR = far::z().max(20 * BLOCK);
    let chunk_r = 12 * BLOCK;
    let mut s = 0;
    while s < chunks() {
        let fslot = unsafe { CHUNKS[s].face_slot };
        if unsafe { CHUNKS[s].loaded } && fslot != NO_SLOT {
            let p = fslot as usize;
            let npl = unsafe { POOL_NPLANT[p] } as usize;
            if npl != 0 {
                let cx = unsafe { CHUNKS[s].cx };
                let cz = unsafe { CHUNKS[s].cz };
                // The same box in the chunk's own cells.
                let (x0, x1) = ((lo[0] - cx * CW).max(0), (hi[0] - cx * CW).min(CW - 1));
                let (z0, z1) = ((lo[2] - cz * CW).max(0), (hi[2] - cz * CW).min(CW - 1));
                let secs = vis_mask(cx, cz);
                if x0 > x1 || z0 > z1 || y0 > y1 || !crate::regions::chunk_shown(cx, cz) {
                    s += 1;
                    continue;
                }
                let ccx = (cx * CW + CW / 2) * BLOCK;
                let ccz = (cz * CW + CW / 2) * BLOCK;
                let dxb = ccx - cam.x;
                let dzb = ccz - cam.z;
                let zc = ((dxb * cam.sy) + (dzb * cam.cy)) >> 12; // forward depth
                let xc = ((dxb * cam.cy) - (dzb * cam.sy)) >> 12; // right
                                                                  // Near, ahead, and within the horizontal FOV cone (+ chunk half-extent).
                if zc - chunk_r <= PLANT_FAR && chunk_seen(cam, zc, xc) {
                    let ox = cx * CW * BLOCK;
                    let oz = cz * CW * BLOCK;
                    let mut k = 0;
                    while k < npl {
                        let e = unsafe { POOL_PLANTS[p][k] };
                        let lx = (e & 15) as i32;
                        let ly = ((e >> 4) & 127) as i32;
                        let lz = ((e >> 11) & 15) as i32;
                        let b = ((e >> 15) & 255) as u8;
                        let (wx, wz) = (ox + lx * BLOCK, oz + lz * BLOCK);
                        k += 1;
                        if shapes && !is_small_block(b) {
                            break;
                        }
                        if secs >> (ly >> 4) & 1 == 0
                            || (ly < y0) | (ly > y1) | (lx < x0) | (lx > x1) | (lz < z0) | (lz > z1)
                        {
                            continue;
                        }
                        // A cross sprite farther than `sprite_far` on either axis is
                        // farther than that on the plane, and the caller drops it
                        // (its distance test is the circle); only built shapes and
                        // portals draw that far. Most of the ring's entries die
                        // here, without the caller's multiplies.
                        if !is_small_block(b)
                            && b != PORTAL
                            && b != VOID_PORTAL
                            && ((wx + BLOCK / 2 - cam.x).abs() > sprite_far
                                || (wz + BLOCK / 2 - cam.z).abs() > sprite_far)
                        {
                            continue;
                        }
                        emit(b, wx, ly * BLOCK, wz);
                    }
                }
            }
        }
        s += 1;
    }
}

/// Host builds only: the largest committed chunk mesh (faces) this session.
#[cfg(not(target_arch = "mips"))]
pub fn faces_peak() -> u32 {
    unsafe { FACES_PEAK }
}

/// Fingerprint of the world's own hidden state for the demo audit: the fire
/// RNG, the generator's extra seed, and which chunks the ring holds (a chunk
/// that streamed in on a different frame changes what spawns next).
#[cfg(any(feature = "demo-audit", feature = "prints"))]
pub fn audit_hash() -> u32 {
    use crate::demo_audit::mix;
    let mut h = 0x811C_9DC5u32;
    unsafe {
        h = mix(h, FIRE_RNG);
        h = mix(h, SEED_XTRA as u32);
        h = mix(h, PLAYER_CX as u32);
        h = mix(h, PLAYER_CZ as u32);
        let mut i = 0;
        while i < chunks() {
            let c = &CHUNKS[i];
            h = mix(h, c.cx as u32);
            h = mix(h, c.cz as u32);
            // Only the ring's membership: which chunks are loaded decides what
            // mobs, fluids and fire may touch. `dirty` and the mesh counters are
            // renderer scheduling, which a renderer change must be free to move
            // without failing a demo tape.
            h = mix(h, c.loaded as u32);
            i += 1;
        }
    }
    h
}
