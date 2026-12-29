//! Block shapes: the one table that says what a block that is not a whole cube
//! looks like, how it is picked and what it collides with.
//!
//! A shape is a few boxes in sixteenths of a block. Rendering, the crosshair
//! ray and collision all read the same boxes, so a door cannot look open and
//! block like a closed one. Facing is a quarter turn of a box laid out for
//! facing 0 (the block faces +Z), done here once; none of the renderers or the
//! physics know about facing.
//!
//! Face order everywhere is +X -X +Y -Y +Z -Z.
//!
//! Plain data and integer maths, no allocation, so the host tests include this
//! file as it is.

use crate::bstate::{self, kind_of, state_of};
use crate::tex;
use crate::{
    BED, BUTTON, DOOR_C, FENCE, FENCE_GATE, LADDER, LEVER, PISTON, PISTON_HEAD, PLATE_S,
    PLATE_W, RAIL, REPEATER, RSTORCH, SIGN, SLAB, STAIRS_E, STAIRS_N, STAIRS_S, STAIRS_W, STICKY,
    TORCH, WIRE,
};

pub const MAX_PARTS: usize = 5;
/// A fence draws up to a post and two rails for each of its four sides; only
/// the renderer's fence path needs this many boxes.
pub const FENCE_PARTS: usize = 9;
/// Marks a face that is not drawn.
pub const NO_TILE: u8 = 0xFF;

/// How the texture sits on a part's side faces.
#[derive(Copy, Clone, PartialEq, Eq)]
pub enum Uv {
    /// Cut from the face's own extent, as a full block would wear the tile: a
    /// half-height slab shows half the tile.
    Auto,
    /// A narrow strip: sides read columns `u0..u1` over the part's own height,
    /// aligned to the bottom of the tile (a torch's stick and flame; a short
    /// torch keeps its flame and loses stick, so it starts at `top_v`); the top
    /// and bottom read `u0..u1` by `top_v..top_v + (u1 - u0)`.
    Strip { u0: u8, u1: u8, top_v: u8 },
}

#[derive(Copy, Clone)]
pub struct Part {
    /// Box in sixteenths: x0 y0 z0 x1 y1 z1.
    pub b: [u8; 6],
    pub tile: [u8; 6],
    pub uv: Uv,
    /// Quarter turns of the texture on the top and bottom faces (a rotated
    /// block's top is rotated with it).
    pub turn: u8,
}

pub const EMPTY: Part = Part {
    b: [0; 6],
    tile: [NO_TILE; 6],
    uv: Uv::Auto,
    turn: 0,
};

/// What the player's body does with the block.
#[derive(Copy, Clone, PartialEq, Eq, Debug)]
pub enum Solid {
    /// Walk through it (air, plants, dust, torches, ladders).
    No,
    /// A whole cube.
    Full,
    /// Collides with its `parts` only.
    Parts,
}

const fn part(b: [u8; 6], tile: [u8; 6]) -> Part {
    Part {
        b,
        tile,
        uv: Uv::Auto,
        turn: 0,
    }
}

/// All six faces wear `t`.
const fn all(t: u8) -> [u8; 6] {
    [t; 6]
}

/// Quarter turns of a horizontal direction index (0 +Z, 1 +X, 2 -Z, 3 -X)
/// onto a face index (+X -X +Y -Y +Z -Z).
const RING: [usize; 4] = [4, 0, 5, 1];

/// Turn a part laid out for facing 0 by `f` quarter turns about the cell's
/// vertical axis (+Z toward +X for f = 1).
fn turned(p: Part, f: u8) -> Part {
    let f = f & 3;
    if f == 0 {
        return p;
    }
    let [x0, y0, z0, x1, y1, z1] = p.b;
    // (x, z) of the two corners through the turn, then min and max.
    let map = |x: u8, z: u8| -> (u8, u8) {
        match f {
            1 => (z, 16 - x),
            2 => (16 - x, 16 - z),
            _ => (16 - z, x),
        }
    };
    let (ax, az) = map(x0, z0);
    let (bx, bz) = map(x1, z1);
    let mut tile = p.tile;
    // Horizontal faces move round the ring; +Y and -Y stay.
    let mut d = 0;
    while d < 4 {
        tile[RING[(d + f as usize) & 3]] = p.tile[RING[d]];
        d += 1;
    }
    Part {
        b: [ax.min(bx), y0, az.min(bz), ax.max(bx), y1, az.max(bz)],
        tile,
        uv: p.uv,
        turn: (p.turn + f) & 3,
    }
}

/// The box of a button (facing `f`) when it is in: half as deep.
pub fn press_in(p: &mut Part, f: u8) {
    match f & 3 {
        0 => p.b[5] = 1,
        1 => p.b[3] = 1,
        2 => p.b[2] = 15,
        _ => p.b[0] = 15,
    }
}

