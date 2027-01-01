//! The world's edits, most of them compressed.
//!
//! The world is cut into pages, one chunk wide and four long (16 x 64 blocks).
//! Every page has a compressed copy in `arena`; the ones near the player are
//! also unpacked into `hot`, the record table the rest of the game works on.
//! The arena, in page order, is what a save writes, so what limits a world is
//! the bytes it takes on a memory card and not a number of records.
//!
//! A page belongs to its records' start corners, as a home chunk does, and
//! keeps how far they reach past it. `need` unpacks every page with a record
//! that could touch an area before anything looks at it; inside `win`, which
//! `tick` keeps around the player, that has been done already and costs a few
//! compares.
//!
//! A record can also land in a page that is not unpacked: cutting a long box
//! near the player leaves a piece that starts far away. Such a page is DIRTY and
//! not LOADED, and the two halves are joined when it is packed again.
use super::*;

/// Bytes a world's edits may take in a save, page table included.
pub const LIMIT: usize = 106_000;
/// Room behind a full arena for the page being packed.
const TAIL: usize = 6_144;
const ARENA: usize = ROOM + TAIL;
/// Pages a world can have.
pub const PAGES: usize = 1_536;
/// What there is memory for: more on the PC, for worlds that need not fit a
/// card (`Store::big`). A world read back may always use all of it.
pub const ROOM: usize = if cfg!(target_arch = "mips") { LIMIT } else { 800_000 };
const PAGE_ROOM: usize = if cfg!(target_arch = "mips") { PAGES } else { 12_288 };
/// Chunks along z in a page, as a shift.
const PZ: i32 = 2;

const LOADED: u32 = 1;
const DIRTY: u32 = 2;
/// Bits 2..=5: the page's four chunks that RESET CHUNK leaves alone.
const PROT: u32 = 4;
const FLAGS: u32 = 8;

/// What one more record is charged until its page is packed and the real size
/// is known (about two bytes).
const CHARGE: usize = 6;
/// Bytes a page takes in the saved table: about 6, or 9 with a reach.
const ENTRY: usize = 9;
/// First word of a saved section.
const MARK: u16 = 0xFFFD;
/// Every page, also those with no tag at all.
const ALL: u8 = 0xFF;
/// Chunks the window reaches past the player's own.
const WIN: i32 = 3;
/// Records kept free when the window is chosen, for what is edited in it.
const SPARE: usize = 500;
/// Frames a page in the window may wait for one with time for it.
const PATIENCE: u8 = 12;

/// What `Store::find_cell` came to.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Find {
    /// Dimension and true cell.
    At(u8, i32, i32, i32),
    /// Not in these pages; go on from this one.
    More(usize),
    None,
}

// ---- The coder: adaptive binary range coding with trained starting odds. ----

const EG: usize = 29;
const C_DX: usize = 0;
const C_DZ: usize = C_DX + EG;
const C_DY: usize = C_DZ + EG;
const C_B: usize = C_DY + EG;
const C_K: usize = C_B + 2 * EG;
const C_EX: usize = C_K + EG;
const C_EZ: usize = C_EX + EG;
const C_EY: usize = C_EZ + 2 * EG;
const C_L: usize = C_EY + 4 * EG;
const C_NC: usize = C_L + 3 * EG;
const C_YE: usize = C_NC + 1;
const C_YR: usize = C_YE + 1;
const C_YI: usize = C_YR + 1;
const C_SS: usize = C_YI + 2;
const C_CZ: usize = C_SS + 2;
const C_Z: usize = C_CZ + 4;
const C_Y: usize = C_Z + 16;
const C_NB: usize = C_Y + 128;
/// Odds the coder keeps.
pub const ODDS: usize = C_NB + 256;
const HALF: u16 = 1 << 11;
const RATE: u32 = 4;
/// Blocks remembered to code the next one as a short number.
const PAL: usize = 15;

/// Where the coder's bits go: written, read, or only counted (the trainer).
trait Bits {
    fn bit(&mut self, odds: &mut [u16; ODDS], at: usize, b: u32) -> u32;
    fn raw(&mut self, b: u32) -> u32;
}

struct Put<'a> {
    out: &'a mut [u8],
    at: usize,
    low: u32,
    range: u32,
    cache: u8,
    pend: u32,
    carry: bool,
    first: bool,
    full: bool,
}

impl<'a> Put<'a> {
    fn new(out: &'a mut [u8]) -> Self {
        Put { out, at: 0, low: 0, range: !0, cache: 0, pend: 0, carry: false, first: true, full: false }
    }
    #[inline]
    fn byte(&mut self, b: u8) {
        if self.at < self.out.len() {
            self.out[self.at] = b;
            self.at += 1;
        } else {
            self.full = true;
        }
    }
    #[inline(never)]
    #[optimize(size)]
    fn shift(&mut self) {
        if self.low < 0xFF00_0000 || self.carry {
            let c = self.carry as u8;
            if !self.first {
                let b = self.cache.wrapping_add(c);
                self.byte(b);
            }
            self.first = false;
            while self.pend > 0 {
                self.byte(0xFFu8.wrapping_add(c));
                self.pend -= 1;
            }
            self.cache = (self.low >> 24) as u8;
            self.carry = false;
        } else {
            self.pend += 1;
        }
        self.low <<= 8;
    }
    #[inline]
    fn add(&mut self, v: u32) {
        let (l, c) = self.low.overflowing_add(v);
        self.low = l;
        self.carry |= c;
    }
    /// Finish, leaving off the zero bytes the reader makes up for itself.
    #[optimize(size)]
    fn end(mut self) -> Option<usize> {
        // The value in the final range with the most zero bytes at its end.
        let mut keep = 24;
        while keep > 0 {
            let mask = (1u32 << keep) - 1;
            let up = mask & self.low.wrapping_neg();
            if up < self.range {
                self.add(up);
                break;
            }
            keep -= 8;
        }
        let mut i = 0;
        while i < 5 {
            self.shift();
            i += 1;
        }
        if self.full {
            return None;
        }
        while self.at > 0 && self.out[self.at - 1] == 0 {
            self.at -= 1;
        }
        Some(self.at)
    }
}

impl Bits for Put<'_> {
    #[inline(always)]
    fn bit(&mut self, odds: &mut [u16; ODDS], at: usize, b: u32) -> u32 {
        let p = odds[at] as u32;
        let cut = (self.range >> 12) * p;
        if b != 0 {
            self.range = cut;
            odds[at] = (p + ((4096 - p) >> RATE)).min(4032) as u16;
        } else {
            self.add(cut);
            self.range -= cut;
            odds[at] = (p - (p >> RATE)).max(64) as u16;
        }
        while self.range < 1 << 24 {
            self.range <<= 8;
            self.shift();
        }
        b
    }
    #[inline(always)]
    fn raw(&mut self, b: u32) -> u32 {
        self.range >>= 1;
        if b == 0 {
            self.add(self.range);
        }
        while self.range < 1 << 24 {
            self.range <<= 8;
            self.shift();
        }
        b
    }
}

struct Take<'a> {
    src: &'a [u8],
    at: usize,
    code: u32,
    range: u32,
}

impl<'a> Take<'a> {
    fn new(src: &'a [u8]) -> Self {
        let mut t = Take { src, at: 0, code: 0, range: !0 };
        let mut i = 0;
        while i < 4 {
            t.next();
            i += 1;
        }
        t
    }
    #[inline(always)]
    fn next(&mut self) {
        let b = if self.at < self.src.len() { self.src[self.at] } else { 0 };
        self.at += 1;
        self.code = self.code << 8 | b as u32;
    }
}

impl Bits for Take<'_> {
    #[inline(always)]
    fn bit(&mut self, odds: &mut [u16; ODDS], at: usize, _b: u32) -> u32 {
        let p = odds[at] as u32;
        let cut = (self.range >> 12) * p;
        let b;
        if self.code < cut {
            self.range = cut;
            odds[at] = (p + ((4096 - p) >> RATE)).min(4032) as u16;
            b = 1;
        } else {
            self.code -= cut;
            self.range -= cut;
            odds[at] = (p - (p >> RATE)).max(64) as u16;
            b = 0;
        }
        while self.range < 1 << 24 {
            self.range <<= 8;
            self.next();
        }
        b
    }
    #[inline(always)]
    fn raw(&mut self, _b: u32) -> u32 {
        self.range >>= 1;
        let b = if self.code < self.range {
            1
        } else {
            self.code -= self.range;
            0
        };
        while self.range < 1 << 24 {
            self.range <<= 8;
            self.next();
        }
        b
    }
}

/// A number under 255: its length, the two bits after the top one, the rest.
#[inline(never)]
fn eg<B: Bits>(io: &mut B, odds: &mut [u16; ODDS], base: usize, v: u32) -> u32 {
    // When reading, `v` is whatever the last record left, and is not looked at.
    let v = v.wrapping_add(1);
    let want = 31u32.wrapping_sub(v.leading_zeros());
    let mut n = 0;
    while n < 7 && io.bit(odds, base + n as usize, (n < want) as u32) != 0 {
        n += 1;
    }
    let mut m = 1u32;
    let mut i = n;
    while i > 0 {
        i -= 1;
        let b = v >> i & 1;
        let seen = n - 1 - i;
        m = m << 1
            | if seen < 2 {
                // One context for the first bit, one for the second by the first.
                io.bit(odds, base + 8 + (n as usize - 1) * 3 + (m as usize - 1), b)
            } else {
                io.raw(b)
            };
    }
    m - 1
}

/// `n` bits, each coded knowing the ones above it.
#[inline(never)]
fn tree<B: Bits>(io: &mut B, odds: &mut [u16; ODDS], base: usize, v: u32, n: u32) -> u32 {
    let mut m = 1u32;
    let mut i = n;
    while i > 0 {
        i -= 1;
        m = m << 1 | io.bit(odds, base + m as usize, v >> i & 1);
    }
    m - (1 << n)
}

/// What the coder remembers of the records before this one.
struct Ctx {
    cz: i32,
    x: i32,
    z: i32,
    /// The top of the last record if it was a box, else its first row.
    top: i32,
    rows: [u8; 4],
    pal: [u8; PAL],
    np: usize,
    shapes: [u32; 32],
}

impl Ctx {
    const fn new() -> Self {
        Ctx { cz: 0, x: 0, z: 0, top: -1, rows: [31, 30, 32, 29], pal: [0; PAL], np: 0, shapes: [0; 32] }
    }
}

/// A record's extent and kind in one word: dx, dy and dz as signed bytes.
#[inline]
fn shape_word(r: &Rec) -> u32 {
    (r.x1 - r.x0) as u8 as u32
        | ((r.y1 - r.y0) as u8 as u32) << 8
        | ((r.z1 - r.z0) as u8 as u32) << 16
        | (r.kind as u32) << 24
}

