//! The player's edits to the world: what differs from the seeded terrain.
//!
//! Edits are stored as disjoint axis-aligned boxes plus straight diagonal line
//! runs in world coordinates, one record per shape. A wall, floor, line or
//! cuboid that crosses chunk borders stays one record; a straight stair-step
//! diagonal of one block (horizontal or 3D) is also one record. On the
//! `wip/mega-edits` branch the RAM limit is `CAP = 20000` records (five times
//! 1.1.3's 4,096, with a ~186 KB store). The packed card layout is admitted by
//! bytes (`CARD_MAX` ~106 KB: 1,280 five-byte chunk headers plus 20,000
//! five-byte world boxes), so the whole store fits on one 14-block card file
//! beside the settings file. A store past the budget (20,000 extended
//! records: lines, ribbons or oversized boxes at 7 B each) refuses to save
//! rather than truncating. The record encoding is 8 bytes (two u32 words)
//! plus a 5-bit shape kind.
//!
//! Records are grouped in RAM by dimension and sorted by home chunk (the
//! chunk holding the shape's start cell), then by start cell. Lookups use that
//! order to scan only home chunks whose shapes can reach the target.
//!
//! The current card layout is VOXS v28, a self-describing packed section: the
//! first word `V28_MARK` (an impossible legacy chunk count), then the header
//! count, then 5-byte chunk headers. Records are single cells 3 B, x-runs 4 B,
//! chunk-local boxes 5 B, world boxes 5 B when their extents are <= 63 and
//! their height <= 15 and they end below y 64, and 8 B otherwise. The 8-byte
//! form opens with `EXT_MARK` and carries a u32 payload: a box (extents, top
//! y, block) or a diagonal line/ribbon (direction, length, block, thickness)
//! with a shape nibble at the top, plus the y bit-6 flags.
//!
//! Legacy v15..=v26 packed sections (7-byte headers, 6-byte world boxes with
//! 4-bit payload markers) still load, so released cards stay readable; the
//! writer only emits v28. The in-development v27 layout was never released
//! and is not read: its saves go through the PC converter first.
//!
//! Plain data with no dependencies, so the host tests include this file as it is.

/// Shapes `sync_chunk` takes out in one call. On the console each one moves up to
/// the whole table a few times over: a chunk of a dense farm stood still for four
/// seconds. The rest waits until the chunk is loaded again.
const SYNC_SHAPES: usize = if cfg!(target_arch = "mips") { 8 } else { usize::MAX };

/// Edit records (boxes) held at once: five times 1.1.3's 4,096. The v27 card
/// budget is sized so a full store of five-byte world boxes still saves (see
/// `CARD_MAX`); a store of seven-byte extended records can need more and is
/// then refused rather than truncated.
// The bench build gives up records for its own code; the boot code has to fit.
pub const CAP: usize = if !cfg!(target_arch = "mips") {
    20_000
} else if cfg!(feature = "demo-audit") {
    // The fingerprints take room of their own.
    6_000
} else {
    SLOTS
};
/// Lever: VOXIDE_EDIT_SLOTS, nine bytes of RAM each. Fewer make a dense town more
/// likely to need its packed copy; the world holds as much either way. The PGO
/// twin is larger than the game and has to be profiled with 8000.
const SLOTS: usize = match option_env!("VOXIDE_EDIT_SLOTS") {
    Some(v) => {
        let (v, mut n, mut i) = (v.as_bytes(), 0, 0);
        while i < v.len() {
            n = n * 10 + (v[i] - b'0') as usize;
            i += 1;
        }
        assert!(n >= 3_000 && n <= 20_000, "VOXIDE_EDIT_SLOTS: 3000 to 20000");
        n
    }
    None => 11_000,
};
/// Home chunks / protected chunks the store can name at once.
pub const CHUNKS: usize = 2_560;

/// How far `Edits::read_packed_part` has got.
#[derive(Default)]
pub struct Part {
    c: usize,
    at: usize,
    last: Option<(u8, i32, i32, i32, i32, i32)>,
    pub more: bool,
}
/// Protected chunks named by this table: `pages` keeps them, and only an old
/// save still lists them here on its way in.
const NAMED: usize = if cfg!(target_arch = "mips") { 256 } else { CHUNKS };
const _: () = assert!(CAP < u16::MAX as usize);
const _: () = assert!(CHUNKS <= u16::MAX as usize);

/// Records below which a store is admitted without walking its table. The
/// packed card layout is admitted by bytes (`CARD_MAX`), not this count: small
/// records can exceed `SAVE_CAP` (up to 35,461 single cells across three
/// chunks), while a store that does not fit is refused rather than truncated.
pub const SAVE_CAP: usize = 4_096;
/// Chunk headers the packed card layout can name. A sprawling build touches
/// fewer chunks than it has records, but 256 (1.1.3's) would refuse a world
/// edited across more than a 256x256-block square, so the packed format allows
/// 1,280 (a 640x640-block square, enough for a fivefold castle town) at 5 B a
/// header.
pub const SAVE_CHUNKS: usize = 1_280;

/// Legacy (v15..=v26) card record sizes: a 7-byte chunk header, then 3-byte
/// cells, 4-byte runs, 5-byte chunk-local boxes and 6-byte world boxes. v27
/// packs a chunk header and a small world box into five bytes (see
/// `CHUNK_REC_V27` and `SMALL_BOX_REC`); the legacy sizes are still read by
/// `walk_packed` and the tools, which tell the two layouts apart by the
/// section's first word.
pub const CHUNK_REC: usize = 7;
/// A v27 chunk header: dimension, 11-bit chunk x/z and a 15-bit record count
/// whose top bit is the protected flag.
const CHUNK_REC_V27: usize = 5;
/// First word of a v28 packed section: an impossible legacy chunk count,
/// followed by the real one. Old readers refused it; this one branches on it.
/// v28 also widens the stored y range from 64 to 128 rows by borrowing
/// otherwise-unused bits in each record form, so the marker is what tells the
/// reader which y layout the section uses.
const V28_MARK: u16 = 0xFFFE;
/// Rows a stored edit can address. `CHU` is this in the world build; the card
/// tools include this module without the world, so the bound lives here.
const MAX_Y: i32 = 128;
pub const EDIT_REC: usize = 3;
/// A column/x-run record on the packed card: tag u16, block u8, then the
/// length in the low nibble and (v28) the y0 high bit in bit 7.
const RUN_REC: usize = 4;
/// A chunk-local box record on the packed card: tag u16, block u8, max cell u16.
pub const BOX_REC: usize = 5;
/// A legacy world-coordinate box/line record: tag u16, block u8, payload u24.
pub const WORLD_BOX_REC: usize = 6;
/// A v28 extended world box: the v27 seven-byte payload plus one byte with the
/// y0/y1 bit-6 flags, which the packed word has no room for.
const EXT_BOX_REC_V28: usize = 8;
/// A v27 world box small enough to fit five bytes: extents <= 63 each and a
/// height (y1 - y0) <= 15. The block keeps its whole byte; the escape to the
/// wider form is a marker byte rather than a stolen bit.
const SMALL_BOX_REC: usize = 5;
/// A v27 world record that needs its full geometry: a box with an extent over
/// 63 or a height over 15, and every line or ribbon. `EXT_MARK`, then a u32
/// payload carrying the block and the shape (see `write_packed`).
const EXT_REC: usize = 7;
/// Escape byte opening a v27 extended world record. It is not a cell id:
/// `bstate` hands out 0..=216 and 233..=238, so a small box never starts
/// with it.
const EXT_MARK: u8 = 0xFF;
/// Top nibble of a world record's payload marking a diagonal line (v23).
const LINE_MARK: u32 = 0xF;
/// Top nibble marking a diagonal ribbon (v24): line × thickness 2..=16.
const RIBBON_MARK: u32 = 0x1;
/// Record shape kind stored in `Rec::kind` / `Edits::kind`:
/// 0 = box, 1 = plain line, 2..=16 = ribbon with that thickness.
const KIND_BOX: u8 = 0;
const KIND_LINE: u8 = 1;
/// Number of straight diagonal directions a line can take (canonical order).
const LINE_DIRS: [(i32, i32, i32); 10] = [
    (1, 0, 1),
    (1, 0, -1),
    (1, 1, 0),
    (1, -1, 0),
    (1, 1, 1),
    (1, 1, -1),
    (1, -1, 1),
    (1, -1, -1),
    (0, 1, 1),
    (0, -1, 1),
];
/// Top bits of a packed record's cell tag: a run of cells, a local box, or a
/// world box (both bits set).
const RUN: u16 = 0x8000;
const BOX: u16 = 0x4000;
const WBOX: u16 = RUN | BOX;
/// Top bit of a chunk's record count: this chunk is protected from RESET CHUNK.
const PROTECTED: u16 = 0x8000;

/// World block coordinate range of a stored box. A 15-bit unsigned offset
/// from -16384 gives -16384..=16383; a box's max corner is clamped to 16383.
const WORLD_MIN: i32 = -16384;
const WORLD_MAX: i32 = 16383;
/// Largest extent (max - min) a box/line can hold on either horizontal axis.
const MAX_EXT: i32 = 127;
/// Home chunk columns the reach table tells apart (`Edits::reach`).
const REACH_COLS: usize = 64;
/// No record, in `Edits::find_around`'s answer.
const NO_REC: u16 = u16::MAX;

/// The record `find_around` found at an offset of -1..=1 from its cell.
#[inline]
fn at27(near: &[u16; 27], dx: i32, dy: i32, dz: i32) -> Option<usize> {
    let i = near[((dx + 1) * 9 + (dy + 1) * 3 + dz + 1) as usize];
    if i == NO_REC {
        None
    } else {
        Some(i as usize)
    }
}

/// One decoded box or diagonal line. Coordinates are inclusive world block
/// cells; for a line `(x0,y0,z0)..(x1,y1,z1)` are its canonical endpoints.
#[derive(Copy, Clone)]
struct Rec {
    x0: i32,
    z0: i32,
    x1: i32,
    z1: i32,
    y0: i32,
    y1: i32,
    blk: u8,
    kind: u8,
}

/// Per-record metadata is 7 bits: the 5-bit shape kind (0..=16) plus the two
/// y high bits v28 needs (y0 and y1 are 7 bits now). Packed into
/// `Edits::kind`, so the biggest store pays 7/8 byte a record.
// A whole byte: packed to the 7 bits it needs, moving the tail on every insert
// went bit by bit and took as long as the rest of the insert.
const KIND_BITS: usize = 8;
const KIND_BYTES: usize = (CAP * KIND_BITS + 7) / 8;
const SHAPE_BITS: u8 = 5;
const KIND_MASK: u8 = (1 << SHAPE_BITS) - 1;
/// Bit 5 of the 7-bit word: y0 bit 6. Bit 6: y1 bit 6.
const Y0_HI: u8 = 1 << 5;
const Y1_HI: u8 = 1 << 6;

const EMPTY_REC: Rec = Rec {
    x0: 0,
    z0: 0,
    x1: 0,
    z1: 0,
    y0: 0,
    y1: 0,
    blk: 0,
    kind: 0,
};

/// One block of cells set at once by `Edits::record_runs`: the column
/// `x`/`z..=z+dz` and the rows `y0..=y1`, a box. Eight bytes, `i16`/`u8`
/// because a run only ever names a cell inside the world.
///
/// The z stretch is what keeps a crater compact: neighbouring columns of a
/// blast commonly lose the same rows, so the caller logs them as one run
/// instead of one a column (a 23 x 23 crater logs tens of runs, not hundreds).
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub struct Run {
    pub x: i16,
    pub z: i16,
    pub y0: u8,
    pub y1: u8,
    /// Columns the run covers after `z` (0 is a single column).
    pub dz: u8,
}

impl Run {
    #[inline]
    fn rec(&self, blk: u8) -> Rec {
        Rec {
            x0: self.x as i32,
            z0: self.z as i32,
            x1: self.x as i32,
            z1: self.z as i32 + self.dz as i32,
            y0: self.y0 as i32,
            y1: self.y1 as i32,
            blk,
            kind: 0,
        }
    }
}

/// A store key (`key`) in a form `Edits` can carry from frame to frame: the
/// home chunk and the record's start cell. `before` is the store's own order
/// (`key`'s tuple, lexicographic), written out by hand: the derived `Ord`
/// spends a quarter of a kilobyte of code on `Option<Ordering>` plumbing, and
/// this is called from a binary search.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
struct PendKey {
    hcx: i16,
    hcz: i16,
    x0: i16,
    z0: i16,
    y0: i16,
}

impl PendKey {
    #[inline]
    fn of(r: &Rec) -> PendKey {
        PendKey {
            hcx: (r.x0 >> 4) as i16,
            hcz: (r.z0 >> 4) as i16,
            x0: r.x0 as i16,
            z0: r.z0 as i16,
            y0: r.y0 as i16,
        }
    }

    #[inline]
    fn of_run(r: &Run) -> PendKey {
        PendKey {
            hcx: (r.x as i32 >> 4) as i16,
            hcz: (r.z as i32 >> 4) as i16,
            x0: r.x,
            z0: r.z,
            y0: r.y0 as i16,
        }
    }

    /// Does this key sort before `other` in the store?
    #[inline(always)]
    fn before(&self, other: &PendKey) -> bool {
        if self.hcx != other.hcx {
            return self.hcx < other.hcx;
        }
        if self.hcz != other.hcz {
            return self.hcz < other.hcz;
        }
        if self.x0 != other.x0 {
            return self.x0 < other.x0;
        }
        if self.z0 != other.z0 {
            return self.z0 < other.z0;
        }
        self.y0 < other.y0
    }

    /// The key as a one-cell record, which is what the store's search takes
    /// (its order is `key`'s).
    #[inline]
    fn rec(&self) -> Rec {
        Rec {
            x0: self.x0 as i32,
            y0: self.y0 as i32,
            z0: self.z0 as i32,
            x1: self.x0 as i32,
            y1: self.y0 as i32,
            z1: self.z0 as i32,
            blk: 0,
            kind: 0,
        }
    }

    /// The first key after this one (a key names a cell, so at most one record
    /// starts at it).
    #[inline]
    fn next(&self) -> PendKey {
        PendKey {
            y0: self.y0 + 1,
            ..*self
        }
    }
}

/// Runs one `record_runs` call takes (512 x 8 B in the caller's buffer), and
/// the home chunks it may name (a blast's cube spans three by three at most).
pub const RUNS_MAX: usize = 512;
pub const RUNS_HOMES: usize = 16;

pub struct Edits {
    // Two u32 words per record (8 B * CAP = 32 KiB). Fields:
    //   lo: x0 offset 15 | z0 offset 15 << 15 | y0 low 2 << 30
    //   hi: y0 high 4 | ex 7 << 4 | ez 7 << 11 | y1 6 << 18 | blk 8 << 24
    // x0/z0 are offset by -WORLD_MIN (-16384), ex/ez are extent 0..127.
    lo: [u32; CAP],
    hi: [u32; CAP],
    /// Per-record bits: shape kind (5) and the y0/y1 high bits (1 each),
    /// a byte to a record. One spare byte lets `meta` read two bytes.
    kind: [u8; KIND_BYTES + 1],
    // Records are ordered dim 0, dim 1, dim 2; dim is implicit from these
    // counts. Within a dimension they are sorted by the key
    // (home_cx, home_cz, x0, z0, y0).
    dim_n: [u16; 3],
    n: usize,
    /// Entries of `CAP` this load of the store may not use. Zero is all of it,
    /// so that an empty store stays all zeroes.
    pub held_back: usize,
    // Protected chunks (chunk coords, dim). Up to CHUNKS, linear scan.
    pcx: [i16; NAMED],
    pcz: [i16; NAMED],
    pdim: [u8; NAMED],
    pn: usize,
    /// Distinct home chunks (dim + chunk coords) currently holding boxes.
    nck: usize,
    /// Scratch 16x16x16 bit grid (x fastest, then z, then y) for the save/load
    /// Edit coalescing pass; only live while `compact_blocks` runs.
    scratch: [u8; 512],
    /// For the home chunk columns with x chunk = index mod REACH_COLS: how far
    /// their records reach past their start corners, toward +x (plus one; zero
    /// for no records), +z and -z. It only grows until the store is cleared, so
    /// a lookup may scan too much but never too little.
    reach: [[u8; 3]; REACH_COLS],
    /// The join pass `record_runs` leaves for `merge_pending`: the
    /// dimension, whether one is pending, and the key range it covers plus the
    /// next key to look at (see `merge_pending`).
    pend_dim: u8,
    pend_on: bool,
    pend_next: PendKey,
    pend_hi: PendKey,
    /// Pages the last change touched, for `pages::Store`; `touched_all` if they
    /// were too many to list. Records added since it last packed everything.
    touched: [u32; TOUCHED],
    touched_n: usize,
    touched_all: bool,
    grown: usize,
}

const TOUCHED: usize = 32;

/// A home chunk's page (`pages`): dimension, chunk x and a quarter of chunk z,
/// in the order the records are kept in.
#[inline]
fn page_key(dim: u8, hcx: i32, hcz: i32) -> u32 {
    (dim as u32) << 20
        | ((hcx - (WORLD_MIN >> 4)) as u32) << 9
        | ((hcz - (WORLD_MIN >> 4)) as u32 >> 2)
}

#[path = "pages.rs"]
pub mod pages;

#[inline]
#[optimize(size)]
fn encode(x: usize, y: usize, z: usize) -> u16 {
    ((y as u16) << 8) | ((z as u16) << 4) | x as u16
}

#[inline]
#[optimize(size)]
fn decode(c: u16) -> (usize, usize, usize) {
    (
        (c & 15) as usize,
        (c >> 8) as usize,
        ((c >> 4) & 15) as usize,
    )
}

#[inline]
fn line_step(r: &Rec) -> (i32, i32, i32) {
    (
        (r.x1 - r.x0).signum(),
        (r.y1 - r.y0).signum(),
        (r.z1 - r.z0).signum(),
    )
}

#[inline]
fn line_len(r: &Rec) -> usize {
    let dx = (r.x1 - r.x0).abs();
    let dy = (r.y1 - r.y0).abs();
    let dz = (r.z1 - r.z0).abs();
    dx.max(dy).max(dz) as usize + 1
}

#[inline(never)]
#[optimize(size)]
fn line_dir_len(r: &Rec) -> (usize, i32) {
    let (sx, sy, sz) = line_step(r);
    let n = line_len(r) as i32;
    let mut i = 0;
    while i < LINE_DIRS.len() {
        if LINE_DIRS[i] == (sx, sy, sz) {
            return (i, n);
        }
        i += 1;
    }
    (0, n)
}

#[inline]
fn is_ribbon(r: &Rec) -> bool {
    r.kind >= 2
}

/// The axis a ribbon thickens along: the zero-step axis of an 8 two-axis
/// diagonal direction. (3-D directions have no zero step and are plain lines.)
#[inline]
fn ribbon_axis(r: &Rec) -> usize {
    let (sx, sy, _) = line_step(r);
    if sx == 0 {
        0
    } else if sy == 0 {
        1
    } else {
        2
    }
}

/// Is this line direction one of the 8 that has a perpendicular axis?
#[inline]
fn ribbon_dir_ok(dir: usize) -> bool {
    dir <= 3 || dir >= 8
}

#[inline]
fn axis_value(x: i32, y: i32, z: i32, axis: usize) -> i32 {
    match axis {
        0 => x,
        1 => y,
        _ => z,
    }
}

#[inline]
fn ribbon_base(r: &Rec) -> i32 {
    axis_value(r.x0, r.y0, r.z0, ribbon_axis(r))
}

#[inline(never)]
fn ribbon_cell(r: &Rec, t: i32, k: i32) -> (i32, i32, i32) {
    let (mut x, mut y, mut z) = line_cell(r, t);
    match ribbon_axis(r) {
        0 => x += k,
        1 => y += k,
        _ => z += k,
    }
    (x, y, z)
}

#[inline(never)]
fn bbox(r: &Rec) -> (i32, i32, i32, i32) {
    let x0 = r.x0.min(r.x1);
    let mut x1 = r.x0.max(r.x1);
    let z0 = r.z0.min(r.z1);
    let mut z1 = r.z0.max(r.z1);
    if is_ribbon(r) {
        let extra = r.kind as i32 - 1;
        match ribbon_axis(r) {
            0 => x1 += extra,
            2 => z1 += extra,
            _ => {}
        }
    }
    (x0, x1, z0, z1)
}

#[inline(never)]
fn y_range(r: &Rec) -> (i32, i32) {
    let y0 = r.y0.min(r.y1);
    let mut y1 = r.y0.max(r.y1);
    if is_ribbon(r) && ribbon_axis(r) == 1 {
        y1 += r.kind as i32 - 1;
    }
    (y0, y1)
}

#[inline(never)]
fn volume(r: &Rec) -> usize {
    if r.kind != 0 {
        let n = line_len(r);
        if r.kind >= 2 {
            return n * r.kind as usize;
        }
        return n;
    }
    if r.x0 > r.x1 || r.y0 > r.y1 || r.z0 > r.z1 {
        return 0;
    }
    ((r.x1 - r.x0 + 1) as usize)
        * ((r.y1 - r.y0 + 1) as usize)
        * ((r.z1 - r.z0 + 1) as usize)
}

/// Card bytes one record takes in the packed layout: 3 for a single cell, 4
/// for an x-run, 5 for a box inside one chunk and 6 for a world box or a
/// diagonal line/ribbon. Mirrors `write_packed`'s choice of encoding.
#[inline]
fn packed_record_len(r: &Rec) -> usize {
    if r.kind != 0 {
        return EXT_REC;
    }
    if r.x0 == r.x1 && r.z0 == r.z1 && r.y0 == r.y1 {
        // A single cell above y=63 has no room for the seventh y bit in the
        // 3-byte tag, so it rides the 4-byte run form's spare bit instead.
        return if r.y0 < 64 { EDIT_REC } else { RUN_REC };
    }
    let same_cx = (r.x0.max(r.x1) >> 4) == (r.x0 >> 4);
    let same_cz = (r.z0.max(r.z1) >> 4) == (r.z0 >> 4);
    if r.y0 == r.y1 && r.z0 == r.z1 && same_cx {
        RUN_REC
    } else if same_cx && same_cz {
        BOX_REC
    } else if (r.x1 - r.x0) <= 63
        && (r.z1 - r.z0) <= 63
        && (r.y1 - r.y0) <= 15
        && r.blk != EXT_MARK
        && r.y1 < 64
    {
        // The five-byte world box has no spare bit for a y over 63.
        SMALL_BOX_REC
    } else {
        // The extended world box carries the y high bits in an extra byte; a
        // line or ribbon (kind != 0) still fits its y0 high bit in the payload.
        EXT_BOX_REC_V28
    }
}

#[inline(never)]
#[optimize(size)]
fn encodable(r: &Rec) -> bool {
    if r.kind != 0 {
        if r.kind > 16 {
            return false;
        }
        let (sx, sy, sz) = line_step(r);
        let ax = (r.x1 - r.x0).abs();
        let ay = (r.y1 - r.y0).abs();
        let az = (r.z1 - r.z0).abs();
        let m = ax.max(ay).max(az);
        let nonzero = (sx != 0) as u8 + (sy != 0) as u8 + (sz != 0) as u8;
        if nonzero < 2 || m < 1 || m > MAX_EXT {
            return false;
        }
        if (ax != 0 && ax != m) || (ay != 0 && ay != m) || (az != 0 && az != m) {
            return false;
        }
        // Canonical endpoints: smaller x if x changes, else smaller z.
        if r.x0 != r.x1 {
            if r.x0 >= r.x1 {
                return false;
            }
        } else if r.z0 >= r.z1 {
            return false;
        }
        let mut dir = usize::MAX;
        let mut i = 0;
        while i < LINE_DIRS.len() {
            if LINE_DIRS[i] == (sx, sy, sz) {
                dir = i;
                break;
            }
            i += 1;
        }
        if dir == usize::MAX {
            return false;
        }
        if r.kind >= 2 {
            if r.kind == 1 || !ribbon_dir_ok(dir) {
                return false;
            }
        }
        let (x0, x1, z0, z1) = bbox(r);
        let (y0, y1) = y_range(r);
        return x0 >= WORLD_MIN
            && z0 >= WORLD_MIN
            && x1 <= WORLD_MAX
            && z1 <= WORLD_MAX
            && y0 >= 0
            && y1 < MAX_Y;
    }
    r.x0 >= WORLD_MIN
        && r.z0 >= WORLD_MIN
        && r.x1 <= WORLD_MAX
        && r.z1 <= WORLD_MAX
        && r.x0 <= r.x1
        && r.z0 <= r.z1
        && r.x1 - r.x0 <= MAX_EXT
        && r.z1 - r.z0 <= MAX_EXT
        && r.y0 >= 0
        && r.y0 <= r.y1
        && r.y1 < MAX_Y
}

#[inline]
#[optimize(size)]
fn air_bit_idx(x: i32, y: i32, z: i32) -> usize {
    ((y as usize) * 256 + (z as usize) * 16 + x as usize) as usize
}

#[inline]
#[optimize(size)]
fn air_bit(g: &[u8; 512], x: i32, y: i32, z: i32) -> bool {
    let i = air_bit_idx(x, y, z);
    g[i >> 3] & (1u8 << (i & 7)) != 0
}

#[inline]
#[optimize(size)]
fn air_bit_set(g: &mut [u8; 512], x: i32, y: i32, z: i32) {
    let i = air_bit_idx(x, y, z);
    g[i >> 3] |= 1u8 << (i & 7);
}

#[inline]
#[optimize(size)]
fn air_bit_clear(g: &mut [u8; 512], x: i32, y: i32, z: i32) {
    let i = air_bit_idx(x, y, z);
    g[i >> 3] &= !(1u8 << (i & 7));
}

/// Is record `r` of block `kind` wholly inside the 16x16x16 region at
/// (rx,ry,rz)?
#[inline(never)]
fn in_region(r: &Rec, rx: i32, ry: i32, rz: i32, kind: u8) -> bool {
    if r.blk != kind {
        return false;
    }
    let (xa, xb, za, zb) = bbox(r);
    let (ya, yb) = y_range(r);
    xa >= rx && xb < rx + 16 && ya >= ry && yb < ry + 16 && za >= rz && zb < rz + 16
}

#[inline]
fn key(r: &Rec) -> (i32, i32, i32, i32, i32) {
    (r.x0 >> 4, r.z0 >> 4, r.x0, r.z0, r.y0)
}

/// The canonical v22+ writer emits records grouped by dimension in strictly
/// increasing key order. The direct reader trusts that order and skips the
/// merge/overlap scans, so refuse a card that breaks it.
#[inline]
fn direct_order_ok(
    last: &mut Option<(u8, i32, i32, i32, i32, i32)>,
    dim: u8,
    r: &Rec,
) -> bool {
    let k = (dim, r.x0 >> 4, r.z0 >> 4, r.x0, r.z0, r.y0);
    if let Some(prev) = *last {
        if k <= prev {
            return false;
        }
    }
    *last = Some(k);
    true
}

#[inline]
fn same_home(r: &Rec, hcx: i32, hcz: i32) -> bool {
    (r.x0 >> 4) == hcx && (r.z0 >> 4) == hcz
}

#[inline(never)]
fn contains(r: &Rec, x: i32, y: i32, z: i32) -> bool {
    if r.kind == KIND_BOX {
        return x >= r.x0 && x <= r.x1 && y >= r.y0 && y <= r.y1 && z >= r.z0 && z <= r.z1;
    }
    let (sx, sy, sz) = line_step(r);
    let m = (line_len(r) - 1) as i32;
    if r.kind >= 2 {
        let axis = ribbon_axis(r);
        let base = ribbon_base(r);
        let c = axis_value(x, y, z, axis);
        if c < base || c - base >= r.kind as i32 {
            return false;
        }
        let (px, py, pz) = match axis {
            0 => (base, y, z),
            1 => (x, base, z),
            _ => (x, y, base),
        };
        let t = if sx != 0 {
            (px - r.x0) * sx
        } else if sz != 0 {
            (pz - r.z0) * sz
        } else {
            (py - r.y0) * sy
        };
        return t >= 0
            && t <= m
            && px == r.x0 + sx * t
            && py == r.y0 + sy * t
            && pz == r.z0 + sz * t;
    }
    let t = if sx != 0 {
        (x - r.x0) * sx
    } else if sz != 0 {
        (z - r.z0) * sz
    } else {
        (y - r.y0) * sy
    };
    t >= 0
        && t <= m
        && x == r.x0 + sx * t
        && y == r.y0 + sy * t
        && z == r.z0 + sz * t
}

/// A cell on a diagonal line at step index `t`, or on a box (unused).
#[inline]
fn line_cell(r: &Rec, t: i32) -> (i32, i32, i32) {
    let (sx, sy, sz) = line_step(r);
    (r.x0 + sx * t, r.y0 + sy * t, r.z0 + sz * t)
}

/// A straight diagonal line of two cells, canonical by start (x then z).
#[inline(never)]
#[optimize(size)]
fn line_from_cells(
    ax: i32,
    ay: i32,
    az: i32,
    bx: i32,
    by: i32,
    bz: i32,
    blk: u8,
) -> Option<Rec> {
    let (x0, y0, z0, x1, y1, z1) = if (ax, az) <= (bx, bz) {
        (ax, ay, az, bx, by, bz)
    } else {
        (bx, by, bz, ax, ay, az)
    };
    let r = Rec {
        x0,
        z0,
        x1,
        z1,
        y0,
        y1,
        blk,
        kind: KIND_LINE,
    };
    if encodable(&r) {
        Some(r)
    } else {
        None
    }
}

/// Extend a plain diagonal line by one endpoint cell, if that cell is exactly
/// one step beyond either end and the result is encodable.
#[inline(never)]
#[optimize(size)]
fn extend_line_with_cell(r: &Rec, x: i32, y: i32, z: i32, blk: u8) -> Option<Rec> {
    if r.kind == KIND_BOX || r.blk != blk {
        return None;
    }
    let (sx, sy, sz) = line_step(r);
    let u = if x == r.x0 - sx && y == r.y0 - sy && z == r.z0 - sz {
        Rec {
            x0: x,
            z0: z,
            x1: r.x1,
            z1: r.z1,
            y0: y,
            y1: r.y1,
            blk,
            kind: r.kind,
        }
    } else if x == r.x1 + sx && y == r.y1 + sy && z == r.z1 + sz {
        Rec {
            x0: r.x0,
            z0: r.z0,
            x1: x,
            z1: z,
            y0: r.y0,
            y1: y,
            blk,
            kind: r.kind,
        }
    } else {
        return None;
    };
    if encodable(&u) {
        Some(u)
    } else {
        None
    }
}