/// A part laid out facing up, turned to face `dir` (+X -X +Y -Y +Z -Z). Pistons
/// are symmetric about their axis, so a swap of axes does for a turn.
fn aimed(p: Part, dir: u8) -> Part {
    let [x0, y0, z0, x1, y1, z1] = p.b;
    let t = p.tile;
    // Faces: 0 +X, 1 -X, 2 +Y, 3 -Y, 4 +Z, 5 -Z.
    let (b, tile) = match dir {
        2 => return p,
        3 => (
            [x0, 16 - y1, z0, x1, 16 - y0, z1],
            [t[0], t[1], t[3], t[2], t[4], t[5]],
        ),
        4 => (
            [x0, z0, y0, x1, z1, y1],
            [t[0], t[1], t[4], t[5], t[2], t[3]],
        ),
        5 => (
            [x0, z0, 16 - y1, x1, z1, 16 - y0],
            [t[0], t[1], t[5], t[4], t[3], t[2]],
        ),
        0 => (
            [y0, x0, z0, y1, x1, z1],
            [t[2], t[3], t[0], t[1], t[4], t[5]],
        ),
        _ => (
            [16 - y1, x0, z0, 16 - y0, x1, z1],
            [t[3], t[2], t[0], t[1], t[4], t[5]],
        ),
    };
    Part {
        b,
        tile,
        uv: p.uv,
        turn: 0,
    }
}

fn push(out: &mut [Part], n: &mut usize, p: Part) {
    if *n < out.len() {
        out[*n] = p;
        *n += 1;
    }
}

/// The boxes of a fence that joins the neighbours in `mask` (bit 0 +X,
/// bit 1 -X, bit 2 +Z, bit 3 -Z): the central post, then two rails per joined
/// side, at the post's heights 6..9 and 12..15, running out to the cell edge
/// where the neighbour's own rails begin. The renderer calls this with the
/// live neighbour mask; `parts` returns a post plus one tall box per side,
/// which is the area the crosshair (which has no world to read) accepts.
pub fn fence_parts(mask: u8, out: &mut [Part; FENCE_PARTS]) -> usize {
    let mut n = 0;
    push(
        out,
        &mut n,
        part([6, 0, 6, 10, 16, 10], all(tex::T_WOOD_SIDE)),
    );
    // +X, -X, +Z, -Z: the low rail then the high one.
    const SIDE: [(u8, [u8; 6], [u8; 6]); 4] = [
        (0x01, [10, 6, 6, 16, 9, 10], [10, 12, 6, 16, 15, 10]),
        (0x02, [0, 6, 6, 6, 9, 10], [0, 12, 6, 6, 15, 10]),
        (0x04, [6, 6, 10, 10, 9, 16], [6, 12, 10, 10, 15, 16]),
        (0x08, [6, 6, 0, 10, 9, 6], [6, 12, 0, 10, 15, 6]),
    ];
    // A fence that goes straight through has each rail in one piece: the texels
    // under the post are the post's own.
    const THROUGH: [(u8, [u8; 6], [u8; 6]); 2] = [
        (0x03, [0, 6, 6, 16, 9, 10], [0, 12, 6, 16, 15, 10]),
        (0x0C, [6, 6, 0, 10, 9, 16], [6, 12, 0, 10, 15, 16]),
    ];
    let mut i = 0;
    while i < 4 {
        let (both, low, high) = THROUGH[i / 2];
        if mask & both == both {
            let mut tiles = all(tex::T_WOOD_SIDE);
            let end = if i < 2 { 0 } else { 4 };
            tiles[end] = NO_TILE;
            tiles[end + 1] = NO_TILE;
            push(out, &mut n, part(low, tiles));
            push(out, &mut n, part(high, tiles));
            i += 2;
            continue;
        }
        if mask & SIDE[i].0 != 0 {
            // A rail's ends touch its post and the next cell's rail or gate post,
            // which cover them, so they are not drawn. The exception is a gate
            // turned side-on to the fence, where the outer end is open.
            let mut tiles = all(tex::T_WOOD_SIDE);
            let end = if i < 2 { 0 } else { 4 };
            tiles[end] = NO_TILE;
            tiles[end + 1] = NO_TILE;
            push(out, &mut n, part(SIDE[i].1, tiles));
            push(out, &mut n, part(SIDE[i].2, tiles));
        }
        i += 1;
    }
    n
}