/// One record of page column `hcx`, whose first chunk row is `cz0`: written
/// from `r` or read into it, by the same steps.
#[inline(never)]
fn code<B: Bits>(io: &mut B, odds: &mut [u16; ODDS], c: &mut Ctx, hcx: i32, cz0: i32, r: &mut Rec) {
    let cz = (r.z0 >> 4) - cz0;
    let (lx, lz) = (r.x0 & 15, r.z0 & 15);
    let nc = io.bit(odds, C_NC, (cz != c.cz) as u32) != 0;
    if nc {
        c.cz = tree(io, odds, C_CZ, cz as u32, 2) as i32;
        c.x = 0;
        c.z = 0;
    }
    let dx = eg(io, odds, C_DX, (lx - c.x) as u32) as i32;
    c.x += dx;
    let mut same = false;
    if dx != 0 || nc {
        c.z = tree(io, odds, C_Z, lz as u32, 4) as i32;
    } else {
        let dz = eg(io, odds, C_DZ, (lz - c.z) as u32) as i32;
        c.z += dz;
        same = dz == 0;
    }
    let mut row = 3;
    let y0;
    if same && c.top >= 0 {
        y0 = c.top + 1 + eg(io, odds, C_DY, (r.y0 - c.top - 1) as u32) as i32;
        let mut i = 0;
        while i < 3 {
            if c.rows[i] as i32 == y0 {
                row = i;
                break;
            }
            i += 1;
        }
    } else {
        let y = r.y0 as u8;
        if io.bit(odds, C_YE, (y == c.rows[0]) as u32) != 0 {
            row = 0;
            y0 = c.rows[0] as i32;
        } else {
            let known = y == c.rows[1] || y == c.rows[2] || y == c.rows[3];
            if io.bit(odds, C_YR, known as u32) != 0 {
                row = if io.bit(odds, C_YI, (y == c.rows[1]) as u32) != 0 {
                    1
                } else if io.bit(odds, C_YI + 1, (y == c.rows[2]) as u32) != 0 {
                    2
                } else {
                    3
                };
                y0 = c.rows[row] as i32;
            } else {
                y0 = tree(io, odds, C_Y, y as u32, 7) as i32;
            }
        }
    }
    while row > 0 {
        c.rows[row] = c.rows[row - 1];
        row -= 1;
    }
    c.rows[0] = y0 as u8;

    // The block: its place among the last few, or itself.
    let mut i = 0;
    while i < c.np && c.pal[i] != r.blk {
        i += 1;
    }
    i = eg(io, odds, C_B + if same { EG } else { 0 }, i as u32) as usize;
    let blk = if i < c.np {
        c.pal[i]
    } else {
        i = c.np;
        if c.np < PAL {
            c.np += 1;
        } else {
            i = PAL - 1;
        }
        tree(io, odds, C_NB, r.blk as u32, 8) as u8
    };
    let last = i == 0;
    while i > 0 {
        c.pal[i] = c.pal[i - 1];
        i -= 1;
    }
    c.pal[0] = blk;

    // The shape: the block's last one, or spelled out.
    let known = &mut c.shapes[blk as usize & 31];
    let mut sh = shape_word(r);
    if io.bit(odds, C_SS + last as usize, (sh == *known) as u32) != 0 {
        sh = *known;
    } else {
        let k = eg(io, odds, C_K, sh >> 24);
        if k == 0 {
            let ex = eg(io, odds, C_EX, sh & 0xFF);
            let a = (ex != 0) as usize;
            let ez = eg(io, odds, C_EZ + a * EG, sh >> 16 & 0xFF);
            let ey = eg(io, odds, C_EY + (a * 2 + (ez != 0) as usize) * EG, sh >> 8 & 0xFF);
            sh = ex | ey << 8 | ez << 16;
        } else {
            let mut w = k << 24;
            let mut j = 0;
            while j < 3 {
                let v = (sh >> (j * 8)) as u8 as i8 as i32;
                let v = (v.unsigned_abs() << 1) | (v < 0) as u32;
                let v = eg(io, odds, C_L + j * EG, v);
                let v = if v & 1 != 0 { ((v >> 1) as i32).wrapping_neg() } else { (v >> 1) as i32 };
                w |= (v as u8 as u32) << (j * 8);
                j += 1;
            }
            sh = w;
        }
    }
    *known = sh;
    r.x0 = hcx * 16 + (c.x & 15);
    r.z0 = (cz0 + c.cz) * 16 + (c.z & 15);
    r.y0 = y0;
    r.x1 = r.x0 + sh as i8 as i32;
    r.y1 = y0 + (sh >> 8) as i8 as i32;
    r.z1 = r.z0 + (sh >> 16) as i8 as i32;
    r.blk = blk;
    r.kind = (sh >> 24) as u8;
    c.top = if r.kind == 0 { r.y1 } else { r.y0 };
}

/// Starting odds, from the worlds in `tools/voxide-tools/examples/train_odds.rs`.
#[path = "pageodds.rs"]
mod pageodds;

/// Every cell of `r`, in the order the store has always given them.
#[inline(never)]
#[optimize(size)]
fn cells(r: &Rec, f: &mut dyn FnMut(i32, i32, i32)) {
    if r.kind != 0 {
        let n = line_len(r) as i32;
        let thick = r.kind as i32;
        let mut t = 0;
        while t < n {
            let mut k = 0;
            while k < thick {
                let (x, y, z) = if thick >= 2 { ribbon_cell(r, t, k) } else { line_cell(r, t) };
                f(x, y, z);
                k += 1;
            }
            t += 1;
        }
        return;
    }
    let mut y = r.y0;
    while y <= r.y1 {
        let mut z = r.z0;
        while z <= r.z1 {
            let mut x = r.x0;
            while x <= r.x1 {
                f(x, y, z);
                x += 1;
            }
            z += 1;
        }
        y += 1;
    }
}

#[derive(Copy, Clone)]
struct Area {
    dim: u8,
    x0: i32,
    x1: i32,
    z0: i32,
    z1: i32,
}

const NOWHERE: Area = Area { dim: 3, x0: 0, x1: 0, z0: 0, z1: 0 };

pub struct Store {
    /// Room for more than a card holds: a PC world without PS1 mode.
    #[cfg(not(target_arch = "mips"))]
    pub big: bool,
    /// The unpacked pages' records.
    pub hot: Edits,
    /// Page key (`super::page_key`) and flags, in store order.
    key: [u32; PAGE_ROOM],
    /// Packed bytes and the records in them.
    len: [u16; PAGE_ROOM],
    cnt: [u16; PAGE_ROOM],
    /// How far the packed records reach past the page: +x, +z, -z.
    far: [[u8; 3]; PAGE_ROOM],
    /// What kinds of block the packed records hold (`tag`).
    tags: [u8; PAGE_ROOM],
    np: usize,
    used: usize,
    win_on: bool,
    win: Area,
    /// The chunk `tick` is making the window for, plus one; whether it is done.
    at: (i32, i32, u8),
    waited: u8,
    settled: bool,
    /// Chunks the window falls short of `WIN`, where all of it is too much for `hot`.
    short: u8,
    /// Counts what would trip up a `Peek`: pages moved, the coder used.
    stamp: u32,
    /// Sorts blocks into the kinds `for_kinds` can ask for. None is all of them.
    pub tag: Option<fn(u8) -> u8>,
    odds: [u16; ODDS],
    arena: [u8; ARENA],
}

/// How far `Store::peek` has got.
pub struct Peek {
    area: Area,
    on: bool,
    stamp: u32,
    i: usize,
    end: usize,
    left: u16,
    at: usize,
    code: u32,
    range: u32,
    ctx: Ctx,
    rec: Rec,
}

impl Peek {
    pub const fn new() -> Self {
        Peek {
            area: NOWHERE,
            on: false,
            stamp: 0,
            i: 0,
            end: 0,
            left: 0,
            at: 0,
            code: 0,
            range: 0,
            ctx: Ctx::new(),
            rec: EMPTY_REC,
        }
    }
    pub fn start(&mut self, dim: u8, cx: i32, cz: i32) {
        self.on = false;
        self.area = Area { dim, x0: cx * 16, x1: cx * 16 + 15, z0: cz * 16, z1: cz * 16 + 15 };
    }
}

impl Store {
    pub const fn new() -> Self {
        Store {
            #[cfg(not(target_arch = "mips"))]
            big: false,
            hot: Edits::new(),
            key: [0; PAGE_ROOM],
            len: [0; PAGE_ROOM],
            cnt: [0; PAGE_ROOM],
            far: [[0; 3]; PAGE_ROOM],
            tags: [0; PAGE_ROOM],
            np: 0,
            used: 0,
            win_on: false,
            win: Area { dim: 0, x0: 0, x1: 0, z0: 0, z1: 0 },
            at: (0, 0, 0),
            waited: 0,
            settled: false,
            short: 0,
            stamp: 0,
            tag: None,
            odds: [0; ODDS],
            arena: [0; ARENA],
        }
    }

    /// The limits in force.
    #[inline(always)]
    pub fn limit(&self) -> usize {
        #[cfg(not(target_arch = "mips"))]
        if self.big {
            return ROOM;
        }
        LIMIT
    }
    #[inline(always)]
    fn page_cap(&self) -> usize {
        #[cfg(not(target_arch = "mips"))]
        if self.big {
            return PAGE_ROOM;
        }
        PAGES
    }

    /// Would the console take these edits?
    #[cfg(not(target_arch = "mips"))]
    #[allow(dead_code)]
    pub fn fits_ps1(&self) -> bool {
        self.bytes() <= LIMIT && self.np <= PAGES
    }

    /// Records `hot` may hold.
    #[inline]
    fn cap(&self) -> usize {
        CAP - self.hot.held_back
    }

    #[optimize(size)]
    pub fn clear(&mut self) {
        self.hot.clear();
        self.np = 0;
        self.used = 0;
        self.win_on = false;
        self.settled = false;
        self.at = (0, 0, 0);
    }

    // ---- The page table ----

    /// The first page whose key is not below `k`.
    fn find(&self, k: u32) -> usize {
        let (mut a, mut b) = (0, self.np);
        while a < b {
            let m = (a + b) / 2;
            if self.key[m] >> FLAGS < k {
                a = m + 1;
            } else {
                b = m;
            }
        }
        a
    }

    /// The page `k`, made if it is new; None if the table is full.
    #[inline(never)]
    #[optimize(size)]
    fn page(&mut self, k: u32) -> Option<usize> {
        let i = self.find(k);
        if i < self.np && self.key[i] >> FLAGS == k {
            return Some(i);
        }
        if self.np == PAGE_ROOM {
            return None;
        }
        self.stamp = self.stamp.wrapping_add(1);
        let n = self.np;
        self.key.copy_within(i..n, i + 1);
        self.len.copy_within(i..n, i + 1);
        self.cnt.copy_within(i..n, i + 1);
        self.far.copy_within(i..n, i + 1);
        self.tags.copy_within(i..n, i + 1);
        // Nothing of it is packed, so everything it has is unpacked.
        self.key[i] = k << FLAGS | LOADED;
        self.len[i] = 0;
        self.cnt[i] = 0;
        self.far[i] = [0; 3];
        self.tags[i] = 0;
        self.np = n + 1;
        Some(i)
    }

