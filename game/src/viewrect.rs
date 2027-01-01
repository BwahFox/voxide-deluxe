//! The part of each block plane the camera sees, worked out once a frame.
//!
//! The view is a pyramid: the eye and the four corners of its far plane. It
//! meets each plane x = k, y = k or z = k in a convex shape whose corners lie
//! on the pyramid's eight edges, so stepping along the edges finds the
//! rectangle around that shape for every plane at once. A meshed face lies in
//! one such plane: outside the rectangle it cannot be on screen, and four small
//! compares say so where the exact test takes a GTE transform and a dozen
//! multiplies. Pure arithmetic, so the host tests check it with rustc.

/// Blocks each way from the camera's that a table covers.
pub const N: i32 = 2 * (crate::far::MAX_BLOCKS + 1) + 2;
pub use crate::far::{Cell, Long};
pub const LEN: usize = 2 * N as usize + 1;
/// Fixed point: 1024 to the block.
pub const ONE: i32 = 1024;
/// Rounding slack added on every side.
const SLACK: i32 = if N < 64 { 96 } else { 96 + 2 * N }; // the steps' rounding adds up

/// Cells seen on one plane, inclusive, counted from the camera's block. Empty
/// when `a0 > a1`.
#[derive(Copy, Clone)]
pub struct Rect {
    pub a0: Cell,
    pub a1: Cell,
    pub b0: Cell,
    pub b1: Cell,
}
pub const EMPTY: Rect = Rect { a0: Cell::MAX, a1: Cell::MIN, b0: Cell::MAX, b1: Cell::MIN };

/// `T[axis][k + N]`: the plane `axis` = k. `a` and `b` are the other two axes
/// in x, y, z order except that x-planes take y first (as the mesher does).
pub type Table = [[Rect; LEN]; 3];

const OTHER: [(usize, usize); 3] = [(1, 2), (0, 2), (0, 1)];

/// First and last plane of each axis with anything in view, counted like `k`.
pub type Spans = [(i32, i32); 3];

/// `eye` and the far `corners` (in order around the pyramid), in ONEths of a
/// block from the camera's block corner.
#[inline(never)]
#[cfg_attr(target_arch = "mips", optimize(speed))]
pub fn build(t: &mut Table, spans: &mut Spans, eye: [i32; 3], corners: &[[i32; 3]; 4]) {
    let mut axis = 0;
    while axis < 3 {
        // Only last frame's planes hold anything (all of them at boot).
        let (mut i, was) = spans[axis];
        let (mut first, mut end) = (i32::MAX, i32::MIN);
        let row = &mut t[axis];
        while i <= was {
            row[(i + N) as usize] = EMPTY;
            i += 1;
        }
        let (a, b) = OTHER[axis];
        let mut e = 0;
        while e < 8 {
            let p = &corners[e & 3];
            let q = if e < 4 { &eye } else { &corners[(e + 1) & 3] };
            let (lo, hi) = if p[axis] <= q[axis] { (p, q) } else { (q, p) };
            let mut k = (lo[axis] + ONE - 1) >> 10;
            let last = (hi[axis] >> 10).min(N);
            // The corners never lie outside the table (N), so `k` starts in it.
            if k <= last && k >= -N {
                first = first.min(k);
                end = end.max(last);
                let d = hi[axis] - lo[axis];
                let (da, db) = (hi[a] - lo[a], hi[b] - lo[b]);
                let (mut va, mut vb, mut sa, mut sb) = (lo[a], lo[b], 0, 0);
                if d != 0 {
                    let f = k * ONE - lo[axis];
                    va += (f as Long * da as Long / d as Long) as i32;
                    vb += (f as Long * db as Long / d as Long) as i32;
                    if k < last {
                        sa = da * ONE / d;
                        sb = db * ONE / d;
                    }
                }
                let mut at = (k + N) as usize;
                while k <= last {
                    let r = unsafe { row.get_unchecked_mut(at) };
                    let (l, h) = (((va - SLACK) >> 10) as Cell, ((va + SLACK) >> 10) as Cell);
                    if l < r.a0 {
                        r.a0 = l;
                    }
                    if h > r.a1 {
                        r.a1 = h;
                    }
                    let (l, h) = (((vb - SLACK) >> 10) as Cell, ((vb + SLACK) >> 10) as Cell);
                    if l < r.b0 {
                        r.b0 = l;
                    }
                    if h > r.b1 {
                        r.b1 = h;
                    }
                    va += sa;
                    vb += sb;
                    k += 1;
                    at += 1;
                }
            }
            e += 1;
        }
        spans[axis] = (first, end);
        axis += 1;
    }
}

/// Can a chunk be on screen whose middle is `zc` ahead and `xc` aside, on the
/// ground? `below` and `above` are the camera's height over the world's floor and
/// under its top; `sp` and `cp` the pitch (q12, `sp` < 0 looks down), `t` the
/// view's half width over its distance as a fraction. All in one unit, of which
/// a chunk is 16 * `block`. A camera that looks down from high up sees wider on
/// the ground than its cone straight ahead: the pitch turns height into depth.
#[inline(always)]
pub fn chunk_seen(
    (zc, xc): (i32, i32),
    (below, above): (i32, i32),
    (sp, cp): (i32, i32),
    t: (i32, i32),
    block: i32,
) -> bool {
    let r = 12 * block; // from its middle to a corner, and some
    let tall = if sp < 0 { below } else { above }.max(0);
    let deep = (zc * cp + tall * sp.abs()) >> 12;
    // The most its round outline reaches over the cone's side:
    // sqrt(1 + t * t) <= 1 + t * t / 2.
    let side = r + r * t.0 / t.1 * t.0 / (2 * t.1);
    deep >= -r && xc.abs() - side <= deep * t.0 / t.1
}