/// The fence boxes the crosshair and body tests see: the post and one box per
/// side covering both rails.
fn fence_pick_parts(out: &mut [Part; MAX_PARTS]) -> usize {
    let mut n = 0;
    push(
        out,
        &mut n,
        part([6, 0, 6, 10, 16, 10], all(tex::T_WOOD_SIDE)),
    );
    const SIDE: [[u8; 6]; 4] = [
        [10, 6, 6, 16, 15, 10],
        [0, 6, 6, 6, 15, 10],
        [6, 6, 10, 10, 15, 16],
        [6, 6, 0, 10, 15, 6],
    ];
    let mut i = 0;
    while i < 4 {
        push(out, &mut n, part(SIDE[i], all(tex::T_WOOD_SIDE)));
        i += 1;
    }
    n
}

/// The boxes of block `b` (any cell, state included), in drawing order. Empty
/// for a block that is not a shape.
#[cfg_attr(not(test), optimize(size))]
pub fn parts(b: u8, out: &mut [Part; MAX_PARTS]) -> usize {
    // Two halves, each with its own stack frame: the walk over a boat's
    // collisions runs this in the scratchpad's 1 KB, and one frame for every
    // block's boxes does not fit there.
    match kind_of(b) {
        REPEATER | BUTTON | PLATE_S | PLATE_W | PISTON | STICKY | PISTON_HEAD => {
            redstone_parts(b, out)
        }
        _ => plain_parts(b, out),
    }
}

#[inline(never)]
#[cfg_attr(not(test), optimize(size))]
fn redstone_parts(b: u8, out: &mut [Part; MAX_PARTS]) -> usize {
    let mut n = 0;
    let k = kind_of(b);
    match k {
        REPEATER => {
            // Laid out for facing 0 (+Z): a plate with a torch at the front that
            // stays put and one behind it that steps back with the delay.
            let f = bstate::repeater_facing(b);
            let side = tex::T_STONE;
            let plate = part(
                [0, 0, 0, 16, 2, 16],
                [side, side, tex::T_REPEATER, NO_TILE, side, side],
            );
            push(out, &mut n, turned(plate, f));
            let torch = |z: u8| Part {
                uv: Uv::Strip {
                    u0: 7,
                    u1: 9,
                    top_v: 6,
                },
                ..part([7, 2, z, 9, 7, z + 2], all(tex::T_RSTORCH))
            };
            push(out, &mut n, turned(torch(12), f));
            push(
                out,
                &mut n,
                turned(torch(10 - 2 * bstate::repeater_delay(b)), f),
            );
        }
        BUTTON => {
            // Laid out for facing 0, against the -Z wall.
            let p = part([5, 6, 0, 11, 10, 2], all(tex::T_STONE));
            push(out, &mut n, turned(p, bstate::state_of(b)));
        }
        PLATE_S | PLATE_W => {
            let t = if k == PLATE_S { tex::T_STONE } else { tex::T_PLANK };
            push(out, &mut n, part([1, 0, 1, 15, 2, 15], all(t)));
        }
        PISTON | STICKY | PISTON_HEAD => {
            // Laid out facing up: a stone body and a wooden face plate, or for the
            // arm, the plate and a shaft back to the piston.
            let d = bstate::piston_dir(b);
            let body = all(tex::T_COBBLE);
            let plate = [
                tex::T_WOOD_SIDE,
                tex::T_WOOD_SIDE,
                if k == STICKY { tex::T_STICKY } else { tex::T_PLANK },
                tex::T_COBBLE,
                tex::T_WOOD_SIDE,
                tex::T_WOOD_SIDE,
            ];
            if k != PISTON_HEAD {
                push(out, &mut n, aimed(part([0, 0, 0, 16, 12, 16], body), d));
                if !bstate::piston_extended(b) {
                    push(out, &mut n, aimed(part([0, 12, 0, 16, 16, 16], plate), d));
                }
            } else {
                push(out, &mut n, aimed(part([0, 12, 0, 16, 16, 16], plate), d));
                push(
                    out,
                    &mut n,
                    aimed(part([6, 0, 6, 10, 12, 10], all(tex::T_WOOD_SIDE)), d),
                );
            }
        }
        _ => {}
    }
    n
}