    #[optimize(size)]
    fn drop_page(&mut self, i: usize) {
        self.stamp = self.stamp.wrapping_add(1);
        let n = self.np;
        self.key.copy_within(i + 1..n, i);
        self.len.copy_within(i + 1..n, i);
        self.cnt.copy_within(i + 1..n, i);
        self.far.copy_within(i + 1..n, i);
        self.tags.copy_within(i + 1..n, i);
        self.np = n - 1;
    }

    #[inline]
    fn place(&self, i: usize) -> (u8, i32, i32) {
        let k = self.key[i] >> FLAGS;
        (
            (k >> 20) as u8,
            (k >> 9 & 0x7FF) as i32 + (WORLD_MIN >> 4),
            ((k & 0x1FF) as i32 + (WORLD_MIN >> (4 + PZ))) << PZ,
        )
    }

    fn offset(&self, i: usize) -> usize {
        let mut at = 0;
        let mut j = 0;
        while j < i {
            at += self.len[j] as usize;
            j += 1;
        }
        at
    }

    /// Could a packed record of page `i` touch the area?
    fn touches(&self, i: usize, a: &Area) -> bool {
        let (dim, hcx, hcz) = self.place(i);
        let [rx, rf, rn] = self.far[i];
        dim == a.dim
            && hcx * 16 <= a.x1
            && hcx * 16 + 15 + rx as i32 >= a.x0
            && hcz * 16 - rn as i32 <= a.z1
            && hcz * 16 + 63 + rf as i32 >= a.z0
    }

    /// The pages of `a`'s dimension whose column could reach it.
    fn columns(&self, a: &Area) -> (usize, usize) {
        let lo = (a.x0 - MAX_EXT).clamp(WORLD_MIN, WORLD_MAX) >> 4;
        let hi = a.x1.clamp(WORLD_MIN, WORLD_MAX) >> 4;
        (
            self.find(page_key(a.dim, lo, WORLD_MIN >> 4)),
            self.find(page_key(a.dim, hi, WORLD_MAX >> 4) + 1),
        )
    }

    /// Page `i`'s records in `hot`.
    fn span(&self, i: usize) -> (usize, usize) {
        let (dim, hcx, hcz) = self.place(i);
        (
            self.hot.lower_bound_home(dim, hcx, hcz),
            self.hot.lower_bound_home(dim, hcx, hcz + (1 << PZ)),
        )
    }

    // ---- What takes the room ----

    /// Every chunk with edits, about how many bytes of the save are its, and
    /// whether RESET CHUNK leaves it alone. For a world just read, all packed.
    #[cfg(not(target_arch = "mips"))]
    #[allow(dead_code)]
    pub fn chunk_sizes(&mut self, f: &mut dyn FnMut((u8, i32, i32), usize, bool)) {
        for i in 0..self.np {
            let (dim, cx, cz) = self.place(i);
            let mut n = [0usize; 1 << PZ];
            self.unpack(i, &mut |r| n[(r.z0 >> 4) as usize & ((1 << PZ) - 1)] += 1);
            let all = n.iter().sum::<usize>().max(1);
            let bytes = self.len[i] as usize + ENTRY;
            for (k, n) in n.into_iter().enumerate() {
                if n > 0 {
                    f((dim, cx, cz + k as i32), (bytes * n).div_ceil(all), self.key[i] & PROT << k != 0);
                }
            }
        }
    }

    // ---- Packing and unpacking ----

    /// Every packed record of page `i`, in order. Damaged bytes give wrong
    /// records, never a stray access.
    fn unpack(&mut self, i: usize, f: &mut dyn FnMut(&Rec)) {
        self.stamp = self.stamp.wrapping_add(1);
        let (_, hcx, hcz) = self.place(i);
        let at = self.offset(i);
        let mut io = Take::new(&self.arena[at..at + self.len[i] as usize]);
        self.odds = pageodds::START;
        let mut c = Ctx::new();
        let mut r = EMPTY_REC;
        let mut left = self.cnt[i];
        while left > 0 {
            code(&mut io, &mut self.odds, &mut c, hcx, hcz, &mut r);
            if encodable(&r) {
                f(&r);
            }
            left -= 1;
        }
    }

    /// Unpack page `i` into `hot`. False if there is no room for it.
    #[inline(never)]
    fn load(&mut self, i: usize) -> bool {
        if self.key[i] & LOADED != 0 {
            return true;
        }
        let n = self.cnt[i] as usize;
        if self.hot.n + n > self.cap() {
            return false;
        }
        self.stamp = self.stamp.wrapping_add(1);
        let (dim, hcx, hcz) = self.place(i);
        let (a, b) = self.span(i);
        let at = self.offset(i);
        let mut io = Take::new(&self.arena[at..at + self.len[i] as usize]);
        self.odds = pageodds::START;
        let mut c = Ctx::new();
        let mut r = EMPTY_REC;
        let hot = &mut self.hot;
        if a != b {
            // Records have landed here since it was packed (see DIRTY above).
            let mut left = n;
            while left > 0 {
                code(&mut io, &mut self.odds, &mut c, hcx, hcz, &mut r);
                if encodable(&r) {
                    let pos = hot.lower_bound_rec(dim, &r);
                    hot.insert_raw(dim, pos, &r);
                }
                left -= 1;
            }
            hot.touched_n = 0;
        } else if n > 0 {
            let end = hot.n;
            hot.move_shapes(a, end, a + n);
            hot.lo.copy_within(a..end, a + n);
            hot.hi.copy_within(a..end, a + n);
            let mut home = i32::MIN;
            let mut k = 0;
            while k < n {
                code(&mut io, &mut self.odds, &mut c, hcx, hcz, &mut r);
                hot.put_rec(a + k, &r);
                hot.nck += (r.z0 >> 4 != home) as usize;
                home = r.z0 >> 4;
                k += 1;
            }
            hot.n = end + n;
            hot.dim_n[dim as usize] += n as u16;
        }
        self.key[i] |= LOADED;
        true
    }

    /// Pack page `i`'s unpacked records over its old copy. They stay unpacked.
    #[inline(never)]
    fn pack(&mut self, i: usize) -> bool {
        if self.key[i] & DIRTY == 0 {
            return true;
        }
        if !self.load(i) {
            return false;
        }
        self.stamp = self.stamp.wrapping_add(1);
        let (_, hcx, hcz) = self.place(i);
        let (a, b) = self.span(i);
        self.odds = pageodds::START;
        let mut c = Ctx::new();
        let mut far = [0u8; 3];
        let mut tags = 0;
        let len = {
            let mut io = Put::new(&mut self.arena[self.used..]);
            let mut k = a;
            while k < b {
                let mut r = self.hot.get_rec(k);
                let (_, x1, z0, z1) = bbox(&r);
                far[0] = far[0].max((x1 - (hcx * 16 + 15)).max(0) as u8);
                far[1] = far[1].max((z1 - (hcz * 16 + 63)).max(0) as u8);
                far[2] = far[2].max((hcz * 16 - z0).max(0) as u8);
                tags |= self.tag.map_or(0xFF, |t| t(r.blk));
                code(&mut io, &mut self.odds, &mut c, hcx, hcz, &mut r);
                k += 1;
            }
            match io.end() {
                Some(n) if n <= u16::MAX as usize => n,
                _ => return false,
            }
        };
        // The new bytes are behind the rest; the old ones go, and the new ones
        // turn into their place.
        let at = self.offset(i);
        let old = self.len[i] as usize;
        let end = self.used + len;
        self.arena.copy_within(at + old..end, at);
        self.used = end - old;
        self.arena[at..self.used].rotate_right(len);
        self.len[i] = len as u16;
        self.cnt[i] = (b - a) as u16;
        self.far[i] = far;
        self.tags[i] = tags;
        self.key[i] &= !DIRTY;
        true
    }

    /// Pack page `i` if it has changed and drop its records from `hot`.
    #[inline(never)]
    #[optimize(size)]
    fn evict(&mut self, i: usize) -> bool {
        if !self.pack(i) {
            return false;
        }
        let (dim, hcx, _) = self.place(i);
        let (a, b) = self.span(i);
        let hot = &mut self.hot;
        if b > a {
            let mut home = i32::MIN;
            let mut k = a;
            while k < b {
                let z = hot.get_rec(k).z0 >> 4;
                hot.nck -= (z != home) as usize;
                home = z;
                k += 1;
            }
            let end = hot.n;
            hot.move_shapes(b, end, a);
            hot.lo.copy_within(b..end, a);
            hot.hi.copy_within(b..end, a);
            hot.n = end - (b - a);
            hot.dim_n[dim as usize] -= (b - a) as u16;
        }
        self.key[i] &= !LOADED;
        self.stamp = self.stamp.wrapping_add(1);
        if self.cnt[i] == 0 && self.key[i] & (PROT * 15) == 0 {
            self.drop_page(i);
        }
        // Forget how far the column's records reach once it has none left, or
        // lookups would slow down for good wherever a long box has been.
        let mut j = 0;
        while j < self.np {
            let (_, x, _) = self.place(j);
            if self.key[j] & (LOADED | DIRTY) != 0 && (x - hcx) as usize & (REACH_COLS - 1) == 0 {
                return true;
            }
            j += 1;
        }
        self.hot.reach[hcx as usize & (REACH_COLS - 1)] = [0; 3];
        true
    }

    /// Make room in `hot` by packing pages that touch neither the window nor `a`.
    #[inline(never)]
    #[optimize(size)]
    fn make_room(&mut self, n: usize, a: &Area) {
        let mut i = self.np;
        while i > 0 && self.hot.n + n > self.cap() {
            i -= 1;
            if self.key[i] & LOADED == 0 {
                continue;
            }
            if !self.near(i, a) && !(self.win_on && self.near(i, &self.win)) {
                self.evict(i);
            }
        }
    }

    /// Is page `i` of use to an area? By where its packed records reach, or if
    /// it has changed since then, by where any could.
    fn near(&self, i: usize, a: &Area) -> bool {
        if self.key[i] & DIRTY == 0 {
            return self.touches(i, a);
        }
        let (dim, hcx, hcz) = self.place(i);
        dim == a.dim
            && hcx * 16 <= a.x1
            && hcx * 16 + 15 + MAX_EXT >= a.x0
            && hcz * 16 - MAX_EXT <= a.z1
            && hcz * 16 + 63 + MAX_EXT >= a.z0
    }

    /// Unpack every page with a record that could touch these cells.
    #[inline(always)]
    fn need(&mut self, dim: u8, x0: i32, x1: i32, z0: i32, z1: i32) -> bool {
        let w = &self.win;
        if self.win_on && w.dim == dim && x0 >= w.x0 && x1 <= w.x1 && z0 >= w.z0 && z1 <= w.z1 {
            return true;
        }
        self.fetch(&Area { dim, x0, x1, z0, z1 })
    }

