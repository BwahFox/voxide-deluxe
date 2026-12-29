//! Which 16-block-high sections of the loaded chunks can be seen from the
//! camera's, by following openings (cave culling). Pure data and no game state,
//! so the host tests walk it with rustc.
//!
//! A face is only ever meshed next to a cell that can be seen through, so a
//! straight line from the eye to a visible face crosses see-through cells only.
//! `connect` notes, for one section, which of its six sides are joined through
//! such cells; `walk` follows those joints outward. A straight line never turns
//! back on an axis, so each octant is walked on its own, away from the camera:
//! every section a line could reach is marked (nothing visible is ever dropped),
//! and a cave that would need a U-turn is not.

pub const SECTIONS: usize = 8;
/// Chunks each way from the camera's that `walk` covers.
pub const R: usize = 2;
pub const W: usize = 2 * R + 1;

/// Sides as the mesher numbers directions: +x, -x, +y, -y, +z, -z.
/// `Conn[side]` is the set of sides joined to it.
pub type Conn = [u8; 6];
pub const OPEN: Conn = [0x3F; 6];

/// Columns `lx + lz * 16`: the section's 16 cells, bit 0 lowest.
static mut SEE: [u16; 256] = [0; 256];
static mut FILL: [u16; 256] = [0; 256];
static mut QUEUE: [u8; 256] = [0; 256];

/// Every cell of `see` joined to `c` up and down the column.
#[inline(always)]
fn column(see: u32, c: u32) -> u32 {
    if see == 0xFFFF {
        return see;
    }
    let (mut g, mut p) = (c, see);
    g |= p & (g << 1);
    p &= p << 1;
    g |= p & (g << 2);
    p &= p << 2;
    g |= p & (g << 4);
    p &= p << 4;
    g |= p & (g << 8);
    p = see;
    g |= p & (g >> 1);
    p &= p >> 1;
    g |= p & (g >> 2);
    p &= p >> 2;
    g |= p & (g >> 4);
    p &= p >> 4;
    g | p & (g >> 8)
}

/// The joints of section `sec` of a chunk given its columns' see-through cells
/// (`lx + lz * 16`, bit = y).
///
/// # Safety
/// Uses module statics: one call at a time.
#[inline(never)]
#[optimize(size)]
pub unsafe fn connect(cols: *const [u32; 4], sec: usize) -> Conn {
    let see = core::ptr::addr_of_mut!(SEE) as *mut u16;
    let fill = core::ptr::addr_of_mut!(FILL) as *mut u16;
    let queue = core::ptr::addr_of_mut!(QUEUE) as *mut u8;
    let (mut all, mut any) = (0xFFFFu16, 0u16);
    let mut i = 0;
    while i < 256 {
        let v = ((*cols.add(i))[sec >> 1] >> ((sec & 1) * 16)) as u16;
        *see.add(i) = v;
        *fill.add(i) = 0;
        all &= v;
        any |= v;
        i += 1;
    }
    if all == 0xFFFF {
        return OPEN;
    }
    let mut out: Conn = [0; 6];
    if any == 0 {
        return out;
    }
    let mut seed = 0;
    while seed < 256 {
        let left = *see.add(seed) & !*fill.add(seed);
        if left == 0 {
            seed += 1;
            continue;
        }
        // One pocket: its lowest unfilled cell, then outward a column at a time.
        let mut sides = 0u8;
        let first = column(*see.add(seed) as u32, (left & left.wrapping_neg()) as u32) as u16;
        *fill.add(seed) |= first;
        *queue = seed as u8;
        // A column waits in the ring at most once per gain, and gains are
        // whole runs of cells: 255 waiting at once cannot happen before the
        // front has moved on (at most eight runs fit a column, and a column is
        // queued again only for a new one).
        let (mut head, mut len) = (0usize, 1usize);
        while len != 0 {
            let c = *queue.add(head) as usize;
            head = (head + 1) & 255;
            len -= 1;
            let f = *fill.add(c);
            let (x, z) = (c & 15, c >> 4);
            if f & 0x8000 != 0 {
                sides |= 1 << 2;
            }
            if f & 1 != 0 {
                sides |= 1 << 3;
            }
            let mut d = 0;
            while d < 4 {
                let (edge, side, n) = match d {
                    0 => (x == 15, 0, c + 1),
                    1 => (x == 0, 1, c.wrapping_sub(1)),
                    2 => (z == 15, 4, c + 16),
                    _ => (z == 0, 5, c.wrapping_sub(16)),
                };
                if edge {
                    sides |= 1 << side;
                } else {
                    let s = *see.add(n);
                    let old = *fill.add(n);
                    if f & s & !old != 0 {
                        *fill.add(n) = old | column(s as u32, (f & s) as u32) as u16;
                        if len == 256 {
                            return OPEN; // no room: claim nothing is hidden
                        }
                        *queue.add((head + len) & 255) = n as u8;
                        len += 1;
                    }
                }
                d += 1;
            }
        }
        let mut s = 0;
        while s < 6 {
            if sides >> s & 1 != 0 {
                out[s] |= sides;
            }
            s += 1;
        }
    }
    out
}

/// Mark in `out` (`(cz + R) * W + cx + R`, a bit per section) what the camera in
/// section `sec` of the middle chunk can see. `slot` names each chunk's row of
/// `conn`; 255 is a chunk without one, which hides nothing.
#[inline(never)]
#[optimize(size)]
pub fn walk(sec: usize, slot: &[u8; W * W], conn: &[[Conn; SECTIONS]], out: &mut [u8; W * W]) {
    *out = [0; W * W];
    let mut oct = 0;
    while oct < 8 {
        // The three ways out of a section in this octant, and the side of the
        // next one each comes in by.
        let (ox, oy, oz) = (oct & 1, 2 + (oct >> 1 & 1), 4 + (oct >> 2));
        // Sides entered by, one bit each: x, y, z.
        let mut came = [[0u8; SECTIONS]; (R + 1) * (R + 1)];
        came[0][sec] = 8;
        let mut dz = 0;
        while dz <= R {
            let mut dx = 0;
            while dx <= R {
                let k = dz * (R + 1) + dx;
                let cx = if ox == 0 { R + dx } else { R - dx };
                let cz = if oz == 4 { R + dz } else { R - dz };
                let at = cz * W + cx;
                let mut y = sec as i32;
                while y >= 0 && y < SECTIONS as i32 {
                    let e = came[k][y as usize];
                    if e != 0 {
                        out[at] |= 1 << y;
                        let mut exits = 0x3F;
                        if e & 8 == 0 && slot[at] != 255 {
                            let c = &conn[slot[at] as usize][y as usize];
                            exits = 0;
                            if e & 1 != 0 {
                                exits |= c[ox ^ 1];
                            }
                            if e & 2 != 0 {
                                exits |= c[oy ^ 1];
                            }
                            if e & 4 != 0 {
                                exits |= c[oz ^ 1];
                            }
                        }
                        if exits >> ox & 1 != 0 && dx < R {
                            came[k + 1][y as usize] |= 1;
                        }
                        if exits >> oz & 1 != 0 && dz < R {
                            came[k + R + 1][y as usize] |= 4;
                        }
                        let ny = y + if oy == 2 { 1 } else { -1 };
                        if exits >> oy & 1 != 0 && ny >= 0 && ny < SECTIONS as i32 {
                            came[k][ny as usize] |= 2;
                        }
                    }
                    y += if oy == 2 { 1 } else { -1 };
                }
                dx += 1;
            }
            dz += 1;
        }
        oct += 1;
    }
}