#[inline(never)]
#[cfg_attr(not(test), optimize(size))]
fn plain_parts(b: u8, out: &mut [Part; MAX_PARTS]) -> usize {
    let mut n = 0;
    let k = kind_of(b);
    let s = state_of(b);
    match k {
        SLAB => push(out, &mut n, part([0, 0, 0, 16, 8, 16], all(tex::T_COBBLE))),
        STAIRS_N | STAIRS_E | STAIRS_S | STAIRS_W => {
            push(out, &mut n, part([0, 0, 0, 16, 8, 16], all(tex::T_COBBLE)));
            let step = match k {
                STAIRS_N => [0, 8, 8, 16, 16, 16],
                STAIRS_S => [0, 8, 0, 16, 16, 8],
                STAIRS_E => [8, 8, 0, 16, 16, 16],
                _ => [0, 8, 0, 8, 16, 16],
            };
            push(out, &mut n, part(step, all(tex::T_COBBLE)));
        }
        FENCE => n = fence_pick_parts(out),
        FENCE_GATE => {
            let f = bstate::gate_facing(b);
            let wood = all(tex::T_WOOD_SIDE);
            let plank = all(tex::T_PLANK);
            // Laid out for facing 0: the closed gate spans the cell across
            // the placer's look, its panel coplanar with the fence line, the
            // two frame posts at the cell edges. Open, the three bars swing
            // back against the -X post (the leaf folded into the cell) while
            // the posts stay put, exactly like a fence gate whose leaf is
            // swung open.
            if bstate::gate_open(b) {
                push(out, &mut n, turned(part([0, 0, 6, 2, 16, 10], wood), f));
                push(out, &mut n, turned(part([14, 0, 6, 16, 16, 10], wood), f));
                push(out, &mut n, turned(part([2, 2, 2, 6, 4, 14], plank), f));
                push(out, &mut n, turned(part([2, 7, 2, 6, 9, 14], plank), f));
                push(out, &mut n, turned(part([2, 12, 2, 6, 14, 14], plank), f));
            } else {
                push(out, &mut n, turned(part([0, 0, 6, 2, 16, 10], wood), f));
                push(out, &mut n, turned(part([14, 0, 6, 16, 16, 10], wood), f));
                push(out, &mut n, turned(part([2, 2, 6, 14, 4, 10], plank), f));
                push(out, &mut n, turned(part([2, 7, 6, 14, 9, 10], plank), f));
                push(out, &mut n, turned(part([2, 12, 6, 14, 14, 10], plank), f));
            }
        }
        DOOR_C => {
            let f = bstate::door_facing(b);
            let tile = if bstate::door_upper(b) {
                tex::T_DOOR_UP
            } else {
                tex::T_DOOR_LO
            };
            let edge = tex::T_WOOD_SIDE;
            // Laid out for facing 0, the placer looking along +Z: the closed
            // panel on the near (-Z) edge, the open one on the hinge side
            // (the placer's left, +X).
            let mut p = if bstate::door_open(b) {
                part([13, 0, 0, 16, 16, 16], [tile, tile, edge, edge, edge, edge])
            } else {
                part([0, 0, 0, 16, 16, 3], [edge, edge, edge, edge, tile, tile])
            };
            if bstate::door_hinge(b) {
                // Mirror across the facing-0 plane so the leaf opens from the
                // opposite jamb; the closed panel (full width) stays coplanar.
                let [x0, y0, z0, x1, y1, z1] = p.b;
                p.b = [16 - x1, y0, z0, 16 - x0, y1, z1];
                let tx = p.tile[0];
                p.tile[0] = p.tile[1];
                p.tile[1] = tx;
            }
            push(out, &mut n, turned(p, f));
        }
        BED => {
            let f = bstate::bed_facing(b);
            let top = if bstate::bed_head(b) {
                tex::T_BED_HEAD
            } else {
                tex::T_BED_FOOT
            };
            let side = tex::T_BED_SIDE;
            let p = part(
                [0, 0, 0, 16, 9, 16],
                [side, side, top, tex::T_PLANK, side, side],
            );
            push(out, &mut n, turned(p, f));
        }
        TORCH | RSTORCH => {
            let t = if k == TORCH {
                tex::T_TORCH
            } else {
                tex::T_RSTORCH
            };
            let strip = Uv::Strip {
                u0: 7,
                u1: 9,
                top_v: 6,
            };
            if s == 0 {
                push(
                    out,
                    &mut n,
                    Part {
                        uv: strip,
                        ..part([7, 0, 7, 9, 10, 9], all(t))
                    },
                );
            } else {
                // On a wall facing s - 1: laid out for facing 0, against the
                // -Z wall, then turned.
                let p = Part {
                    uv: strip,
                    ..part([7, 3, 0, 9, 13, 2], all(t))
                };
                push(out, &mut n, turned(p, s - 1));
            }
        }
        LEVER => {
            let on = bstate::lever_on(b);
            let m = bstate::mount_of(b);
            let base = all(tex::T_COBBLE);
            let stick = Uv::Strip {
                u0: 7,
                u1: 9,
                top_v: 0,
            };
            if m == 0 {
                push(out, &mut n, part([4, 0, 5, 12, 3, 11], base));
                let h = if on {
                    [7, 3, 8, 9, 11, 10]
                } else {
                    [7, 3, 6, 9, 11, 8]
                };
                push(
                    out,
                    &mut n,
                    Part {
                        uv: stick,
                        ..part(h, all(tex::T_WOOD_SIDE))
                    },
                );
            } else {
                let f = m - 1;
                let plate = part([5, 4, 0, 11, 12, 3], base);
                let h = if on {
                    [7, 8, 3, 9, 15, 5]
                } else {
                    [7, 1, 3, 9, 8, 5]
                };
                let hp = Part {
                    uv: stick,
                    ..part(h, all(tex::T_WOOD_SIDE))
                };
                push(out, &mut n, turned(plate, f));
                push(out, &mut n, turned(hp, f));
            }
        }
        LADDER => {
            // Laid out for facing 0, against the -Z wall: a thin panel.
            let t = tex::T_LADDER_W;
            let p = part(
                [0, 0, 0, 16, 16, 2],
                [NO_TILE, NO_TILE, NO_TILE, NO_TILE, t, t],
            );
            push(out, &mut n, turned(p, bstate::ladder_facing(b)));
        }
        SIGN => {
            // Laid out for facing 0: a board on a post, or flat on the wall
            // behind it. The words are drawn over the board (draw_sign_text).
            let face = crate::sign::face(s);
            if face & crate::sign::WALL != 0 {
                let p = part([0, 4, 0, 16, 12, 2], all(tex::T_PLANK));
                push(out, &mut n, turned(p, face));
            } else {
                let post = part([7, 0, 7, 9, 7, 9], all(tex::T_WOOD_SIDE));
                let board = part([0, 7, 7, 16, 15, 9], all(tex::T_PLANK));
                push(out, &mut n, turned(post, face));
                push(out, &mut n, turned(board, face));
            }
        }
        WIRE => {
            // Only the box the crosshair aims at; dust is drawn by its own pass.
            push(out, &mut n, part([0, 0, 0, 16, 1, 16], all(NO_TILE)));
        }
        RAIL => {
            // Two low iron rails on wooden ties: opaque tiles, no cutout
            // ladder texture (that made rails look like trapdoors). State 0 is
            // the legacy unoriented flat rail (drawn NS, as 1.0 did); state 1
            // is flat NS; state 2 is flat EW; states 3..6 are stepped ramps
            // ascending +Z/+X/-Z/-X.
            if s < 3 {
                let p1 = part([2, 0, 0, 4, 2, 16], all(tex::T_COBBLE));
                let p2 = part([12, 0, 0, 14, 2, 16], all(tex::T_COBBLE));
                let p3 = part([0, 0, 2, 16, 1, 5], all(tex::T_PLANK));
                let p4 = part([0, 0, 10, 16, 1, 13], all(tex::T_PLANK));
                let f = if s == 2 { 1 } else { 0 };
                push(out, &mut n, turned(p1, f));
                push(out, &mut n, turned(p2, f));
                push(out, &mut n, turned(p3, f));
                push(out, &mut n, turned(p4, f));
            } else {
                let f = (s - 3) & 3;
                // Laid out ascending +Z (low at z=0, high at z=16), then turned.
                let low_l = part([2, 0, 0, 4, 4, 9], all(tex::T_COBBLE));
                let high_l = part([2, 8, 7, 4, 12, 16], all(tex::T_COBBLE));
                let low_r = part([12, 0, 0, 14, 4, 9], all(tex::T_COBBLE));
                let high_r = part([12, 8, 7, 14, 12, 16], all(tex::T_COBBLE));
                let tie = part([0, 4, 5, 16, 6, 9], all(tex::T_PLANK));
                push(out, &mut n, turned(low_l, f));
                push(out, &mut n, turned(low_r, f));
                push(out, &mut n, turned(high_l, f));
                push(out, &mut n, turned(high_r, f));
                push(out, &mut n, turned(tie, f));
            }
        }
        _ => {}
    }
    n
}