    #[inline(never)]
    #[optimize(size)]
    fn fetch(&mut self, a: &Area) -> bool {
        let mut all = true;
        let (mut i, _) = self.columns(a);
        // Making room can take pages out of the table, so its end is looked up
        // again each time round.
        while i < self.np && i < self.columns(a).1 {
            if self.key[i] & LOADED == 0 && self.touches(i, a) {
                let k = self.key[i] >> FLAGS;
                if self.hot.n + self.cnt[i] as usize > self.cap() {
                    self.make_room(self.cnt[i] as usize, a);
                    i = self.find(k);
                }
                all &= self.load(i);
            }
            i += 1;
        }
        all
    }

    /// Note which pages the last change to `hot` touched.
    #[inline(never)]
    #[optimize(size)]
    fn settle(&mut self) {
        let mut j = 0;
        while j < self.hot.touched_n {
            let k = self.hot.touched[j];
            let i = self.find(k);
            if i < self.np && self.key[i] >> FLAGS == k {
                self.key[i] |= DIRTY;
            } else if let Some(i) = self.page(k) {
                self.key[i] |= DIRTY;
            }
            j += 1;
        }
        self.hot.touched_n = 0;
        if self.hot.touched_all {
            self.hot.touched_all = false;
            let mut i = 0;
            while i < self.np {
                if self.key[i] & LOADED != 0 {
                    self.key[i] |= DIRTY;
                }
                i += 1;
            }
            // New pages among them are only found by looking at every record.
            self.adopt();
        }
    }

    // ---- Following the player ----

    /// The area `tick` keeps unpacked.
    fn window(&self) -> Area {
        let r = (WIN - self.short as i32) * 16;
        let (x, z) = (self.at.0 * 16, self.at.1 * 16);
        Area { dim: self.at.2.wrapping_sub(1), x0: x - r, x1: x + 15 + r, z0: z - r, z1: z + 15 + r }
    }

    /// Records of the pages that reach an area.
    #[inline(never)]
    #[optimize(size)]
    fn records_near(&self, a: &Area) -> usize {
        let (mut i, end) = self.columns(a);
        let mut n = 0;
        while i < end {
            if self.touches(i, a) {
                n += self.cnt[i] as usize;
            }
            i += 1;
        }
        n
    }

    /// Keep the pages around the player unpacked, a page a call: called once a
    /// frame, `work` the records the frame has time for. True while there is
    /// more to do.
    #[inline(never)]
    #[optimize(size)]
    pub fn tick(&mut self, dim: u8, x: i32, z: i32, work: usize) -> bool {
        let at = (x >> 4, z >> 4, dim + 1);
        if at != self.at {
            self.at = at;
            self.settled = false;
            // As wide as there is room for, counted before anything is unpacked.
            // To find out by trying went on for good: `hold` threw out for its
            // area what this had unpacked for the window, every frame.
            self.short = 0;
            while (self.short as i32) < WIN && self.records_near(&self.window()) + SPARE > self.cap() {
                self.short += 1;
            }
        }
        if self.settled {
            return false;
        }
        // The window is two chunks ahead of what is needed. A page too big for
        // any frame's spare time goes in alone well before that, not together
        // with others when all of them are asked for.
        self.waited = self.waited.saturating_add(1);
        let work = if self.waited > PATIENCE { usize::MAX } else { work };
        if work == 0 {
            return true;
        }
        let a = self.window();
        let (mut i, end) = self.columns(&a);
        let mut late = false;
        while i < end {
            if self.key[i] & LOADED == 0 && self.touches(i, &a) {
                if self.cnt[i] as usize > work {
                    late = true;
                    i += 1;
                    continue;
                }
                if self.hot.n + self.cnt[i] as usize > self.cap() {
                    self.win_on = false;
                    let n = self.cnt[i] as usize;
                    self.make_room(n, &a);
                    // Only when what has changed since it was packed is more by far.
                    // Reads past the window go through the packed copy.
                    if self.hot.n + n > self.cap() {
                        self.settled = self.short as i32 == WIN;
                        self.short += !self.settled as u8;
                    }
                    return !self.settled;
                }
                self.load(i);
                self.waited = 0;
                return true;
            }
            i += 1;
        }
        if late {
            return true;
        }
        self.win = a;
        self.win_on = true;
        // Two chunks further out before a page goes, so that walking to and fro
        // over a line does not pack and unpack it each time.
        let far = Area { dim, x0: a.x0 - 32, x1: a.x1 + 32, z0: a.z0 - 32, z1: a.z1 + 32 };
        let mut i = 0;
        while i < self.np {
            if self.key[i] & (LOADED | DIRTY) != 0 && !self.near(i, &far) {
                if !self.evict(i) {
                    break;
                }
                return true;
            }
            i += 1;
        }
        self.settled = true;
        false
    }

    // ---- What the game asks for ----

    /// Records in the world.
    #[optimize(size)]
    pub fn len(&self) -> usize {
        let mut n = self.hot.n;
        let mut i = 0;
        while i < self.np {
            if self.key[i] & LOADED == 0 {
                n += self.cnt[i] as usize;
            }
            i += 1;
        }
        n
    }

    /// Bytes the edits take on a card, at most.
    pub fn bytes(&self) -> usize {
        self.used + self.np * ENTRY + 16 + self.hot.grown * CHARGE
    }

    /// Records that can certainly still be added. Close to the limit it packs
    /// what has changed, to know how much that really takes.
    #[optimize(size)]
    pub fn room(&mut self) -> usize {
        if self.win_on {
            self.make_room(2_200, &NOWHERE);
        }
        self.left()
    }

    /// `room` without packing anything away: a page fetched for an edit has to
    /// still be there when the edit is made.
    #[optimize(size)]
    fn left(&mut self) -> usize {
        const CLOSE: usize = 2_200 * CHARGE;
        if self.hot.grown > 64 && self.bytes() + CLOSE > self.limit() {
            self.flush(&mut |_| {});
        }
        // A little is held back for changing blocks already edited in a full world.
        let bytes = (self.limit() - 1_024).saturating_sub(self.bytes()) / CHARGE;
        // A change can name a few new pages.
        let pages = if self.np + 8 > self.page_cap() { 0 } else { CAP };
        // Leave room to unpack what is a step away.
        let hot = self.cap().saturating_sub(self.hot.n);
        bytes.min(pages).min(hot)
    }

    /// Pack every changed page. False if one would not go.
    #[inline(never)]
    #[optimize(size)]
    pub fn flush(&mut self, tick: &mut dyn FnMut(usize)) -> bool {
        self.settle();
        let mut all = true;
        let mut i = 0;
        while i < self.np {
            if self.key[i] & DIRTY != 0 {
                let n = self.cnt[i] as usize;
                if self.key[i] & LOADED == 0 && self.hot.n + n > self.cap() {
                    let k = self.key[i] >> FLAGS;
                    self.make_room(n, &NOWHERE);
                    i = self.find(k);
                }
                all &= self.pack(i);
                tick(i);
                if self.key[i] & DIRTY == 0 && self.cnt[i] == 0 && self.key[i] & (PROT * 15) == 0 {
                    self.drop_page(i);
                    continue;
                }
            }
            i += 1;
        }
        if all {
            self.hot.grown = 0;
        }
        all
    }

    /// Ready `hot` for an edit in an area that adds up to `n` records.
    #[optimize(size)]
    fn ready(&mut self, a: &Area, n: usize) -> bool {
        if self.hot.n + n > self.cap() {
            self.make_room(n, a);
        }
        self.need(a.dim, a.x0, a.x1, a.z0, a.z1)
    }

    #[optimize(size)]
    fn near_cell(&mut self, dim: u8, x: i32, z: i32) -> bool {
        self.ready(&Area { dim, x0: x - 1, x1: x + 1, z0: z - 1, z1: z + 1 }, 64)
    }

    pub fn get(&mut self, dim: u8, x: i32, y: i32, z: i32) -> Option<u8> {
        if !self.need(dim, x, x, z, z) {
            let mut found = None;
            self.packed_chunk(dim, x >> 4, z >> 4, &mut |cx, cy, cz, b| {
                if (cx, cy, cz) == (x, y, z) {
                    found = Some(b);
                }
            });
            if found.is_some() {
                return found;
            }
        }
        self.hot.get(dim, x, y, z)
    }

    #[optimize(size)]
    pub fn has_room_for(&mut self, dim: u8, x: i32, y: i32, z: i32) -> bool {
        self.near_cell(dim, x, z) && self.takes(dim, x, y, z) && self.hot.has_room_for(dim, x, y, z)
    }

    /// Would the card still hold the world after this edit? A cell edited
    /// before may go a little past where new ones stop; seven records is the
    /// most one block can take.
    #[optimize(size)]
    fn takes(&mut self, dim: u8, x: i32, y: i32, z: i32) -> bool {
        self.left() >= 7
            || self.bytes() + 7 * CHARGE <= self.limit() && self.np + 8 <= self.page_cap() && self.hot.get(dim, x, y, z).is_some()
    }

    #[optimize(size)]
    pub fn record(&mut self, dim: u8, x: i32, y: i32, z: i32, b: u8) -> bool {
        self.record_as(dim, x, y, z, b, true)
    }

    #[optimize(size)]
    pub fn record_plain(&mut self, dim: u8, x: i32, y: i32, z: i32, b: u8) -> bool {
        self.record_as(dim, x, y, z, b, false)
    }

    #[inline(never)]
    #[optimize(size)]
    fn record_as(&mut self, dim: u8, x: i32, y: i32, z: i32, b: u8, join: bool) -> bool {
        if !self.near_cell(dim, x, z) || !self.takes(dim, x, y, z) {
            return false;
        }
        let ok = self.hot.record_inner(dim, x, y, z, b, join);
        self.settle();
        ok
    }

    #[optimize(size)]
    fn need_runs(&mut self, dim: u8, runs: &[Run]) -> bool {
        let (mut x0, mut x1, mut z0, mut z1) = (i32::MAX, i32::MIN, i32::MAX, i32::MIN);
        for r in runs {
            x0 = x0.min(r.x as i32 - 1);
            x1 = x1.max(r.x as i32 + 1);
            z0 = z0.min(r.z as i32 - 1);
            z1 = z1.max(r.z as i32 + r.dz as i32 + 1);
        }
        runs.is_empty() || self.ready(&Area { dim, x0, x1, z0, z1 }, runs.len())
    }

    #[optimize(size)]
    pub fn runs_overlap_flags(&mut self, dim: u8, runs: &[Run], blk: u8, flags: &mut [bool]) {
        if !self.need_runs(dim, runs) {
            // Unknown is a yes: the caller then goes cell by cell.
            flags.fill(true);
            return;
        }
        self.hot.runs_overlap_flags(dim, runs, blk, flags)
    }

    #[optimize(size)]
    pub fn record_runs(&mut self, dim: u8, runs: &[Run], blk: u8) -> bool {
        if !self.need_runs(dim, runs) || self.left() < runs.len() {
            return false;
        }
        let ok = self.hot.record_runs(dim, runs, blk);
        self.settle();
        ok
    }