/// Merge two collinear adjacent lines or ribbons of the same block, kind
/// and direction.
#[inline(never)]
#[optimize(size)]
fn union_lines(a: &Rec, b: &Rec) -> Option<Rec> {
    if a.kind == KIND_BOX || a.kind != b.kind || a.blk != b.blk
        || line_step(a) != line_step(b)
    {
        return None;
    }
    if is_ribbon(a) && ribbon_base(a) != ribbon_base(b) {
        return None;
    }
    let (sx, sy, sz) = line_step(a);
    let (p, q) = if sx != 0 {
        if a.x0 <= b.x0 {
            (a, b)
        } else {
            (b, a)
        }
    } else if a.z0 <= b.z0 {
        (a, b)
    } else {
        (b, a)
    };
    if p.x1 + sx != q.x0 || p.y1 + sy != q.y0 || p.z1 + sz != q.z0 {
        return None;
    }
    let u = Rec {
        x0: p.x0,
        z0: p.z0,
        x1: q.x1,
        z1: q.z1,
        y0: p.y0,
        y1: q.y1,
        blk: a.blk,
        kind: a.kind,
    };
    if encodable(&u) && volume(&u) == volume(a) + volume(b) {
        Some(u)
    } else {
        None
    }
}

/// Merge two parallel lines/ribbons with the same line track, adjacent in
/// their thickness axis, into one thicker ribbon (up to 16 cells thick).
#[inline(never)]
#[optimize(size)]
fn union_ribbons(a: &Rec, b: &Rec) -> Option<Rec> {
    if a.kind == KIND_BOX
        || b.kind == KIND_BOX
        || a.blk != b.blk
        || line_step(a) != line_step(b)
        || line_len(a) != line_len(b)
    {
        return None;
    }
    let (sx, sy, sz) = line_step(a);
    let axis = if sx == 0 {
        0
    } else if sy == 0 {
        1
    } else if sz == 0 {
        2
    } else {
        return None;
    };
    if axis != 0 && (a.x0 != b.x0 || a.x1 != b.x1) {
        return None;
    }
    if axis != 1 && (a.y0 != b.y0 || a.y1 != b.y1) {
        return None;
    }
    if axis != 2 && (a.z0 != b.z0 || a.z1 != b.z1) {
        return None;
    }
    let base_a = axis_value(a.x0, a.y0, a.z0, axis);
    let base_b = axis_value(b.x0, b.y0, b.z0, axis);
    let ta = if a.kind == KIND_LINE { 1 } else { a.kind as i32 };
    let tb = if b.kind == KIND_LINE { 1 } else { b.kind as i32 };
    let lo = if base_b == base_a + ta {
        a
    } else if base_a == base_b + tb {
        b
    } else {
        return None;
    };
    let thickness = ta + tb;
    if thickness > 16 {
        return None;
    }
    let mut u = *lo;
    u.kind = thickness as u8;
    if encodable(&u) && volume(&u) == volume(a) + volume(b) {
        Some(u)
    } else {
        None
    }
}

/// If `r` is a 2..=16-cell axis-aligned run (one cell thick in the other two
/// axes), return (thickness axis, thickness). Such a run is one cross-section
/// of a diagonal ribbon.
#[inline(never)]
#[optimize(size)]
fn box_run(r: &Rec) -> Option<(usize, i32)> {
    if r.kind != KIND_BOX || r.x0 > r.x1 || r.y0 > r.y1 || r.z0 > r.z1 {
        return None;
    }
    let dx = r.x1 - r.x0;
    let dy = r.y1 - r.y0;
    let dz = r.z1 - r.z0;
    if dy == 0 && dz == 0 && dx > 0 && dx < 16 {
        Some((0, dx + 1))
    } else if dx == 0 && dz == 0 && dy > 0 && dy < 16 {
        Some((1, dy + 1))
    } else if dx == 0 && dy == 0 && dz > 0 && dz < 16 {
        Some((2, dz + 1))
    } else {
        None
    }
}

/// Merge a box-run cross-section with another adjacent run, or extend a
/// ribbon by one box-run cross-section at either end.
#[inline(never)]
#[optimize(size)]
fn union_box_ribbon(a: &Rec, b: &Rec) -> Option<Rec> {
    if a.kind == KIND_BOX && b.kind == KIND_BOX {
        let (aa, ta) = box_run(a)?;
        let (ab, tb) = box_run(b)?;
        if a.blk != b.blk || aa != ab || ta != tb {
            return None;
        }
        let same_span = match aa {
            0 => a.x0 == b.x0 && a.x1 == b.x1,
            1 => a.y0 == b.y0 && a.y1 == b.y1,
            _ => a.z0 == b.z0 && a.z1 == b.z1,
        };
        if !same_span {
            return None;
        }
        let (ax, ay, az) = (a.x0, a.y0, a.z0);
        let (bx, by, bz) = (b.x0, b.y0, b.z0);
        let (sx, sy, sz, ex, ey, ez) = if (ax, az) <= (bx, bz) {
            (ax, ay, az, bx, by, bz)
        } else {
            (bx, by, bz, ax, ay, az)
        };
        let u = Rec {
            x0: sx,
            z0: sz,
            x1: ex,
            z1: ez,
            y0: sy,
            y1: ey,
            blk: a.blk,
            kind: ta as u8,
        };
        return (encodable(&u) && volume(&u) == volume(a) + volume(b)).then_some(u);
    }
    let (run, rib) = if a.kind == KIND_BOX && b.kind >= 2 {
        (a, b)
    } else if b.kind == KIND_BOX && a.kind >= 2 {
        (b, a)
    } else {
        return None;
    };
    let (axis, t) = box_run(run)?;
    if t != rib.kind as i32 || axis != ribbon_axis(rib) || run.blk != rib.blk {
        return None;
    }
    let base = ribbon_base(rib);
    let (lo, hi) = match axis {
        0 => (run.x0, run.x1),
        1 => (run.y0, run.y1),
        _ => (run.z0, run.z1),
    };
    if lo != base || hi != base + t - 1 {
        return None;
    }
    let u = extend_line_with_cell(rib, run.x0, run.y0, run.z0, rib.blk)?;
    (volume(&u) == volume(rib) + volume(run)).then_some(u)
}

/// Do two stored shapes share any cell? Boxes, lines and ribbons are handled.
#[inline(never)]
#[optimize(size)]
fn shapes_intersect(a: &Rec, b: &Rec) -> bool {
    let (ax0, ax1, az0, az1) = bbox(a);
    let (bx0, bx1, bz0, bz1) = bbox(b);
    let (ay0, ay1) = y_range(a);
    let (by0, by1) = y_range(b);
    if ax1 < bx0 || bx1 < ax0 || az1 < bz0 || bz1 < az0 || ay1 < by0 || by1 < ay0 {
        return false;
    }
    if a.kind == KIND_BOX && b.kind == KIND_BOX {
        return true;
    }
    let probe = if a.kind != KIND_BOX { a } else { b };
    let other = if a.kind != KIND_BOX { b } else { a };
    if probe.kind == KIND_LINE {
        let n = line_len(probe) as i32;
        let mut t = 0;
        while t < n {
            let (x, y, z) = line_cell(probe, t);
            if contains(other, x, y, z) {
                return true;
            }
            t += 1;
        }
        return false;
    }
    let n = line_len(probe) as i32;
    let thick = probe.kind as i32;
    let mut t = 0;
    while t < n {
        let mut k = 0;
        while k < thick {
            let (x, y, z) = ribbon_cell(probe, t, k);
            if contains(other, x, y, z) {
                return true;
            }
            k += 1;
        }
        t += 1;
    }
    false
}

/// The cell rectangle of ribbon `r` inside chunk (cx, cz):
/// `(first_t, last_t, first_k, last_k)`, or None when disjoint.
#[inline(never)]
#[optimize(size)]
fn ribbon_chunk_rect(r: &Rec, cx: i32, cz: i32) -> Option<(i32, i32, i32, i32)> {
    let cx0 = cx * 16;
    let cz0 = cz * 16;
    let n = line_len(r) as i32;
    let tmax = r.kind as i32;
    let axis = ribbon_axis(r);
    let base = ribbon_base(r);
    let (mut k0, mut k1) = (0, tmax - 1);
    if axis == 0 {
        k0 = k0.max(cx0 - base);
        k1 = k1.min(cx0 + 15 - base);
    }
    if axis == 2 {
        k0 = k0.max(cz0 - base);
        k1 = k1.min(cz0 + 15 - base);
    }
    if k0 > k1 {
        return None;
    }
    let (mut first, mut last) = (i32::MAX, -1);
    let mut t = 0;
    while t < n {
        let (x, _, z) = line_cell(r, t);
        let inside = match axis {
            0 => z >= cz0 && z <= cz0 + 15,
            1 => x >= cx0 && x <= cx0 + 15 && z >= cz0 && z <= cz0 + 15,
            _ => x >= cx0 && x <= cx0 + 15,
        };
        if inside {
            if first == i32::MAX {
                first = t;
            }
            last = t;
        }
        t += 1;
    }
    (last >= first).then_some((first, last, k0, k1))
}

/// Build a valid box/line/ribbon covering ribbon `r` cells with line indices
/// `t0..=t1` and thickness offsets `k0..=k1`.
#[inline(never)]
#[optimize(size)]
fn ribbon_range(r: &Rec, t0: i32, t1: i32, k0: i32, k1: i32) -> Rec {
    if t0 == t1 {
        let (ax, ay, az) = ribbon_cell(r, t0, k0);
        let (bx, by, bz) = ribbon_cell(r, t0, k1);
        return Rec {
            x0: ax.min(bx),
            z0: az.min(bz),
            x1: ax.max(bx),
            z1: az.max(bz),
            y0: ay.min(by),
            y1: ay.max(by),
            blk: r.blk,
            kind: KIND_BOX,
        };
    }
    let (ax, ay, az) = ribbon_cell(r, t0, k0);
    let (bx, by, bz) = ribbon_cell(r, t1, k0);
    let kind = if k0 == k1 {
        KIND_LINE
    } else {
        (k1 - k0 + 1) as u8
    };
    Rec {
        x0: ax,
        z0: az,
        x1: bx,
        z1: bz,
        y0: ay,
        y1: by,
        blk: r.blk,
        kind,
    }
}

#[inline(never)]
#[optimize(size)]
fn push_ribbon_range(
    out: &mut [Rec],
    n: &mut usize,
    r: &Rec,
    t0: i32,
    t1: i32,
    k0: i32,
    k1: i32,
) {
    if t0 <= t1 && k0 <= k1 {
        out[*n] = ribbon_range(r, t0, t1, k0, k1);
        *n += 1;
    }
}

#[inline(never)]
fn overlaps_chunk(r: &Rec, cx: i32, cz: i32) -> bool {
    let x0 = cx * 16;
    let z0 = cz * 16;
    if r.kind == KIND_BOX {
        return r.x1 >= x0 && r.x0 <= x0 + 15 && r.z1 >= z0 && r.z0 <= z0 + 15;
    }
    if r.kind >= 2 {
        return ribbon_chunk_rect(r, cx, cz).is_some();
    }
    let (bx0, bx1, bz0, bz1) = bbox(r);
    if bx1 < x0 || bx0 > x0 + 15 || bz1 < z0 || bz0 > z0 + 15 {
        return false;
    }
    let n = line_len(r) as i32;
    let mut t = 0;
    while t < n {
        let (x, _, z) = line_cell(r, t);
        if x >= x0 && x <= x0 + 15 && z >= z0 && z <= z0 + 15 {
            return true;
        }
        t += 1;
    }
    false
}

/// Intersection of a shape with one chunk, or None.
#[inline(never)]
#[optimize(size)]
fn clipped_to_chunk(r: &Rec, cx: i32, cz: i32) -> Option<Rec> {
    if r.kind >= 2 {
        let (first, last, k0, k1) = ribbon_chunk_rect(r, cx, cz)?;
        return Some(ribbon_range(r, first, last, k0, k1));
    }
    if r.kind == KIND_LINE {
        let x0 = cx * 16;
        let z0 = cz * 16;
        let n = line_len(r) as i32;
        let (mut first, mut last) = (i32::MAX, -1);
        let mut t = 0;
        while t < n {
            let (x, _, z) = line_cell(r, t);
            if x >= x0 && x <= x0 + 15 && z >= z0 && z <= z0 + 15 {
                if first == i32::MAX {
                    first = t;
                }
                last = t;
            }
            t += 1;
        }
        if last < first {
            return None;
        }
        if first == last {
            let (x, y, z) = line_cell(r, first);
            return Some(Rec {
                x0: x,
                z0: z,
                x1: x,
                z1: z,
                y0: y,
                y1: y,
                blk: r.blk,
                kind: KIND_BOX,
            });
        }
        let (x0s, y0s, z0s) = line_cell(r, first);
        let (x1s, y1s, z1s) = line_cell(r, last);
        return Some(Rec {
            x0: x0s,
            z0: z0s,
            x1: x1s,
            z1: z1s,
            y0: y0s,
            y1: y1s,
            blk: r.blk,
            kind: KIND_LINE,
        });
    }
    let x0 = r.x0.max(cx * 16);
    let x1 = r.x1.min(cx * 16 + 15);
    let z0 = r.z0.max(cz * 16);
    let z1 = r.z1.min(cz * 16 + 15);
    if x0 > x1 || z0 > z1 {
        None
    } else {
        Some(Rec {
            x0,
            z0,
            x1,
            z1,
            y0: r.y0,
            y1: r.y1,
            blk: r.blk,
            kind: KIND_BOX,
        })
    }
}

/// Append one straight line segment of `len` cells starting at (x,y,z) with
/// step (sx,sy,sz). A one-cell segment is stored as a box.
#[inline(never)]
#[optimize(size)]
fn push_line_seg(
    out: &mut [Rec],
    n: &mut usize,
    x: i32,
    y: i32,
    z: i32,
    sx: i32,
    sy: i32,
    sz: i32,
    len: i32,
    blk: u8,
) {
    if len <= 0 {
        return;
    }
    if len == 1 {
        out[*n] = Rec {
            x0: x,
            z0: z,
            x1: x,
            z1: z,
            y0: y,
            y1: y,
            blk,
            kind: KIND_BOX,
        };
    } else {
        out[*n] = Rec {
            x0: x,
            z0: z,
            x1: x + sx * (len - 1),
            z1: z + sz * (len - 1),
            y0: y,
            y1: y + sy * (len - 1),
            blk,
            kind: KIND_LINE,
        };
    }
    *n += 1;
}

/// Partition `r` around one cell into at most six boxes (or two line/ribbon
/// pieces plus up to two thickness boxes for a ribbon).
#[inline(never)]
#[optimize(size)]
fn split_around_rec(r: &Rec, x: i32, y: i32, z: i32, out: &mut [Rec; 6]) -> usize {
    if r.kind >= 2 {
        let axis = ribbon_axis(r);
        let base = ribbon_base(r);
        let k = axis_value(x, y, z, axis) - base;
        let (px, py, pz) = match axis {
            0 => (r.x0, y, z),
            1 => (x, r.y0, z),
            _ => (x, y, r.z0),
        };
        let (sx, sy, sz) = line_step(r);
        let n = line_len(r) as i32;
        let m = n - 1;
        let t = if sx != 0 {
            (px - r.x0) * sx
        } else if sz != 0 {
            (pz - r.z0) * sz
        } else {
            (py - r.y0) * sy
        };
        let thick = r.kind as i32;
        let mut c = 0usize;
        if t > 0 {
            push_ribbon_range(out, &mut c, r, 0, t - 1, 0, thick - 1);
        }
        if t < m {
            push_ribbon_range(out, &mut c, r, t + 1, m, 0, thick - 1);
        }
        if k > 0 {
            push_ribbon_range(out, &mut c, r, t, t, 0, k - 1);
        }
        if k + 1 < thick {
            push_ribbon_range(out, &mut c, r, t, t, k + 1, thick - 1);
        }
        return c;
    }
    if r.kind == KIND_LINE {
        let n = line_len(r) as i32;
        let (sx, sy, sz) = line_step(r);
        let m = n - 1;
        let t = if sx != 0 {
            (x - r.x0) * sx
        } else if sz != 0 {
            (z - r.z0) * sz
        } else {
            (y - r.y0) * sy
        };
        let mut k = 0usize;
        if t > 0 {
            push_line_seg(out, &mut k, r.x0, r.y0, r.z0, sx, sy, sz, t, r.blk);
        }
        if t < m {
            let (px, py, pz) = line_cell(r, t + 1);
            push_line_seg(out, &mut k, px, py, pz, sx, sy, sz, m - t, r.blk);
        }
        return k;
    }
    let mut n = 0usize;
    let mut push = |xa: i32, ya: i32, za: i32, xb: i32, yb: i32, zb: i32| {
        if xa <= xb && ya <= yb && za <= zb {
            out[n] = Rec {
                x0: xa,
                z0: za,
                x1: xb,
                z1: zb,
                y0: ya,
                y1: yb,
                blk: r.blk,
                kind: KIND_BOX,
            };
            n += 1;
        }
    };
    if x > r.x0 {
        push(r.x0, r.y0, r.z0, x - 1, r.y1, r.z1);
    }
    if x < r.x1 {
        push(x + 1, r.y0, r.z0, r.x1, r.y1, r.z1);
    }
    if y > r.y0 {
        push(x, r.y0, r.z0, x, y - 1, r.z1);
    }
    if y < r.y1 {
        push(x, y + 1, r.z0, x, r.y1, r.z1);
    }
    if z > r.z0 {
        push(x, y, r.z0, x, y, z - 1);
    }
    if z < r.z1 {
        push(x, y, z + 1, x, y, r.z1);
    }
    n
}

/// Partition `r` outside one chunk's x/z footprint. The result covers every
/// cell of `r` not inside the chunk, in at most four boxes/line/ribbon pieces.
#[inline(never)]
#[optimize(size)]
fn subtract_chunk(r: &Rec, cx: i32, cz: i32, out: &mut [Rec; 4]) -> usize {
    if r.kind >= 2 {
        let Some((first, last, k0, k1)) = ribbon_chunk_rect(r, cx, cz) else {
            out[0] = *r;
            return 1;
        };
        let n = line_len(r) as i32;
        let thick = r.kind as i32;
        let mut c = 0usize;
        if first > 0 {
            push_ribbon_range(out, &mut c, r, 0, first - 1, 0, thick - 1);
        }
        if last + 1 < n {
            push_ribbon_range(out, &mut c, r, last + 1, n - 1, 0, thick - 1);
        }
        if k0 > 0 {
            push_ribbon_range(out, &mut c, r, first, last, 0, k0 - 1);
        }
        if k1 + 1 < thick {
            push_ribbon_range(out, &mut c, r, first, last, k1 + 1, thick - 1);
        }
        return c;
    }
    if r.kind == KIND_LINE {
        let x0 = cx * 16;
        let z0 = cz * 16;
        let n = line_len(r) as i32;
        let (mut first, mut last) = (i32::MAX, -1);
        let mut t = 0;
        while t < n {
            let (x, _, z) = line_cell(r, t);
            if x >= x0 && x <= x0 + 15 && z >= z0 && z <= z0 + 15 {
                if first == i32::MAX {
                    first = t;
                }
                last = t;
            }
            t += 1;
        }
        let mut k = 0usize;
        if last < first {
            out[0] = *r;
            return 1;
        }
        let (sx, sy, sz) = line_step(r);
        if first > 0 {
            push_line_seg(out, &mut k, r.x0, r.y0, r.z0, sx, sy, sz, first, r.blk);
        }
        if last + 1 < n {
            let (px, py, pz) = line_cell(r, last + 1);
            push_line_seg(out, &mut k, px, py, pz, sx, sy, sz, n - 1 - last, r.blk);
        }
        return k;
    }
    let cx0 = cx * 16;
    let cx1 = cx0 + 15;
    let cz0 = cz * 16;
    let cz1 = cz0 + 15;
    let mut n = 0usize;
    let mut push = |xa: i32, za: i32, xb: i32, zb: i32| {
        if xa <= xb && za <= zb {
            out[n] = Rec {
                x0: xa,
                z0: za,
                x1: xb,
                z1: zb,
                y0: r.y0,
                y1: r.y1,
                blk: r.blk,
                kind: KIND_BOX,
            };
            n += 1;
        }
    };
    let lx1 = r.x1.min(cx0 - 1);
    if r.x0 <= lx1 {
        push(r.x0, r.z0, lx1, r.z1);
    }
    let rx0 = r.x0.max(cx1 + 1);
    if rx0 <= r.x1 {
        push(rx0, r.z0, r.x1, r.z1);
    }
    let mx0 = r.x0.max(cx0);
    let mx1 = r.x1.min(cx1);
    if mx0 <= mx1 {
        let lz1 = r.z1.min(cz0 - 1);
        if r.z0 <= lz1 {
            push(mx0, r.z0, mx1, lz1);
        }
        let hz0 = r.z0.max(cz1 + 1);
        if hz0 <= r.z1 {
            push(mx0, hz0, mx1, r.z1);
        }
    }
    n
}

impl Edits {
    /// Record `i` for the host tools: dim, x0, y0, z0, x1, y1, z1, block, kind.
    #[cfg(not(target_arch = "mips"))]
    pub fn raw(&self, i: usize) -> [i32; 9] {
        let r = self.get_rec(i);
        let mut d = 0;
        let mut left = i;
        while left >= self.dim_n[d] as usize {
            left -= self.dim_n[d] as usize;
            d += 1;
        }
        [d as i32, r.x0, r.y0, r.z0, r.x1, r.y1, r.z1, r.blk as i32, r.kind as i32]
    }

    pub const fn new() -> Self {
        Self {
            lo: [0; CAP],
            hi: [0; CAP],
            kind: [0; KIND_BYTES + 1],
            dim_n: [0; 3],
            n: 0,
            held_back: 0,
            pcx: [0; NAMED],
            pcz: [0; NAMED],
            pdim: [0; NAMED],
            pn: 0,
            nck: 0,
            scratch: [0; 512],
            reach: [[0; 3]; REACH_COLS],
            pend_dim: 0,
            pend_on: false,
            pend_next: PendKey {
                hcx: 0,
                hcz: 0,
                x0: 0,
                z0: 0,
                y0: 0,
            },
            pend_hi: PendKey {
                hcx: 0,
                hcz: 0,
                x0: 0,
                z0: 0,
                y0: 0,
            },
            touched: [0; TOUCHED],
            touched_n: 0,
            touched_all: false,
            grown: 0,
        }
    }

    /// Note that the records of a home chunk have changed.
    #[inline(never)]
    #[optimize(size)]
    fn touch(&mut self, dim: u8, hcx: i32, hcz: i32) {
        let k = page_key(dim, hcx, hcz);
        let mut i = 0;
        while i < self.touched_n {
            if self.touched[i] == k {
                return;
            }
            i += 1;
        }
        if i == TOUCHED {
            self.touched_all = true;
            return;
        }
        self.touched[i] = k;
        self.touched_n = i + 1;
    }

    #[optimize(size)]
    pub fn clear(&mut self) {
        self.n = 0;
        self.dim_n = [0; 3];
        self.pn = 0;
        self.nck = 0;
        self.reach = [[0; 3]; REACH_COLS];
        self.pend_on = false;
        self.touched_n = 0;
        self.touched_all = false;
        self.grown = 0;
    }

    /// The home chunks (first and last z) in column `hcx` whose records can
    /// touch x >= `minx` and z in `minz..=maxz`, or None when none can.
    #[inline]
    fn window(&self, hcx: i32, minx: i32, minz: i32, maxz: i32) -> Option<(i32, i32)> {
        let [rx, far, near] = self.reach[hcx as usize & (REACH_COLS - 1)];
        if rx == 0 || hcx * 16 + 15 + (rx as i32 - 1) < minx {
            return None;
        }
        Some(((minz - far as i32) >> 4, (maxz + near as i32) >> 4))
    }

    /// Storage records in use.
    #[optimize(size)]
    pub fn len(&self) -> usize {
        self.n
    }

    /// Storage records that can still be added.
    #[optimize(size)]
    pub fn room(&self) -> usize {
        (CAP - self.held_back).saturating_sub(self.n)
    }

    /// Distinct home chunks holding boxes.
    #[optimize(size)]
    pub fn chunks(&self) -> usize {
        self.nck
    }

    #[inline]
    #[optimize(size)]
    fn dim_start(&self, dim: u8) -> usize {
        match dim {
            0 => 0,
            1 => self.dim_n[0] as usize,
            2 => self.dim_n[0] as usize + self.dim_n[1] as usize,
            _ => self.n,
        }
    }

    #[inline]
    #[optimize(size)]
    fn dim_end(&self, dim: u8) -> usize {
        if (dim as usize) < 3 {
            self.dim_start(dim) + self.dim_n[dim as usize] as usize
        } else {
            self.dim_start(dim)
        }
    }

    /// The 7-bit per-record word: shape kind in bits 0..4, y0/y1 high bits.
    #[inline]
    fn meta(&self, i: usize) -> u8 {
        if KIND_BITS == 8 {
            return self.kind[i];
        }
        let bit = i * KIND_BITS;
        let at = bit >> 3;
        let sh = (bit & 7) as u32;
        let w = self.kind[at] as u16 | (self.kind[at + 1] as u16) << 8;
        ((w >> sh) as u8) & ((1u16 << KIND_BITS) - 1) as u8
    }

    /// Shape kind of record `i` (0 = box, 1 = line, 2..=16 = ribbon thickness).
    #[inline]
    fn shape(&self, i: usize) -> u8 {
        self.meta(i) & KIND_MASK
    }

    #[inline]
    fn set_meta(&mut self, i: usize, m: u8) {
        if KIND_BITS == 8 {
            self.kind[i] = m;
            return;
        }
        let bit = i * KIND_BITS;
        let at = bit >> 3;
        let sh = (bit & 7) as u32;
        let w = self.kind[at] as u16 | (self.kind[at + 1] as u16) << 8;
        let mask = ((1u16 << KIND_BITS) - 1) << sh;
        let w = (w & !mask) | ((m as u16) << sh);
        self.kind[at] = w as u8;
        self.kind[at + 1] = (w >> 8) as u8;
    }

    /// Set only the shape kind, keeping the y high bits in the same word.
    #[inline]
    #[allow(dead_code)]
    fn set_shape(&mut self, i: usize, v: u8) {
        let m = self.meta(i);
        self.set_meta(i, (m & !KIND_MASK) | (v & KIND_MASK));
    }

    /// Move the packed shapes of records `from..to` to `dst`, matching a
    /// `copy_within` of `lo`/`hi` (either direction). Moves whole bytes of the
    /// packed bit array rather than one 5-bit field at a time: insert/remove
    /// already memmoves 8 B a record, so this must stay in the same league.
    #[inline(never)]
    #[optimize(size)]
    fn move_shapes(&mut self, from: usize, to: usize, dst: usize) {
        if from == to {
            return;
        }
        if KIND_BITS == 8 {
            self.kind.copy_within(from..to, dst);
            return;
        }
        let nbits = (to - from) * KIND_BITS;
        let sbit = from * KIND_BITS;
        let dbit = dst * KIND_BITS;
        let nbytes = (nbits + 7) / 8;
        if dbit > sbit {
            let mut i = nbytes;
            while i > 0 {
                i -= 1;
                let v = self.kind_bits(sbit + i * 8);
                self.kind_put(dbit + i * 8, v);
            }
        } else {
            let mut i = 0;
            while i < nbytes {
                let v = self.kind_bits(sbit + i * 8);
                self.kind_put(dbit + i * 8, v);
                i += 1;
            }
        }
    }

    /// Eight shape bits starting at absolute bit `bit` (may straddle two bytes).
    #[inline(always)]
    fn kind_bits(&self, bit: usize) -> u8 {
        let at = bit >> 3;
        let sh = (bit & 7) as u32;
        let w = self.kind[at] as u16 | (self.kind[at + 1] as u16) << 8;
        (w >> sh) as u8
    }

    #[inline(always)]
    fn kind_put(&mut self, bit: usize, v: u8) {
        let at = bit >> 3;
        let sh = (bit & 7) as u32;
        let w = self.kind[at] as u16 | (self.kind[at + 1] as u16) << 8;
        let w = (w & !(0xFFu16 << sh)) | ((v as u16) << sh);
        self.kind[at] = w as u8;
        self.kind[at + 1] = (w >> 8) as u8;
    }

    #[inline]
    fn get_rec(&self, i: usize) -> Rec {
        let a = self.lo[i];
        let b = self.hi[i];
        let m = self.meta(i);
        let x0 = (a & 0x7FFF) as i32 + WORLD_MIN;
        let z0 = ((a >> 15) & 0x7FFF) as i32 + WORLD_MIN;
        let y0 = (((a >> 30) & 3) | ((b & 0xF) << 2)) as i32
            | ((m & Y0_HI != 0) as i32) << 6;
        let blk = (b >> 24) as u8;
        let shape = m & KIND_MASK;
        if shape != 0 {
            let dir = ((b >> 4) & 0xF) as usize;
            let len = (((b >> 8) & 0x7F) as i32) + 2;
            let (sx, sy, sz) = if dir < LINE_DIRS.len() {
                LINE_DIRS[dir]
            } else {
                (1, 0, 0)
            };
            Rec {
                x0,
                z0,
                x1: x0 + sx * (len - 1),
                z1: z0 + sz * (len - 1),
                y0,
                y1: y0 + sy * (len - 1),
                blk,
                kind: shape,
            }
        } else {
            let ex = ((b >> 4) & 0x7F) as i32;
            let ez = ((b >> 11) & 0x7F) as i32;
            let y1 = ((b >> 18) & 0x3F) as i32 | ((m & Y1_HI != 0) as i32) << 6;
            Rec {
                x0,
                z0,
                x1: x0 + ex,
                z1: z0 + ez,
                y0,
                y1,
                blk,
                kind: 0,
            }
        }
    }