// One byte per cell id, built at compile time: bit 0 a shape (drawn from its
// boxes, not meshed), bits 1..2 what the body does with it. These are asked of
// every plant entry and every cell a collision test touches, so they are a
// load, not a chain of compares.
const SHAPE: u8 = 1;
const BODY_NO: u8 = 2;
const BODY_PARTS: u8 = 4;

const fn class_of(b: u8) -> u8 {
    match bstate::kind_of_c(b) {
        SLAB | STAIRS_N | STAIRS_E | STAIRS_S | STAIRS_W | DOOR_C | BED | PISTON | STICKY
        | PISTON_HEAD => {
            SHAPE | BODY_PARTS
        }
        TORCH | RSTORCH | LEVER | BUTTON | REPEATER | LADDER | WIRE | RAIL | SIGN | PLATE_S
        | PLATE_W => {
            SHAPE | BODY_NO
        }
        // The fence stays a whole solid cell for the body (a fence is 1.5 high
        // in Java, which the player cannot jump), though it draws as a post.
        FENCE => SHAPE,
        // A closed gate is a full cell like the fence; an open one is the
        // posts and a folded-back leaf, so only its boxes would matter -- and
        // those are clear of the walkway.
        FENCE_GATE => {
            if bstate::state_of_c(b) & 1 != 0 {
                SHAPE | BODY_NO
            } else {
                SHAPE
            }
        }
        _ => 0,
    }
}