    #[optimize(size)]
    pub fn merge_pending(&mut self, max: usize) -> usize {
        let n = self.hot.merge_pending(max);
        if n > 0 {
            self.settle();
        }
        n
    }

    fn need_chunk(&mut self, dim: u8, cx: i32, cz: i32) -> bool {
        self.need(dim, cx * 16, cx * 16 + 15, cz * 16, cz * 16 + 15)
    }

    #[optimize(size)]
    pub fn sync_chunk<F: FnMut(u16, u8) -> bool>(&mut self, dim: u8, cx: i32, cz: i32, keep: F) -> usize {
        if !self.need_chunk(dim, cx, cz) {
            return 0;
        }
        let n = self.hot.sync_chunk(dim, cx, cz, keep);
        self.settle();
        if n > 0 && !self.hot.chunk_has_edits(dim, cx, cz) {
            self.protect(dim, cx, cz, false);
        }
        n
    }

    #[optimize(size)]
    pub fn count_chunk(&mut self, dim: u8, cx: i32, cz: i32) -> usize {
        self.need_chunk(dim, cx, cz);
        self.hot.count_chunk(dim, cx, cz)
    }

    #[optimize(size)]
    pub fn clear_chunk(&mut self, dim: u8, cx: i32, cz: i32) -> usize {
        if !self.need_chunk(dim, cx, cz) {
            return 0;
        }
        let n = self.hot.clear_chunk(dim, cx, cz);
        self.settle();
        if n > 0 {
            self.protect(dim, cx, cz, false);
        }
        n
    }

    fn prot_bit(cz: i32) -> u32 {
        PROT << (cz & ((1 << PZ) - 1))
    }

    #[optimize(size)]
    fn protect(&mut self, dim: u8, cx: i32, cz: i32, on: bool) -> bool {
        let k = page_key(dim, cx, cz);
        let i = self.find(k);
        let there = i < self.np && self.key[i] >> FLAGS == k;
        if !on {
            if there {
                self.key[i] &= !Self::prot_bit(cz);
            }
            return true;
        }
        match self.page(k) {
            Some(i) => {
                self.key[i] |= Self::prot_bit(cz);
                true
            }
            None => false,
        }
    }

    #[optimize(size)]
    pub fn is_protected(&self, dim: u8, cx: i32, cz: i32) -> bool {
        let k = page_key(dim, cx, cz);
        let i = self.find(k);
        i < self.np && self.key[i] >> FLAGS == k && self.key[i] & Self::prot_bit(cz) != 0
    }

    #[optimize(size)]
    pub fn set_protected(&mut self, dim: u8, cx: i32, cz: i32, on: bool) -> bool {
        self.need_chunk(dim, cx, cz) && self.hot.chunk_has_edits(dim, cx, cz) && self.protect(dim, cx, cz, on)
    }

    pub fn for_chunk<F: FnMut(usize, usize, usize, u8)>(&mut self, dim: u8, cx: i32, cz: i32, mut f: F) {
        if !self.need_chunk(dim, cx, cz) {
            self.packed_chunk(dim, cx, cz, &mut |x, y, z, b| {
                f((x - cx * 16) as usize, y as usize, (z - cz * 16) as usize, b)
            });
        }
        self.hot.for_chunk(dim, cx, cz, f);
    }

    /// `for_chunk` of the blocks `want` says yes to, for code on the scratchpad
    /// stack, which has no room to unpack a page: `hold` has to have been called
    /// for the area.
    pub fn for_held_chunk<W: Fn(u8) -> bool, F: FnMut(usize, usize, usize, u8)>(
        &self,
        dim: u8,
        cx: i32,
        cz: i32,
        want: W,
        f: F,
    ) {
        self.hot.for_chunk_of(dim, cx, cz, want, f);
    }

    /// Unpack what reaches the square `r` blocks around a column.
    #[optimize(size)]
    pub fn hold(&mut self, dim: u8, x: i32, z: i32, r: i32) {
        // Not past a window that is as large as there is room for.
        if self.at.2 == dim + 1 && (WIN - self.short as i32) * 16 < r {
            return;
        }
        self.need(dim, x - r, x + r, z - r, z + r);
    }

    /// A chunk's cells from the pages `hot` has no room for.
    #[inline(never)]
    #[optimize(size)]
    fn packed_chunk(&mut self, dim: u8, cx: i32, cz: i32, f: &mut dyn FnMut(i32, i32, i32, u8)) {
        let a = Area { dim, x0: cx * 16, x1: cx * 16 + 15, z0: cz * 16, z1: cz * 16 + 15 };
        let (mut i, end) = self.columns(&a);
        while i < end {
            if self.key[i] & LOADED == 0 && self.touches(i, &a) {
                self.unpack(i, &mut |r| {
                    if let Some(c) = clipped_to_chunk(r, cx, cz) {
                        cells(&c, &mut |x, y, z| f(x, y, z, r.blk));
                    }
                });
            }
            i += 1;
        }
    }

    /// Might a record reach this chunk? Yes for some it does not (a page is four
    /// chunks long).
    #[optimize(size)]
    pub fn near_chunk(&self, dim: u8, cx: i32, cz: i32) -> bool {
        let a = Area { dim, x0: cx * 16, x1: cx * 16 + 15, z0: cz * 16, z1: cz * 16 + 15 };
        let (mut i, end) = self.columns(&a);
        while i < end {
            if self.key[i] & LOADED == 0 && self.cnt[i] != 0 && self.touches(i, &a) {
                return true;
            }
            i += 1;
        }
        self.hot.chunk_has_edits(dim, cx, cz)
    }

    /// `for_chunk` a little at a time, leaving the pages as they are: for the
    /// far view, which must not change what is unpacked when. `f` gets boxes,
    /// first and last cell. True once it is through; a store that changed in
    /// between is gone through from the start again.
    #[inline(never)]
    pub fn peek(&mut self, p: &mut Peek, work: usize, f: &mut dyn FnMut([i32; 3], [i32; 3], u8)) -> bool {
        let a = p.area;
        let (cx, cz) = (a.x0 >> 4, a.z0 >> 4);
        if !p.on || p.stamp != self.stamp {
            (p.i, p.end) = self.columns(&a);
            p.on = true;
            p.left = 0;
            p.stamp = self.stamp;
        }
        // What a record takes of `work`: one of another chunk is only read.
        let mut give = |r: &Rec| {
            let c = clipped_to_chunk(r, cx, cz);
            let cost = if c.is_some() { 4 } else { 1 };
            if let Some(c) = c {
                if c.kind == 0 {
                    f([c.x0, c.y0, c.z0], [c.x1, c.y1, c.z1], c.blk);
                } else {
                    cells(&c, &mut |x, y, z| f([x, y, z], [x, y, z], c.blk));
                }
            }
            cost
        };
        let mut work = work as i32;
        while p.i < p.end {
            let i = p.i;
            if p.left == 0 {
                if self.key[i] & LOADED != 0 || self.cnt[i] == 0 || !self.touches(i, &a) {
                    p.i += 1;
                    continue;
                }
                let at = self.offset(i);
                let t = Take::new(&self.arena[at..at + self.len[i] as usize]);
                (p.at, p.code, p.range) = (t.at, t.code, t.range);
                self.odds = pageodds::START;
                p.ctx = Ctx::new();
                p.rec = EMPTY_REC;
                p.left = self.cnt[i];
            }
            let (_, hcx, hcz) = self.place(i);
            let at = self.offset(i);
            let mut io = Take { src: &self.arena[at..at + self.len[i] as usize], at: p.at, code: p.code, range: p.range };
            while p.left > 0 && work > 0 {
                code(&mut io, &mut self.odds, &mut p.ctx, hcx, hcz, &mut p.rec);
                work -= if encodable(&p.rec) { give(&p.rec) } else { 1 };
                p.left -= 1;
            }
            (p.at, p.code, p.range) = (io.at, io.code, io.range);
            if p.left > 0 {
                return false;
            }
            p.i += 1;
            if work <= 0 {
                return false;
            }
        }
        let hot = &self.hot;
        let end = hot.dim_end(a.dim);
        let mut hcx = (a.x0 - MAX_EXT) >> 4;
        while hcx <= cx {
            if let Some((lo, hi)) = hot.window(hcx, a.x0, a.z0, a.z1) {
                let mut i = hot.lower_bound_home(a.dim, hcx, lo);
                while i < end {
                    let r = hot.get_rec(i);
                    if (r.x0 >> 4) != hcx || (r.z0 >> 4) > hi {
                        break;
                    }
                    give(&r);
                    i += 1;
                }
            }
            hcx += 1;
        }
        p.on = false;
        true
    }

    /// Every edited cell, as `Edits::for_each`.
    pub fn for_each<F: FnMut(u8, i32, i32, i32, u8)>(&mut self, mut f: F) {
        self.for_kinds(ALL, &mut f)
    }

    /// Every edited cell in the pages that hold a block with one of these tags.
    #[optimize(size)]
    pub fn for_kinds(&mut self, tags: u8, f: &mut dyn FnMut(u8, i32, i32, i32, u8)) {
        self.visit(&NOWHERE, tags, f)
    }

    #[inline(never)]
    #[optimize(size)]
    fn visit(&mut self, a: &Area, tags: u8, f: &mut dyn FnMut(u8, i32, i32, i32, u8)) {
        let mut i = 0;
        while i < self.np {
            let (dim, _, _) = self.place(i);
            let mut one = |r: &Rec| cells(r, &mut |x, y, z| f(dim, x, y, z, r.blk));
            if self.key[i] & LOADED == 0 && (tags == ALL || self.tags[i] & tags != 0 || self.touches(i, a)) {
                self.unpack(i, &mut one);
            }
            if self.key[i] & (LOADED | DIRTY) != 0 {
                let (a, b) = self.span(i);
                let mut k = a;
                while k < b {
                    one(&self.hot.get_rec(k));
                    k += 1;
                }
            }
            i += 1;
        }
    }

    /// Look for a cell of `blk` that `is` accepts, from page `from` on, in the
    /// pages that hold a block with one of these tags. It stops after about
    /// `work` records; `More` is where to go on.
    #[inline(never)]
    #[optimize(size)]
    pub fn find_cell(
        &mut self,
        tags: u8,
        blk: u8,
        from: usize,
        work: usize,
        is: &mut dyn FnMut(u8, i32, i32, i32) -> bool,
    ) -> Find {
        let mut hit = Find::None;
        let (mut i, mut done) = (from, 0);
        while i < self.np {
            if done >= work {
                return Find::More(i);
            }
            let (dim, _, _) = self.place(i);
            let mut one = |r: &Rec| {
                if r.blk == blk {
                    cells(r, &mut |x, y, z| {
                        if is(dim, x, y, z) {
                            hit = Find::At(dim, x, y, z);
                        }
                    });
                }
            };
            if self.key[i] & LOADED == 0 && self.tags[i] & tags != 0 {
                done += self.cnt[i] as usize * 4; // unpacking is the slow part
                self.unpack(i, &mut one);
            }
            if self.key[i] & (LOADED | DIRTY) != 0 {
                let (a, b) = self.span(i);
                done += b - a;
                let mut k = a;
                while k < b {
                    one(&self.hot.get_rec(k));
                    k += 1;
                }
            }
            if hit != Find::None {
                return hit;
            }
            done += 4;
            i += 1;
        }
        Find::None
    }