    #[inline]
    fn put_rec(&mut self, i: usize, r: &Rec) {
        let (_, bx1, bz0, bz1) = bbox(r);
        let e = &mut self.reach[(r.x0 >> 4) as usize & (REACH_COLS - 1)];
        e[0] = e[0].max((bx1 - r.x0).min(MAX_EXT) as u8 + 1);
        e[1] = e[1].max((bz1 - r.z0).min(MAX_EXT) as u8);
        e[2] = e[2].max((r.z0 - bz0).min(MAX_EXT) as u8);
        // Computed before the stores so the call clears caller-clobbered
        // register tracking in the link-time cache gate (linear scan).
        let (dir, len) = line_dir_len(r);
        let xoff = (r.x0 - WORLD_MIN) as u32;
        let zoff = (r.z0 - WORLD_MIN) as u32;
        let y0 = r.y0 as u32;
        let lo = (xoff & 0x7FFF) | ((zoff & 0x7FFF) << 15) | ((y0 & 3) << 30);
        self.lo[i] = lo;
        if r.kind != 0 {
            let thick = if r.kind >= 2 {
                (r.kind as u32 - 1) << 15
            } else {
                0
            };
            self.hi[i] = ((y0 >> 2) & 0xF)
                | ((dir as u32 & 0xF) << 4)
                | (((len - 2) as u32 & 0x7F) << 8)
                | thick
                | ((r.blk as u32) << 24);
            self.set_meta(i, (r.kind & KIND_MASK) | (((y0 >> 6) as u8 & 1) << 5));
        } else {
            let ex = (r.x1 - r.x0) as u32;
            let ez = (r.z1 - r.z0) as u32;
            let y1 = r.y1 as u32;
            self.hi[i] = ((y0 >> 2) & 0xF)
                | ((ex & 0x7F) << 4)
                | ((ez & 0x7F) << 11)
                | ((y1 & 0x3F) << 18)
                | ((r.blk as u32) << 24);
            self.set_meta(
                i,
                (((y0 >> 6) as u8 & 1) << 5) | (((y1 >> 6) as u8 & 1) << 6),
            );
        }
    }

    /// First record in `dim` whose (home_cx, home_cz) is >= (hcx, hcz).
    fn lower_bound_home(&self, dim: u8, hcx: i32, hcz: i32) -> usize {
        // Both chunk numbers are the top 11 bits of the packed 15-bit offsets,
        // so one compare orders them without decoding the record.
        const BASE: i32 = WORLD_MIN >> 4;
        let want = (hcx - BASE) * 2048 + (hcz - BASE).clamp(0, 2048);
        let mut a = self.dim_start(dim);
        let mut b = self.dim_end(dim);
        while a < b {
            let m = (a + b) / 2;
            let w = self.lo[m];
            let home = ((w >> 4 & 0x7FF) << 11 | w >> 19 & 0x7FF) as i32;
            if home < want {
                a = m + 1;
            } else {
                b = m;
            }
        }
        a
    }

    fn lower_bound_rec(&self, dim: u8, r: &Rec) -> usize {
        let mut a = self.dim_start(dim);
        let mut b = self.dim_end(dim);
        let k = key(r);
        while a < b {
            let m = (a + b) / 2;
            if key(&self.get_rec(m)) < k {
                a = m + 1;
            } else {
                b = m;
            }
        }
        a
    }

    #[optimize(size)]
    /// Exact lookup of a box-run candidate (start cell key order); used by
    /// compaction ribbon recognition so it does not scan the 9x9 lookup window
    /// for every pillar/run on the store.
    fn box_run_at(&self, dim: u8, cand: &Rec) -> Option<usize> {
        let end = self.dim_end(dim);
        let pos = self.lower_bound_rec(dim, cand);
        if pos < end {
            let o = self.get_rec(pos);
            if o.kind == KIND_BOX
                && o.blk == cand.blk
                && o.x0 == cand.x0
                && o.y0 == cand.y0
                && o.z0 == cand.z0
                && o.x1 == cand.x1
                && o.y1 == cand.y1
                && o.z1 == cand.z1
            {
                return Some(pos);
            }
        }
        None
    }

    fn home_exists_other(&self, dim: u8, hcx: i32, hcz: i32, exclude: Option<usize>) -> bool {
        let end = self.dim_end(dim);
        let mut i = self.lower_bound_home(dim, hcx, hcz);
        while i < end {
            let r = self.get_rec(i);
            if (r.x0 >> 4) != hcx || (r.z0 >> 4) != hcz {
                return false;
            }
            if Some(i) != exclude {
                return true;
            }
            i += 1;
        }
        false
    }

    #[inline]
    #[optimize(size)]
    fn home_exists(&self, dim: u8, hcx: i32, hcz: i32) -> bool {
        self.home_exists_other(dim, hcx, hcz, None)
    }

    #[optimize(size)]
    fn add_protected_loaded(&mut self, dim: u8, cx: i32, cz: i32) -> bool {
        if self.is_protected(dim, cx, cz) {
            return true;
        }
        if self.pn >= NAMED {
            return false;
        }
        let i = self.pn;
        self.pcx[i] = cx as i16;
        self.pcz[i] = cz as i16;
        self.pdim[i] = dim;
        self.pn += 1;
        true
    }

    #[optimize(size)]
    fn remove_protected(&mut self, dim: u8, cx: i32, cz: i32) {
        let mut i = 0;
        while i < self.pn {
            if self.pdim[i] == dim
                && self.pcx[i] as i32 == cx
                && self.pcz[i] as i32 == cz
            {
                let last = self.pn - 1;
                self.pcx[i] = self.pcx[last];
                self.pcz[i] = self.pcz[last];
                self.pdim[i] = self.pdim[last];
                self.pn = last;
                return;
            }
            i += 1;
        }
    }

    #[optimize(size)]
    fn protected_only_count(&self) -> usize {
        let mut n = 0usize;
        let mut i = 0;
        while i < self.pn {
            if !self.home_exists(self.pdim[i], self.pcx[i] as i32, self.pcz[i] as i32) {
                n += 1;
            }
            i += 1;
        }
        n
    }

    #[optimize(size)]
    fn header_count(&self) -> usize {
        self.nck + self.protected_only_count()
    }

    /// Would removing `remove` (one record in `dim`) and inserting `adds`
    /// fit the store's record table and named-chunk table?
    #[optimize(size)]
    fn placement_fits(&self, dim: u8, remove: Option<usize>, adds: &[Rec]) -> bool {
        let mut i = 0;
        while i < adds.len() {
            if !encodable(&adds[i]) {
                return false;
            }
            i += 1;
        }
        let freed = if remove.is_some() { 1 } else { 0 };
        if self.room() + freed < adds.len() {
            return false;
        }
        if self.nck + self.pn + adds.len() <= CHUNKS {
            return true;
        }
        let mut nck_after = self.nck;
        if let Some(pos) = remove {
            let old = self.get_rec(pos);
            if !self.home_exists_other(dim, old.x0 >> 4, old.z0 >> 4, Some(pos)) {
                nck_after -= 1;
            }
        }
        let mut new_keys = [(0i32, 0i32); 8];
        let mut nnew = 0usize;
        i = 0;
        while i < adds.len() {
            let k = (adds[i].x0 >> 4, adds[i].z0 >> 4);
            let mut dup = false;
            let mut j = 0;
            while j < nnew {
                if new_keys[j] == k {
                    dup = true;
                    break;
                }
                j += 1;
            }
            if !dup && !self.home_exists_other(dim, k.0, k.1, remove) {
                if nnew < new_keys.len() {
                    new_keys[nnew] = k;
                    nnew += 1;
                }
                nck_after += 1;
            }
            i += 1;
        }
        if nck_after > CHUNKS {
            return false;
        }
        let mut prot_only = 0usize;
        i = 0;
        while i < self.pn {
            let pd = self.pdim[i];
            let px = self.pcx[i] as i32;
            let pz = self.pcz[i] as i32;
            let mut is_home = false;
            let mut j = 0;
            while j < nnew {
                if pd == dim && new_keys[j] == (px, pz) {
                    is_home = true;
                    break;
                }
                j += 1;
            }
            if !is_home {
                let excl = if pd == dim { remove } else { None };
                is_home = self.home_exists_other(pd, px, pz, excl);
            }
            if !is_home {
                prot_only += 1;
            }
            i += 1;
        }
        nck_after + prot_only <= CHUNKS
    }

    fn insert_raw(&mut self, dim: u8, pos: usize, r: &Rec) {
        let start = self.dim_start(dim);
        let end = self.dim_end(dim);
        let hcx = r.x0 >> 4;
        let hcz = r.z0 >> 4;
        let dup = (pos > start && same_home(&self.get_rec(pos - 1), hcx, hcz))
            || (pos < end && same_home(&self.get_rec(pos), hcx, hcz));
        if !dup {
            self.nck += 1;
        }
        self.touch(dim, hcx, hcz);
        self.grown += 1;
        let n = self.n;
        if pos < n {
            self.move_shapes(pos, n, pos + 1);
            self.lo.copy_within(pos..n, pos + 1);
            self.hi.copy_within(pos..n, pos + 1);
        }
        self.put_rec(pos, r);
        self.n = n + 1;
        self.dim_n[dim as usize] += 1;
    }

    fn remove_raw(&mut self, dim: u8, pos: usize) {
        let start = self.dim_start(dim);
        let end = self.dim_end(dim);
        let r = self.get_rec(pos);
        let hcx = r.x0 >> 4;
        let hcz = r.z0 >> 4;
        let prev_same = pos > start && same_home(&self.get_rec(pos - 1), hcx, hcz);
        let next_same = pos + 1 < end && same_home(&self.get_rec(pos + 1), hcx, hcz);
        if !prev_same && !next_same {
            self.nck -= 1;
        }
        self.touch(dim, hcx, hcz);
        let n = self.n;
        if pos + 1 < n {
            self.move_shapes(pos + 1, n, pos);
            self.lo.copy_within(pos + 1..n, pos);
            self.hi.copy_within(pos + 1..n, pos);
        }
        self.set_meta(n - 1, 0);
        self.n = n - 1;
        self.dim_n[dim as usize] -= 1;
    }

    fn insert_sorted(&mut self, dim: u8, r: &Rec) -> usize {
        let pos = self.lower_bound_rec(dim, r);
        self.insert_raw(dim, pos, r);
        pos
    }

    /// Whether the packed record `i`, starting at offsets (x0, z0), is a box
    /// that misses the cells within `m` of offsets (ox, oz) and height y. Read
    /// off the packed words: nearly every candidate of a search ends here.
    #[inline(always)]
    fn box_misses(&self, i: usize, x0: i32, z0: i32, ox: i32, y: i32, oz: i32, m: i32) -> bool {
        let (a, b, k) = (self.lo[i], self.hi[i], self.meta(i));
        if k & KIND_MASK != 0 {
            return false;
        }
        x0 + ((b >> 4 & 0x7F) as i32) < ox - m
            || z0 + ((b >> 11 & 0x7F) as i32) < oz - m
            || z0 > oz + m
            || (a >> 30 | (b & 0xF) << 2 | ((k & Y0_HI != 0) as u32) << 6) as i32 > y + m
            || ((b >> 18 & 0x3F | ((k & Y1_HI != 0) as u32) << 6) as i32) < y - m
    }

    /// Find the box or line covering a cell. Home chunks are only searched
    /// where a shape of extent at most MAX_EXT could have its start corner.
    fn find_box_idx(&self, dim: u8, x: i32, y: i32, z: i32) -> Option<usize> {
        if !(0..MAX_Y).contains(&y) || x < WORLD_MIN || x > WORLD_MAX || z < WORLD_MIN || z > WORLD_MAX {
            return None;
        }
        let cx = x >> 4;
        let end = self.dim_end(dim);
        let (ox, oz) = (x - WORLD_MIN, z - WORLD_MIN);
        let mut hcx = (x - MAX_EXT) >> 4;
        while hcx <= cx {
            let Some((lo_hcz, hi_hcz)) = self.window(hcx, x, z, z) else {
                hcx += 1;
                continue;
            };
            let [rx, far, near] = self.reach[hcx as usize & (REACH_COLS - 1)];
            let mut i = self.lower_bound_home(dim, hcx, lo_hcz);
            while i < end {
                // The start corner alone rules nearly every record out.
                let w = self.lo[i];
                let x0 = (w & 0x7FFF) as i32;
                let z0 = (w >> 15 & 0x7FFF) as i32;
                if (x0 + WORLD_MIN) >> 4 != hcx || (z0 + WORLD_MIN) >> 4 > hi_hcz {
                    break;
                }
                if x0 <= ox
                    && ox - x0 < rx as i32
                    && oz - z0 <= far as i32
                    && z0 - oz <= near as i32
                    && !self.box_misses(i, x0, z0, ox, y, oz, 0)
                    && contains(&self.get_rec(i), x, y, z)
                {
                    return Some(i);
                }
                i += 1;
            }
            hcx += 1;
        }
        None
    }

    /// `find_box_idx` for the 27 cells around and including (x, y, z) in one
    /// pass: joining an edit to its neighbours asks for nearly all of them.
    /// Indexed as `cell27`, NO_REC where no record is.
    #[inline(never)]
    fn find_around(&self, dim: u8, x: i32, y: i32, z: i32) -> [u16; 27] {
        let mut out = [NO_REC; 27];
        let end = self.dim_end(dim);
        let (ox, oz) = (x - WORLD_MIN, z - WORLD_MIN);
        let mut hcx = (x - 1 - MAX_EXT) >> 4;
        while hcx <= (x + 1) >> 4 {
            let Some((lo_hcz, hi_hcz)) = self.window(hcx, x - 1, z - 1, z + 1) else {
                hcx += 1;
                continue;
            };
            let [rx, far, near] = self.reach[hcx as usize & (REACH_COLS - 1)];
            let mut i = self.lower_bound_home(dim, hcx, lo_hcz);
            while i < end {
                let w = self.lo[i];
                let x0 = (w & 0x7FFF) as i32;
                let z0 = (w >> 15 & 0x7FFF) as i32;
                if (x0 + WORLD_MIN) >> 4 != hcx || (z0 + WORLD_MIN) >> 4 > hi_hcz {
                    break;
                }
                if x0 <= ox + 1
                    && ox - x0 <= rx as i32
                    && oz - z0 <= far as i32 + 1
                    && z0 - oz <= near as i32 + 1
                    && !self.box_misses(i, x0, z0, ox, y, oz, 1)
                {
                    self.mark_around(i, x, y, z, &mut out);
                }
                i += 1;
            }
            hcx += 1;
        }
        out
    }

    /// Enter record `i` for the cells of `find_around` it covers.
    #[inline(never)]
    fn mark_around(&self, i: usize, x: i32, y: i32, z: i32, out: &mut [u16; 27]) {
        let r = self.get_rec(i);
        let (y0, y1) = y_range(&r);
        if y1 < y - 1 || y0 > y + 1 {
            return;
        }
        if r.kind == KIND_BOX {
            let (x0, x1) = (r.x0.max(x - 1) - x + 1, r.x1.min(x + 1) - x + 1);
            let (y0, y1) = (y0.max(y - 1) - y + 1, y1.min(y + 1) - y + 1);
            let (z0, z1) = (r.z0.max(z - 1) - z + 1, r.z1.min(z + 1) - z + 1);
            let mut a = x0;
            while a <= x1 {
                let mut b = y0;
                while b <= y1 {
                    let mut c = z0;
                    while c <= z1 {
                        let e = &mut out[(a * 9 + b * 3 + c) as usize];
                        if *e == NO_REC {
                            *e = i as u16;
                        }
                        c += 1;
                    }
                    b += 1;
                }
                a += 1;
            }
            return;
        }
        let mut c = 0;
        while c < 27 {
            let (cx, cy, cz) = (x + c / 9 - 1, y + c / 3 % 3 - 1, z + c % 3 - 1);
            if out[c as usize] == NO_REC && contains(&r, cx, cy, cz) {
                out[c as usize] = i as u16;
            }
            c += 1;
        }
    }

    /// Merge record `idx` with any adjacent same-block box or collinear line
    /// whose union is one shape. Also joins a lone cell diagonally to a line.
    #[inline(never)]
    #[optimize(size)]
    fn merge_at(&mut self, dim: u8, idx: usize) -> usize {
        self.merge_at_max(dim, idx, usize::MAX).0
    }

    /// `merge_at` for at most `max` merges (each re-inserts a record and shifts
    /// the tail, so a caller with a frame to fill bounds them). Returns where
    /// the last merged record ended up and how many merges it made.
    #[inline(never)]
    #[optimize(size)]
    fn merge_at_max(&mut self, dim: u8, mut idx: usize, mut max: usize) -> (usize, usize) {
        let mut merges = 0usize;
        loop {
            let r = self.get_rec(idx);
            let mut found: Option<(usize, Rec)> = None;
            if r.kind != KIND_BOX {
                let (sx, sy, sz) = line_step(&r);
                let mut cand: [(i32, i32, i32); 4] = [
                    (r.x0 - sx, r.y0 - sy, r.z0 - sz),
                    (r.x1 + sx, r.y1 + sy, r.z1 + sz),
                    (0, 0, 0),
                    (0, 0, 0),
                ];
                let mut nc = 2usize;
                let dir = line_dir_len(&r).0;
                if ribbon_dir_ok(dir) {
                    let axis = ribbon_axis(&r);
                    let t_r = if r.kind == KIND_LINE {
                        1
                    } else {
                        r.kind as i32
                    };
                    cand[2] = match axis {
                        0 => (r.x0 + t_r, r.y0, r.z0),
                        1 => (r.x0, r.y0 + t_r, r.z0),
                        _ => (r.x0, r.y0, r.z0 + t_r),
                    };
                    cand[3] = match axis {
                        0 => (r.x0 - 1, r.y0, r.z0),
                        1 => (r.x0, r.y0 - 1, r.z0),
                        _ => (r.x0, r.y0, r.z0 - 1),
                    };
                    nc = 4;
                }
                let mut d = 0usize;
                while d < nc && found.is_none() {
                    let (fx, fy, fz) = cand[d];
                    let along = d < 2;
                    d += 1;
                    if !(0..MAX_Y).contains(&fy) {
                        continue;
                    }
                    let Some(j) = self.find_box_idx(dim, fx, fy, fz) else {
                        continue;
                    };
                    if j == idx {
                        continue;
                    }
                    let o = self.get_rec(j);
                    if o.blk != r.blk {
                        continue;
                    }
                    let u = if along {
                        if o.kind == KIND_BOX {
                            if volume(&o) == 1 {
                                // One cell is a step of a line, not of a thicker
                                // ribbon: joined to that, it claimed the cells
                                // beside it as well.
                                if r.kind == KIND_LINE {
                                    extend_line_with_cell(&r, o.x0, o.y0, o.z0, r.blk)
                                } else {
                                    None
                                }
                            } else {
                                union_box_ribbon(&r, &o)
                            }
                        } else {
                            union_lines(&r, &o)
                        }
                    } else if o.kind == KIND_BOX {
                        None
                    } else {
                        union_ribbons(&r, &o)
                    };
                    if let Some(u) = u {
                        found = Some((j, u));
                    }
                }
            } else {
                // A lone cell asks for all its neighbours; a box for a few.
                let lone = volume(&r) == 1;
                let near = if lone {
                    self.find_around(dim, r.x0, r.y0, r.z0)
                } else {
                    [NO_REC; 27]
                };
                let faces = [
                    (r.x1 + 1, r.y0, r.z0),
                    (r.x0 - 1, r.y0, r.z0),
                    (r.x0, r.y1 + 1, r.z0),
                    (r.x0, r.y0 - 1, r.z0),
                    (r.x0, r.y0, r.z1 + 1),
                    (r.x0, r.y0, r.z0 - 1),
                ];
                let mut d = 0;
                while d < 6 {
                    let (fx, fy, fz) = faces[d];
                    d += 1;
                    let at = if lone {
                        at27(&near, fx - r.x0, fy - r.y0, fz - r.z0)
                    } else {
                        self.find_box_idx(dim, fx, fy, fz)
                    };
                    if let Some(j) = at {
                        if j == idx {
                            continue;
                        }
                        let o = self.get_rec(j);
                        if o.kind != KIND_BOX || o.blk != r.blk {
                            continue;
                        }
                        let u = Rec {
                            x0: r.x0.min(o.x0),
                            z0: r.z0.min(o.z0),
                            x1: r.x1.max(o.x1),
                            z1: r.z1.max(o.z1),
                            y0: r.y0.min(o.y0),
                            y1: r.y1.max(o.y1),
                            blk: r.blk,
                            kind: KIND_BOX,
                        };
                        if !encodable(&u) || volume(&u) != volume(&r) + volume(&o) {
                            continue;
                        }
                        found = Some((j, u));
                        break;
                    }
                }
                // A thickness run (column-built staircase/ramp section) joins
                // an adjacent run or ribbon endpoint into a ribbon.
                if found.is_none() {
                    if let Some((axis, _)) = box_run(&r) {
                        let offs = match axis {
                            0 => [(0, -1, -1), (0, -1, 1), (0, 1, -1), (0, 1, 1)],
                            1 => [(-1, 0, -1), (-1, 0, 1), (1, 0, -1), (1, 0, 1)],
                            _ => [(-1, -1, 0), (-1, 1, 0), (1, -1, 0), (1, 1, 0)],
                        };
                        let mut d = 0usize;
                        while d < 4 && found.is_none() {
                            let (dx, dy, dz) = offs[d];
                            d += 1;
                            let (fx, fy, fz) = (r.x0 + dx, r.y0 + dy, r.z0 + dz);
                            if !(0..MAX_Y).contains(&fy) {
                                continue;
                            }
                            let Some(j) = self.find_box_idx(dim, fx, fy, fz) else {
                                continue;
                            };
                            if j == idx {
                                continue;
                            }
                            let o = self.get_rec(j);
                            if o.blk == r.blk && o.kind != KIND_LINE {
                                if let Some(u) = union_box_ribbon(&r, &o) {
                                    found = Some((j, u));
                                }
                            }
                        }
                    }
                }
                // A lone cell joins a diagonal line (or another lone cell)
                // into a line, so a diagonal built cell by cell is one edit.
                if found.is_none() && lone {
                    let (cx, cy, cz) = (r.x0, r.y0, r.z0);
                    let mut dx = -1;
                    while dx <= 1 && found.is_none() {
                        let mut dy = -1;
                        while dy <= 1 && found.is_none() {
                            let mut dz = -1;
                            while dz <= 1 && found.is_none() {
                                let nz = (dx != 0) as u8 + (dy != 0) as u8 + (dz != 0) as u8;
                                if nz >= 2 {
                                    let ny = cy + dy;
                                    if (0..MAX_Y).contains(&ny) {
                                        if let Some(j) = at27(&near, dx, dy, dz) {
                                            if j != idx {
                                                let o = self.get_rec(j);
                                                if o.blk == r.blk {
                                                    let u = if o.kind == KIND_LINE {
                                                        extend_line_with_cell(&o, cx, cy, cz, r.blk)
                                                    } else if o.kind == KIND_BOX
                                                        && volume(&o) == 1
                                                    {
                                                        line_from_cells(cx, cy, cz, o.x0, o.y0, o.z0, r.blk)
                                                    } else {
                                                        None
                                                    };
                                                    if let Some(u) = u {
                                                        found = Some((j, u));
                                                    }
                                                }
                                            }
                                        }
                                    }
                                }
                                dz += 1;
                            }
                            dy += 1;
                        }
                        dx += 1;
                    }
                }
            }
            let Some((j, u)) = found else {
                return (idx, merges);
            };
            if merges >= max {
                return (idx, merges);
            }
            merges += 1;
            max -= 1;
            let (lo, hi) = (idx.min(j), idx.max(j));
            self.remove_raw(dim, hi);
            self.remove_raw(dim, lo);
            idx = self.insert_sorted(dim, &u);
        }
    }

    /// Extend an existing diagonal line (or turn a diagonally adjacent lone
    /// cell into a line) by one cell without needing a free record slot.
    #[inline(never)]
    #[optimize(size)]
    fn try_grow_line(&mut self, dim: u8, x: i32, y: i32, z: i32, b: u8, near: &[u16; 27]) -> bool {
        let mut dx = -1;
        while dx <= 1 {
            let mut dy = -1;
            while dy <= 1 {
                let mut dz = -1;
                while dz <= 1 {
                    let nz = (dx != 0) as u8 + (dy != 0) as u8 + (dz != 0) as u8;
                    if nz >= 2 {
                        let ny = y + dy;
                        if (0..MAX_Y).contains(&ny) {
                            if let Some(pos) = at27(near, dx, dy, dz) {
                                let o = self.get_rec(pos);
                                if o.blk == b {
                                    let cand = if o.kind == KIND_LINE {
                                        extend_line_with_cell(&o, x, y, z, b)
                                    } else if o.kind == KIND_BOX && volume(&o) == 1 {
                                        line_from_cells(x, y, z, o.x0, o.y0, o.z0, b)
                                    } else {
                                        None
                                    };
                                    if let Some(u) = cand {
                                        if self.placement_fits(dim, Some(pos), &[u]) {
                                            self.remove_raw(dim, pos);
                                            let at = self.insert_sorted(dim, &u);
                                            let _ = self.merge_at(dim, at);
                                            return true;
                                        }
                                    }
                                }
                            }
                        }
                    }
                    dz += 1;
                }
                dy += 1;
            }
            dx += 1;
        }
        false
    }

    /// Grow an existing same-block box by one adjacent cell, when their union
    /// is still a box. Needs no new record.
    #[inline(never)]
    #[optimize(size)]
    fn try_grow_box(&mut self, dim: u8, x: i32, y: i32, z: i32, b: u8, near: &[u16; 27]) -> bool {
        let dirs: [(i32, i32, i32); 6] = [
            (1, 0, 0),
            (-1, 0, 0),
            (0, 1, 0),
            (0, -1, 0),
            (0, 0, 1),
            (0, 0, -1),
        ];
        let mut d = 0;
        while d < 6 {
            let (dx, dy, dz) = dirs[d];
            d += 1;
            if !(0..MAX_Y).contains(&(y + dy)) {
                continue;
            }
            let Some(pos) = at27(near, dx, dy, dz) else {
                continue;
            };
            let r = self.get_rec(pos);
            if r.kind != KIND_BOX || r.blk != b {
                continue;
            }
            let u = Rec {
                x0: r.x0.min(x),
                z0: r.z0.min(z),
                x1: r.x1.max(x),
                z1: r.z1.max(z),
                y0: r.y0.min(y),
                y1: r.y1.max(y),
                blk: b,
                kind: KIND_BOX,
            };
            if !encodable(&u) || volume(&u) != volume(&r) + 1 {
                continue;
            }
            if !self.placement_fits(dim, Some(pos), &[u]) {
                continue;
            }
            self.remove_raw(dim, pos);
            let at = self.insert_sorted(dim, &u);
            let _ = self.merge_at(dim, at);
            return true;
        }
        false
    }

    /// Would an edit at this cell fit? A cell inside a multi-cell box may need
    /// up to six slots to split that box around the new block.
    #[inline(never)]
    #[optimize(size)]
    pub fn has_room_for(&self, dim: u8, x: i32, y: i32, z: i32) -> bool {
        let Some(pos) = self.find_box_idx(dim, x, y, z) else {
            return self.room() > 0;
        };
        let r = self.get_rec(pos);
        let mut pieces = [EMPTY_REC; 6];
        let np = split_around_rec(&r, x, y, z, &mut pieces);
        let cell = Rec {
            x0: x,
            z0: z,
            x1: x,
            z1: z,
            y0: y,
            y1: y,
            blk: r.blk,
            kind: 0,
        };
        let mut adds = [EMPTY_REC; 7];
        let mut i = 0;
        while i < np {
            adds[i] = pieces[i];
            i += 1;
        }
        adds[np] = cell;
        self.placement_fits(dim, Some(pos), &adds[..np + 1])
    }

    /// Record that the cell at (x, y, z) in `dim` now holds `b`. False when the
    /// store needs more slots than it has room for (an edit that needs no new
    /// slot always updates).
    #[inline(never)]
    #[optimize(size)]
    pub fn record(&mut self, dim: u8, x: i32, y: i32, z: i32, b: u8) -> bool {
        self.record_inner(dim, x, y, z, b, true)
    }

    /// `record` for the crater log's cells: a cell no record covers is inserted
    /// as it stands, without `try_grow_box`/`try_grow_line`. Each of those
    /// guesses walks the chunks a record could be reached from (up to nine by
    /// nine) for every face and diagonal neighbour, so a lone cell cost more
    /// than a hundred store probes, and the log's own boxes are joined a few a
    /// frame by `merge_pending` anyway.
    #[inline(never)]
    #[optimize(size)]
    pub fn record_plain(&mut self, dim: u8, x: i32, y: i32, z: i32, b: u8) -> bool {
        self.record_inner(dim, x, y, z, b, false)
    }

    #[inline(never)]
    #[optimize(size)]
    fn record_inner(&mut self, dim: u8, x: i32, y: i32, z: i32, b: u8, join: bool) -> bool {
        if dim > 2 {
            return false;
        }
        if !(0..MAX_Y).contains(&y) {
            return true;
        }
        if x < WORLD_MIN || x > WORLD_MAX || z < WORLD_MIN || z > WORLD_MAX {
            return false;
        }
        let near = if join {
            self.find_around(dim, x, y, z)
        } else {
            [NO_REC; 27]
        };
        let here = if join {
            at27(&near, 0, 0, 0)
        } else {
            self.find_box_idx(dim, x, y, z)
        };
        if let Some(pos) = here {
            let r = self.get_rec(pos);
            if r.blk == b {
                return true;
            }
            let mut pieces = [EMPTY_REC; 6];
            let np = split_around_rec(&r, x, y, z, &mut pieces);
            let cell = Rec {
                x0: x,
                z0: z,
                x1: x,
                z1: z,
                y0: y,
                y1: y,
                blk: b,
                kind: 0,
            };
            let mut adds = [EMPTY_REC; 7];
            let mut i = 0;
            while i < np {
                adds[i] = pieces[i];
                i += 1;
            }
            adds[np] = cell;
            if !self.placement_fits(dim, Some(pos), &adds[..np + 1]) {
                return false;
            }
            self.remove_raw(dim, pos);
            i = 0;
            while i < np {
                self.insert_sorted(dim, &adds[i]);
                i += 1;
            }
            let at = self.insert_sorted(dim, &cell);
            if join {
                let _ = self.merge_at(dim, at);
            }
            return true;
        }
        if join && self.try_grow_box(dim, x, y, z, b, &near) {
            return true;
        }
        if join && self.try_grow_line(dim, x, y, z, b, &near) {
            return true;
        }
        let cell = Rec {
            x0: x,
            z0: z,
            x1: x,
            z1: z,
            y0: y,
            y1: y,
            blk: b,
            kind: 0,
        };
        if !self.placement_fits(dim, None, &[cell]) {
            return false;
        }
        // try_grow_box / try_grow_line already checked every face and
        // diagonal neighbour that could merge with this lone cell, unless the
        // caller skipped them (`record_plain`).
        let _ = self.insert_sorted(dim, &cell);
        true
    }