const fn class_table() -> [u8; 256] {
    let mut t = [0u8; 256];
    let mut i = 0;
    while i < 256 {
        t[i] = class_of(i as u8);
        i += 1;
    }
    t
}

static CLASS: [u8; 256] = class_table();

/// Is `b` drawn from its boxes (and not meshed as a cube or a cross sprite)?
#[inline(always)]
pub fn is_shape(b: u8) -> bool {
    CLASS[b as usize] & SHAPE != 0
}

/// The whole-kind answer; the ext ids of a family share it.
#[inline(always)]
pub fn solid(b: u8) -> Solid {
    let c = CLASS[b as usize];
    if c & BODY_PARTS != 0 {
        Solid::Parts
    } else if c & BODY_NO != 0 {
        Solid::No
    } else {
        Solid::Full
    }
}

/// True if the box `part` of the block at cell (bx, by, bz) overlaps the body
/// box (centre x/z, feet y, half width, height), all in world units.
pub fn part_hits(
    p: &Part,
    bx: i32,
    by: i32,
    bz: i32,
    cx: i32,
    feet: i32,
    cz: i32,
    hw: i32,
    h: i32,
) -> bool {
    let (x0, y0, z0, x1, y1, z1) = world_box(p, bx, by, bz);
    cx + hw > x0 && cx - hw < x1 && feet + h > y0 && feet < y1 && cz + hw > z0 && cz - hw < z1
}

/// A part's box in world units (a block is 64 units, so a sixteenth is 4).
#[inline]
pub fn world_box(p: &Part, bx: i32, by: i32, bz: i32) -> (i32, i32, i32, i32, i32, i32) {
    let [x0, y0, z0, x1, y1, z1] = p.b;
    let (ox, oy, oz) = (bx * 64, by * 64, bz * 64);
    (
        ox + x0 as i32 * 4,
        oy + y0 as i32 * 4,
        oz + z0 as i32 * 4,
        ox + x1 as i32 * 4,
        oy + y1 as i32 * 4,
        oz + z1 as i32 * 4,
    )
}

/// Does the body overlap block `b` standing at cell (bx, by, bz)? For
/// `Solid::Parts` blocks only the boxes count.
pub fn body_hits(
    b: u8,
    bx: i32,
    by: i32,
    bz: i32,
    cx: i32,
    feet: i32,
    cz: i32,
    hw: i32,
    h: i32,
) -> bool {
    let mut ps = [EMPTY; MAX_PARTS];
    let n = parts(b, &mut ps);
    let mut i = 0;
    while i < n {
        if part_hits(&ps[i], bx, by, bz, cx, feet, cz, hw, h) {
            return true;
        }
        i += 1;
    }
    false
}

/// The height (world units) of the highest part of block `b` at (bx, by, bz)
/// that the body's footprint (centre cx/cz, half width hw) stands over.
pub fn top_under(b: u8, bx: i32, by: i32, bz: i32, cx: i32, cz: i32, hw: i32) -> Option<i32> {
    let mut ps = [EMPTY; MAX_PARTS];
    let n = parts(b, &mut ps);
    let mut best: Option<i32> = None;
    let mut i = 0;
    while i < n {
        let (x0, _, z0, x1, y1, z1) = world_box(&ps[i], bx, by, bz);
        if cx + hw > x0
            && cx - hw < x1
            && cz + hw > z0
            && cz - hw < z1
            && best.map_or(true, |v| y1 > v)
        {
            best = Some(y1);
        }
        i += 1;
    }
    best
}

/// Does the point (world units) lie inside a part of block `b` at (bx, by, bz)?
pub fn point_in(b: u8, bx: i32, by: i32, bz: i32, x: i32, y: i32, z: i32) -> bool {
    let mut ps = [EMPTY; MAX_PARTS];
    let n = parts(b, &mut ps);
    let mut i = 0;
    while i < n {
        let (x0, y0, z0, x1, y1, z1) = world_box(&ps[i], bx, by, bz);
        if x >= x0 && x < x1 && y >= y0 && y < y1 && z >= z0 && z < z1 {
            return true;
        }
        i += 1;
    }
    false
}