    /// Records in each page.
    #[cfg(not(target_arch = "mips"))]
    pub fn counts(&self) -> &[u16] {
        &self.cnt[..self.np]
    }

    /// Pages the world is cut into.
    #[cfg(not(target_arch = "mips"))]
    pub fn pages(&self) -> usize {
        self.np
    }

    /// Every protected chunk.
    #[cfg(not(target_arch = "mips"))]
    pub fn for_protected(&self, mut f: impl FnMut(u8, i32, i32)) {
        for i in 0..self.np {
            let (dim, hcx, hcz) = self.place(i);
            for k in 0..4 {
                if self.is_protected(dim, hcx, hcz + k) {
                    f(dim, hcx, hcz + k);
                }
            }
        }
    }

    /// Every edited cell of the pages that reach into an area, and of any
    /// others that hold a block with one of these tags.
    #[optimize(size)]
    pub fn for_near(&mut self, dim: u8, x0: i32, x1: i32, z0: i32, z1: i32, tags: u8, f: &mut dyn FnMut(u8, i32, i32, i32, u8)) {
        self.visit(&Area { dim, x0, x1, z0, z1 }, tags, f)
    }

    // ---- Saving ----

    /// Write the whole world's edits; 0 if they do not fit `out` or the card.
    ///
    /// MARK, pages u16, packed bytes u32, checksum u32, then a page a line of
    /// key step, bytes and records (7 bits a byte), protection with a flag for
    /// the reach, tags and reach, and then the packed pages in the same order.
    #[inline(never)]
    #[optimize(size)]
    pub fn write(&mut self, out: &mut [u8], tick: &mut dyn FnMut(usize)) -> usize {
        if !self.flush(tick) || self.used + 12 + self.np * 14 > out.len() {
            return 0;
        }
        out[..2].copy_from_slice(&MARK.to_le_bytes());
        out[2..4].copy_from_slice(&(self.np as u16).to_le_bytes());
        out[4..8].copy_from_slice(&(self.used as u32).to_le_bytes());
        let mut at = 12;
        let mut last = 0;
        let mut i = 0;
        while i < self.np {
            let k = self.key[i];
            for v in [(k >> FLAGS) - last, self.len[i] as u32, self.cnt[i] as u32] {
                let mut v = v;
                while v > 127 {
                    out[at] = v as u8 | 128;
                    at += 1;
                    v >>= 7;
                }
                out[at] = v as u8;
                at += 1;
            }
            last = k >> FLAGS;
            let far = self.far[i];
            let long = far != [0; 3];
            out[at] = (k / PROT) as u8 & 15 | (long as u8) << 4;
            out[at + 1] = self.tags[i];
            at += 2;
            if long {
                out[at..at + 3].copy_from_slice(&far);
                at += 3;
            }
            i += 1;
        }
        out[at..at + self.used].copy_from_slice(&self.arena[..self.used]);
        at += self.used;
        if at > self.limit() {
            return 0;
        }
        let sum = checksum(&out[12..at]);
        out[8..12].copy_from_slice(&sum.to_le_bytes());
        at
    }

    /// The length of a whole section of `write`'s, or None.
    #[inline(never)]
    #[optimize(size)]
    pub fn check(src: &[u8]) -> Option<usize> {
        Self::walk(src, |_, _| {})
    }

    /// Read the table of a section: `f(page index, line)` for each page.
    #[inline(never)]
    #[optimize(size)]
    fn walk(src: &[u8], mut f: impl FnMut(usize, &Line)) -> Option<usize> {
        if src.len() < 12 || src[..2] != MARK.to_le_bytes() {
            return None;
        }
        let np = u16::from_le_bytes([src[2], src[3]]) as usize;
        let used = u32::from_le_bytes([src[4], src[5], src[6], src[7]]) as usize;
        if np > PAGE_ROOM || used > ROOM {
            return None;
        }
        let mut at = 12;
        let (mut key, mut sum) = (0u32, 0usize);
        let mut i = 0;
        while i < np {
            let mut v = [0u32; 3];
            for w in v.iter_mut() {
                let mut sh = 0;
                loop {
                    let b = *src.get(at)?;
                    at += 1;
                    *w |= ((b & 127) as u32) << sh;
                    sh += 7;
                    if b < 128 {
                        break;
                    }
                    if sh > 21 {
                        return None;
                    }
                }
            }
            let head = src.get(at..at + 2)?;
            at += 2;
            let mut far = [0; 3];
            if head[0] & 16 != 0 {
                far.copy_from_slice(src.get(at..at + 3)?);
                at += 3;
            }
            if i > 0 && v[0] == 0 || v[1] > u16::MAX as u32 || v[2] as usize > CAP {
                return None;
            }
            key += v[0];
            if key >= 3 << 20 {
                return None;
            }
            f(i, &Line { key, len: v[1] as u16, cnt: v[2] as u16, prot: head[0] & 15, tags: head[1], far, at: sum });
            sum += v[1] as usize;
            i += 1;
        }
        let end = at + used;
        if sum != used || end > src.len() {
            return None;
        }
        let want = u32::from_le_bytes([src[8], src[9], src[10], src[11]]);
        (checksum(&src[12..end]) == want).then_some(end)
    }

    /// Replace the world with a section's.
    #[inline(never)]
    #[optimize(size)]
    pub fn read(&mut self, src: &[u8]) -> Option<usize> {
        let end = Self::check(src)?;
        self.clear();
        Self::walk(src, |i, l| {
            self.key[i] = l.key << FLAGS | l.prot as u32 * PROT;
            self.len[i] = l.len;
            self.cnt[i] = l.cnt;
            self.far[i] = l.far;
            self.tags[i] = l.tags;
            self.used = l.at + l.len as usize;
            self.np = i + 1;
        });
        self.arena[..self.used].copy_from_slice(&src[end - self.used..end]);
        Some(end)
    }

    /// Replace the world with a save's from before pages (format 30 and older).
    #[inline(never)]
    #[optimize(size)]
    pub fn read_old(&mut self, src: &[u8], fix: fn(u8) -> u8) -> Option<usize> {
        self.clear();
        self.append_old(src, fix)
    }

    /// `read_old` on top of what is there; the two may not overlap.
    #[optimize(size)]
    pub fn append_old(&mut self, src: &[u8], fix: fn(u8) -> u8) -> Option<usize> {
        let mut part = super::Part::default();
        loop {
            let Some(n) = self.hot.read_packed_part(src, fix, &mut part) else {
                self.clear();
                return None;
            };
            self.adopt();
            if !part.more {
                return Some(n);
            }
            // More than fits unpacked: pack all of it and go on. A page cut in
            // two here is joined when the rest of it is packed.
            let mut i = self.np;
            while i > 0 {
                i -= 1;
                if self.key[i] & LOADED != 0 && !self.evict(i) {
                    self.clear();
                    return None;
                }
            }
        }
    }

    /// Give every record in `hot` its page, and the page its protected chunks.
    #[optimize(size)]
    fn adopt(&mut self) {
        let mut dim = 0;
        while dim < 3 {
            let mut i = self.hot.dim_start(dim);
            let end = self.hot.dim_end(dim);
            let mut last = !0;
            while i < end {
                let r = self.hot.get_rec(i);
                let k = page_key(dim, r.x0 >> 4, r.z0 >> 4);
                if k != last {
                    last = k;
                    if let Some(i) = self.page(k) {
                        self.key[i] |= DIRTY;
                    }
                }
                i += 1;
            }
            dim += 1;
        }
        while self.hot.pn > 0 {
            let p = self.hot.pn - 1;
            self.hot.pn = p;
            let (d, x, z) = (self.hot.pdim[p], self.hot.pcx[p] as i32, self.hot.pcz[p] as i32);
            self.protect(d, x, z, true);
        }
        self.hot.touched_n = 0;
        self.hot.touched_all = false;
    }

    /// Drop the pages of a section that hold nothing near a chunk `keep` wants,
    /// in place. The new length and records left.
    #[inline(never)]
    #[optimize(size)]
    pub fn prune(src: &mut [u8], mut keep: impl FnMut(u8, i32, i32) -> bool) -> Option<Pruned> {
        let end = Self::check(src)?;
        let np = u16::from_le_bytes([src[2], src[3]]) as usize;
        let used = u32::from_le_bytes([src[4], src[5], src[6], src[7]]) as usize;
        let body = end - used;
        // Table lines only ever get longer by a longer key step, and a dropped
        // line's own bytes are more than that, so writing never passes reading.
        let (mut from, mut to) = (12, 12);
        let (mut key, mut last) = (0u32, 0u32);
        let (mut left, mut records) = (0usize, 0usize);
        let (mut data, mut kept) = (body, 0usize);
        let mut i = 0;
        while i < np {
            let mut v = [0u32; 3];
            let start_rest;
            let mut rest = 0;
            for (j, w) in v.iter_mut().enumerate() {
                let mut sh = 0;
                loop {
                    let b = src[from];
                    from += 1;
                    *w |= ((b & 127) as u32) << sh;
                    sh += 7;
                    if b < 128 {
                        break;
                    }
                }
                if j == 0 {
                    rest = from;
                }
            }
            start_rest = rest;
            let long = src[from] & 16 != 0;
            let far = if long { [src[from + 2], src[from + 3], src[from + 4]] } else { [0; 3] };
            from += if long { 5 } else { 2 };
            key += v[0];
            let dim = (key >> 20) as u8;
            let hcx = (key >> 9 & 0x7FF) as i32 + (WORLD_MIN >> 4);
            let hcz = ((key & 0x1FF) as i32 + (WORLD_MIN >> (4 + PZ))) << PZ;
            let mut want = false;
            let mut cx = hcx;
            while cx <= (hcx * 16 + 15 + far[0] as i32) >> 4 && !want {
                let mut cz = (hcz * 16 - far[2] as i32) >> 4;
                while cz <= (hcz * 16 + 63 + far[1] as i32) >> 4 && !want {
                    want = keep(dim, cx, cz);
                    cz += 1;
                }
                cx += 1;
            }
            if want {
                let mut step = key - last;
                last = key;
                while step > 127 {
                    src[to] = step as u8 | 128;
                    to += 1;
                    step >>= 7;
                }
                src[to] = step as u8;
                to += 1;
                src.copy_within(start_rest..from, to);
                to += from - start_rest;
                src.copy_within(data..data + v[1] as usize, body + kept);
                kept += v[1] as usize;
                left += 1;
                records += v[2] as usize;
            }
            data += v[1] as usize;
            i += 1;
        }
        src.copy_within(body..body + kept, to);
        let len = to + kept;
        src[2..4].copy_from_slice(&(left as u16).to_le_bytes());
        src[4..8].copy_from_slice(&(kept as u32).to_le_bytes());
        let sum = checksum(&src[12..len]);
        src[8..12].copy_from_slice(&sum.to_le_bytes());
        Some(Pruned { len, records })
    }
}