    /// `split` is kept as a small compatibility helper: world cell -> chunk
    /// coords and the legacy local cell index.
    #[optimize(size)]
    pub fn split(x: i32, y: i32, z: i32) -> (i32, i32, u16) {
        let (cx, cz) = (x >> 4, z >> 4);
        let (lx, lz) = ((x & 15) as u16, (z & 15) as u16);
        (cx, cz, ((y as u16) << 8) | (lz << 4) | lx)
    }

    /// The edit at a position, if there is one.
    #[inline(never)]
    #[optimize(size)]
    pub fn get(&self, dim: u8, x: i32, y: i32, z: i32) -> Option<u8> {
        self.find_box_idx(dim, x, y, z).map(|i| self.get_rec(i).blk)
    }

    /// Which of `runs` touch a record already in the store, one flag each (the
    /// caller sends those down `record`'s cell-at-a-time path). One walk of the
    /// home chunks any of them could be reached from, rather than one walk a
    /// run: a run's window is up to nine by nine home chunks, since a stored box
    /// may start `MAX_EXT` cells away and still reach it, so a batch of a
    /// hundred runs spent millions of cycles probing the same chunks a hundred
    /// times.
    ///
    /// The batch is disjoint and lands in the order it is inserted, so a run
    /// that touches nothing now cannot be reached by an earlier run's records
    /// later: one pass up front is enough.
    #[inline(never)]
    #[optimize(size)]
    pub fn runs_overlap_flags(&self, dim: u8, runs: &[Run], blk: u8, flags: &mut [bool]) {
        let k = if runs.len() < flags.len() {
            runs.len()
        } else {
            flags.len()
        };
        let mut i = 0;
        while i < k {
            flags[i] = false;
            i += 1;
        }
        if dim > 2 || k == 0 {
            return;
        }
        // The window the whole batch can be reached from, as `overlaps_any`
        // computes it for one shape.
        let (mut minx, mut maxx) = (i32::MAX, i32::MIN);
        let (mut minz, mut maxz) = (i32::MAX, i32::MIN);
        i = 0;
        while i < k {
            let r = &runs[i];
            minx = minx.min(r.x as i32);
            maxx = maxx.max(r.x as i32);
            minz = minz.min(r.z as i32);
            maxz = maxz.max(r.z as i32 + r.dz as i32);
            i += 1;
        }
        let (mut miny, mut maxy) = (i32::MAX, i32::MIN);
        i = 0;
        while i < k {
            miny = miny.min(runs[i].y0 as i32);
            maxy = maxy.max(runs[i].y1 as i32);
            i += 1;
        }
        let (lo_hcx, hi_hcx) = ((minx - MAX_EXT) >> 4, maxx >> 4);
        let end = self.dim_end(dim);
        let mut left = k;
        let mut hcx = lo_hcx;
        while hcx <= hi_hcx && left > 0 {
            let Some((lo_hcz, hi_hcz)) = self.window(hcx, minx, minz, maxz) else {
                hcx += 1;
                continue;
            };
            let mut i = self.lower_bound_home(dim, hcx, lo_hcz);
            while i < end {
                let o = self.get_rec(i);
                if (o.x0 >> 4) != hcx || (o.z0 >> 4) > hi_hcz {
                    break;
                }
                // The batch is a small box: a record outside it touches no run,
                // and rejecting it here keeps the run tests to the few that do
                // (a mined-out mine's store holds thousands of records inside
                // the window above).
                let (ox0, ox1, oz0, oz1) = bbox(&o);
                if ox1 < minx
                    || maxx < ox0
                    || oz1 < minz
                    || maxz < oz0
                    || y_range(&o).1 < miny
                    || maxy < y_range(&o).0
                {
                    i += 1;
                    continue;
                }
                let mut j = 0;
                while j < k {
                    if !flags[j] && shapes_intersect(&o, &runs[j].rec(blk)) {
                        flags[j] = true;
                        left -= 1;
                    }
                    j += 1;
                }
                i += 1;
            }
            hcx += 1;
        }
    }

    /// Log a crater's holes in one pass over the store.
    ///
    /// `runs` are disjoint boxes in store key order (home chunk, then x, then
    /// z, then y0), which is the order a blast walks its cube in. `runs` must
    /// be the clean part of the log: the caller asks `runs_overlap_flags` first
    /// and sends any run that touches a record already in the store down
    /// `record`'s cell-at-a-time path instead, so a blast into a wall the player
    /// built still splits that record.
    ///
    /// The point is the cost: `record` shifts the stored tail once a cell, so a
    /// crater in a world with a few thousand edits spent whole seconds of the
    /// frame in the store. The batch lands as it stands in one shift, and
    /// `merge_pending` joins it with itself and its neighbours a few records a
    /// frame, so the frame a crater lands in stays flat.
    ///
    /// Refused (false, nothing logged) when the store has no room or the batch
    /// would name more than `RUNS_HOMES` home chunks.
    #[inline(never)]
    #[optimize(size)]
    pub fn record_runs(&mut self, dim: u8, runs: &[Run], blk: u8) -> bool {
        if dim > 2 {
            return false;
        }
        let k = runs.len();
        if k == 0 {
            return true;
        }
        if k > RUNS_MAX || self.room() < k {
            return false;
        }
        // Every run has to be encodable and inside the world.
        let mut homes = [(0i32, 0i32); RUNS_HOMES];
        let mut nhomes = 0usize;
        let mut i = 0;
        while i < k {
            let r = runs[i].rec(blk);
            if !encodable(&r)
                || !(0..MAX_Y).contains(&r.y0)
                || !(0..MAX_Y).contains(&r.y1)
                || r.x0 < WORLD_MIN
                || r.x0 > WORLD_MAX
                || r.z0 < WORLD_MIN
                || r.z0 > WORLD_MAX
            {
                return false;
            }
            let h = (r.x0 >> 4, r.z0 >> 4);
            let mut seen = false;
            let mut j = 0;
            while j < nhomes {
                if homes[j] == h {
                    seen = true;
                    break;
                }
                j += 1;
            }
            if !seen {
                if nhomes == RUNS_HOMES {
                    return false;
                }
                homes[nhomes] = h;
                nhomes += 1;
            }
            i += 1;
        }
        // The home chunks the batch names must fit the card's budget, and the
        // ones it adds count once (as `insert_raw` counts them).
        let mut nnew = 0usize;
        i = 0;
        while i < nhomes {
            if !self.home_exists(dim, homes[i].0, homes[i].1) {
                nnew += 1;
            }
            i += 1;
        }
        if self.nck + nnew > CHUNKS {
            return false;
        }
        // One shift for the whole batch, then a forward merge of the runs into
        // the gap it left.
        let end = self.n;
        let start = self.lower_bound_rec(dim, &runs[0].rec(blk));
        if start < end {
            self.move_shapes(start, end, start + k);
            self.lo.copy_within(start..end, start + k);
            self.hi.copy_within(start..end, start + k);
        }
        let mut dst = start;
        let mut src = start + k;
        let src_end = end + k;
        // Only this dimension's records are in the runs' order: the next one's
        // start over, and a run must not sort in among them.
        let dim_end = self.dim_end(dim) + k;
        i = 0;
        while i < k {
            let r = runs[i].rec(blk);
            while src < dim_end {
                let o = self.get_rec(src);
                if key(&o) > key(&r) {
                    break;
                }
                self.put_rec(dst, &o);
                dst += 1;
                src += 1;
            }
            self.put_rec(dst, &r);
            dst += 1;
            i += 1;
        }
        while src < src_end {
            let o = self.get_rec(src);
            self.put_rec(dst, &o);
            dst += 1;
            src += 1;
        }
        self.n = end + k;
        self.dim_n[dim as usize] += k as u16;
        self.nck += nnew;
        self.grown += k;
        i = 0;
        while i < nhomes {
            self.touch(dim, homes[i].0, homes[i].1);
            i += 1;
        }
        // The batch's records answer lookups already; joining them with
        // themselves and their neighbours waits for `merge_pending`, since a
        // merge re-inserts a record and shifts the whole tail (a crate of boxes
        // touching a mined-out mine spent tens of millions of cycles inside the
        // frame the crater landed in).
        self.pend_add(dim, PendKey::of_run(&runs[0]), PendKey::of_run(&runs[k - 1]));
        true
    }

    /// Ask `merge_pending` to join the records between these two keys.
    #[inline]
    #[optimize(size)]
    fn pend_add(&mut self, dim: u8, lo: PendKey, hi: PendKey) {
        if !self.pend_on || self.pend_dim != dim || self.pend_hi.before(&self.pend_next) {
            self.pend_dim = dim;
            self.pend_next = lo;
            self.pend_hi = hi;
            self.pend_on = true;
            return;
        }
        if lo.before(&self.pend_next) {
            self.pend_next = lo;
        }
        if self.pend_hi.before(&hi) {
            self.pend_hi = hi;
        }
    }

    /// Join the records a crater log left unjoined (`record_runs`),
    /// at most `max_merges` of them per call, in store key order.
    ///
    /// Joining only re-cuts records over the same cells into fewer, so it may
    /// run any time, skip a record, or be dropped entirely without changing the
    /// world; leaving it undone leaves a crater as one record a logged box
    /// instead of the few boxes the pass would build. The pass walks by key
    /// rather than by index because a merge removes two records and inserts
    /// their union, which moves everything after them. Returns the merges it
    /// made; a record that joined nothing counts as one unit of work.
    #[inline(never)]
    #[optimize(size)]
    pub fn merge_pending(&mut self, max_merges: usize) -> usize {
        if !self.pend_on {
            return 0;
        }
        let dim = self.pend_dim;
        let end = self.dim_end(dim);
        let mut done = 0usize;
        while done < max_merges {
            if self.pend_hi.before(&self.pend_next) {
                self.pend_on = false;
                break;
            }
            // The first record at or after the cursor (a merge moves records,
            // so the pass walks by key, not by index).
            let a = self.lower_bound_rec(dim, &self.pend_next.rec());
            if a >= end {
                self.pend_on = false;
                break;
            }
            let k = PendKey::of(&self.get_rec(a));
            if self.pend_hi.before(&k) {
                self.pend_on = false;
                break;
            }
            // Step past this record before merging: the merge moves or removes
            // it, and the next lookup goes by key.
            let budget = max_merges - done;
            let (at, steps) = self.merge_at_max(dim, a, budget);
            done += if steps == 0 { 1 } else { steps };
            // Out of budget mid-way, the union may still have a neighbour to
            // take: come back to it rather than stepping past it unjoined.
            self.pend_next = if steps == budget {
                PendKey::of(&self.get_rec(at))
            } else {
                k.next()
            };
        }
        done
    }

    /// Reconcile one chunk's saved edits with the freshly generated chunk.
    /// Only cells inside (cx, cz) are checked; parts of a cross-chunk box
    /// outside the chunk are untouched. Returns the number of cells dropped.
    #[inline(never)]
    #[optimize(size)]
    pub fn sync_chunk<F: FnMut(u16, u8) -> bool>(
        &mut self,
        dim: u8,
        cx: i32,
        cz: i32,
        mut keep: F,
    ) -> usize {
        let mut dropped = 0usize;
        let mut shapes = 0;
        let lo_hcx = (cx * 16 - MAX_EXT) >> 4;
        let lo_hcz = (cz * 16 - MAX_EXT) >> 4;
        let hi_hcz = (cz * 16 + 15 + MAX_EXT) >> 4;
        let mut hcx = lo_hcx;
        while hcx <= cx {
        let mut i = self.lower_bound_home(dim, hcx, lo_hcz);
        while i < self.dim_end(dim) && shapes < SYNC_SHAPES {
            let r = self.get_rec(i);
            if (r.x0 >> 4) != hcx || (r.z0 >> 4) > hi_hcz {
                break;
            }
            if !overlaps_chunk(&r, cx, cz) {
                i += 1;
                continue;
            }
            let Some(c) = clipped_to_chunk(&r, cx, cz) else {
                i += 1;
                continue;
            };
            let total = volume(&c);
            let mut matched = 0usize;
            let mut first: Option<(i32, i32, i32)> = None;
            if c.kind >= 2 {
                let n = line_len(&c) as i32;
                let thick = c.kind as i32;
                let mut t = 0;
                while t < n {
                    let mut k = 0;
                    while k < thick {
                        let (x, y, z) = ribbon_cell(&c, t, k);
                        let lx = (x - cx * 16) as usize;
                        let lz = (z - cz * 16) as usize;
                        let idx = encode(lx, y as usize, lz);
                        if !keep(idx, r.blk) {
                            matched += 1;
                            if first.is_none() {
                                first = Some((x, y, z));
                            }
                        }
                        k += 1;
                    }
                    t += 1;
                }
            } else if c.kind == KIND_LINE {
                let n = line_len(&c) as i32;
                let mut t = 0;
                while t < n {
                    let (x, y, z) = line_cell(&c, t);
                    let lx = (x - cx * 16) as usize;
                    let lz = (z - cz * 16) as usize;
                    let idx = encode(lx, y as usize, lz);
                    if !keep(idx, r.blk) {
                        matched += 1;
                        if first.is_none() {
                            first = Some((x, y, z));
                        }
                    }
                    t += 1;
                }
            } else {
                let mut y = c.y0;
                while y <= c.y1 {
                    let mut z = c.z0;
                    while z <= c.z1 {
                        let mut x = c.x0;
                        while x <= c.x1 {
                            let lx = (x - cx * 16) as usize;
                            let lz = (z - cz * 16) as usize;
                            let idx = encode(lx, y as usize, lz);
                            if !keep(idx, r.blk) {
                                matched += 1;
                                if first.is_none() {
                                    first = Some((x, y, z));
                                }
                            }
                            x += 1;
                        }
                        z += 1;
                    }
                    y += 1;
                }
            }
            if matched == 0 {
                i += 1;
                continue;
            }
            if matched == total {
                let mut pieces = [EMPTY_REC; 4];
                let np = subtract_chunk(&r, cx, cz, &mut pieces);
                if !self.placement_fits(dim, Some(i), &pieces[..np]) {
                    i += 1;
                    continue;
                }
                shapes += 1;
                self.remove_raw(dim, i);
                let mut k = 0;
                while k < np {
                    self.insert_sorted(dim, &pieces[k]);
                    k += 1;
                }
                dropped += total;
                continue;
            }
            let (dx, dy, dz) = first.unwrap();
            let mut pieces = [EMPTY_REC; 6];
            let np = split_around_rec(&r, dx, dy, dz, &mut pieces);
            if !self.placement_fits(dim, Some(i), &pieces[..np]) {
                i += 1;
                continue;
            }
            shapes += 1;
            self.remove_raw(dim, i);
            let mut k = 0;
            while k < np {
                self.insert_sorted(dim, &pieces[k]);
                k += 1;
            }
            dropped += 1;
        }
        hcx += 1;
        }
        if !self.chunk_has_edits(dim, cx, cz) {
            self.remove_protected(dim, cx, cz);
        }
        dropped
    }

    #[optimize(size)]
    fn chunk_has_edits(&self, dim: u8, cx: i32, cz: i32) -> bool {
        let end = self.dim_end(dim);
        let lo_hcx = (cx * 16 - MAX_EXT) >> 4;
        let mut hcx = lo_hcx;
        while hcx <= cx {
            let Some((lo_hcz, hi_hcz)) = self.window(hcx, cx * 16, cz * 16, cz * 16 + 15) else {
                hcx += 1;
                continue;
            };
            let mut i = self.lower_bound_home(dim, hcx, lo_hcz);
            while i < end {
                let r = self.get_rec(i);
                if (r.x0 >> 4) != hcx || (r.z0 >> 4) > hi_hcz {
                    break;
                }
                if overlaps_chunk(&r, cx, cz) {
                    return true;
                }
                i += 1;
            }
            hcx += 1;
        }
        false
    }

    /// Edit records intersecting one chunk.
    #[optimize(size)]
    pub fn count_chunk(&self, dim: u8, cx: i32, cz: i32) -> usize {
        let mut n = 0usize;
        let end = self.dim_end(dim);
        let lo_hcx = (cx * 16 - MAX_EXT) >> 4;
        let mut hcx = lo_hcx;
        while hcx <= cx {
            let Some((lo_hcz, hi_hcz)) = self.window(hcx, cx * 16, cz * 16, cz * 16 + 15) else {
                hcx += 1;
                continue;
            };
            let mut i = self.lower_bound_home(dim, hcx, lo_hcz);
            while i < end {
                let r = self.get_rec(i);
                if (r.x0 >> 4) != hcx || (r.z0 >> 4) > hi_hcz {
                    break;
                }
                if overlaps_chunk(&r, cx, cz) {
                    n += 1;
                }
                i += 1;
            }
            hcx += 1;
        }
        n
    }

    /// Is this chunk protected from RESET CHUNK?
    #[inline(never)]
    #[optimize(size)]
    pub fn is_protected(&self, dim: u8, cx: i32, cz: i32) -> bool {
        let mut i = 0;
        while i < self.pn {
            if self.pdim[i] == dim
                && self.pcx[i] as i32 == cx
                && self.pcz[i] as i32 == cz
            {
                return true;
            }
            i += 1;
        }
        false
    }

    /// Set or clear the protection flag on a chunk that has edits in the store.
    #[inline(never)]
    #[optimize(size)]
    pub fn set_protected(&mut self, dim: u8, cx: i32, cz: i32, protect: bool) -> bool {
        if !self.chunk_has_edits(dim, cx, cz) {
            return false;
        }
        if !protect {
            self.remove_protected(dim, cx, cz);
            return true;
        }
        if self.is_protected(dim, cx, cz) {
            return true;
        }
        if self.pn >= NAMED {
            return false;
        }
        if !self.home_exists(dim, cx, cz) && self.header_count() >= CHUNKS {
            return false;
        }
        self.add_protected_loaded(dim, cx, cz)
    }

    #[optimize(size)]
    fn max_new_piece_homes() -> usize {
        24
    }

    /// Remove every edit cell inside one chunk and return how many cells were
    /// removed. Cross-chunk boxes are clipped to the rest of their shape. If
    /// the split cannot fit in `CAP` records / `CHUNKS` headers, nothing changes.
    #[inline(never)]
    #[optimize(size)]
    pub fn clear_chunk(&mut self, dim: u8, cx: i32, cz: i32) -> usize {
        let mut final_n = self.n;
        let mut removed_cells = 0usize;
        let mut new_keys = [(0i32, 0i32); 24];
        let mut nnew = 0usize;
        let mut i = self.dim_start(dim);
        while i < self.dim_end(dim) {
            let r = self.get_rec(i);
            if !overlaps_chunk(&r, cx, cz) {
                i += 1;
                continue;
            }
            let Some(c) = clipped_to_chunk(&r, cx, cz) else {
                i += 1;
                continue;
            };
            removed_cells += volume(&c);
            let mut pieces = [EMPTY_REC; 4];
            let np = subtract_chunk(&r, cx, cz, &mut pieces);
            final_n += np;
            final_n -= 1;
            let mut k = 0;
            while k < np {
                let p = &pieces[k];
                let key = (p.x0 >> 4, p.z0 >> 4);
                let known = self.home_exists(dim, key.0, key.1)
                    || self.is_protected(dim, key.0, key.1);
                if !known {
                    let mut dup = false;
                    let mut j = 0;
                    while j < nnew {
                        if new_keys[j] == key {
                            dup = true;
                            break;
                        }
                        j += 1;
                    }
                    if !dup && nnew < new_keys.len() {
                        new_keys[nnew] = key;
                        nnew += 1;
                    }
                }
                k += 1;
            }
            i += 1;
        }
        if removed_cells == 0 {
            return 0;
        }
        let cap = CAP - self.held_back;
        if final_n > cap {
            return 0;
        }
        if self.header_count() + nnew > CHUNKS {
            return 0;
        }
        let mut i = self.dim_start(dim);
        let mut removed = 0usize;
        while i < self.dim_end(dim) {
            let r = self.get_rec(i);
            if !overlaps_chunk(&r, cx, cz) {
                i += 1;
                continue;
            }
            let Some(c) = clipped_to_chunk(&r, cx, cz) else {
                i += 1;
                continue;
            };
            removed += volume(&c);
            let mut pieces = [EMPTY_REC; 4];
            let np = subtract_chunk(&r, cx, cz, &mut pieces);
            self.remove_raw(dim, i);
            let mut k = 0;
            while k < np {
                self.insert_sorted(dim, &pieces[k]);
                k += 1;
            }
        }
        if !self.chunk_has_edits(dim, cx, cz) {
            self.remove_protected(dim, cx, cz);
        }
        removed
    }

    /// Call `f(local x, y, z, block)` for each cell a chunk's boxes cover.
    #[inline(never)]
    #[optimize(size)]
    pub fn for_chunk<F: FnMut(usize, usize, usize, u8)>(&self, dim: u8, cx: i32, cz: i32, f: F) {
        self.for_chunk_of(dim, cx, cz, |_| true, f);
    }

    /// `for_chunk` for the blocks `want` says yes to. It is asked once a box, so
    /// looking for a few torches does not go over the cells of every wall.
    #[inline(never)]
    #[optimize(size)]
    pub fn for_chunk_of<W: Fn(u8) -> bool, F: FnMut(usize, usize, usize, u8)>(
        &self,
        dim: u8,
        cx: i32,
        cz: i32,
        want: W,
        mut f: F,
    ) {
        let end = self.dim_end(dim);
        let lo_hcx = (cx * 16 - MAX_EXT) >> 4;
        let mut hcx = lo_hcx;
        while hcx <= cx {
            let Some((lo_hcz, hi_hcz)) = self.window(hcx, cx * 16, cz * 16, cz * 16 + 15) else {
                hcx += 1;
                continue;
            };
            let mut i = self.lower_bound_home(dim, hcx, lo_hcz);
            while i < end {
                let w = self.lo[i];
                let x0 = (w & 0x7FFF) as i32 + WORLD_MIN;
                let z0 = (w >> 15 & 0x7FFF) as i32 + WORLD_MIN;
                if (x0 >> 4) != hcx || (z0 >> 4) > hi_hcz {
                    break;
                }
                if !want((self.hi[i] >> 24) as u8) {
                    i += 1;
                    continue;
                }
                let r = self.get_rec(i);
                if let Some(c) = clipped_to_chunk(&r, cx, cz) {
                    if c.kind >= 2 {
                        let n = line_len(&c) as i32;
                        let thick = c.kind as i32;
                        let mut t = 0;
                        while t < n {
                            let mut k = 0;
                            while k < thick {
                                let (x, y, z) = ribbon_cell(&c, t, k);
                                f(
                                    (x - cx * 16) as usize,
                                    y as usize,
                                    (z - cz * 16) as usize,
                                    r.blk,
                                );
                                k += 1;
                            }
                            t += 1;
                        }
                    } else if c.kind == KIND_LINE {
                        let n = line_len(&c) as i32;
                        let mut t = 0;
                        while t < n {
                            let (x, y, z) = line_cell(&c, t);
                            f(
                                (x - cx * 16) as usize,
                                y as usize,
                                (z - cz * 16) as usize,
                                r.blk,
                            );
                            t += 1;
                        }
                    } else {
                        let mut y = c.y0;
                        while y <= c.y1 {
                            let mut z = c.z0;
                            while z <= c.z1 {
                                let mut x = c.x0;
                                while x <= c.x1 {
                                    f(
                                        (x - cx * 16) as usize,
                                        y as usize,
                                        (z - cz * 16) as usize,
                                        r.blk,
                                    );
                                    x += 1;
                                }
                                z += 1;
                            }
                            y += 1;
                        }
                    }
                }
                i += 1;
            }
            hcx += 1;
        }
    }

    /// The card's old chunk walk: `f(dim, home chunk x, home chunk z, boxes)`
    /// and `g(min local cell index, block)` for each box in the home chunk.
    #[inline(never)]
    #[optimize(size)]
    pub fn for_each_chunk<F: FnMut(u8, i32, i32, usize), G: FnMut(u16, u8)>(
        &self,
        mut f: F,
        mut g: G,
    ) {
        let mut dim = 0u8;
        while dim < 3 {
            let start = self.dim_start(dim);
            let end = self.dim_end(dim);
            let mut i = start;
            while i < end {
                let r = self.get_rec(i);
                let hcx = r.x0 >> 4;
                let hcz = r.z0 >> 4;
                let gs = i;
                while i < end {
                    let r2 = self.get_rec(i);
                    if (r2.x0 >> 4) != hcx || (r2.z0 >> 4) != hcz {
                        break;
                    }
                    i += 1;
                }
                f(dim, hcx, hcz, i - gs);
                let mut j = gs;
                while j < i {
                    let rj = self.get_rec(j);
                    let lx = (rj.x0 - hcx * 16) as usize;
                    let lz = (rj.z0 - hcz * 16) as usize;
                    g(encode(lx, rj.y0 as usize, lz), rj.blk);
                    j += 1;
                }
            }
            dim += 1;
        }
    }

    /// Every edited cell as world coordinates: `f(dim, x, y, z, block)`.
    #[inline(never)]
    #[optimize(size)]
    pub fn for_each<F: FnMut(u8, i32, i32, i32, u8)>(&self, mut f: F) {
        let mut dim = 0u8;
        while dim < 3 {
            let mut i = self.dim_start(dim);
            let end = self.dim_end(dim);
            while i < end {
                let r = self.get_rec(i);
                if r.kind >= 2 {
                    let n = line_len(&r) as i32;
                    let thick = r.kind as i32;
                    let mut t = 0;
                    while t < n {
                        let mut k = 0;
                        while k < thick {
                            let (x, y, z) = ribbon_cell(&r, t, k);
                            f(dim, x, y, z, r.blk);
                            k += 1;
                        }
                        t += 1;
                    }
                } else if r.kind == KIND_LINE {
                    let n = line_len(&r) as i32;
                    let mut t = 0;
                    while t < n {
                        let (x, y, z) = line_cell(&r, t);
                        f(dim, x, y, z, r.blk);
                        t += 1;
                    }
                } else {
                    let mut y = r.y0;
                    while y <= r.y1 {
                        let mut z = r.z0;
                        while z <= r.z1 {
                            let mut x = r.x0;
                            while x <= r.x1 {
                                f(dim, x, y, z, r.blk);
                                x += 1;
                            }
                            z += 1;
                        }
                        y += 1;
                    }
                }
                i += 1;
            }
            dim += 1;
        }
    }

    #[optimize(size)]
    fn cell_count(&self) -> usize {
        let mut n = 0usize;
        let mut i = 0;
        while i < self.n {
            n += volume(&self.get_rec(i));
            i += 1;
        }
        n
    }
    #[optimize(size)]
    fn legacy_cell_count(&self) -> usize {
        let mut n = 0usize;
        let mut i = 0;
        while i < self.n {
            let r = self.get_rec(i);
            if let Some(c) = clipped_to_chunk(&r, r.x0 >> 4, r.z0 >> 4) {
                n += volume(&c);
            }
            i += 1;
        }
        n
    }

    /// Bytes the legacy flat card layout needs for the represented cells.
    #[optimize(size)]
    pub fn card_bytes(&self) -> usize {
        2 + self.nck * CHUNK_REC + self.legacy_cell_count() * EDIT_REC
    }

    /// Lay the edits out in the legacy flat cell layout, expanding boxes in
    /// their home chunk. New saves use `write_packed`; this remains for the
    /// v13-14 reader/tools (and cannot represent cross-chunk boxes exactly).
    #[inline(never)]
    #[optimize(size)]
    pub fn write_card(&self, out: &mut [u8]) -> usize {
        let put16 = |o: &mut [u8], at: usize, v: u16| {
            o[at] = v as u8;
            o[at + 1] = (v >> 8) as u8;
        };
        let mut dst = 2usize;
        let mut dim = 0u8;
        while dim < 3 {
            let start = self.dim_start(dim);
            let end = self.dim_end(dim);
            let mut i = start;
            while i < end {
                let r = self.get_rec(i);
                let hcx = r.x0 >> 4;
                let hcz = r.z0 >> 4;
                let gs = i;
                while i < end {
                    let r2 = self.get_rec(i);
                    if (r2.x0 >> 4) != hcx || (r2.z0 >> 4) != hcz {
                        break;
                    }
                    i += 1;
                }
                let mut cells = 0usize;
                let mut j = gs;
                while j < i {
                    let rj = self.get_rec(j);
                    if let Some(c) = clipped_to_chunk(&rj, hcx, hcz) {
                        cells += volume(&c);
                    }
                    j += 1;
                }
                let header = dst;
                out[dst] = dim;
                put16(out, dst + 1, hcx as u16);
                put16(out, dst + 3, hcz as u16);
                put16(out, dst + 5, cells as u16);
                dst += CHUNK_REC;
                j = gs;
                while j < i {
                    let rj = self.get_rec(j);
                    if let Some(c) = clipped_to_chunk(&rj, hcx, hcz) {
                        if c.kind >= 2 {
                            let n = line_len(&c) as i32;
                            let thick = c.kind as i32;
                            let mut t = 0;
                            while t < n {
                                let mut k = 0;
                                while k < thick {
                                    let (x, y, z) = ribbon_cell(&c, t, k);
                                    let lx = (x - hcx * 16) as usize;
                                    let lz = (z - hcz * 16) as usize;
                                    put16(out, dst, encode(lx, y as usize, lz));
                                    out[dst + 2] = rj.blk;
                                    dst += EDIT_REC;
                                    k += 1;
                                }
                                t += 1;
                            }
                        } else if c.kind == KIND_LINE {
                            let n = line_len(&c) as i32;
                            let mut t = 0;
                            while t < n {
                                let (x, y, z) = line_cell(&c, t);
                                let lx = (x - hcx * 16) as usize;
                                let lz = (z - hcz * 16) as usize;
                                put16(out, dst, encode(lx, y as usize, lz));
                                out[dst + 2] = rj.blk;
                                dst += EDIT_REC;
                                t += 1;
                            }
                        } else {
                            let mut y = c.y0;
                            while y <= c.y1 {
                                let mut z = c.z0;
                                while z <= c.z1 {
                                    let mut x = c.x0;
                                    while x <= c.x1 {
                                        let lx = (x - hcx * 16) as usize;
                                        let lz = (z - hcz * 16) as usize;
                                        put16(out, dst, encode(lx, y as usize, lz));
                                        out[dst + 2] = rj.blk;
                                        dst += EDIT_REC;
                                        x += 1;
                                    }
                                    z += 1;
                                }
                                y += 1;
                            }
                        }
                    }
                    j += 1;
                }
                let _ = header;
            }
            dim += 1;
        }
        put16(out, 0, self.nck as u16);
        dst
    }