/// The nearest distance along the ray `o + d * t` (d a Q12 direction, t in
/// world units) at which it enters a part of block `b` at (bx, by, bz), no
/// further than `reach`. A ray that starts inside a part enters it at 0.
pub fn ray_hit(
    b: u8,
    bx: i32,
    by: i32,
    bz: i32,
    o: [i32; 3],
    d: [i32; 3],
    reach: i32,
) -> Option<i32> {
    let mut ps = [EMPTY; MAX_PARTS];
    let n = parts(b, &mut ps);
    let mut best: Option<i32> = None;
    let mut i = 0;
    while i < n {
        let (x0, y0, z0, x1, y1, z1) = world_box(&ps[i], bx, by, bz);
        let lo = [x0, y0, z0];
        let hi = [x1, y1, z1];
        // Slab test, t in world units: (wall - origin) * 4096 / d.
        let (mut tmin, mut tmax) = (0i32, reach);
        let mut a = 0;
        let mut hit = true;
        while a < 3 {
            if d[a] == 0 {
                if o[a] < lo[a] || o[a] >= hi[a] {
                    hit = false;
                    break;
                }
            } else {
                let t0 = ((lo[a] - o[a]) << 12) / d[a];
                let t1 = ((hi[a] - o[a]) << 12) / d[a];
                let (near, far) = if t0 < t1 { (t0, t1) } else { (t1, t0) };
                tmin = tmin.max(near);
                tmax = tmax.min(far);
                if tmin > tmax {
                    hit = false;
                    break;
                }
            }
            a += 1;
        }
        if hit && best.map_or(true, |v| tmin < v) {
            best = Some(tmin);
        }
        i += 1;
    }
    best
}

#[cfg(test)]
mod tests {
    use super::*;

    fn first(b: u8) -> Part {
        let mut ps = [EMPTY; MAX_PARTS];
        assert!(parts(b, &mut ps) > 0);
        ps[0]
    }

    #[test]
    fn a_turn_keeps_the_box_in_the_cell() {
        for f in 0..4 {
            let p = turned(part([0, 0, 0, 16, 16, 3], all(1)), f);
            assert!(p.b[0] < p.b[3] && p.b[2] < p.b[5]);
            assert!(p.b.iter().all(|&v| v <= 16));
        }
        // A panel on the -Z edge turns to the -X edge for facing 1... the
        // placer looking +X stands on the -X side.
        let p = turned(part([0, 0, 0, 16, 16, 3], all(1)), 1);
        assert_eq!(p.b, [0, 0, 0, 3, 16, 16]);
        let p = turned(part([0, 0, 0, 16, 16, 3], all(1)), 2);
        assert_eq!(p.b, [0, 0, 13, 16, 16, 16]);
        let p = turned(part([0, 0, 0, 16, 16, 3], all(1)), 3);
        assert_eq!(p.b, [13, 0, 0, 16, 16, 16]);
    }

    #[test]
    fn turned_faces_follow_the_box() {
        // The +Z face of a facing-0 part is its front; at facing 1 that face is
        // +X, at 2 it is -Z, at 3 it is -X.
        let p = part([0, 0, 0, 16, 16, 3], [10, 11, 12, 13, 14, 15]);
        assert_eq!(turned(p, 1).tile[0], 14);
        assert_eq!(turned(p, 2).tile[5], 14);
        assert_eq!(turned(p, 3).tile[1], 14);
        assert_eq!(turned(p, 1).tile[2], 12);
    }

    #[test]
    fn door_hinge_mirrors_open_leaf_and_keeps_closed_coplanar() {
        let mut a = [EMPTY; MAX_PARTS];
        let mut b = [EMPTY; MAX_PARTS];
        let c0 = bstate::door(false, 0, false);
        let c1 = bstate::door_hinged(false, 0, false, true);
        assert_eq!(parts(c0, &mut a), parts(c1, &mut b));
        assert_eq!(a[0].b, b[0].b);
        let o0 = bstate::door_hinged(false, 0, true, false);
        let o1 = bstate::door_hinged(false, 0, true, true);
        assert_eq!(parts(o0, &mut a), parts(o1, &mut b));
        assert_eq!(a[0].b, [13, 0, 0, 16, 16, 16]);
        assert_eq!(b[0].b, [0, 0, 0, 3, 16, 16]);
    }