/// Counts instead of coding, to work out the starting odds.
#[cfg(not(target_arch = "mips"))]
struct Tally<'a>(&'a mut [[u32; 2]; ODDS]);

#[cfg(not(target_arch = "mips"))]
impl Bits for Tally<'_> {
    fn bit(&mut self, _odds: &mut [u16; ODDS], at: usize, b: u32) -> u32 {
        self.0[at][b as usize] += 1;
        b
    }
    fn raw(&mut self, b: u32) -> u32 {
        b
    }
}

/// Add a store's records to the counts `train_odds` makes the odds from.
#[cfg(not(target_arch = "mips"))]
pub fn tally(e: &Edits, counts: &mut [[u32; 2]; ODDS]) {
    let mut odds = [HALF; ODDS];
    let mut dim = 0;
    while dim < 3 {
        let mut c = Ctx::new();
        let mut last = !0;
        for i in e.dim_start(dim)..e.dim_end(dim) {
            let mut r = e.get_rec(i);
            let (x, z) = (r.x0 >> 4, r.z0 >> 4);
            let k = page_key(dim, x, z);
            if k != last {
                c = Ctx::new();
                last = k;
            }
            code(&mut Tally(counts), &mut odds, &mut c, x, z & !3, &mut r);
        }
        dim += 1;
    }
}

/// A page in a saved section's table.
struct Line {
    key: u32,
    len: u16,
    cnt: u16,
    prot: u8,
    tags: u8,
    far: [u8; 3],
    at: usize,
}