    /// Check the bytes of the legacy flat cell layout without keeping
    /// anything. Their length if they are whole and fit `CAP`, else None.
    #[optimize(size)]
    pub fn validate_card(src: &[u8]) -> Option<usize> {
        let get16 = |at: usize| -> Option<usize> {
            Some(*src.get(at)? as usize | (*src.get(at + 1)? as usize) << 8)
        };
        let chunks = get16(0)?;
        if chunks > CHUNKS {
            return None;
        }
        let (mut at, mut total) = (2, 0);
        let mut c = 0;
        while c < chunks {
            let dim = *src.get(at)?;
            let n = get16(at + 5)?;
            at += CHUNK_REC;
            total += n;
            if dim > 2 || total > CAP || at + n * EDIT_REC > src.len() {
                return None;
            }
            let mut k = 0;
            while k < n {
                if get16(at + k * EDIT_REC)? >= 64 * 256 {
                    return None;
                }
                k += 1;
            }
            at += n * EDIT_REC;
            c += 1;
        }
        Some(at)
    }

    /// Read what `write_card` wrote (an old v13-14 save), adding to this
    /// store (blocks go through `fix`). None if it is short, out of range or
    /// does not fit.
    #[optimize(size)]
    pub fn read_card<F: Fn(u8) -> u8>(&mut self, src: &[u8], fix: F) -> Option<usize> {
        let get16 = |at: usize| -> Option<u16> {
            Some(*src.get(at)? as u16 | (*src.get(at + 1)? as u16) << 8)
        };
        let chunks = get16(0)? as usize;
        if chunks > CHUNKS {
            return None;
        }
        let mut at = 2;
        let mut c = 0;
        while c < chunks {
            let dim = *src.get(at)?;
            let cx = get16(at + 1)? as i16 as i32;
            let cz = get16(at + 3)? as i16 as i32;
            let n = get16(at + 5)? as usize;
            at += CHUNK_REC;
            if dim > 2 || at + n * EDIT_REC > src.len() {
                return None;
            }
            let mut k = 0;
            while k < n {
                let idx = get16(at)?;
                let b = fix(src[at + 2]);
                at += EDIT_REC;
                if idx >= 64 * 256 {
                    return None;
                }
                let x = cx * 16 + (idx & 15) as i32;
                let z = cz * 16 + ((idx >> 4) & 15) as i32;
                if !self.record(dim, x, (idx >> 8) as i32, z, b) {
                    return None;
                }
                k += 1;
            }
            c += 1;
        }
        Some(at)
    }

    /// Does `r` overlap any stored shape in `dim`?
    #[optimize(size)]
    fn overlaps_any(&self, dim: u8, r: &Rec) -> bool {
        let (minx, maxx, minz, maxz) = bbox(r);
        let end = self.dim_end(dim);
        let lo_hcx = (minx - MAX_EXT) >> 4;
        let hi_hcx = maxx >> 4;
        let mut hcx = lo_hcx;
        while hcx <= hi_hcx {
            let Some((lo_hcz, hi_hcz)) = self.window(hcx, minx, minz, maxz) else {
                hcx += 1;
                continue;
            };
            let mut i = self.lower_bound_home(dim, hcx, lo_hcz);
            while i < end {
                let o = self.get_rec(i);
                if (o.x0 >> 4) != hcx || (o.z0 >> 4) > hi_hcz {
                    break;
                }
                if shapes_intersect(&o, r) {
                    return true;
                }
                i += 1;
            }
            hcx += 1;
        }
        false
    }

    /// Fill the 16x16x16 bitset `scratch` from all box/line records of `kind`
    /// in this home chunk lying inside the chunk and the y window at `wy`.
    #[inline(never)]
    #[optimize(size)]
    fn fill_region(&mut self, dim: u8, hcx: i32, hcz: i32, wy: i32, kind: u8) -> usize {
        self.scratch = [0; 512];
        let rx = hcx * 16;
        let rz = hcz * 16;
        let mut count = 0usize;
        let end = self.dim_end(dim);
        let mut i = self.lower_bound_home(dim, hcx, hcz);
        while i < end {
            let r = self.get_rec(i);
            if (r.x0 >> 4) != hcx || (r.z0 >> 4) != hcz {
                break;
            }
            if in_region(&r, rx, wy, rz, kind) {
                count += 1;
                if r.kind >= 2 {
                    let n = line_len(&r) as i32;
                    let thick = r.kind as i32;
                    let mut t = 0;
                    while t < n {
                        let mut kc = 0;
                        while kc < thick {
                            let (x, y, z) = ribbon_cell(&r, t, kc);
                            air_bit_set(&mut self.scratch, x - rx, y - wy, z - rz);
                            kc += 1;
                        }
                        t += 1;
                    }
                } else if r.kind == KIND_LINE {
                    let n = line_len(&r) as i32;
                    let mut t = 0;
                    while t < n {
                        let (x, y, z) = line_cell(&r, t);
                        air_bit_set(&mut self.scratch, x - rx, y - wy, z - rz);
                        t += 1;
                    }
                } else {
                    let mut y = r.y0;
                    while y <= r.y1 {
                        let mut z = r.z0;
                        while z <= r.z1 {
                            let mut x = r.x0;
                            while x <= r.x1 {
                                air_bit_set(&mut self.scratch, x - rx, y - wy, z - rz);
                                x += 1;
                            }
                            z += 1;
                        }
                        y += 1;
                    }
                }
            }
            i += 1;
        }
        count
    }