    #[test]
    fn closed_door_blocks_and_open_door_leaves_the_doorway() {
        let closed = bstate::door(false, 0, false);
        let open = bstate::door(false, 0, true);
        // A body in the middle of the doorway cell, standing on the floor.
        let (cx, cz) = (32, 32);
        assert!(!body_hits(closed, 0, 0, 0, cx, 0, cz, 12, 56)); // panel z 0..12, body z 20..44
                                                                 // Against the near edge the closed panel stops it...
        assert!(body_hits(closed, 0, 0, 0, 32, 0, 6, 12, 56));
        // ...and the open door does not (the panel is at x 52..64).
        assert!(!body_hits(open, 0, 0, 0, 32, 0, 6, 12, 56));
        assert!(body_hits(open, 0, 0, 0, 56, 0, 32, 12, 56));
    }

    #[test]
    fn slab_and_stairs_match_the_old_boxes() {
        assert_eq!(first(SLAB).b, [0, 0, 0, 16, 8, 16]);
        let mut ps = [EMPTY; MAX_PARTS];
        assert_eq!(parts(STAIRS_N, &mut ps), 2);
        assert_eq!(ps[1].b, [0, 8, 8, 16, 16, 16]);
        assert_eq!(parts(STAIRS_W, &mut ps), 2);
        assert_eq!(ps[1].b, [0, 8, 0, 8, 16, 16]);
    }

    #[test]
    fn a_ray_passes_over_the_top_half_of_a_slab_cell() {
        // Looking along +X at y = 48 (3/4 up): above the slab's 8/16.
        let o = [-100, 48, 32];
        let d = [4096, 0, 0];
        assert_eq!(ray_hit(SLAB, 0, 0, 0, o, d, 400), None);
        let o = [-100, 20, 32];
        assert_eq!(ray_hit(SLAB, 0, 0, 0, o, d, 400), Some(100));
    }

    #[test]
    fn a_ray_inside_a_part_enters_at_zero() {
        let o = [10, 10, 10];
        assert_eq!(ray_hit(SLAB, 0, 0, 0, o, [4096, 0, 0], 400), Some(0));
    }

    #[test]
    fn a_fence_joins_each_neighbour_with_two_rails() {
        let mut ps = [EMPTY; FENCE_PARTS];
        assert_eq!(fence_parts(0, &mut ps), 1, "a lone fence is its post");
        assert_eq!(fence_parts(0x0F, &mut ps), 5, "post + two rails each way through");
        assert_eq!(fence_parts(0x0B, &mut ps), 5, "through one way, joined on one side");
        // With only +X joined, the arms run from the post (x=10) to the edge.
        assert_eq!(fence_parts(0x01, &mut ps), 3);
        assert_eq!(ps[1].b[0], 10);
        assert_eq!(ps[1].b[3], 16);
        assert_eq!(ps[1].b[1], 6);
        assert_eq!(ps[2].b[1], 12);
        assert_eq!(fence_parts(0x08, &mut ps), 3);
        assert_eq!(ps[1].b[2], 0);
        assert_eq!(ps[1].b[5], 6);
        // The picking boxes are the post plus one tall arm per side.
        let mut pp = [EMPTY; MAX_PARTS];
        assert_eq!(parts(FENCE, &mut pp), 5);
        assert_eq!(pp[0].b, [6, 0, 6, 10, 16, 10]);
    }

    #[test]
    fn a_gate_opens_into_the_cell_and_stops_blocking() {
        let mut ps = [EMPTY; MAX_PARTS];
        for f in 0..4 {
            let closed = bstate::gate(false, f);
            assert_eq!(parts(closed, &mut ps), 5, "two posts and three bars");
            assert_eq!(solid(closed), Solid::Full);
            let open = bstate::gate(true, f);
            assert_eq!(parts(open, &mut ps), 5);
            assert_eq!(solid(open), Solid::No);
        }
        // Facing 0: the closed panel spans x at the cell's middle depth, and
        // the open bars fold back along the -X post.
        assert_eq!(parts(bstate::gate(false, 0), &mut ps), 5);
        assert_eq!(ps[0].b, [0, 0, 6, 2, 16, 10]);
        assert_eq!(ps[2].b, [2, 2, 6, 14, 4, 10]);
        assert_eq!(parts(bstate::gate(true, 0), &mut ps), 5);
        assert_eq!(ps[2].b, [2, 2, 2, 6, 4, 14]);
        // Facing 1 turns the panel to span z.
        assert_eq!(parts(bstate::gate(false, 1), &mut ps), 5);
        assert_eq!(ps[2].b, [6, 2, 2, 10, 4, 14]);
    }

    #[test]
    fn solid_classes() {
        assert_eq!(solid(bstate::door(true, 2, true)), Solid::Parts);
        assert_eq!(solid(WIRE), Solid::No);
        assert_eq!(solid(bstate::lever(2, true)), Solid::No);
        assert_eq!(solid(FENCE), Solid::Full);
        assert!(is_shape(FENCE) && is_shape(bstate::bed(true, 1)));
    }
}