/// Two running sums, so that swapped bytes show.
#[optimize(size)]
fn checksum(b: &[u8]) -> u32 {
    let (mut a, mut c) = (1u32, 0u32);
    for &v in b {
        a = a.wrapping_add(v as u32);
        c = c.wrapping_add(a).rotate_left(1);
    }
    c ^ a << 8
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::{BTreeMap, BTreeSet};

    type Cells = BTreeMap<(u8, i32, i32, i32), u8>;

    struct Rng(u32);
    impl Rng {
        fn up(&mut self, n: u32) -> i32 {
            self.0 ^= self.0 << 13;
            self.0 ^= self.0 >> 17;
            self.0 ^= self.0 << 5;
            (self.0 >> 3) as i32 % n as i32
        }
    }

    /// Tagged as the game does it: most blocks have none.
    fn store() -> Box<Store> {
        let mut s = Box::new(Store::new());
        s.tag = Some(|b| (b == 7) as u8);
        s
    }

    fn all(s: &mut Store) -> Cells {
        let mut m = Cells::new();
        s.for_each(|d, x, y, z, b| {
            assert_eq!(m.insert((d, x, y, z), b), None, "cell twice: {d} {x} {y} {z}");
        });
        m
    }

    fn copy(s: &mut Store) -> Box<Store> {
        let mut out = vec![0; LIMIT + 32_768];
        let n = s.write(&mut out, &mut |_| {});
        assert!(n > 0);
        let mut t = store();
        t.hot.held_back = s.hot.held_back;
        assert_eq!(t.read(&out[..n]), Some(n));
        t
    }

    /// The table, the arena and `hot` have to agree with each other.
    fn sound(s: &Store) {
        assert_eq!(s.used, s.len[..s.np].iter().map(|&n| n as usize).sum::<usize>());
        let mut homes = BTreeSet::new();
        let mut seen = 0;
        for i in 0..s.np {
            assert!(i == 0 || s.key[i - 1] >> FLAGS < s.key[i] >> FLAGS);
            let (a, b) = s.span(i);
            assert!(a == b || s.key[i] & (LOADED | DIRTY) != 0, "records in a page that is packed");
            seen += b - a;
            for k in a..b {
                let r = s.hot.get_rec(k);
                homes.insert((s.place(i).0, r.x0 >> 4, r.z0 >> 4));
            }
        }
        assert_eq!(seen, s.hot.n, "records without a page");
        assert_eq!(homes.len(), s.hot.nck);
    }

    /// Building, digging and blasting all over a wide world while walking
    /// through it, against a plain map, with room for `hot` records unpacked.
    fn play(seed: u32, hot: usize, steps: usize) {
        let mut rng = Rng(seed);
        let mut s = store();
        s.hot.held_back = CAP - hot;
        let mut m = Cells::new();
        let (mut px, mut pz, mut dim) = (-5, 3, 0u8);
        for step in 0..steps {
            px += rng.up(25) - 12;
            pz += rng.up(25) - 12;
            if rng.up(400) == 0 {
                px = rng.up(600) - 300;
                pz = rng.up(600) - 300;
            }
            if rng.up(500) == 0 {
                dim = rng.up(3) as u8;
            }
            for _ in 0..rng.up(6) {
                // Every third world is never packed away: the records alone.
                if seed % 3 != 0 {
                    s.tick(dim, px, pz, usize::MAX);
                }
            }
            // Mostly beside the player; now and then something far off.
            let r = if rng.up(20) == 0 { 200 } else { 20 };
            let (x, z) = (px + rng.up(2 * r) - r as i32, pz + rng.up(2 * r) - r as i32);
            let high = rng.up(4) == 0;
            let y = rng.up(if high { 128 } else { 6 });
            let b = [0, 0, 1, 1, 5, 9, 200][rng.up(7) as usize];
            match rng.up(12) {
                0 => {
                    // A wall or floor laid block by block, long enough to cross pages.
                    let (ax, az, ay) = [(1, 0, 0), (0, 1, 0), (0, 0, 1), (1, 1, 0), (1, -1, 0), (1, 0, 1)][rng.up(6) as usize];
                    let n = 1 + rng.up(120);
                    let thick = 1 + rng.up(3);
                    for w in 0..thick {
                        for t in 0..n {
                            let c = (x + ax * t + az * w, y + ay * t, z + az * t + ax * w);
                            if c.1 < MAX_Y && s.has_room_for(dim, c.0, c.1, c.2) && s.record(dim, c.0, c.1, c.2, b) {
                                m.insert((dim, c.0, c.1, c.2), b);
                            }
                        }
                    }
                }
                1 => {
                    // A crater: whole runs where nothing is logged, else cell by cell.
                    let mut runs = Vec::new();
                    for cx in x >> 4..=(x + 6) >> 4 {
                        for cz in z >> 4..=(z + 6) >> 4 {
                            for rx in x.max(cx * 16)..=(x + 6).min(cx * 16 + 15) {
                                let (a, e) = (z.max(cz * 16), (z + 6).min(cz * 16 + 15));
                                runs.push(Run { x: rx as i16, z: a as i16, y0: 40, y1: 44, dz: (e - a) as u8 });
                            }
                        }
                    }
                    let mut hit = vec![false; runs.len()];
                    s.runs_overlap_flags(dim, &runs, 0, &mut hit);
                    let clean: Vec<Run> = runs.iter().zip(&hit).filter(|(_, h)| !**h).map(|(r, _)| *r).collect();
                    for (r, h) in runs.iter().zip(&hit) {
                        let touched = (r.y0..=r.y1).any(|y| (0..=r.dz as i32).any(|d| m.contains_key(&(dim, r.x as i32, y as i32, r.z as i32 + d))));
                        assert!(!touched || *h, "crater run over an edit");
                    }
                    if s.record_runs(dim, &clean, 0) {
                        for r in &clean {
                            for y in r.y0..=r.y1 {
                                for d in 0..=r.dz as i32 {
                                    m.insert((dim, r.x as i32, y as i32, r.z as i32 + d), 0);
                                }
                            }
                        }
                    }
                }
                2 => {
                    s.merge_pending(8);
                }
                3 => {
                    let (cx, cz) = (x >> 4, z >> 4);
                    let mut got = Cells::new();
                    s.for_chunk(dim, cx, cz, |lx, ly, lz, b| {
                        assert_eq!(got.insert((dim, cx * 16 + lx as i32, ly as i32, cz * 16 + lz as i32), b), None);
                    });
                    let want: Cells = m.iter().filter(|(k, _)| k.0 == dim && k.1 >> 4 == cx && k.3 >> 4 == cz).map(|(k, v)| (*k, *v)).collect();
                    assert_eq!(got, want, "chunk {cx} {cz} at step {step}");
                    if rng.up(8) == 0 {
                        let had = want.len();
                        let cleared = s.clear_chunk(dim, cx, cz);
                        assert!(cleared == had || cleared == 0);
                        if cleared > 0 {
                            m.retain(|k, _| !(k.0 == dim && k.1 >> 4 == cx && k.3 >> 4 == cz));
                        }
                    }
                }
                4 => {
                    let (cx, cz) = (x >> 4, z >> 4);
                    // Terrain that is stone below 3: what matches it is forgotten.
                    s.sync_chunk(dim, cx, cz, |c, b| !(b == 1 && c >> 8 < 3));
                    let mut left = BTreeSet::new();
                    s.for_chunk(dim, cx, cz, |lx, ly, lz, _| {
                        left.insert((dim, cx * 16 + lx as i32, ly as i32, cz * 16 + lz as i32));
                    });
                    m.retain(|k, b| !(k.0 == dim && k.1 >> 4 == cx && k.3 >> 4 == cz && *b == 1 && k.2 < 3) || left.contains(k));
                }
                _ => {
                    assert_eq!(s.get(dim, x, y, z), m.get(&(dim, x, y, z)).copied(), "get at step {step}");
                    if s.has_room_for(dim, x, y, z) && s.record(dim, x, y, z, b) {
                        m.insert((dim, x, y, z), b);
                    }
                }
            }
            if step % 500 == 499 {
                s.settle();
                sound(&s);
                assert!(all(&mut s) == m, "seed {seed} step {step}");
                let mut t = copy(&mut s);
                sound(&t);
                assert!(all(&mut t) == m, "seed {seed} step {step}, saved");
                if rng.up(2) == 0 {
                    s = t;
                }
            }
        }
        assert!(m.len() > 5_000, "{}", m.len());
    }

    #[test]
    fn a_paged_world_holds_what_a_plain_map_does() {
        std::thread::scope(|t| {
            for seed in 1..=12u32 {
                t.spawn(move || play(seed * 7919, if seed % 2 == 0 { 700 } else { 9_000 }, 6_000));
            }
        });
    }

    #[test]
    fn every_record_shape_survives_packing() {
        let mut rng = Rng(99);
        let mut s = store();
        let mut want = Vec::new();
        for _ in 0..4_000 {
            let r = if rng.up(3) == 0 {
                let (sx, sy, sz) = LINE_DIRS[rng.up(10) as usize];
                let n = 1 + rng.up(127);
                let (x0, z0, y0) = (rng.up(32_000) - 16_000, rng.up(32_000) - 16_000, rng.up(128));
                let dir = LINE_DIRS.iter().position(|d| *d == (sx, sy, sz)).unwrap();
                let kind = if rng.up(2) == 0 && ribbon_dir_ok(dir) { 2 + rng.up(15) as u8 } else { 1 };
                Rec { x0, z0, y0, x1: x0 + sx * n, y1: y0 + sy * n, z1: z0 + sz * n, blk: rng.up(256) as u8, kind }
            } else {
                let (x0, z0, y0) = (rng.up(32_000) - 16_384, rng.up(32_000) - 16_384, rng.up(128));
                Rec { x0, z0, y0, x1: x0 + rng.up(128), z1: z0 + rng.up(128), y1: y0 + rng.up(128 - y0 as u32), blk: rng.up(256) as u8, kind: 0 }
            };
            if !encodable(&r) || s.np + 1 >= PAGES {
                continue;
            }
            let dim = rng.up(3) as u8;
            let pos = s.hot.lower_bound_rec(dim, &r);
            if pos < s.hot.dim_end(dim) && key(&s.hot.get_rec(pos)) == key(&r) {
                continue;
            }
            s.hot.insert_raw(dim, pos, &r);
            s.settle();
        }
        for i in 0..s.hot.n {
            want.push(s.hot.raw(i));
        }
        assert!(want.len() > 1_200);
        let mut t = copy(&mut s);
        for i in 0..t.np {
            assert!(t.load(i));
        }
        let got: Vec<_> = (0..t.hot.n).map(|i| t.hot.raw(i)).collect();
        assert_eq!(got, want);
    }

    #[test]
    fn protection_and_reach_survive_a_save_and_damage_is_refused() {
        let mut s = store();
        for x in 0..100 {
            s.record(0, x, 5, 7, 3);
        }
        s.record(1, -300, 9, 40, 4);
        assert!(!s.set_protected(0, 40, 40, true));
        assert!(s.set_protected(0, 3, 0, true));
        assert!(s.set_protected(1, -19, 2, true));
        let mut t = copy(&mut s);
        assert!(t.is_protected(0, 3, 0) && t.is_protected(1, -19, 2) && !t.is_protected(0, 2, 0));
        assert_eq!(t.get(0, 99, 5, 7), Some(3));
        t.tick(0, 5_000, 5_000, usize::MAX);
        while t.tick(0, 5_000, 5_000, usize::MAX) {}
        assert_eq!(t.hot.len(), 0);
        assert!(t.is_protected(0, 3, 0));
        t.clear_chunk(0, 3, 0);
        assert!(!t.is_protected(0, 3, 0));
        assert_eq!((t.get(0, 47, 5, 7), t.get(0, 48, 5, 7), t.get(0, 64, 5, 7)), (Some(3), None, Some(3)));
        let mut out = vec![0; LIMIT + 32_768];
        let n = s.write(&mut out, &mut |_| {});
        for i in 0..n {
            for bit in [1, 128] {
                out[i] ^= bit;
                assert_eq!(Store::check(&out[..n]), None, "byte {i}");
                out[i] ^= bit;
            }
            assert_eq!(Store::check(&out[..i]), None);
        }
        assert_eq!(Store::check(&out[..n]), Some(n));
    }

    #[test]
    fn a_big_world_goes_past_the_card_and_comes_back_whole() {
        let mut s = store();
        s.big = true;
        let mut rng = Rng(11);
        let mut m = Cells::new();
        // One patch at a time, as a player builds.
        for patch in 0..700 {
            let (px, pz) = ((patch % 28) * 40 - 560, (patch / 28) * 72 - 900);
            while s.tick(0, px, pz, usize::MAX) {}
            for _ in 0..200 {
                let (x, y, z, b) = (px + rng.up(32), rng.up(60), pz + rng.up(32), rng.up(60) as u8);
                assert!(s.record(0, x, y, z, b), "refused in patch {patch} at {} bytes", s.bytes());
                m.insert((0, x, y, z), b);
            }
        }
        assert!(s.flush(&mut |_| {}));
        assert!(s.bytes() > 2 * LIMIT && !s.fits_ps1(), "{} bytes", s.bytes());
        sound(&s);
        let mut out = vec![0; ROOM + 32_768];
        let n = s.write(&mut out, &mut |_| {});
        assert!(n > 0);
        let mut t = store();
        t.big = true;
        assert_eq!(t.read(&out[..n]), Some(n));
        assert!(all(&mut t) == m, "cells lost or changed");
        // Each chunk is told of once, and their sizes come to the whole.
        let mut u = store();
        u.big = true;
        u.read(&out[..n]);
        let (mut told, mut sum) = (BTreeSet::new(), 0);
        u.chunk_sizes(&mut |c, bytes, _| {
            assert!(told.insert(c));
            sum += bytes;
        });
        assert!(m.keys().filter(|c| told.contains(&(c.0, c.1 >> 4, c.3 >> 4))).count() > m.len() / 2);
        assert!(sum >= u.bytes() && sum < u.bytes() * 11 / 10, "{sum} of {}", u.bytes());
        // The same world under the console's limit is neither saved nor added to.
        t.big = false;
        assert_eq!(t.write(&mut out, &mut |_| {}), 0);
        assert!(!t.record(0, 5_000, 5, 5_000, 3));
    }

    #[test]
    fn damaged_pages_never_leave_the_arrays() {
        let mut s = store();
        let mut rng = Rng(5);
        for _ in 0..3_000 {
            s.record(0, rng.up(64), rng.up(128), rng.up(64), rng.up(200) as u8);
        }
        s.flush(&mut |_| {});
        for i in 0..s.used {
            s.arena[i] = rng.up(256) as u8;
        }
        while s.np > 0 && s.key[0] & LOADED != 0 {
            s.key[0] &= !(LOADED | DIRTY);
            s.key[..].rotate_left(1);
            s.np -= 1;
        }
        let mut n = 0;
        for i in 0..4 {
            s.cnt[i] = 5_000;
            s.key[i] = page_key(0, 0, i as i32 * 4) << FLAGS;
            s.np = 4;
            s.unpack(i, &mut |_| n += 1);
        }
        assert!(n > 0);
    }

    #[test]
    fn pruning_keeps_the_pages_near_the_chunks_asked_for() {
        let mut s = store();
        for i in 0..60 {
            for x in 0..40 {
                s.record(0, i * 100 + x, 5 + i % 3, i * 37, 3);
            }
        }
        let mut out = vec![0; LIMIT + 32_768];
        let n = s.write(&mut out, &mut |_| {});
        let whole = all(&mut s);
        let keep = |d: u8, x: i32, z: i32| d == 0 && (x, z) == (1_015 >> 4, 370 >> 4) || (x, z) == (3_039 >> 4, 1_110 >> 4);
        let p = Store::prune(&mut out[..n], keep).unwrap();
        assert!(p.len < n / 4);
        let mut t = store();
        assert_eq!(t.read(&out[..p.len]), Some(p.len));
        assert_eq!(t.len(), p.records);
        let left = all(&mut t);
        for (k, b) in &whole {
            if keep(k.0, k.1 >> 4, k.3 >> 4) {
                assert_eq!(left.get(k), Some(b));
            }
        }
        assert!(left.iter().all(|(k, b)| whole.get(k) == Some(b)));
    }

    #[test]
    fn a_far_cell_is_found_a_few_pages_at_a_time() {
        let mut s = store();
        s.tag = Some(|b| (b == 44) as u8 * 8);
        for i in 0..60 {
            for x in 0..30 {
                s.record(0, i * 90 + x * 2, 5 + i % 3, i * 41, 3);
            }
        }
        let want = [(0, 7, 9, 3), (0, 5_000, 60, -900), (2, -3_000, 11, 4_000)];
        for (d, x, y, z) in want {
            assert!(s.record(d, x, y, z, 44));
        }
        s.tick(0, 2_000, 2_000, 1 << 20);
        for at in want.into_iter().chain([(1, 0, 0, 0)]) {
            let (mut from, mut steps) = (0, 0);
            let got = loop {
                steps += 1;
                match s.find_cell(8, 44, from, 100, &mut |d, x, y, z| (d, x, y, z) == at) {
                    Find::More(i) => from = i,
                    got => break got,
                }
            };
            let (d, x, y, z) = at;
            assert_eq!(got, if d == 1 { Find::None } else { Find::At(d, x, y, z) });
            assert!(steps < 40);
        }
    }

    #[test]
    fn a_world_from_before_pages_loads_whole_through_a_small_window() {
        let mut old = Box::new(Edits::new());
        let mut rng = Rng(4242);
        let mut want = Cells::new();
        for i in 0..7_000 {
            // Neighbouring cells, long diagonals and boxes over the page seams.
            let (dim, x, z) = ((i % 7 == 0) as u8, rng.up(400) - 200, rng.up(400) - 200);
            let (y, b) = (rng.up(120), rng.up(40) as u8);
            if old.record(dim, x, y, z, b) {
                want.insert((dim, x, y, z), b);
            }
        }
        for t in 0..60 {
            assert!(old.record(0, 400 + t, 5, 460 - t, 3));
            want.insert((0, 400 + t, 5, 460 - t), 3);
        }
        assert!(old.add_protected_loaded(0, 90, 90));
        let mut out = vec![0; 200_000];
        let n = old.write_packed(&mut out);
        assert_eq!(Edits::validate_packed(&out[..n]), Some(n));
        for room in [1_500, 4_000, CAP] {
            let mut s = store();
            s.hot.held_back = CAP - room;
            assert_eq!(s.read_old(&out[..n], |b| b), Some(n), "room {room}");
            s.settle();
            sound(&s);
            assert!(s.is_protected(0, 90, 90));
            assert_eq!(all(&mut s), want, "room {room}");
            assert_eq!(all(&mut copy(&mut s)), want, "room {room}, saved");
        }
    }

    #[test]
    fn a_full_world_says_so_and_still_saves() {
        let mut s = store();
        let mut rng = Rng(77);
        let mut n = 0;
        let mut wide = 0;
        // Noise packs worst of all; it has to be refused before the card overflows.
        while wide < 4_000 {
            wide += 1;
            let (cx, cz) = (wide % 30 * 16, wide / 30 * 64);
            s.tick(0, cx, cz, usize::MAX);
            for _ in 0..400 {
                let (x, y, z, b) = (cx + rng.up(16), rng.up(128), cz + rng.up(64), rng.up(200) as u8);
                if !s.has_room_for(0, x, y, z) {
                    wide = 4_000;
                    break;
                }
                assert!(s.record(0, x, y, z, b));
                n += 1;
            }
        }
        assert!(n > 20_000, "{n}");
        let t = copy(&mut s);
        assert_eq!(t.len(), s.len());
        eprintln!("noise: {n} cells, {} records in {} bytes", s.len(), s.bytes());
    }
}