    /// Greedy maximal-box pass over the 16x16x16 bitset; clears the cells it
    /// consumes and returns how many boxes the filled volume needs.
    #[inline(never)]
    #[optimize(size)]
    fn grid_count(&mut self) -> usize {
        let mut count = 0usize;
        let mut y = 0i32;
        while y < 16 {
            let mut z = 0i32;
            while z < 16 {
                let mut x = 0i32;
                while x < 16 {
                    if air_bit(&self.scratch, x, y, z) {
                        let mut x1 = x;
                        while x1 + 1 < 16 && air_bit(&self.scratch, x1 + 1, y, z) {
                            x1 += 1;
                        }
                        let mut z1 = z;
                        'z: while z1 + 1 < 16 {
                            let mut xx = x;
                            while xx <= x1 {
                                if !air_bit(&self.scratch, xx, y, z1 + 1) {
                                    break 'z;
                                }
                                xx += 1;
                            }
                            z1 += 1;
                        }
                        let mut y1 = y;
                        'y: while y1 + 1 < 16 {
                            let mut zz = z;
                            while zz <= z1 {
                                let mut xx = x;
                                while xx <= x1 {
                                    if !air_bit(&self.scratch, xx, y1 + 1, zz) {
                                        break 'y;
                                    }
                                    xx += 1;
                                }
                                zz += 1;
                            }
                            y1 += 1;
                        }
                        let mut yy = y;
                        while yy <= y1 {
                            let mut zz = z;
                            while zz <= z1 {
                                let mut xx = x;
                                while xx <= x1 {
                                    air_bit_clear(&mut self.scratch, xx, yy, zz);
                                    xx += 1;
                                }
                                zz += 1;
                            }
                            yy += 1;
                        }
                        count += 1;
                    }
                    x += 1;
                }
                z += 1;
            }
            y += 1;
        }
        count
    }

    /// Emit the same greedy boxes from the bitset back into the sorted table.
    #[inline(never)]
    #[optimize(size)]
    fn grid_emit(&mut self, dim: u8, hcx: i32, hcz: i32, wy: i32, kind: u8) {
        let rx = hcx * 16;
        let rz = hcz * 16;
        let mut y = 0i32;
        while y < 16 {
            let mut z = 0i32;
            while z < 16 {
                let mut x = 0i32;
                while x < 16 {
                    if air_bit(&self.scratch, x, y, z) {
                        let mut x1 = x;
                        while x1 + 1 < 16 && air_bit(&self.scratch, x1 + 1, y, z) {
                            x1 += 1;
                        }
                        let mut z1 = z;
                        'z: while z1 + 1 < 16 {
                            let mut xx = x;
                            while xx <= x1 {
                                if !air_bit(&self.scratch, xx, y, z1 + 1) {
                                    break 'z;
                                }
                                xx += 1;
                            }
                            z1 += 1;
                        }
                        let mut y1 = y;
                        'y: while y1 + 1 < 16 {
                            let mut zz = z;
                            while zz <= z1 {
                                let mut xx = x;
                                while xx <= x1 {
                                    if !air_bit(&self.scratch, xx, y1 + 1, zz) {
                                        break 'y;
                                    }
                                    xx += 1;
                                }
                                zz += 1;
                            }
                            y1 += 1;
                        }
                        let mut yy = y;
                        while yy <= y1 {
                            let mut zz = z;
                            while zz <= z1 {
                                let mut xx = x;
                                while xx <= x1 {
                                    air_bit_clear(&mut self.scratch, xx, yy, zz);
                                    xx += 1;
                                }
                                zz += 1;
                            }
                            yy += 1;
                        }
                        let rec = Rec {
                            x0: rx + x,
                            z0: rz + z,
                            x1: rx + x1,
                            z1: rz + z1,
                            y0: wy + y,
                            y1: wy + y1,
                            blk: kind,
                            kind: 0,
                        };
                        let _ = self.insert_sorted(dim, &rec);
                    }
                    x += 1;
                }
                z += 1;
            }
            y += 1;
        }
    }

    /// Coalesce `kind` records in one 16x16x16 chunk window when that strictly
    /// reduces the record count. Returns records saved.
    #[inline(never)]
    #[optimize(size)]
    fn compact_region(
        &mut self,
        dim: u8,
        hcx: i32,
        hcz: i32,
        wy: i32,
        kind: u8,
    ) -> usize {
        let rx = hcx * 16;
        let rz = hcz * 16;
        let old = self.fill_region(dim, hcx, hcz, wy, kind);
        if old < 2 {
            return 0;
        }
        let new = self.grid_count();
        if new >= old {
            return 0;
        }
        let again = self.fill_region(dim, hcx, hcz, wy, kind);
        if again != old {
            return 0;
        }
        let mut i = self.lower_bound_home(dim, hcx, hcz);
        while i < self.dim_end(dim) {
            let r = self.get_rec(i);
            if (r.x0 >> 4) != hcx || (r.z0 >> 4) != hcz {
                break;
            }
            if in_region(&r, rx, wy, rz, kind) {
                self.remove_raw(dim, i);
            } else {
                i += 1;
            }
        }
        self.grid_emit(dim, hcx, hcz, wy, kind);
        old - new
    }

    /// Coalesce fragmented edits of every block kind into maximal boxes in
    /// overlapping 16x16x16 home-chunk windows (x/z = chunk, y windows stepped
    /// by 8). AIR leaf decay and remodel splits can leave dozens of pieces
    /// where a few boxes cover the same cells; this pass is meant for the quiet
    /// save/load paths, never increases the record count, and skips a non-AIR
    /// kind with fewer than three fully-contained records in a window.
    #[inline(never)]
    #[optimize(size)]
    pub fn compact_blocks(&mut self) -> usize {
        self.compact_blocks_ticked(&mut |_| {})
    }

    /// Coalesce fragments only when the packed card layout would not hold the
    /// store as it stands. The greedy pass costs far more than the pack
    /// itself, and on a store that already fits it is pure cost: a card save,
    /// a demo snapshot and a world load all used to pay it on every pass.
    /// A store that does not fit is repacked in the hope that coalescing
    /// brings it back under the budget.
    #[inline(never)]
    #[optimize(size)]
    pub fn compact_for_card(&mut self) -> usize {
        self.compact_for_card_ticked(&mut |_| {})
    }

    /// `compact_for_card` that keeps reporting through a long repack.
    #[inline(never)]
    #[optimize(size)]
    pub fn compact_for_card_ticked(&mut self, tick: &mut dyn FnMut(usize)) -> usize {
        if self.card_representable() {
            return 0;
        }
        self.compact_blocks_ticked(tick)
    }

    /// `compact_blocks` that calls `tick` once per home chunk and periodically
    /// through the merge scan, so the save screen can keep flipping frames
    /// while a large store is coalesced instead of freezing on one call.
    #[inline(never)]
    #[optimize(size)]
    pub fn compact_blocks_ticked(&mut self, tick: &mut dyn FnMut(usize)) -> usize {
        let mut saved = 0usize;
        let mut units = 0usize;
        let mut dim = 0u8;
        while dim < 3 {
            let mut i = self.dim_start(dim);
            while i < self.dim_end(dim) {
                let r = self.get_rec(i);
                let (hcx, hcz) = (r.x0 >> 4, r.z0 >> 4);
                let end = self.dim_end(dim);
                let mut j = i + 1;
                while j < end {
                    let r2 = self.get_rec(j);
                    if (r2.x0 >> 4) != hcx || (r2.z0 >> 4) != hcz {
                        break;
                    }
                    j += 1;
                }
                if j - i >= 2 {
                    let rx = hcx * 16;
                    let rz = hcz * 16;
                    // Which kinds have at least 2 (AIR) / 3 (other) records
                    // wholly in one overlapping y window (0,8,..,48)?
                    let mut w = 0i32;
                    while w <= MAX_Y / 8 - 2 {
                        let wy = w * 8;
                        let mut seen = [0u8; 32];
                        let mut twice = [0u8; 32];
                        let mut many = [0u8; 32];
                        let mut k = i;
                        while k < j {
                            let rr = self.get_rec(k);
                            if in_region(&rr, rx, wy, rz, rr.blk) {
                                let b = rr.blk as usize;
                                let bit = 1u8 << (b & 7);
                                if seen[b >> 3] & bit == 0 {
                                    seen[b >> 3] |= bit;
                                } else if twice[b >> 3] & bit == 0 {
                                    twice[b >> 3] |= bit;
                                } else {
                                    many[b >> 3] |= bit;
                                }
                            }
                            k += 1;
                            // The window scan is the expensive part of this
                            // pass; advance the caller's progress inside it so
                            // a chunk with many records still keeps turning.
                            if k & 63 == 0 {
                                units += 1;
                                tick(units);
                            }
                        }
                        let mut b = 0usize;
                        while b < 32 {
                            let mut v = many[b];
                            if b == 0 {
                                v |= twice[0] & 1;
                            }
                            while v != 0 {
                                let bit = v.trailing_zeros() as usize;
                                saved += self.compact_region(
                                    dim,
                                    hcx,
                                    hcz,
                                    wy,
                                    (b * 8 + bit) as u8,
                                );
                                v &= v - 1;
                            }
                            b += 1;
                        }
                        w += 1;
                    }
                }
                let end2 = self.dim_end(dim);
                let mut next = i + 1;
                while next < end2 {
                    let r2 = self.get_rec(next);
                    if (r2.x0 >> 4) != hcx || (r2.z0 >> 4) != hcz {
                        break;
                    }
                    next += 1;
                }
                i = next;
                units += 1;
                tick(units);
            }
            dim += 1;
        }
        // Join column-built thickness runs (and existing parallel lines) into
        // ribbons after the greedy box pass. Normal boxes are skipped quickly;
        // only runs, lines and ribbons pay for the merge scan.
        let mut dim = 0u8;
        while dim < 3 {
            let mut i = self.dim_start(dim);
            while i < self.dim_end(dim) {
                units += 1;
                if units & 31 == 0 {
                    tick(units);
                }
                let r = self.get_rec(i);
                if r.kind != KIND_BOX {
                    let before = self.n;
                    let at = self.merge_at(dim, i);
                    if self.n < before {
                        saved += before - self.n;
                        i = at;
                        continue;
                    }
                } else if let Some((axis, _)) = box_run(&r) {
                    let offs = match axis {
                        0 => [(0, -1, -1), (0, -1, 1), (0, 1, -1), (0, 1, 1)],
                        1 => [(-1, 0, -1), (-1, 0, 1), (1, 0, -1), (1, 0, 1)],
                        _ => [(-1, -1, 0), (-1, 1, 0), (1, -1, 0), (1, 1, 0)],
                    };
                    let mut d = 0usize;
                    let mut merged = false;
                    while d < 4 && !merged {
                        let (dx, dy, dz) = offs[d];
                        d += 1;
                        let (x0, y0, z0) = (r.x0 + dx, r.y0 + dy, r.z0 + dz);
                        if y0 < 0 || y0 >= MAX_Y || y0 + (r.y1 - r.y0) >= MAX_Y {
                            continue;
                        }
                        if x0 < WORLD_MIN || x0 > WORLD_MAX || z0 < WORLD_MIN || z0 > WORLD_MAX {
                            continue;
                        }
                        let cand = Rec {
                            x0,
                            y0,
                            z0,
                            x1: r.x1 + dx,
                            y1: r.y1 + dy,
                            z1: r.z1 + dz,
                            blk: r.blk,
                            kind: KIND_BOX,
                        };
                        let Some(j) = self.box_run_at(dim, &cand) else {
                            continue;
                        };
                        let o = self.get_rec(j);
                        let Some(u) = union_box_ribbon(&r, &o) else {
                            continue;
                        };
                        let before = self.n;
                        let (lo, hi) = (i.min(j), i.max(j));
                        self.remove_raw(dim, hi);
                        self.remove_raw(dim, lo);
                        let at = self.insert_sorted(dim, &u);
                        let _ = self.merge_at(dim, at);
                        if self.n < before {
                            saved += before - self.n;
                            i = at;
                            merged = true;
                        }
                    }
                    if merged {
                        continue;
                    }
                }
                i += 1;
            }
            dim += 1;
        }
        saved
    }

    /// Append a record from a canonical v22+ packed save. The writer emits
    /// the already-disjoint, already-merged store in key order, so loading
    /// each record straight into its sorted slot avoids the O(records^2)
    /// overlap and neighbour-merge scans that old/crafted shapes need.
    #[inline(never)]
    #[optimize(size)]
    fn load_direct(&mut self, dim: u8, r: &Rec) -> bool {
        if dim > 2 || !encodable(r) || !self.placement_fits(dim, None, &[*r]) {
            return false;
        }
        let pos = self.lower_bound_rec(dim, r);
        self.insert_raw(dim, pos, r);
        true
    }

    /// Insert a box or line read from a card. Disjoint shapes go in as one
    /// record and merge with neighbours; overlapping shapes fall back to
    /// cell-by-cell last-write-wins, matching the old reader.
    #[optimize(size)]
    fn load_shape(&mut self, dim: u8, r: Rec) -> bool {
        if !encodable(&r) {
            return false;
        }
        if !self.overlaps_any(dim, &r) && self.placement_fits(dim, None, &[r]) {
            let at = self.insert_sorted(dim, &r);
            let _ = self.merge_at(dim, at);
            return true;
        }
        if r.kind >= 2 {
            let n = line_len(&r) as i32;
            let thick = r.kind as i32;
            let mut t = 0;
            while t < n {
                let mut k = 0;
                while k < thick {
                    let (x, y, z) = ribbon_cell(&r, t, k);
                    if !self.record(dim, x, y, z, r.blk) {
                        return false;
                    }
                    k += 1;
                }
                t += 1;
            }
            return true;
        }
        if r.kind == KIND_LINE {
            let n = line_len(&r) as i32;
            let mut t = 0;
            while t < n {
                let (x, y, z) = line_cell(&r, t);
                if !self.record(dim, x, y, z, r.blk) {
                    return false;
                }
                t += 1;
            }
            return true;
        }
        let mut y = r.y0;
        while y <= r.y1 {
            let mut z = r.z0;
            while z <= r.z1 {
                let mut x = r.x0;
                while x <= r.x1 {
                    if !self.record(dim, x, y, z, r.blk) {
                        return false;
                    }
                    x += 1;
                }
                z += 1;
            }
            y += 1;
        }
        true
    }

    #[optimize(size)]
    fn load_box(&mut self, dim: u8, r: Rec) -> bool {
        self.load_shape(dim, r)
    }

    #[optimize(size)]
    fn load_line(&mut self, dim: u8, r: Rec) -> bool {
        self.load_shape(dim, r)
    }

    #[optimize(size)]
    fn load_ribbon(&mut self, dim: u8, r: Rec) -> bool {
        self.load_shape(dim, r)
    }

    /// Fast path for tools and generators: insert one disjoint box. Overlapping
    /// or adjacent inputs fall back to the normal last-write / merge rules.
    #[optimize(size)]
    pub fn record_box(
        &mut self,
        dim: u8,
        x0: i32,
        y0: i32,
        z0: i32,
        x1: i32,
        y1: i32,
        z1: i32,
        blk: u8,
    ) -> bool {
        if dim > 2 {
            return false;
        }
        self.load_box(
            dim,
            Rec {
                x0,
                z0,
                x1,
                z1,
                y0,
                y1,
                blk,
                kind: 0,
            },
        )
    }

    /// Whether the packed card layout can hold the whole store right now.
    ///
    /// The card budget is bytes, not records: a record takes 3..=7 B, so a
    /// store of single cells saves far more than `SAVE_CAP` while a store of
    /// extended records stops at ~15,200. `SAVE_CAP` is only the threshold
    /// below which a store is known to fit without walking the table.
    #[optimize(size)]
    pub fn card_representable(&self) -> bool {
        let headers = self.header_count();
        if headers > SAVE_CHUNKS {
            return false;
        }
        // The cheapest record is EDIT_REC bytes, so anything above this line
        // cannot fit whatever its shapes are.
        if 4 + headers * CHUNK_REC_V27 + self.n * EDIT_REC > CARD_MAX {
            return false;
        }
        // Anything with this few records fits even as extended records; skip
        // walking the table (the usual save).
        if self.n <= SAVE_CAP {
            return true;
        }
        self.packed_bytes() <= CARD_MAX
    }

    /// Bytes `write_packed` will emit for this store: the v27 marker and
    /// header-count words, one `CHUNK_REC_V27` header per named chunk, then
    /// each record at its packed size. Admission for stores whose record
    /// count passes `SAVE_CAP` but whose bytes still fit the card budget.
    #[optimize(size)]
    pub fn packed_bytes(&self) -> usize {
        let mut total = 4 + self.header_count() * CHUNK_REC_V27;
        let mut i = 0;
        while i < self.n {
            total += packed_record_len(&self.get_rec(i));
            i += 1;
        }
        total
    }

    /// `write_card` with boxes kept compact and rows still run-length packed.
    /// Packs straight from the box table; `out` needs `CARD_MAX` bytes.
    #[inline(never)]
    #[optimize(size)]
    pub fn write_packed(&self, out: &mut [u8]) -> usize {
        self.write_packed_ticked(out, &mut |_| {})
    }

    /// `write_packed` that calls `tick` once per packed home chunk, so the
    /// save screen can flip frames while a full card is laid out.
    #[inline(never)]
    #[optimize(size)]
    pub fn write_packed_ticked(&self, out: &mut [u8], tick: &mut dyn FnMut(usize)) -> usize {
        if out.len() < 4 || !self.card_representable() {
            return 0;
        }
        let mut units = 0usize;
        let put16 = |o: &mut [u8], at: usize, v: u16| {
            o[at] = v as u8;
            o[at + 1] = (v >> 8) as u8;
        };
        put16(out, 0, V28_MARK);
        let mut dst = 4usize;
        let mut headers = 0u16;
        let mut dim = 0u8;
        while dim < 3 {
            let start = self.dim_start(dim);
            let end = self.dim_end(dim);
            let mut i = start;
            while i < end {
                let gs = i;
                let first = self.get_rec(i);
                let hcx = first.x0 >> 4;
                let hcz = first.z0 >> 4;
                while i < end {
                    let r2 = self.get_rec(i);
                    if (r2.x0 >> 4) != hcx || (r2.z0 >> 4) != hcz {
                        break;
                    }
                    i += 1;
                }
                if dst + CHUNK_REC_V27 > out.len() {
                    return 0;
                }
                // v27 header: dim, chunk x/z biased by 1024 (11 bits each,
                // the world's edits end at +-1024 chunks), count 15 bits with
                // the protected flag on top.
                let ux = hcx + 1024;
                let uz = hcz + 1024;
                if !(0..2048).contains(&ux) || !(0..2048).contains(&uz) {
                    return 0;
                }
                let (ux, uz) = (ux as u32, uz as u32);
                out[dst] = dim | ((ux as u8 & 0x3F) << 2);
                out[dst + 1] = ((ux >> 6) as u8 & 0x1F) | ((uz as u8 & 0x07) << 5);
                out[dst + 2] = (uz >> 3) as u8;
                let count_at = dst + 3;
                dst += CHUNK_REC_V27;
                headers += 1;
                units += 1;
                tick(units);
                let mut records = 0u16;
                let mut j = gs;
                while j < i {
                    let r = self.get_rec(j);
                    // The byte estimate above guards the budget; this guards
                    // the slice against a drift between the two.
                    if dst + packed_record_len(&r) > out.len() {
                        return 0;
                    }
                    let lx = (r.x0 - hcx * 16) as usize;
                    let lz = (r.z0 - hcz * 16) as usize;
                    // The tag always carries y0's low six bits; each form has
                    // its own spare bit for bit 6.
                    let idx = encode(lx, (r.y0 & 0x3F) as usize, lz);
                    let same_cx = (r.x0.max(r.x1) >> 4) == hcx;
                    let same_cz = (r.z0.max(r.z1) >> 4) == hcz;
                    if r.kind != 0 {
                        // Extended record: dir/len/block plus, for a ribbon,
                        // its thickness. The escape byte is not a cell id.
                        let (dir, len) = line_dir_len(&r);
                        let mark = if r.kind >= 2 { RIBBON_MARK } else { LINE_MARK };
                        let thick = if r.kind >= 2 {
                            (r.kind as u32 - 1) & 0xF
                        } else {
                            0
                        };
                        let v = (mark << 28)
                            | (((r.y0 as u32 >> 6) & 1) << 23)
                            | (thick << 19)
                            | ((r.blk as u32) << 11)
                            | ((len - 2) as u32 & 0x7F) << 4
                            | (dir as u32 & 0xF);
                        put16(out, dst, idx | WBOX);
                        out[dst + 2] = EXT_MARK;
                        out[dst + 3] = v as u8;
                        out[dst + 4] = (v >> 8) as u8;
                        out[dst + 5] = (v >> 16) as u8;
                        out[dst + 6] = (v >> 24) as u8;
                        dst += EXT_REC;
                    } else if r.x0 == r.x1 && r.z0 == r.z1 && r.y0 == r.y1 && r.y0 < 64 {
                        put16(out, dst, idx);
                        out[dst + 2] = r.blk;
                        dst += EDIT_REC;
                    } else if r.y0 == r.y1 && r.z0 == r.z1 && same_cx {
                        // Runs use the length byte's bit 7 for y0's high bit,
                        // which also carries a single cell above y=63.
                        put16(out, dst, idx | RUN);
                        out[dst + 2] = r.blk;
                        out[dst + 3] = ((r.x1 - r.x0) as u8 & 0x0F)
                            | ((((r.y0 as u32) >> 6) as u8 & 1) << 7);
                        dst += RUN_REC;
                    } else if same_cx && same_cz {
                        let hlx = (r.x1 - hcx * 16) as usize;
                        let hlz = (r.z1 - hcz * 16) as usize;
                        let hi = encode(hlx, (r.y1 & 0x3F) as usize, hlz)
                            | ((((r.y0 as u32) >> 6) as u16 & 1) << 14)
                            | ((((r.y1 as u32) >> 6) as u16 & 1) << 15);
                        put16(out, dst, idx | BOX);
                        out[dst + 2] = r.blk;
                        put16(out, dst + 3, hi);
                        dst += BOX_REC;
                    } else if (r.x1 - r.x0) <= 63
                        && (r.z1 - r.z0) <= 63
                        && (r.y1 - r.y0) <= 15
                        && r.blk != EXT_MARK
                        && r.y1 < 64
                    {
                        // Five-byte world box: extents and height in 16 bits,
                        // the block in the byte before them.
                        let v = (r.x1 - r.x0) as u32
                            | (((r.z1 - r.z0) as u32) << 6)
                            | (((r.y1 - r.y0) as u32) << 12);
                        put16(out, dst, idx | WBOX);
                        out[dst + 2] = r.blk;
                        out[dst + 3] = v as u8;
                        out[dst + 4] = (v >> 8) as u8;
                        dst += SMALL_BOX_REC;
                    } else {
                        // Extended world box: full 7-bit extents, absolute
                        // top y and the block in a u32 payload (marker 0).
                        let v = (r.x1 - r.x0) as u32
                            | (((r.z1 - r.z0) as u32) << 7)
                            | (((r.y1 & 0x3F) as u32) << 14)
                            | ((r.blk as u32) << 20);
                        put16(out, dst, idx | WBOX);
                        out[dst + 2] = EXT_MARK;
                        out[dst + 3] = v as u8;
                        out[dst + 4] = (v >> 8) as u8;
                        out[dst + 5] = (v >> 16) as u8;
                        out[dst + 6] = (v >> 24) as u8;
                        out[dst + 7] =
                            ((((r.y0 as u32) >> 6) & 1) | ((((r.y1 as u32) >> 6) & 1) << 1)) as u8;
                        dst += EXT_BOX_REC_V28;
                    }
                    records += 1;
                    j += 1;
                }
                if self.is_protected(dim, hcx, hcz) {
                    records |= PROTECTED;
                }
                put16(out, count_at, records);
            }
            dim += 1;
        }
        let mut p = 0usize;
        while p < self.pn {
            let pd = self.pdim[p];
            let px = self.pcx[p] as i32;
            let pz = self.pcz[p] as i32;
            // A protected chunk with no edits can be outside the editable
            // world (a far portal chunk). The 11-bit header cannot name it,
            // and it holds no edits to protect, so let it go rather than
            // refuse the whole save.
            if !self.home_exists(pd, px, pz) {
                let ux = px + 1024;
                let uz = pz + 1024;
                if (0..2048).contains(&ux) && (0..2048).contains(&uz) {
                    if dst + CHUNK_REC_V27 > out.len() {
                        return 0;
                    }
                    let (ux, uz) = (ux as u32, uz as u32);
                    out[dst] = pd | ((ux as u8 & 0x3F) << 2);
                    out[dst + 1] = ((ux >> 6) as u8 & 0x1F) | ((uz as u8 & 0x07) << 5);
                    out[dst + 2] = (uz >> 3) as u8;
                    put16(out, dst + 3, PROTECTED);
                    dst += CHUNK_REC_V27;
                    headers += 1;
                }
            }
            p += 1;
        }
        put16(out, 2, headers);
        dst
    }

    /// Check the packed layout. Old v15-v20 single-cell/run records, v21
    /// local boxes and v22 world boxes are all accepted.
    #[inline(never)]
    #[optimize(size)]
    fn walk_packed(
        src: &[u8],
        mut edits: Option<&mut Edits>,
        fix: fn(u8) -> u8,
        direct: bool,
        mut part: Option<&mut Part>,
    ) -> Option<usize> {
        let get16 = |at: usize| -> Option<u16> {
            Some(*src.get(at)? as u16 | (*src.get(at + 1)? as u16) << 8)
        };
        let first = get16(0)?;
        // The packed form is v28 only; a v27 marker (0xFFFF) falls through to
        // the legacy chunk-count read and is refused as too many chunks.
        let packed = first == V28_MARK;
        let chunks;
        let mut at;
        if packed {
            chunks = get16(2)? as usize;
            at = 4;
        } else {
            chunks = first as usize;
            at = 2;
        }
        if chunks > CHUNKS {
            return None;
        }
        let mut c = 0;
        let mut last_key: Option<(u8, i32, i32, i32, i32, i32)> = None;
        if let Some(p) = part.as_deref_mut() {
            if p.at != 0 {
                (c, at, last_key) = (p.c, p.at, p.last);
            }
            p.more = false;
        }
        while c < chunks {
            let (dim, cx, cz, records, protected);
            if let (Some(p), Some(e)) = (part.as_deref_mut(), edits.as_deref()) {
                // The count is the last two bytes of either kind of header.
                let n = get16(at + if packed { 3 } else { 5 })? & !PROTECTED;
                if e.n > 0 && e.n + n as usize > CAP - e.held_back || e.pn == NAMED {
                    *p = Part { c, at, last: last_key, more: true };
                    return Some(at);
                }
            }
            if packed {
                let b0 = *src.get(at)?;
                let b1 = *src.get(at + 1)?;
                let b2 = *src.get(at + 2)?;
                let raw = get16(at + 3)?;
                let ux = (b0 as u32 >> 2) | ((b1 as u32 & 0x1F) << 6);
                let uz = ((b1 as u32 >> 5) & 0x07) | ((b2 as u32) << 3);
                if ux >= 2048 || uz >= 2048 {
                    return None;
                }
                dim = b0 & 0x03;
                cx = ux as i32 - 1024;
                cz = uz as i32 - 1024;
                records = raw & !PROTECTED;
                protected = raw & PROTECTED != 0;
                at += CHUNK_REC_V27;
            } else {
                dim = *src.get(at)?;
                cx = get16(at + 1)? as i16 as i32;
                cz = get16(at + 3)? as i16 as i32;
                let raw = get16(at + 5)?;
                records = raw & !PROTECTED;
                protected = raw & PROTECTED != 0;
                at += CHUNK_REC;
            }
            if dim > 2 {
                return None;
            }
            if protected {
                if let Some(e) = edits.as_deref_mut() {
                    if !e.add_protected_loaded(dim, cx, cz) {
                        return None;
                    }
                }
            }
            let mut r = 0;
            while r < records {
                let tag = get16(at)?;
                let b = *src.get(at + 2)?;
                if tag & WBOX == WBOX {
                    let lo = tag & !WBOX;
                    let lx = (lo & 15) as i32;
                    let lz = ((lo >> 4) & 15) as i32;
                    let y0_lo = ((lo >> 8) & 0x3F) as i32;
                    let x0 = cx * 16 + lx;
                    let z0 = cz * 16 + lz;
                    let mut ribbon = false;
                    let rec;
                    if packed {
                        let b = *src.get(at + 2)?;
                        if b == EXT_MARK {
                            let v = (*src.get(at + 3)? as u32)
                                | ((*src.get(at + 4)? as u32) << 8)
                                | ((*src.get(at + 5)? as u32) << 16)
                                | ((*src.get(at + 6)? as u32) << 24);
                            let mark = v >> 28;
                            if mark == 0 {
                                // The two y high bits ride a fifth payload byte.
                                let yhi = *src.get(at + 7)?;
                                at += EXT_BOX_REC_V28;
                                let ex = (v & 0x7F) as i32;
                                let ez = ((v >> 7) & 0x7F) as i32;
                                let y1 = ((v >> 14) & 0x3F) as i32
                                    | (((yhi >> 1) & 1) as i32) << 6;
                                let blk = ((v >> 20) & 0xFF) as u8;
                                let y0 = y0_lo | (((yhi & 1) as i32) << 6);
                                rec = Rec {
                                    x0,
                                    z0,
                                    x1: x0 + ex,
                                    z1: z0 + ez,
                                    y0,
                                    y1,
                                    blk,
                                    kind: 0,
                                };
                            } else if mark == LINE_MARK || mark == RIBBON_MARK {
                                at += EXT_REC;
                                // Payload bit 23 is y0's high bit; bits 24..27
                                // stay clear. Thickness is 19..22.
                                let y0 = y0_lo | (((v >> 23) & 1) as i32) << 6;
                                ribbon = mark == RIBBON_MARK;
                                let kind = if ribbon {
                                    if (v & 0x0F00_0000) != 0 {
                                        return None;
                                    }
                                    let t = (((v >> 19) & 0xF) as u8) + 1;
                                    if t < 2 {
                                        return None;
                                    }
                                    t
                                } else {
                                    // A plain line carries no thickness: bits
                                    // 19..22 stay clear (23 is y0's high bit).
                                    if (v & 0x0F78_0000) != 0 {
                                        return None;
                                    }
                                    KIND_LINE
                                };
                                let blk = ((v >> 11) & 0xFF) as u8;
                                let len = ((v >> 4) & 0x7F) as i32 + 2;
                                let dir = (v & 0xF) as usize;
                                if dir >= LINE_DIRS.len() || (ribbon && !ribbon_dir_ok(dir)) {
                                    return None;
                                }
                                let (sx, sy, sz) = LINE_DIRS[dir];
                                rec = Rec {
                                    x0,
                                    z0,
                                    x1: x0 + sx * (len - 1),
                                    z1: z0 + sz * (len - 1),
                                    y0,
                                    y1: y0 + sy * (len - 1),
                                    blk,
                                    kind,
                                };
                            } else {
                                return None;
                            }
                        } else {
                            // Five-byte box: extents and height only.
                            let v = get16(at + 3)? as u32;
                            at += SMALL_BOX_REC;
                            let ex = (v & 0x3F) as i32;
                            let ez = ((v >> 6) & 0x3F) as i32;
                            let h = ((v >> 12) & 0xF) as i32;
                            rec = Rec {
                                x0,
                                z0,
                                x1: x0 + ex,
                                z1: z0 + ez,
                                y0: y0_lo,
                                y1: y0_lo + h,
                                blk: b,
                                kind: 0,
                            };
                        }
                    } else {
                        let b = *src.get(at + 2)?;
                        let v = *src.get(at + 3)? as u32
                            | ((*src.get(at + 4)? as u32) << 8)
                            | ((*src.get(at + 5)? as u32) << 16);
                        at += WORLD_BOX_REC;
                        let marker = v >> 20;
                        let y0 = y0_lo;
                        if marker == LINE_MARK || marker == RIBBON_MARK {
                            ribbon = marker == RIBBON_MARK;
                            let kind = if ribbon {
                                if (v & 0x00F800) != 0 {
                                    return None;
                                }
                                let t = (((v >> 7) & 0xF) as u8) + 1;
                                if t < 2 {
                                    return None;
                                }
                                t
                            } else {
                                if (v & 0x00FF80) != 0 {
                                    return None;
                                }
                                KIND_LINE
                            };
                            let dir = ((v >> 16) & 0xF) as usize;
                            let len = ((v & 0x7F) as i32) + 2;
                            if dir >= LINE_DIRS.len() || (ribbon && !ribbon_dir_ok(dir)) {
                                return None;
                            }
                            let (sx, sy, sz) = LINE_DIRS[dir];
                            rec = Rec {
                                x0,
                                z0,
                                x1: x0 + sx * (len - 1),
                                z1: z0 + sz * (len - 1),
                                y0,
                                y1: y0 + sy * (len - 1),
                                blk: b,
                                kind,
                            };
                        } else {
                            if marker != 0 {
                                return None;
                            }
                            let ex = (v & 0x7F) as i32;
                            let ez = ((v >> 7) & 0x7F) as i32;
                            let y1 = ((v >> 14) & 0x3F) as i32;
                            if y1 < y0 {
                                return None;
                            }
                            rec = Rec {
                                x0,
                                z0,
                                x1: x0 + ex,
                                z1: z0 + ez,
                                y0,
                                y1,
                                blk: b,
                                kind: 0,
                            };
                        }
                    }
                    if !encodable(&rec) {
                        return None;
                    }
                    if direct && !direct_order_ok(&mut last_key, dim, &rec) {
                        return None;
                    }
                    if let Some(e) = edits.as_deref_mut() {
                        let rec = Rec {
                            blk: fix(rec.blk),
                            ..rec
                        };
                        let ok = if direct {
                            e.load_direct(dim, &rec)
                        } else if ribbon {
                            e.load_ribbon(dim, rec)
                        } else if rec.kind != 0 {
                            e.load_line(dim, rec)
                        } else {
                            e.load_box(dim, rec)
                        };
                        if !ok {
                            return None;
                        }
                    }
                } else if tag & RUN != 0 {
                    // The length byte's bit 7 is y0's high bit; a run never
                    // leaves its chunk, so the extent fits the low nibble.
                    let lb = *src.get(at + 3)?;
                    let len = 1 + (lb & 0x0F) as usize;
                    let yhi = ((lb >> 7) as i32) << 6;
                    at += RUN_REC;
                    let first = (tag & !RUN) as usize;
                    if first + len > 64 * 256 {
                        return None;
                    }
                    if direct {
                        let x0 = cx * 16 + (first & 15) as i32;
                        let z0 = cz * 16 + ((first >> 4) & 15) as i32;
                        let y0 = (first >> 8) as i32 | yhi;
                        let rec = Rec {
                            x0,
                            z0,
                            x1: x0 + len as i32 - 1,
                            z1: z0,
                            y0,
                            y1: y0,
                            blk: fix(b),
                            kind: 0,
                        };
                        if x0 > WORLD_MAX || x0 + len as i32 - 1 < WORLD_MIN {
                            return None;
                        }
                        if let Some(e) = edits.as_deref_mut() {
                            if !direct_order_ok(&mut last_key, dim, &rec)
                                || !e.load_direct(dim, &rec)
                            {
                                return None;
                            }
                        }
                    } else {
                        let mut idx = first;
                        while idx < first + len {
                            let x = cx * 16 + (idx & 15) as i32;
                            let z = cz * 16 + ((idx >> 4) & 15) as i32;
                            if x < WORLD_MIN || x > WORLD_MAX || z < WORLD_MIN || z > WORLD_MAX {
                                return None;
                            }
                            if let Some(e) = edits.as_deref_mut() {
                                let b = fix(b);
                                if !e.record(dim, x, (idx >> 8) as i32 | yhi, z, b) {
                                    return None;
                                }
                            }
                            idx += 1;
                        }
                    }
                } else if tag & BOX != 0 {
                    let lo = tag & !BOX;
                    let hi = get16(at + 3)?;
                    at += BOX_REC;
                    // The two y high bits sit above the 14-bit cell word.
                    let cells = hi & 0x3FFF;
                    if cells >= 64 * 256 {
                        return None;
                    }
                    let yhi = hi >> 14;
                    let (x0, y0, z0) = decode(lo);
                    let (x1, y1, z1) = decode(cells);
                    let y0 = y0 as i32 | ((yhi & 1) as i32) << 6;
                    let y1 = y1 as i32 | (((yhi >> 1) & 1) as i32) << 6;
                    if x0 > x1 || y0 > y1 || z0 > z1 {
                        return None;
                    }
                    let rec = Rec {
                        x0: cx * 16 + x0 as i32,
                        z0: cz * 16 + z0 as i32,
                        x1: cx * 16 + x1 as i32,
                        z1: cz * 16 + z1 as i32,
                        y0,
                        y1,
                        blk: b,
                        kind: 0,
                    };
                    if !encodable(&rec) {
                        return None;
                    }
                    if let Some(e) = edits.as_deref_mut() {
                        let rec = Rec {
                            blk: fix(rec.blk),
                            ..rec
                        };
                        if direct && !direct_order_ok(&mut last_key, dim, &rec) {
                            return None;
                        }
                        let ok = if direct {
                            e.load_direct(dim, &rec)
                        } else {
                            e.load_box(dim, rec)
                        };
                        if !ok {
                            return None;
                        }
                    }
                } else {
                    let idx = tag as usize;
                    at += EDIT_REC;
                    if idx >= 64 * 256 {
                        return None;
                    }
                    let x = cx * 16 + (idx & 15) as i32;
                    let z = cz * 16 + ((idx >> 4) & 15) as i32;
                    if x < WORLD_MIN || x > WORLD_MAX || z < WORLD_MIN || z > WORLD_MAX {
                        return None;
                    }
                    if let Some(e) = edits.as_deref_mut() {
                        let b = fix(b);
                        let ok = if direct {
                            let y = (idx >> 8) as i32;
                            let rec = Rec {
                                x0: x, z0: z, x1: x, z1: z,
                                y0: y, y1: y, blk: b, kind: 0,
                            };
                            direct_order_ok(&mut last_key, dim, &rec)
                                && e.load_direct(dim, &rec)
                        } else {
                            e.record(dim, x, (idx >> 8) as i32, z, b)
                        };
                        if !ok {
                            return None;
                        }
                    }
                }
                r += 1;
            }
            c += 1;
        }
        Some(at)
    }

    /// `validate_card` for the packed layout.
    #[inline(never)]
    #[optimize(size)]
    pub fn validate_packed(src: &[u8]) -> Option<usize> {
        Self::walk_packed(src, None, |b| b, false, None)
    }

    /// `read_card` for the packed layout (merges old/legacy records).
    #[inline(never)]
    #[optimize(size)]
    pub fn read_packed(&mut self, src: &[u8], fix: fn(u8) -> u8) -> Option<usize> {
        Self::walk_packed(src, Some(self), fix, false, None)
    }

    /// Fast reader for canonical v22+ packed saves. The card writer stores
    /// disjoint, merged shapes in sorted key order, so each one appends
    /// straight into the table without the merge/overlap scans.
    #[inline(never)]
    #[optimize(size)]
    pub fn read_packed_direct(&mut self, src: &[u8], fix: fn(u8) -> u8) -> Option<usize> {
        Self::walk_packed(src, Some(self), fix, true, None)
    }

    /// Put a copy `dx` blocks along x into `out`, for building test worlds. False
    /// if it leaves the world.
    #[cfg(not(target_arch = "mips"))]
    pub fn shift_x_into(&self, dx: i32, out: &mut Edits) -> bool {
        for dim in 0..3 {
            for i in self.dim_start(dim)..self.dim_end(dim) {
                let mut r = self.get_rec(i);
                r.x0 += dx;
                r.x1 += dx;
                if !(-16_000..16_000).contains(&r.x0) {
                    return false;
                }
                out.insert_sorted(dim, &r);
            }
        }
        true
    }

    /// `read_packed_direct` for a store with less room than the save has edits:
    /// stops before a chunk that does not fit, with `part.more` set, and goes on
    /// from there at the next call. The caller empties the store in between.
    #[optimize(size)]
    pub fn read_packed_part(&mut self, src: &[u8], fix: fn(u8) -> u8, part: &mut Part) -> Option<usize> {
        Self::walk_packed(src, Some(self), fix, true, Some(part))
    }

    /// Drop packed records whose shape does not touch any chunk for which
    /// `keep(dim, cx, cz)` is true, compacting in place. Keeps whole shapes
    /// (cross-chunk boxes, lines and ribbons) and protected visited chunks.
    #[inline(never)]
    #[optimize(size)]
    pub fn prune_packed_in_place(
        src: &mut [u8],
        mut keep: impl FnMut(u8, i32, i32) -> bool,
    ) -> Option<Pruned> {
        let total = Self::validate_packed(src)?;
        let packed = src[0..2] == V28_MARK.to_le_bytes();
        let hdr = if packed { CHUNK_REC_V27 } else { CHUNK_REC };
        let chunks = if packed {
            u16::from_le_bytes([src[2], src[3]]) as usize
        } else {
            u16::from_le_bytes([src[0], src[1]]) as usize
        };
        let mut src_at = if packed { 4 } else { 2 };
        let mut dst = src_at;
        let mut out_chunks = 0u16;
        let mut out_records = 0usize;
        let mut c = 0usize;
        while c < chunks {
            let (dim, cx, cz, records, protected);
            if packed {
                let b0 = src[src_at];
                let b1 = src[src_at + 1];
                let b2 = src[src_at + 2];
                let raw = u16::from_le_bytes([src[src_at + 3], src[src_at + 4]]);
                let ux = (b0 as u32 >> 2) | ((b1 as u32 & 0x1F) << 6);
                let uz = ((b1 as u32 >> 5) & 0x07) | ((b2 as u32) << 3);
                dim = b0 & 0x03;
                cx = ux as i32 - 1024;
                cz = uz as i32 - 1024;
                records = (raw & !PROTECTED) as usize;
                protected = raw & PROTECTED != 0;
            } else {
                dim = src[src_at];
                cx = i16::from_le_bytes([src[src_at + 1], src[src_at + 2]]) as i32;
                cz = i16::from_le_bytes([src[src_at + 3], src[src_at + 4]]) as i32;
                let raw = u16::from_le_bytes([src[src_at + 5], src[src_at + 6]]);
                records = (raw & !PROTECTED) as usize;
                protected = raw & PROTECTED != 0;
            }
            src_at += hdr;
            let group_dst = dst;
            dst += hdr;
            let mut kept = 0u16;
            let mut r = 0usize;
            while r < records {
                let tag = u16::from_le_bytes([src[src_at], src[src_at + 1]]);
                let rec_len;
                let (mut x0, mut z0, x1, z1);
                if tag & WBOX == WBOX {
                    let lo = tag & !WBOX;
                    x0 = cx * 16 + (lo & 15) as i32;
                    z0 = cz * 16 + ((lo >> 4) & 15) as i32;
                    let y0 = ((lo >> 8) & 0x3F) as i32;
                    if packed && src[src_at + 2] == EXT_MARK {
                        let v = src[src_at + 3] as u32
                            | ((src[src_at + 4] as u32) << 8)
                            | ((src[src_at + 5] as u32) << 16)
                            | ((src[src_at + 6] as u32) << 24);
                        let marker = v >> 28;
                        if marker == LINE_MARK || marker == RIBBON_MARK {
                            rec_len = EXT_REC;
                            let (sx, sy, sz) = LINE_DIRS[(v & 0xF) as usize];
                            let n = ((v >> 4) & 0x7F) as i32 + 1;
                            let rec = Rec {
                                x0,
                                z0,
                                x1: x0 + sx * n,
                                z1: z0 + sz * n,
                                y0,
                                y1: y0 + sy * n,
                                blk: 0,
                                kind: if marker == RIBBON_MARK {
                                    (((v >> 19) & 0xF) as u8) + 1
                                } else {
                                    KIND_LINE
                                },
                            };
                            let b = bbox(&rec);
                            x0 = b.0;
                            x1 = b.1;
                            z0 = b.2;
                            z1 = b.3;
                        } else {
                            rec_len = EXT_BOX_REC_V28;
                            x1 = x0 + (v & 0x7F) as i32;
                            z1 = z0 + ((v >> 7) & 0x7F) as i32;
                        }
                    } else if packed {
                        rec_len = SMALL_BOX_REC;
                        let v = u16::from_le_bytes([src[src_at + 3], src[src_at + 4]]) as u32;
                        x1 = x0 + (v & 0x3F) as i32;
                        z1 = z0 + ((v >> 6) & 0x3F) as i32;
                    } else {
                        rec_len = WORLD_BOX_REC;
                        let v = src[src_at + 3] as u32
                            | ((src[src_at + 4] as u32) << 8)
                            | ((src[src_at + 5] as u32) << 16);
                        let marker = v >> 20;
                        if marker == LINE_MARK || marker == RIBBON_MARK {
                            let (sx, sy, sz) = LINE_DIRS[((v >> 16) & 0xF) as usize];
                            let n = ((v & 0x7F) as i32) + 1;
                            let rec = Rec {
                                x0,
                                z0,
                                x1: x0 + sx * n,
                                z1: z0 + sz * n,
                                y0,
                                y1: y0 + sy * n,
                                blk: 0,
                                kind: if marker == RIBBON_MARK {
                                    (((v >> 7) & 0xF) as u8) + 1
                                } else {
                                    KIND_LINE
                                },
                            };
                            let b = bbox(&rec);
                            x0 = b.0;
                            x1 = b.1;
                            z0 = b.2;
                            z1 = b.3;
                        } else {
                            x1 = x0 + (v & 0x7F) as i32;
                            z1 = z0 + ((v >> 7) & 0x7F) as i32;
                        }
                    }
                } else if tag & RUN != 0 {
                    rec_len = RUN_REC;
                    let n = 1 + (src[src_at + 3] & 0x0F) as i32;
                    x0 = cx * 16 + (tag & 15) as i32;
                    z0 = cz * 16 + ((tag >> 4) & 15) as i32;
                    x1 = x0 + n - 1;
                    z1 = z0;
                } else if tag & BOX != 0 {
                    rec_len = BOX_REC;
                    let (lx0, _, lz0) = decode(tag & !BOX);
                    let (lx1, _, lz1) =
                        decode(u16::from_le_bytes([src[src_at + 3], src[src_at + 4]]));
                    x0 = cx * 16 + lx0 as i32;
                    x1 = cx * 16 + lx1 as i32;
                    z0 = cz * 16 + lz0 as i32;
                    z1 = cz * 16 + lz1 as i32;
                } else {
                    rec_len = EDIT_REC;
                    x0 = cx * 16 + (tag & 15) as i32;
                    z0 = cz * 16 + ((tag >> 4) & 15) as i32;
                    x1 = x0;
                    z1 = z0;
                }
                let mut hit = false;
                let mut qz = z0 >> 4;
                while qz <= (z1 >> 4) && !hit {
                    let mut qx = x0 >> 4;
                    while qx <= (x1 >> 4) {
                        if keep(dim, qx, qz) {
                            hit = true;
                            break;
                        }
                        qx += 1;
                    }
                    qz += 1;
                }
                if hit {
                    src.copy_within(src_at..src_at + rec_len, dst);
                    dst += rec_len;
                    kept += 1;
                    out_records += 1;
                }
                src_at += rec_len;
                r += 1;
            }
            if kept > 0 || (protected && keep(dim, cx, cz)) {
                if packed {
                    let ux = (cx + 1024) as u32;
                    let uz = (cz + 1024) as u32;
                    src[group_dst] = dim | ((ux as u8 & 0x3F) << 2);
                    src[group_dst + 1] = ((ux >> 6) as u8 & 0x1F) | ((uz as u8 & 0x07) << 5);
                    src[group_dst + 2] = (uz >> 3) as u8;
                    let n = kept | if protected { PROTECTED } else { 0 };
                    src[group_dst + 3..group_dst + 5].copy_from_slice(&n.to_le_bytes());
                } else {
                    src[group_dst] = dim;
                    src[group_dst + 1..group_dst + 3].copy_from_slice(&(cx as i16).to_le_bytes());
                    src[group_dst + 3..group_dst + 5].copy_from_slice(&(cz as i16).to_le_bytes());
                    let n = kept | if protected { PROTECTED } else { 0 };
                    src[group_dst + 5..group_dst + 7].copy_from_slice(&n.to_le_bytes());
                }
                out_chunks += 1;
            } else {
                dst = group_dst;
            }
            c += 1;
        }
        if src_at != total {
            return None;
        }
        if packed {
            src[2..4].copy_from_slice(&out_chunks.to_le_bytes());
        } else {
            src[0..2].copy_from_slice(&out_chunks.to_le_bytes());
        }
        Some(Pruned {
            len: dst,
            records: out_records,
        })
    }
}

/// Result of pruning a packed edit section in place.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub struct Pruned {
    /// New packed section length in bytes.
    pub len: usize,
    /// Kept edit records (protected-only chunk headers are not records).
    pub records: usize,
}

/// The most bytes the edits can take on the v27 packed card: every record a
/// five-byte world box, every chunk named once (`SAVE_CHUNKS`), the marker
/// and header-count words. A store of extended records can need more and is
/// then refused rather than truncated.
pub const CARD_MAX: usize = 4 + SAVE_CHUNKS * CHUNK_REC_V27 + CAP * SMALL_BOX_REC;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn last_write_wins_and_counts_once() {
        let mut e = Box::new(Edits::new());
        assert!(e.record(0, 5, 10, 7, 3));
        assert!(e.record(0, 5, 10, 7, 9));
        assert_eq!(e.len(), 1);
        assert_eq!(e.get(0, 5, 10, 7), Some(9));
        assert_eq!(e.get(1, 5, 10, 7), None);
        assert_eq!(e.get(0, 5, 11, 7), None);
    }

    #[test]
    fn the_reach_window_finds_what_a_full_scan_finds() {
        let mut e = Box::new(Edits::new());
        let mut seed = 0x1234_5678u32;
        let mut rnd = |n: i32| {
            seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            ((seed >> 8) % n as u32) as i32
        };
        let (mut hits, mut misses) = (0, 0);
        for round in 0..6 {
            e.clear();
            for _ in 0..700 {
                let (x, y, z) = (rnd(400) - 200, rnd(127), rnd(400) - 200);
                let dim = rnd(3) as u8;
                match rnd(4) {
                    // Runs of cells along a line in each direction, short and long.
                    0 => {
                        let (sx, sy, sz) = LINE_DIRS[rnd(10) as usize];
                        for t in 0..rnd(if round < 3 { 20 } else { 100 }) {
                            if (0..128).contains(&(y + sy * t)) {
                                e.record(dim, x + sx * t, y + sy * t, z + sz * t, 5);
                            }
                        }
                    }
                    1 if round > 0 => {
                        for t in 0..rnd(120) {
                            e.record(dim, x, y, z + t, 7);
                        }
                    }
                    2 if round > 1 => {
                        for t in 0..rnd(120) {
                            e.record(dim, x + t, y, z, 8);
                        }
                    }
                    _ => {
                        e.record(dim, x, y, z, rnd(3) as u8);
                    }
                }
            }
            for _ in 0..60_000 {
                // Half anywhere, half within a block of one of a record's cells.
                let (mut x, mut y, mut z) = (rnd(560) - 280, rnd(128), rnd(560) - 280);
                let mut dim = rnd(3) as u8;
                if rnd(2) == 0 {
                    let i = rnd(e.len() as i32) as usize;
                    let r = e.get_rec(i);
                    dim = (0..3).find(|&d| i < e.dim_end(d)).unwrap();
                    let t = rnd(128);
                    let mix = |a: i32, b: i32| a + (b - a).signum() * t.min((b - a).abs());
                    x = mix(r.x0, r.x1) + rnd(3) - 1;
                    y = mix(r.y0, r.y1);
                    z = mix(r.z0, r.z1) + rnd(3) - 1;
                }
                let full = (e.dim_start(dim)..e.dim_end(dim))
                    .find(|&i| contains(&e.get_rec(i), x, y, z));
                assert_eq!(e.find_box_idx(dim, x, y, z), full, "{x} {y} {z}");
                let near = e.find_around(dim, x, y, z);
                for c in 0..27 {
                    let (dx, dy, dz) = (c / 9 - 1, c / 3 % 3 - 1, c % 3 - 1);
                    assert_eq!(
                        at27(&near, dx, dy, dz),
                        e.find_box_idx(dim, x + dx, y + dy, z + dz),
                        "{x} {y} {z} {c}"
                    );
                }
                if full.is_some() {
                    hits += 1;
                } else {
                    misses += 1;
                }
            }
            for i in 0..e.len() {
                let r = e.get_rec(i);
                let dim = (0..3).find(|&d| i < e.dim_end(d)).unwrap();
                assert_eq!(e.find_box_idx(dim, r.x1, r.y1, r.z1), Some(i));
                assert!(e.overlaps_any(dim, &r));
                assert!(e.chunk_has_edits(dim, r.x1 >> 4, r.z1 >> 4));
            }
        }
        assert!(hits > 10_000 && misses > 10_000, "{hits} {misses}");
    }

    #[test]
    fn a_crater_stays_out_of_the_other_dimensions_edits() {
        let mut e = Box::new(Edits::new());
        assert!(e.record(0, 500, 5, 500, 3));
        assert!(e.record(1, -500, 9, 7, 4));
        let run = Run { x: 600, z: 600, y0: 10, y1: 12, dz: 3 };
        assert!(e.record_runs(0, &[run], 0));
        assert_eq!(e.get(0, 600, 11, 601), Some(0));
        assert_eq!(e.get(1, 600, 11, 601), None);
        assert_eq!(e.get(1, -500, 9, 7), Some(4));
        assert_eq!(e.get(0, -500, 9, 7), None);
    }

    #[test]
    fn a_crater_sees_a_diagonal_that_starts_in_a_chunk_past_it() {
        let mut e = Box::new(Edits::new());
        // Starts in chunk z 2 and runs back through chunk z 0.
        for t in 0..40 {
            assert!(e.record(0, t, 5, 40 - t, 3));
        }
        let run = Run { x: 35, z: 3, y0: 4, y1: 6, dz: 4 };
        let mut hit = [false];
        e.runs_overlap_flags(0, &[run], 0, &mut hit);
        assert_eq!(hit, [true]);
    }

    #[test]
    fn a_cell_between_two_ribbons_does_not_take_the_cell_beside_it() {
        let mut e = Box::new(Edits::new());
        // Two ribbons two cells thick with one step between them, half of it
        // the same block and half another.
        let ribbon = |x0: i32, y0: i32, n: i32| Rec { x0, y0, z0: 0, x1: x0 + n, y1: y0 + n, z1: 0, blk: 1, kind: 2 };
        e.insert_sorted(0, &ribbon(0, 5, 9));
        e.insert_sorted(0, &ribbon(11, 16, 9));
        let (x, y, z) = (10, 15, 0);
        assert!(e.record_plain(0, x, y, z, 1));
        assert!(e.record_plain(0, x, y, z + 1, 9));
        let at = e.lower_bound_rec(0, &ribbon(0, 5, 9));
        e.merge_at(0, at);
        let mut n = 0;
        e.for_each(|_, _, _, _, _| n += 1);
        assert_eq!(n, 42);
        assert_eq!(e.get(0, x, y, z + 1), Some(9));
    }

    #[test]
    fn negative_coordinates_split_into_the_right_chunk() {
        let mut e = Box::new(Edits::new());
        e.record(0, -1, 0, -1, 4);
        e.record(0, -17, 3, 16, 5);
        let mut seen = Vec::new();
        e.for_chunk(0, -1, -1, |x, y, z, b| seen.push((x, y, z, b)));
        assert_eq!(seen, vec![(15, 0, 15, 4)]);
        let mut seen = Vec::new();
        e.for_chunk(0, -2, 1, |x, y, z, b| seen.push((x, y, z, b)));
        assert_eq!(seen, vec![(15, 3, 0, 5)]);
    }

    #[test]
    fn replay_reads_only_its_chunk() {
        let mut e = Box::new(Edits::new());
        for i in 0..100 {
            e.record(0, i, 5, 0, 7);
        }
        let mut n = 0;
        e.for_chunk(0, 0, 0, |_, _, _, _| n += 1);
        assert_eq!(n, 16);
        let mut n = 0;
        e.for_chunk(0, 6, 0, |_, _, _, _| n += 1);
        assert_eq!(n, 4);
    }

    #[test]
    fn a_wall_is_one_record_and_expands_back_to_its_cells() {
        let mut e = Box::new(Edits::new());
        for z in 0..16 {
            for x in 0..16 {
                assert!(e.record(0, x, 10, z, 5));
            }
        }
        assert_eq!(e.len(), 1);
        assert_eq!(e.get(0, 7, 10, 11), Some(5));
        let mut seen = 0;
        e.for_chunk(0, 0, 0, |_, _, _, _| seen += 1);
        assert_eq!(seen, 256);
        let mut buf = vec![0u8; CARD_MAX];
        let n = e.write_packed(&mut buf);
        assert_eq!(Edits::validate_packed(&buf[..n]), Some(n));
        let mut back = Box::new(Edits::new());
        assert_eq!(back.read_packed(&buf[..n], |b| b), Some(n));
        assert_eq!(back.len(), 1);
        assert_eq!(back.get(0, 15, 10, 15), Some(5));
    }

    #[test]
    fn growing_an_l_shape_does_not_fill_the_missing_corner() {
        let mut e = Box::new(Edits::new());
        assert!(e.record(0, 0, 10, 0, 5));
        assert!(e.record(0, 1, 10, 0, 5));
        assert!(e.record(0, 0, 10, 1, 5));
        assert_eq!(e.get(0, 0, 10, 0), Some(5));
        assert_eq!(e.get(0, 1, 10, 0), Some(5));
        assert_eq!(e.get(0, 0, 10, 1), Some(5));
        assert_eq!(e.get(0, 1, 10, 1), None);
        let mut cells = 0;
        e.for_chunk(0, 0, 0, |_, _, _, _| cells += 1);
        assert_eq!(cells, 3);
    }

    #[test]
    fn overwriting_a_cell_inside_a_box_splits_and_keeps_the_rest() {
        let mut e = Box::new(Edits::new());
        for z in 0..4 {
            for x in 0..4 {
                assert!(e.record(0, x, 10, z, 5));
            }
        }
        assert_eq!(e.len(), 1);
        assert!(e.record(0, 2, 10, 1, 9));
        assert_eq!(e.get(0, 2, 10, 1), Some(9));
        assert_eq!(e.get(0, 0, 10, 0), Some(5));
        assert_eq!(e.get(0, 3, 10, 3), Some(5));
        let mut count = 0;
        e.for_chunk(0, 0, 0, |_, _, _, _| count += 1);
        assert_eq!(count, 16);
    }

    #[test]
    #[ignore = "65k-record debug fill; run with `cargo test -- --ignored`"]
    fn it_holds_far_more_than_the_old_log_and_says_when_full() {
        let mut e = Box::new(Edits::new());
        // Ascending in the store's sort key (home chunk, x0, z0, y0) so every
        // insert appends; a scattered order would turn this into an O(n^2)
        // memmove at 65k records.
        for i in 0..CAP as i32 {
            let u = i % 4096;
            let x = (i / 4096) * 16 + u / 256;
            let z = (u / 16) % 16;
            let y = 20 + u % 30;
            assert!(e.record(0, x, y, z, 1 + (i % 100) as u8), "edit {i}");
        }
        assert_eq!(e.len(), CAP);
        assert!(!e.record(0, 1000, 5, 1000, 1), "a new position needs room");
        assert!(e.record(0, 0, 20, 0, 77));
        assert_eq!(e.get(0, 0, 20, 0), Some(77));
    }

    #[test]
    fn totals_match_between_the_chains_and_the_walk() {
        let mut e = Box::new(Edits::new());
        for i in 0..3000i32 {
            e.record(
                (i % 3) as u8,
                i * 7 % 120 - 60,
                i % 64,
                i * 13 % 120 - 60,
                (i % 120) as u8,
            );
        }
        let mut by_chunk = 0usize;
        e.for_each_chunk(|_, _, _, n| by_chunk += n, |_, _| {});
        let mut by_edit = 0usize;
        e.for_each(|_, _, _, _, _| by_edit += 1);
        assert_eq!(by_chunk, e.len());
        assert!(by_edit >= e.len());
        assert!(
            e.card_bytes() < by_edit * 8,
            "{} bytes for {} cells",
            e.card_bytes(),
            by_edit
        );
    }

    #[test]
    fn the_card_layout_round_trips_and_rejects_damage() {
        let mut e = Box::new(Edits::new());
        for i in 0..2500i32 {
            e.record(
                (i % 3) as u8,
                i * 5 % 400 - 200,
                i % 64,
                i * 11 % 400 - 200,
                (i % 200) as u8 + 1,
            );
        }
        let mut buf = vec![0u8; CARD_MAX];
        let n = e.write_card(&mut buf);
        assert_eq!(n, e.card_bytes());
        let mut back = Box::new(Edits::new());
        assert_eq!(back.read_card(&buf[..n], |b| b), Some(n));
        assert_eq!(back.len(), e.len());
        e.for_each(|d, x, y, z, b| assert_eq!(back.get(d, x, y, z), Some(b)));
        assert_eq!(Edits::validate_card(&buf[..n]), Some(n));
        assert_eq!(Edits::validate_card(&buf[..n - 1]), None);
        let mut again = Box::new(Edits::new());
        assert_eq!(again.read_card(&buf[..n - 1], |b| b), None);
        let mut bad = buf[..n].to_vec();
        bad[2 + 5] = 255;
        bad[2 + 6] = 255;
        assert_eq!(Box::new(Edits::new()).read_card(&bad, |b| b), None);
        assert_eq!(Edits::validate_card(&bad), None);
    }

    #[test]
    fn packed_edits_round_trip_and_shrink_runs() {
        let mut e = Box::new(Edits::new());
        for i in (0..1024i32).rev() {
            e.record(0, i % 32 - 16, 10, i / 32, 3);
        }
        // Stay under SAVE_CHUNKS: on the mega-edits branch the RAM store can
        // name far more chunks than the packed card layout still holds.
        for i in 0..500i32 {
            e.record(1, i * 7 % 200 - 100, i % 64, i * 13 % 200 - 100, (i % 250) as u8);
        }
        assert!(e.card_representable(), "{} headers", e.header_count());
        let mut buf = vec![0u8; CARD_MAX];
        let n = e.write_packed(&mut buf);
        assert!(
            n <= 4 + e.chunks() * CHUNK_REC_V27 + e.len() * SMALL_BOX_REC,
            "{n} bytes"
        );
        assert!(n < e.card_bytes(), "{n} vs {}", e.card_bytes());
        assert_eq!(n, e.packed_bytes());
        assert_eq!(Edits::validate_packed(&buf[..n]), Some(n));
        assert_eq!(Edits::validate_packed(&buf[..n - 1]), None);
        let mut back = Box::new(Edits::new());
        assert_eq!(back.read_packed(&buf[..n], |b| b), Some(n));
        assert_eq!(back.len(), e.len());
        e.for_each(|d, x, y, z, b| assert_eq!(back.get(d, x, y, z), Some(b)));
    }

    #[test]
    fn packed_cap_of_world_boxes_fills_the_card_budget() {
        // CARD_MAX is exactly the worst admitted store: the marker and count
        // words, every chunk header, and CAP five-byte world boxes.
        assert_eq!(
            4 + SAVE_CHUNKS * CHUNK_REC_V27 + CAP * SMALL_BOX_REC,
            CARD_MAX
        );
        let mut e = Box::new(Edits::new());
        let mut made = 0usize;
        let mut c = 0usize;
        while made < CAP {
            // 1,280 home chunks: 16 boxes in the first 800 and 15 in the rest.
            let per = if c < 800 { 16 } else { 15 };
            let cx = (c / 40) as i32;
            let cz = (c % 40) as i32;
            let base = (c as u32) * 53;
            let mut k = 0usize;
            while k < per && made < CAP {
                // Every box crosses its chunk's east border by one column, so
                // it needs the world-coordinate form (five bytes here). A
                // distinct block per row keeps neighbours from merging.
                let x0 = cx * 16 + 15;
                let z0 = cz * 16 + k as i32;
                let b = ((base + k as u32 * 7) & 0x7f) as u8;
                assert!(e.record_box(0, x0, 0, z0, x0 + 1, 0, z0, b), "box {made}");
                made += 1;
                k += 1;
            }
            c += 1;
        }
        assert_eq!(e.len(), CAP);
        assert_eq!(e.header_count(), SAVE_CHUNKS);
        assert!(e.card_representable());
        assert_eq!(e.packed_bytes(), CARD_MAX);
        let mut buf = vec![0u8; CARD_MAX];
        let n = e.write_packed(&mut buf);
        assert_eq!(n, CARD_MAX);
        assert_eq!(Edits::validate_packed(&buf[..n]), Some(n));
    }

    #[test]
    fn packed_bytes_matches_the_writer_for_every_record_form() {
        let mut e = Box::new(Edits::new());
        // A single cell (3 B), an x-run (4 B), a box inside one chunk (5 B),
        // a small world box (5 B), an extended 8-byte world box and an
        // extended line (7 B), all in dim 0.
        assert!(e.record(0, 1, 1, 1, 1));
        for x in 3..7 {
            assert!(e.record(0, x, 2, 2, 2));
        }
        assert!(e.record_box(0, 9, 3, 9, 11, 5, 11, 3));
        assert!(e.record_box(0, 20, 6, 20, 40, 8, 24, 4));
        assert!(e.record_box(0, 20, 70, 20, 40, 72, 24, 6));
        // A diagonal line is a kind record and always 7 B.
        for i in 0..5 {
            assert!(e.record(1, 2 + i, 10 + i, 20 + i, 5));
        }
        assert_eq!(e.len(), 6);
        let expected = 4
            + e.header_count() * CHUNK_REC_V27
            + EDIT_REC
            + RUN_REC
            + BOX_REC
            + SMALL_BOX_REC
            + EXT_BOX_REC_V28
            + EXT_REC;
        assert_eq!(e.packed_bytes(), expected);
        let mut buf = vec![0u8; CARD_MAX];
        let n = e.write_packed(&mut buf);
        assert_eq!(n, expected);
        assert_eq!(Edits::validate_packed(&buf[..n]), Some(n));
        let mut back = Box::new(Edits::new());
        assert_eq!(back.read_packed(&buf[..n], |b| b), Some(n));
        assert_eq!(back.len(), e.len());
        e.for_each(|d, x, y, z, b| assert_eq!(back.get(d, x, y, z), Some(b)));
    }

    #[test]
    fn packed_shape_kinds_round_trip_at_bit_edges() {
        let mut e = Box::new(Edits::new());
        for &i in &[0usize, 1, 6, 7, 8, 9, 15, 16, 17, CAP / 2, CAP - 2, CAP - 1] {
            for v in 0u8..=16 {
                e.set_shape(i, v);
                assert_eq!(e.shape(i), v, "record {i} kind {v}");
            }
            e.set_shape(i, 0);
            assert_eq!(e.shape(i), 0);
        }
    }

    #[test]
    fn packed_shape_shift_moves_every_kind() {
        let mut e = Box::new(Edits::new());
        let n = 300usize;
        for i in 0..n {
            e.set_shape(i, (i % 17) as u8);
        }
        // Insert at 3: records 3.. move up one. Slot 3 is left stale for the
        // caller's put_rec, exactly as insert_sorted leaves it.
        e.move_shapes(3, n, 4);
        for i in 0..3 {
            assert_eq!(e.shape(i), (i % 17) as u8, "below insert at {i}");
        }
        for i in 4..=n {
            assert_eq!(e.shape(i), ((i - 1) % 17) as u8, "above insert at {i}");
        }
        // Remove at 7: records 8.. move down one.
        e.move_shapes(8, n + 1, 7);
        for i in 8..n {
            assert_eq!(e.shape(i), (i % 17) as u8, "above remove at {i}");
        }
        for i in 4..7 {
            assert_eq!(e.shape(i), ((i - 1) % 17) as u8, "below remove at {i}");
        }
    }

    #[test]
    #[ignore = "65k-record debug fill; run with `cargo test -- --ignored`"]
    fn a_full_store_fills_all_of_cap() {
        // CAP cells over 16 chunks, inserted in the store's sort order
        // (home chunk, x0, z0, y0) so every append is O(1). Distinct colours
        // stop neighbours merging, so every cell is its own record.
        let mut e = Box::new(Edits::new());
        for i in 0..CAP {
            let u = i % 4096;
            let x = ((i / 4096) * 16 + u / 256) as i32;
            let z = ((u / 16) % 16) as i32;
            let y = (u % 16) as i32;
            let b = ((x + 16 * y + 32 * z) % 255 + 1) as u8;
            assert!(e.record(0, x, y, z, b));
        }
        assert_eq!(e.len(), CAP);
        assert!(!e.record(0, 1, 40, 1, 1), "store is full");
    }

    #[test]
    fn a_held_back_store_fills_early_and_fits_a_block() {
        let mut e = Box::new(Edits::new());
        e.held_back = CAP - 2000;
        for i in 0..2000i32 {
            assert!(e.record(1, (i % 256) * 16, i / 256, 0, (i / 256 + 1) as u8));
        }
        assert_eq!(e.len(), 2000);
        assert!(!e.record(1, 1, 60, 1, 1));
        assert!(e.record(1, 0, 0, 0, 2), "a cell already held still changes");
        assert!(12 + e.card_bytes() + 256 <= 8192, "{}", e.card_bytes());
    }

    #[test]
    fn world_coordinates_round_trip_through_for_each() {
        let mut e = Box::new(Edits::new());
        e.record(2, -33, 63, 47, 200);
        let mut got = Vec::new();
        e.for_each(|d, x, y, z, b| got.push((d, x, y, z, b)));
        assert_eq!(got, vec![(2, -33, 63, 47, 200)]);
    }

    #[test]
    fn clearing_a_chunk_frees_only_its_edits() {
        let mut e = Box::new(Edits::new());
        e.record(0, 2, 10, 2, 1);
        e.record(0, 5, 10, 5, 2);
        e.record(0, 20, 10, 20, 3);
        e.record(0, 21, 10, 21, 4);
        assert_eq!(e.count_chunk(0, 0, 0), 2);
        assert_eq!(e.clear_chunk(0, 0, 0), 2);
        assert_eq!(e.count_chunk(0, 0, 0), 0);
        assert_eq!(e.get(0, 2, 10, 2), None);
        assert_eq!(e.get(0, 20, 10, 20), Some(3));
        assert_eq!(e.get(0, 21, 10, 21), Some(4));
        assert_eq!(e.len(), 2);
        assert!(e.record(0, 1, 1, 1, 9));
        assert_eq!(e.get(0, 1, 1, 1), Some(9));
    }

    #[test]
    fn inserting_an_earlier_cell_shifts_later_chunks() {
        let mut e = Box::new(Edits::new());
        e.record(0, 4, 10, 4, 1);
        e.record(0, 20, 10, 4, 2);
        e.record(0, 1, 10, 1, 3);
        assert_eq!(e.get(0, 4, 10, 4), Some(1));
        assert_eq!(e.get(0, 20, 10, 4), Some(2));
        assert_eq!(e.get(0, 1, 10, 1), Some(3));
        let mut a = Vec::new();
        e.for_chunk(0, 0, 0, |x, y, z, b| a.push((x, y, z, b)));
        assert_eq!(a, vec![(1, 10, 1, 3), (4, 10, 4, 1)]);
        let mut b = Vec::new();
        e.for_chunk(0, 1, 0, |x, y, z, blk| b.push((x, y, z, blk)));
        // Asking for some blocks gives the cells of those and no others.
        for cx in 0..2 {
            let all = if cx == 0 { &a } else { &b };
            for blk in all.iter().map(|c| c.3).chain([255]) {
                let mut some = Vec::new();
                e.for_chunk_of(0, cx, 0, |b| b == blk, |x, y, z, b| some.push((x, y, z, b)));
                assert!(some.iter().eq(all.iter().filter(|c| c.3 == blk)));
            }
        }
        assert_eq!(b, vec![(4, 10, 4, 2)]);
        let mut buf = vec![0u8; CARD_MAX];
        let n = e.write_packed(&mut buf);
        let mut back = Box::new(Edits::new());
        assert_eq!(back.read_packed(&buf[..n], |b| b), Some(n));
        e.for_each(|d, x, y, z, blk| assert_eq!(back.get(d, x, y, z), Some(blk)));
    }

    #[test]
    fn protected_chunks_round_trip() {
        let mut e = Box::new(Edits::new());
        e.record(0, 4, 10, 4, 3);
        e.record(0, 5, 10, 5, 7);
        e.record(0, 20, 10, 20, 6);
        assert!(e.set_protected(0, 0, 0, true));
        assert!(e.is_protected(0, 0, 0));
        assert!(!e.is_protected(0, 1, 1));
        let mut buf = vec![0u8; CARD_MAX];
        let n = e.write_packed(&mut buf);
        assert_eq!(Edits::validate_packed(&buf[..n]), Some(n));
        let mut back = Box::new(Edits::new());
        assert_eq!(back.read_packed(&buf[..n], |b| b), Some(n));
        assert!(back.is_protected(0, 0, 0));
        assert!(!back.is_protected(0, 1, 1));
        assert_eq!(back.get(0, 20, 10, 20), Some(6));
        assert_eq!(back.clear_chunk(0, 1, 1), 1);
        assert_eq!(back.chunks(), 1);
        assert!(back.set_protected(0, 0, 0, false));
        assert!(!back.is_protected(0, 0, 0));
        assert!(back.record(0, 4, 10, 4, 9));
        assert_eq!(back.get(0, 4, 10, 4), Some(9));
    }

    #[test]
    fn syncing_a_chunk_drops_base_matches_and_keeps_chunk_links() {
        let mut e = Box::new(Edits::new());
        e.record(0, 4, 10, 4, 3);
        e.record(0, 5, 10, 4, 7);
        e.record(0, 20, 10, 4, 6);
        let idx: u16 = (10 << 8) | (4 << 4) | 4;
        let dropped = e.sync_chunk(0, 0, 0, |cell, b| {
            let base = if cell == idx { 3 } else { 2 };
            b != base
        });
        assert_eq!(dropped, 1);
        assert_eq!(e.get(0, 4, 10, 4), None);
        assert_eq!(e.get(0, 5, 10, 4), Some(7));
        assert_eq!(e.get(0, 20, 10, 4), Some(6));
        let dropped = e.sync_chunk(0, 1, 0, |_, _| false);
        assert_eq!(dropped, 1);
        assert_eq!(e.chunks(), 1);
        assert_eq!(e.len(), 1);
        assert_eq!(e.get(0, 5, 10, 4), Some(7));
        assert!(e.record(0, 1, 1, 1, 9));
        assert_eq!(e.get(0, 1, 1, 1), Some(9));
        assert_eq!(e.get(0, 5, 10, 4), Some(7));
    }

    #[test]
    fn syncing_splits_out_matching_cells_and_frees_a_whole_matching_box() {
        let mut e = Box::new(Edits::new());
        for y in 0..4 {
            for z in 0..4 {
                for x in 0..4 {
                    assert!(e.record(0, x, y + 10, z, 5));
                }
            }
        }
        assert_eq!(e.len(), 1);
        // One cell matches the terrain: split it out, leaving the rest boxed.
        let cell = encode(1, 11, 2);
        assert_eq!(e.sync_chunk(0, 0, 0, |c, _| c != cell), 1);
        assert_eq!(e.get(0, 1, 11, 2), None);
        let mut cells = 0;
        e.for_chunk(0, 0, 0, |_, _, _, b| {
            assert_eq!(b, 5);
            cells += 1;
        });
        assert_eq!(cells, 63);
        // Every remaining cell matches: the whole chunk is freed.
        assert_eq!(e.sync_chunk(0, 0, 0, |_, _| false), 63);
        assert_eq!(e.len(), 0);
        assert_eq!(e.chunks(), 0);
    }

    #[test]
    fn a_line_across_five_chunks_is_one_record() {
        let mut e = Box::new(Edits::new());
        for x in 0..80 {
            assert!(e.record(0, x, 10, 0, 5));
        }
        assert_eq!(e.len(), 1);
        assert_eq!(e.get(0, 0, 10, 0), Some(5));
        assert_eq!(e.get(0, 79, 10, 0), Some(5));
        let mut per_chunk = [0usize; 5];
        for c in 0..5 {
            e.for_chunk(0, c, 0, |_, _, _, b| {
                assert_eq!(b, 5);
                per_chunk[c as usize] += 1;
            });
            assert_eq!(e.count_chunk(0, c, 0), 1);
        }
        assert_eq!(per_chunk, [16, 16, 16, 16, 16]);
        let mut buf = vec![0u8; CARD_MAX];
        let n = e.write_packed(&mut buf);
        assert_eq!(n, 4 + CHUNK_REC_V27 + EXT_BOX_REC_V28);
        assert_eq!(Edits::validate_packed(&buf[..n]), Some(n));
        let mut back = Box::new(Edits::new());
        assert_eq!(back.read_packed(&buf[..n], |b| b), Some(n));
        assert_eq!(back.len(), 1);
        assert_eq!(back.get(0, 79, 10, 0), Some(5));
    }

    #[test]
    fn a_box_spans_at_most_128_blocks_per_axis() {
        let mut e = Box::new(Edits::new());
        for x in 0..129 {
            assert!(e.record(0, x, 4, 0, 7));
        }
        assert_eq!(e.len(), 2);
        assert_eq!(e.get(0, 127, 4, 0), Some(7));
        assert_eq!(e.get(0, 128, 4, 0), Some(7));
    }

    #[test]
    fn world_boxes_clear_and_sync_clip_only_their_chunk() {
        let mut e = Box::new(Edits::new());
        for x in 0..64 {
            assert!(e.record(0, x, 20, 0, 9));
        }
        assert_eq!(e.len(), 1);
        // Clear chunk 1 (x 16..31): the line becomes left and right pieces.
        assert_eq!(e.clear_chunk(0, 1, 0), 16);
        assert_eq!(e.len(), 2);
        assert_eq!(e.get(0, 15, 20, 0), Some(9));
        assert_eq!(e.get(0, 16, 20, 0), None);
        assert_eq!(e.get(0, 31, 20, 0), None);
        assert_eq!(e.get(0, 32, 20, 0), Some(9));
        // Sync chunk 2 (x 32..47): drop only the cells matching terrain.
        let idx = encode(0, 20, 0);
        let dropped = e.sync_chunk(0, 2, 0, |cell, _| cell != idx);
        assert_eq!(dropped, 1);
        assert_eq!(e.get(0, 32, 20, 0), None);
        assert_eq!(e.get(0, 33, 20, 0), Some(9));
        // Sync all of chunk 3 (x 48..63): the whole right piece goes.
        assert_eq!(e.sync_chunk(0, 3, 0, |_, _| false), 16);
        assert_eq!(e.count_chunk(0, 3, 0), 0);
        assert_eq!(e.get(0, 47, 20, 0), Some(9));
    }

    #[test]
    fn a_cross_chunk_box_round_trips_and_splits_in_the_middle() {
        let mut e = Box::new(Edits::new());
        for z in 0..40 {
            for x in 0..40 {
                assert!(e.record(0, x, 12, z, 3));
            }
        }
        assert_eq!(e.len(), 1);
        assert!(e.record(0, 20, 12, 20, 8));
        assert_eq!(e.get(0, 20, 12, 20), Some(8));
        assert_eq!(e.get(0, 0, 12, 0), Some(3));
        assert_eq!(e.get(0, 39, 12, 39), Some(3));
        let mut buf = vec![0u8; CARD_MAX];
        let n = e.write_packed(&mut buf);
        assert_eq!(Edits::validate_packed(&buf[..n]), Some(n));
        let mut back = Box::new(Edits::new());
        assert_eq!(back.read_packed(&buf[..n], |b| b), Some(n));
        e.for_each(|d, x, y, z, b| assert_eq!(back.get(d, x, y, z), Some(b)));
        // The whole floor minus one cell is still not more than 6 pieces.
        assert!(back.len() <= 7);
    }

    #[test]
    fn old_packed_local_boxes_still_load() {
        // v21 bytes: one chunk (dim 0, cx 0, cz 0), one local box 0..2 x 5..5 x 0..2.
        let mut bytes = vec![0u8; 2 + CHUNK_REC + BOX_REC];
        bytes[0] = 1;
        bytes[2] = 0; // dim
        bytes[7] = 1; // records
        let lo = encode(0, 5, 0);
        let hi = encode(2, 5, 2);
        let at = 2 + CHUNK_REC;
        bytes[at..at + 2].copy_from_slice(&(lo | BOX).to_le_bytes());
        bytes[at + 2] = 4;
        bytes[at + 3..at + 5].copy_from_slice(&hi.to_le_bytes());
        assert_eq!(Edits::validate_packed(&bytes), Some(bytes.len()));
        let mut e = Box::new(Edits::new());
        assert_eq!(e.read_packed(&bytes, |b| b), Some(bytes.len()));
        assert_eq!(e.len(), 1);
        assert_eq!(e.get(0, 2, 5, 2), Some(4));
    }

    #[test]
    fn a_v21_chunk_local_floor_merges_into_one_world_box_on_load() {
        // Four 16x16 local boxes covering a 32x32 floor in a 2x2 chunk square.
        let mut bytes = vec![0u8; 2 + 4 * CHUNK_REC + 4 * BOX_REC];
        bytes[0] = 4;
        let lo = encode(0, 10, 0);
        let hi = encode(15, 10, 15);
        let mut at = 2;
        for c in 0..4i32 {
            let cx = c & 1;
            let cz = c >> 1;
            bytes[at] = 0;
            bytes[at + 1..at + 3].copy_from_slice(&(cx as i16).to_le_bytes());
            bytes[at + 3..at + 5].copy_from_slice(&(cz as i16).to_le_bytes());
            bytes[at + 5..at + 7].copy_from_slice(&1u16.to_le_bytes());
            at += CHUNK_REC;
            bytes[at..at + 2].copy_from_slice(&(lo | BOX).to_le_bytes());
            bytes[at + 2] = 5;
            bytes[at + 3..at + 5].copy_from_slice(&hi.to_le_bytes());
            at += BOX_REC;
        }
        assert_eq!(Edits::validate_packed(&bytes), Some(bytes.len()));
        let mut e = Box::new(Edits::new());
        assert_eq!(e.read_packed(&bytes, |b| b), Some(bytes.len()));
        assert_eq!(e.len(), 1);
        assert_eq!(e.chunks(), 1);
        assert_eq!(e.get(0, 31, 10, 31), Some(5));
        let mut out = vec![0u8; CARD_MAX];
        let n = e.write_packed(&mut out);
        assert_eq!(n, 4 + CHUNK_REC_V27 + SMALL_BOX_REC);
        assert!(n < bytes.len());
    }

    #[test]
    fn random_ops_match_a_flat_cell_map() {
        use std::collections::HashMap;
        let mut e = Box::new(Edits::new());
        let mut map: HashMap<(u8, i32, i32, i32), u8> = HashMap::new();
        let mut seed = 0x1234_5678u32;
        let mut next = || {
            seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
            seed
        };
        for _ in 0..3000 {
            let dim = (next() % 2) as u8;
            let x = (next() % 48) as i32 - 16;
            let z = (next() % 48) as i32 - 16;
            let y = (next() % 24) as i32 + 4;
            let b = (next() % 6) as u8 + 1;
            match next() % 10 {
                0 => {
                    let cx = x >> 4;
                    let cz = z >> 4;
                    let removed = e.clear_chunk(dim, cx, cz);
                    let mut expect = 0usize;
                    map.retain(|&(d, mx, my, mz), _| {
                        let keep = !(d == dim && (mx >> 4) == cx && (mz >> 4) == cz);
                        if !keep {
                            let _ = my;
                            expect += 1;
                        }
                        keep
                    });
                    assert_eq!(removed, expect);
                }
                1 => {
                    let cx = x >> 4;
                    let cz = z >> 4;
                    // Terrain base is 1 everywhere: sync drops block-1 cells in
                    // this chunk only.
                    let dropped = e.sync_chunk(dim, cx, cz, |_, b| b != 1);
                    let mut expect = 0usize;
                    map.retain(|&(d, mx, _my, mz), &mut b| {
                        let hit = d == dim && (mx >> 4) == cx && (mz >> 4) == cz && b == 1;
                        if hit {
                            expect += 1;
                        }
                        !hit
                    });
                    assert_eq!(dropped, expect);
                }
                _ => {
                    let ok = e.record(dim, x, y, z, b);
                    if ok {
                        map.insert((dim, x, y, z), b);
                    }
                }
            }
        }
        for (&(d, x, y, z), &b) in &map {
            assert_eq!(e.get(d, x, y, z), Some(b), "at {d} {x} {y} {z}");
        }
        let mut seen = 0usize;
        e.for_each(|d, x, y, z, b| {
            assert_eq!(map.get(&(d, x, y, z)), Some(&b), "extra at {d} {x} {y} {z}");
            seen += 1;
        });
        assert_eq!(seen, map.len());
        let mut buf = vec![0u8; CARD_MAX];
        let n = e.write_packed(&mut buf);
        assert_eq!(Edits::validate_packed(&buf[..n]), Some(n));
        let mut back = Box::new(Edits::new());
        assert_eq!(back.read_packed(&buf[..n], |b| b), Some(n));
        for (&(d, x, y, z), &b) in &map {
            assert_eq!(back.get(d, x, y, z), Some(b));
        }
    }

    #[test]
    fn diagonal_lines_are_one_record_in_all_orientations() {
        // Horizontal diagonal (x+, z+).
        let mut e = Box::new(Edits::new());
        for i in 0..10 {
            assert!(e.record(0, i, 5, i, 3));
        }
        assert_eq!(e.len(), 1);
        for i in 0..10 {
            assert_eq!(e.get(0, i, 5, i), Some(3));
        }
        assert_eq!(e.get(0, 10, 5, 10), None);
        let rec = e.get_rec(e.dim_start(0));
        assert!(rec.kind != 0 && volume(&rec) == 10);

        // Horizontal diagonal with opposite z slope, placed in reverse.
        let mut e = Box::new(Edits::new());
        for i in (0..9).rev() {
            assert!(e.record(0, i, 7, 12 - i, 4));
        }
        assert_eq!(e.len(), 1);
        for i in 0..9 {
            assert_eq!(e.get(0, i, 7, 12 - i), Some(4));
        }
        assert!(e.get_rec(0).kind != 0);

        // 3D diagonal (x+, y+, z-).
        let mut e = Box::new(Edits::new());
        for i in 0..12 {
            assert!(e.record(1, -3 + i, 1 + i, 8 - i, 9));
        }
        assert_eq!(e.len(), 1);
        for i in 0..12 {
            assert_eq!(e.get(1, -3 + i, 1 + i, 8 - i), Some(9));
        }

        // Vertical-plane diagonal (z+, y-) at fixed x.
        let mut e = Box::new(Edits::new());
        for i in 0..8 {
            assert!(e.record(2, 4, 20 - i, -6 + i, 6));
        }
        assert_eq!(e.len(), 1);
        for i in 0..8 {
            assert_eq!(e.get(2, 4, 20 - i, -6 + i), Some(6));
        }

        // Axis-aligned runs are still boxes, not lines.
        let mut e = Box::new(Edits::new());
        for i in 0..8 {
            assert!(e.record(0, i, 5, 5, 2));
        }
        assert_eq!(e.len(), 1);
        assert_eq!(e.get_rec(0).kind, 0);
    }

    #[test]
    fn overwriting_a_line_splits_or_trims_it() {
        let mut e = Box::new(Edits::new());
        for i in 0..9 {
            assert!(e.record(0, i, 10, i, 3));
        }
        assert_eq!(e.len(), 1);
        // Overwrite a middle cell: two line segments plus the new box.
        assert!(e.record(0, 4, 10, 4, 8));
        assert_eq!(e.len(), 3);
        for i in 0..9 {
            assert_eq!(e.get(0, i, 10, i), Some(if i == 4 { 8 } else { 3 }));
        }
        // Restore the middle cell: collapses back to one line.
        assert!(e.record(0, 4, 10, 4, 3));
        assert_eq!(e.len(), 1);
        assert!(e.get_rec(0).kind != 0);
        // Same block is a no-op; overwriting the endpoint trims one piece.
        assert!(e.record(0, 0, 10, 0, 3));
        assert_eq!(e.len(), 1);
        assert!(e.record(0, 0, 10, 0, 5));
        assert_eq!(e.len(), 2);
        assert_eq!(e.get(0, 0, 10, 0), Some(5));
        assert_eq!(e.get(0, 1, 10, 1), Some(3));
    }

    #[test]
    fn chunk_clear_and_sync_clip_diagonal_lines() {
        let mut e = Box::new(Edits::new());
        // A 20-cell diagonal through chunks (-1,-1), (0,0), (1,1).
        for i in -2..18 {
            assert!(e.record(0, i, 9, i, 3));
        }
        assert_eq!(e.len(), 1);
        let removed = e.clear_chunk(0, 0, 0);
        assert_eq!(removed, 16);
        assert!(e.len() <= 2);
        for i in -2..18 {
            let want = if (0..16).contains(&i) { None } else { Some(3) };
            assert_eq!(e.get(0, i, 9, i), want, "cell {i}");
        }
        // Sync drops block-3 cells from chunk (1,1), leaving the (-1,-1) side.
        let mut e2 = Box::new(Edits::new());
        for i in -2..18 {
            assert!(e2.record(0, i, 9, i, 3));
        }
        let dropped = e2.sync_chunk(0, 1, 1, |_, _| false);
        assert_eq!(dropped, 2);
        for i in -2..18 {
            let want = if (16..18).contains(&i) { None } else { Some(3) };
            assert_eq!(e2.get(0, i, 9, i), want, "cell {i}");
        }
    }

    #[test]
    fn parallel_diagonal_lines_merge_into_one_ribbon() {
        let mut e = Box::new(Edits::new());
        for y in 10..13 {
            for i in 0..16 {
                assert!(e.record(0, i, y, i, 3));
            }
        }
        assert_eq!(e.len(), 1, "three parallel lines should be one ribbon");
        let r = e.get_rec(0);
        assert_eq!(r.kind, 3);
        assert_eq!(volume(&r), 48);
        let mut n = 0usize;
        e.for_each(|d, x, y, z, b| {
            assert_eq!((d, b), (0, 3));
            assert_eq!((x, z), (x, x));
            assert!((10..13).contains(&y));
            n += 1;
        });
        assert_eq!(n, 48);
        assert_eq!(e.get(0, 5, 12, 5), Some(3));
        assert_eq!(e.get(0, 5, 13, 5), None);
        let mut buf = vec![0u8; CARD_MAX];
        let len = e.write_packed(&mut buf);
        assert_eq!(len, 4 + CHUNK_REC_V27 + EXT_REC);
        let at = 4 + CHUNK_REC_V27;
        assert_eq!(buf[at + 2], EXT_MARK);
        let v = buf[at + 3] as u32
            | ((buf[at + 4] as u32) << 8)
            | ((buf[at + 5] as u32) << 16)
            | ((buf[at + 6] as u32) << 24);
        assert_eq!(v >> 28, RIBBON_MARK);
        assert_eq!((v >> 19) & 0xF, 2);
        assert_eq!(Edits::validate_packed(&buf[..len]), Some(len));
        let mut back = Box::new(Edits::new());
        assert_eq!(back.read_packed_direct(&buf[..len], |b| b), Some(len));
        assert_eq!(back.len(), 1);
        assert_eq!(back.get_rec(0).kind, 3);
        assert_eq!(back.get_rec(0).kind, r.kind);
        let mut cells = 0usize;
        back.for_each(|_, _, _, _, _| cells += 1);
        assert_eq!(cells, 48);
    }

    #[test]
    fn overwriting_and_clearing_clip_ribbons_without_losing_cells() {
        let mut e = Box::new(Edits::new());
        for y in 20..22 {
            for i in -20..21 {
                assert!(e.record(0, i, y, i, 5));
            }
        }
        assert_eq!(e.len(), 1);
        assert_eq!(e.get_rec(0).kind, 2);
        let before = e.cell_count();
        assert_eq!(before, 82);
        // Overwrite an interior cell: bounded pieces, exact remaining map.
        assert!(e.record(0, 0, 21, 0, 4));
        assert_eq!(e.get(0, 0, 21, 0), Some(4));
        assert!(e.len() <= 6, "ribbon split made {} records", e.len());
        assert_eq!(e.cell_count(), before);
        let mut n3 = 0usize;
        e.for_each(|_, _, _, _, b| {
            if b == 5 {
                n3 += 1;
            }
        });
        assert_eq!(n3, before - 1);
        // Clear chunk (-2,-2) (x/z -32..-17): only the ribbon's chunk part goes.
        let mut e2 = Box::new(Edits::new());
        for y in 20..22 {
            for i in -20..21 {
                assert!(e2.record(0, i, y, i, 5));
            }
        }
        let removed = e2.clear_chunk(0, -2, -2);
        assert_eq!(removed, 8);
        assert_eq!(e2.get(0, -20, 20, -20), None);
        assert_eq!(e2.get(0, -16, 20, -16), Some(5));
        assert_eq!(e2.get(0, 20, 21, 20), Some(5));
        let mut left = 0usize;
        e2.for_each(|_, _, _, _, b| {
            assert_eq!(b, 5);
            left += 1;
        });
        assert_eq!(left, 74);
        // Sync in chunk (0,0): drop every 3rd matching cell and keep the rest.
        let mut e3 = Box::new(Edits::new());
        for y in 20..22 {
            for i in -20..21 {
                assert!(e3.record(0, i, y, i, 5));
            }
        }
        let dropped = e3.sync_chunk(0, 0, 0, |cell, _| cell % 3 != 0);
        assert!(dropped > 0);
        let mut after = 0usize;
        e3.for_each(|_, _, _, _, b| {
            assert_eq!(b, 5);
            after += 1;
        });
        assert_eq!(after, before - dropped);
        let mut buf = vec![0u8; CARD_MAX];
        let len = e3.write_packed(&mut buf);
        assert_eq!(Edits::validate_packed(&buf[..len]), Some(len));
    }

    #[test]
    fn ribbon_card_validation_rejects_bad_thickness_and_directions() {
        let mut e = Box::new(Edits::new());
        for y in 10..12 {
            for i in 0..8 {
                assert!(e.record(0, i, y, i, 3));
            }
        }
        assert_eq!(e.len(), 1);
        let mut buf = vec![0u8; CARD_MAX];
        let len = e.write_packed(&mut buf);
        assert_eq!(len, 4 + CHUNK_REC_V27 + EXT_REC);
        let at = 4 + CHUNK_REC_V27;
        let get = |b: &[u8]| -> u32 {
            b[at + 3] as u32
                | ((b[at + 4] as u32) << 8)
                | ((b[at + 5] as u32) << 16)
                | ((b[at + 6] as u32) << 24)
        };
        let put = |b: &mut [u8], v: u32| {
            b[at + 3] = v as u8;
            b[at + 4] = (v >> 8) as u8;
            b[at + 5] = (v >> 16) as u8;
            b[at + 6] = (v >> 24) as u8;
        };
        // Spare bits 24..27 must be zero (23 is v28's y0 high bit).
        let mut bit = 24u32;
        while bit <= 27 {
            let mut bad = buf.clone();
            let v = get(&bad) | (1 << bit);
            put(&mut bad, v);
            assert_eq!(Edits::validate_packed(&bad[..len]), None, "bit {bit}");
            bit += 1;
        }
        // Thickness 1 is canonicalized to a plain line, not marker 0x1.
        let mut bad = buf.clone();
        let v = get(&bad) & !(0xF << 19);
        put(&mut bad, v);
        assert_eq!(Edits::validate_packed(&bad[..len]), None);
        // 3-D direction (1,1,1) has no perpendicular thickness axis.
        let mut bad = buf.clone();
        let v = (get(&bad) & !0xF) | 4;
        put(&mut bad, v);
        assert_eq!(Edits::validate_packed(&bad[..len]), None);
    }

    #[test]
    fn column_built_diagonal_walls_merge_into_ribbons() {
        // Build each thickness run column by column (not row by row).
        let mut e = Box::new(Edits::new());
        for i in 0..8 {
            for z in 0..3 {
                assert!(e.record(0, i, 10 + i, z, 3));
            }
        }
        assert_eq!(e.len(), 1, "column-first wall should be one ribbon");
        let r = e.get_rec(0);
        assert_eq!(r.kind, 3);
        assert_eq!(volume(&r), 24);
        assert_eq!(e.get(0, 4, 14, 2), Some(3));
        assert_eq!(e.get(0, 4, 14, 3), None);
        // The same for a y-thickness ramp deck (columns along x/z).
        let mut e = Box::new(Edits::new());
        for i in 0..8 {
            for y in 20..23 {
                assert!(e.record(0, i, y, i, 5));
            }
        }
        assert_eq!(e.len(), 1);
        assert_eq!(e.get_rec(0).kind, 3);
        assert_eq!(volume(&e.get_rec(0)), 24);
        assert_eq!(e.get(0, 4, 22, 4), Some(5));
        assert_eq!(e.get(0, 4, 23, 4), None);
    }

    #[test]
    fn compaction_recognizes_existing_box_strips_as_ribbons() {
        // Craft a v24 card with five separate local boxes forming a diagonal
        // thickness-3 wall (what an old save or column-built wall looks like).
        let mut bytes = vec![0u8; 2 + CHUNK_REC + 5 * BOX_REC];
        bytes[0] = 1;
        bytes[2] = 0;
        bytes[3..5].copy_from_slice(&0i16.to_le_bytes());
        bytes[5..7].copy_from_slice(&0i16.to_le_bytes());
        bytes[7..9].copy_from_slice(&5u16.to_le_bytes());
        let mut at = 2 + CHUNK_REC;
        for i in 0..5usize {
            let lo = encode(i, 10 + i, 0);
            let hi = encode(i, 10 + i, 2);
            bytes[at..at + 2].copy_from_slice(&(lo | BOX).to_le_bytes());
            bytes[at + 2] = 3;
            bytes[at + 3..at + 5].copy_from_slice(&hi.to_le_bytes());
            at += BOX_REC;
        }
        assert_eq!(Edits::validate_packed(&bytes), Some(bytes.len()));
        let mut e = Box::new(Edits::new());
        assert_eq!(e.read_packed_direct(&bytes, |b| b), Some(bytes.len()));
        assert_eq!(e.len(), 5);
        assert_eq!(e.compact_blocks(), 4);
        assert_eq!(e.len(), 1);
        assert_eq!(e.get_rec(0).kind, 3);
        assert_eq!(volume(&e.get_rec(0)), 15);
        assert_eq!(e.get(0, 2, 12, 1), Some(3));
        assert_eq!(e.get(0, 2, 12, 3), None);
    }

    #[test]
    fn compact_blocks_reboxes_random_leaf_air_into_one_box() {
        let mut cells = Vec::new();
        for y in 10..14 {
            for z in 2..7 {
                for x in 2..7 {
                    cells.push((x, y, z));
                }
            }
        }
        let mut seed = 12345u32;
        let mut i = cells.len() - 1;
        while i > 0 {
            seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
            let j = seed as usize % (i + 1);
            cells.swap(i, j);
            i -= 1;
        }
        let mut e = Box::new(Edits::new());
        for &(x, y, z) in &cells {
            assert!(e.record(0, x, y, z, 0));
        }
        let before = e.len();
        assert!(before > 10, "expected fragmented random fill, got {before}");
        // Add a stone slab and a non-AIR line that must survive untouched.
        for x in 10..15 {
            assert!(e.record(0, x, 20, 10, 3));
        }
        assert!(e.record(0, 10, 30, 10, 4));
        assert!(e.record(0, 11, 31, 11, 4));
        let protected_before = e.set_protected(0, 0, 0, true);
        assert!(protected_before);
        let saved = e.compact_blocks();
        assert!(saved >= before - 1);
        assert_eq!(e.len(), 2 + 1); // one AIR box, one stone slab, one wood line
        for &(x, y, z) in &cells {
            assert_eq!(e.get(0, x, y, z), Some(0));
        }
        assert_eq!(e.get(0, 14, 20, 10), Some(3));
        assert_eq!(e.get(0, 11, 31, 11), Some(4));
        assert!(e.is_protected(0, 0, 0));
    }

    #[test]
    fn compact_for_card_leaves_a_store_that_fits_alone() {
        // Fragments that a repack would merge, in a store that already fits the
        // packed card layout: the save path must not pay the greedy pass.
        // The same shuffled fill the repack tests use: insertion cannot box it
        // greedily, so the store holds separate cells the offline pass merges.
        let mut cells = Vec::new();
        for y in 10..14 {
            for z in 2..7 {
                for x in 2..7 {
                    cells.push((x, y, z));
                }
            }
        }
        let mut seed = 12345u32;
        let mut i = cells.len() - 1;
        while i > 0 {
            seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
            let j = seed as usize % (i + 1);
            cells.swap(i, j);
            i -= 1;
        }
        let mut e = Box::new(Edits::new());
        for &(x, y, z) in &cells {
            assert!(e.record(0, x, y, z, 0));
        }
        let before = e.len();
        assert!(before > 1, "expected unboxed fill, got {before}");
        assert!(e.card_representable());
        assert_eq!(e.compact_for_card(), 0);
        assert_eq!(e.len(), before);
        // The plain pass still does the merge when it is asked for.
        assert!(e.compact_blocks() > 0);
        assert!(e.len() < before);
    }

    #[test]
    fn compact_blocks_is_a_no_op_when_nothing_improves() {
        let mut e = Box::new(Edits::new());
        assert!(e.record(0, 1, 5, 1, 0));
        assert!(e.record(0, 10, 5, 1, 0));
        assert!(e.record(0, 1, 5, 10, 0));
        let before = e.len();
        assert_eq!(e.compact_blocks(), 0);
        assert_eq!(e.len(), before);
        assert_eq!(e.get(0, 1, 5, 1), Some(0));
        assert_eq!(e.get(0, 10, 5, 1), Some(0));
        assert_eq!(e.get(0, 1, 5, 10), Some(0));
    }

    #[test]
    fn compact_blocks_merges_fragmented_non_air_too() {
        let mut cells = Vec::new();
        for y in 10..14 {
            for z in 2..7 {
                for x in 2..7 {
                    cells.push((x, y, z));
                }
            }
        }
        let mut seed = 54321u32;
        let mut i = cells.len() - 1;
        while i > 0 {
            seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
            let j = seed as usize % (i + 1);
            cells.swap(i, j);
            i -= 1;
        }
        let mut e = Box::new(Edits::new());
        for &(x, y, z) in &cells {
            assert!(e.record(0, x, y, z, 14));
        }
        let before = e.len();
        assert!(before > 10, "expected fragmented random fill, got {before}");
        // An untouched stone box must survive alongside the merged glass box.
        for x in 10..15 {
            assert!(e.record(0, x, 20, 10, 3));
        }
        let saved = e.compact_blocks();
        assert!(saved >= before - 1);
        assert_eq!(e.len(), 2);
        for &(x, y, z) in &cells {
            assert_eq!(e.get(0, x, y, z), Some(14));
        }
        assert_eq!(e.get(0, 14, 20, 10), Some(3));
    }

    #[test]
    fn packed_line_spare_bits_are_rejected() {
        let mut e = Box::new(Edits::new());
        for i in 0..5 {
            assert!(e.record(0, i, 10 + i, 20 + i, 3));
        }
        assert_eq!(e.len(), 1);
        let mut buf = vec![0u8; CARD_MAX];
        let n = e.write_packed(&mut buf);
        assert_eq!(n, 4 + CHUNK_REC_V27 + EXT_REC);
        let at = 4 + CHUNK_REC_V27;
        assert_eq!(buf[at + 2], EXT_MARK);
        assert_eq!(buf[at + 6] >> 4, LINE_MARK as u8);
        let mut bit = 19u32;
        while bit <= 27 {
            // Bit 23 carries y0's high bit in v28, so it is not spare.
            if bit == 23 {
                bit += 1;
                continue;
            }
            let mut bad = buf[..n].to_vec();
            bad[at + 3 + (bit / 8) as usize] |= 1u8 << (bit % 8);
            assert_eq!(Edits::validate_packed(&bad), None, "bit {bit}");
            let mut r = Box::new(Edits::new());
            assert_eq!(r.read_packed(&bad, |b| b), None, "bit {bit}");
            assert_eq!(r.read_packed_direct(&bad, |b| b), None, "bit {bit}");
            bit += 1;
        }
        // Bit 23 moves y0 above 63 and must round-trip as the high y.
        let mut hi = buf[..n].to_vec();
        hi[at + 3 + (23 / 8) as usize] |= 1u8 << (23 % 8);
        assert_eq!(Edits::validate_packed(&hi), Some(n));
        let mut r = Box::new(Edits::new());
        assert_eq!(r.read_packed(&hi, |b| b), Some(n));
        assert_eq!(r.get(0, 0, 10 + 64, 20), Some(3));
    }

    #[test]
    fn direct_reader_rejects_out_of_order_records() {
        let mut e = Box::new(Edits::new());
        assert!(e.record(0, 1, 1, 1, 3));
        assert!(e.record(0, 2, 1, 2, 4));
        assert_eq!(e.len(), 2);
        let mut buf = vec![0u8; CARD_MAX];
        let n = e.write_packed(&mut buf);
        assert_eq!(n, 2 + CHUNK_REC + 2 * EDIT_REC);
        let first = 2 + CHUNK_REC;
        let second = first + EDIT_REC;
        // Swap the two single-cell records; the packed bytes stay well-formed
        // and mergeable, but are no longer in canonical key order.
        let a = buf[first..first + EDIT_REC].to_vec();
        let b = buf[second..second + EDIT_REC].to_vec();
        buf[first..first + EDIT_REC].copy_from_slice(&b);
        buf[second..second + EDIT_REC].copy_from_slice(&a);
        assert_eq!(Edits::validate_packed(&buf[..n]), Some(n));
        let mut full = Box::new(Edits::new());
        assert_eq!(full.read_packed(&buf[..n], |b| b), Some(n));
        assert_eq!(full.get(0, 1, 1, 1), Some(3));
        assert_eq!(full.get(0, 2, 1, 2), Some(4));
        let mut direct = Box::new(Edits::new());
        assert_eq!(direct.read_packed_direct(&buf[..n], |b| b), None);
    }

    #[test]
    fn direct_packed_load_matches_the_full_reader() {
        let mut e = Box::new(Edits::new());
        for i in 0..300i32 {
            let b = 1 + (i % 90) as u8;
            match i % 4 {
                0 => { e.record(0, i * 5 % 300 - 150, i % 50, i * 7 % 300 - 150, b); }
                1 => { e.record(1, i * 3 % 120 - 60, i % 40, i * 11 % 120 - 60, b); }
                2 => { e.record(2, i % 20, i % 30, i % 20, b); }
                _ => {
                    for k in 0..8 {
                        e.record(0, i + k, 10, i, b);
                    }
                }
            }
        }
        // A diagonal line record too.
        for k in 0..16 {
            e.record(0, k - 8, 20, k - 8, 7);
        }
        e.set_protected(0, 2, 2, true);
        let mut buf = vec![0u8; CARD_MAX];
        let n = e.write_packed(&mut buf);
        let mut a = Box::new(Edits::new());
        assert_eq!(a.read_packed(&buf[..n], |b| b), Some(n));
        let mut b = Box::new(Edits::new());
        assert_eq!(b.read_packed_direct(&buf[..n], |b| b), Some(n));
        assert_eq!(b.len(), e.len());
        assert_eq!(b.chunks(), e.chunks());
        assert!(b.is_protected(0, 2, 2));
        e.for_each(|d, x, y, z, blk| {
            assert_eq!(b.get(d, x, y, z), Some(blk), "at {d} {x} {y} {z}");
        });
    }

    #[test]
    fn packed_lines_round_trip_and_old_single_cells_merge_on_load() {
        let mut e = Box::new(Edits::new());
        for i in 0..20 {
            assert!(e.record(0, i - 4, 12, i - 4, 3));
        }
        assert_eq!(e.len(), 1);
        let mut buf = vec![0u8; CARD_MAX];
        let n = e.write_packed(&mut buf);
        assert_eq!(n, 4 + CHUNK_REC_V27 + EXT_REC);
        assert_eq!(Edits::validate_packed(&buf[..n]), Some(n));
        let mut back = Box::new(Edits::new());
        assert_eq!(back.read_packed(&buf[..n], |b| b), Some(n));
        assert_eq!(back.len(), 1);
        assert!(back.get_rec(0).kind != 0);
        for i in 0..20 {
            assert_eq!(back.get(0, i - 4, 12, i - 4), Some(3));
        }
        // Old v22 chunk of eight diagonal single-cell records: loads and
        // compresses into one line.
        let mut old = Vec::new();
        old.extend_from_slice(&1u16.to_le_bytes()); // chunk count
        old.push(0); // dim
        old.extend_from_slice(&0i16.to_le_bytes()); // cx
        old.extend_from_slice(&0i16.to_le_bytes()); // cz
        old.extend_from_slice(&8u16.to_le_bytes()); // records
        for i in 0..8u16 {
            let idx = encode(i as usize, 5, i as usize);
            old.extend_from_slice(&idx.to_le_bytes());
            old.push(3);
        }
        assert_eq!(Edits::validate_packed(&old), Some(old.len()));
        let mut loaded = Box::new(Edits::new());
        assert_eq!(loaded.read_packed(&old, |b| b), Some(old.len()));
        assert_eq!(loaded.len(), 1);
        assert!(loaded.get_rec(0).kind != 0);
        for i in 0..8 {
            assert_eq!(loaded.get(0, i, 5, i), Some(3));
        }
    }


    #[test]
    fn sync_can_drop_interior_line_cells_and_leave_the_rest() {
        let mut e = Box::new(Edits::new());
        for i in 0..12 {
            assert!(e.record(0, i, 8, i, 3));
        }
        assert_eq!(e.len(), 1);
        let dropped = e.sync_chunk(0, 0, 0, |idx, _| {
            let lx = (idx & 15) as i32;
            let lz = ((idx >> 4) & 15) as i32;
            // Keep all but the cells at x=4 and x=7 (idx local x == lx).
            !(lx == 4 || (lx == 7 && lz == 7))
        });
        assert_eq!(dropped, 2);
        for i in 0..12 {
            let want = if i == 4 || i == 7 { None } else { Some(3) };
            assert_eq!(e.get(0, i, 8, i), want, "cell {i}");
        }
    }

    #[test]
    fn legacy_card_layout_still_expands_lines() {
        let mut e = Box::new(Edits::new());
        for i in 0..6 {
            assert!(e.record(0, 2 + i, 11, 3 + i, 4));
        }
        assert_eq!(e.len(), 1);
        let mut buf = vec![0u8; CARD_MAX];
        let n = e.write_card(&mut buf);
        assert_eq!(n, e.card_bytes());
        assert_eq!(Edits::validate_card(&buf[..n]), Some(n));
        let mut back = Box::new(Edits::new());
        assert_eq!(back.read_card(&buf[..n], |b| b), Some(n));
        for i in 0..6 {
            assert_eq!(back.get(0, 2 + i, 11, 3 + i), Some(4));
        }
    }

    #[test]
    fn has_room_for_a_cell_inside_an_existing_box_or_line() {
        let mut e = Box::new(Edits::new());
        // A box whose x and z coordinates differ: replacing a cell inside it
        // needs no new slot and must not be mistaken for the edit limit.
        assert!(e.record(0, 2, 7, 9, 3));
        assert!(e.record(0, 3, 7, 9, 3));
        assert_eq!(e.len(), 1);
        assert!(e.has_room_for(0, 2, 7, 9));
        assert!(e.record(0, 2, 7, 9, 5));
        assert_eq!(e.get(0, 2, 7, 9), Some(5));
        // Same for a diagonal line (x and z both differ from each other).
        let mut l = Box::new(Edits::new());
        for i in 0..6 {
            assert!(l.record(0, i + 2, 4, i + 5, 3));
        }
        assert_eq!(l.len(), 1);
        assert!(l.has_room_for(0, 4, 4, 7));
        assert!(l.record(0, 4, 4, 7, 5));
        assert_eq!(l.get(0, 4, 4, 7), Some(5));
    }

    #[test]
    fn packed_records_round_trip_above_y_63() {
        let mut e = Box::new(Edits::new());
        // A local box straddling y=64: both y high bits ride the box's hi word.
        assert!(e.record_box(0, 0, 60, 0, 5, 70, 5, 3));
        // A tall world box over a chunk border: the extended form's extra byte.
        assert!(e.record_box(0, 10, 100, 10, 40, 120, 40, 4));
        // A lone cell in the top row: the run form's spare length bit.
        assert!(e.record(0, 2, 127, 3, 5));
        // An x-run above y 63: the same bit carries its y0 high bit.
        for x in 5..10 {
            assert!(e.record(0, x, 70, 6, 6));
        }
        // A diagonal line above y 63: payload bit 23 carries its y0 high bit.
        for k in 0..8 {
            assert!(e.record(0, 20 + k, 80 + k, 12 + k, 7));
        }
        assert_eq!(e.len(), 5);
        let mut buf = vec![0u8; CARD_MAX];
        let n = e.write_packed(&mut buf);
        assert_eq!(&buf[..2], &V28_MARK.to_le_bytes());
        assert_eq!(n, e.packed_bytes(), "{n} vs {}", e.packed_bytes());
        assert_eq!(Edits::validate_packed(&buf[..n]), Some(n));
        assert_eq!(Edits::validate_packed(&buf[..n - 1]), None);
        let mut back = Box::new(Edits::new());
        assert_eq!(back.read_packed(&buf[..n], |b| b), Some(n));
        assert_eq!(back.len(), e.len());
        e.for_each(|d, x, y, z, b| assert_eq!(back.get(d, x, y, z), Some(b)));
        assert_eq!(back.get(0, 0, 60, 0), Some(3));
        assert_eq!(back.get(0, 5, 70, 5), Some(3));
        assert_eq!(back.get(0, 2, 127, 3), Some(5));
        assert_eq!(back.get(0, 9, 70, 6), Some(6));
        assert_eq!(back.get(0, 27, 87, 19), Some(7));
        // The direct reader sees the same cells and record count.
        let mut fast = Box::new(Edits::new());
        assert_eq!(fast.read_packed_direct(&buf[..n], |b| b), Some(n));
        assert_eq!(fast.len(), e.len());
        e.for_each(|d, x, y, z, b| assert_eq!(fast.get(d, x, y, z), Some(b)));
        // The v27 marker is not a v27 section any more: refused, not misread.
        buf[0] = 0xFF;
        buf[1] = 0xFF;
        assert_eq!(Edits::validate_packed(&buf[..n]), None);
    }
}
