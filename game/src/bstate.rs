//! The block-state palette.
//!
//! A world cell is one byte. Ids below 128 are the *kinds* (what the inventory,
//! recipes, hardness and drops talk about). A kind that has to carry state in
//! the world (a door's facing and swing, a bed's head or foot, a torch's wall,
//! a lever's switch) is a *family*: its state 0 is the kind's own id and its
//! other states take ids from 128 up, handed out in the order of `FAMILIES`.
//! That is the shape Java settled on when it flattened block metadata into one
//! global palette of states, and it gives the same properties here:
//!
//! - the state is part of the cell, so it travels with the block through the
//!   run-length store, the edit log, the save, a piston push and a blast with
//!   no side table to keep in step;
//! - everything that only cares *which* block this is calls `kind_of`;
//! - the id space is the only price: 120 of the 128 spare ids are gone, and the
//!   rest are recipe output codes. The next family has to come out of the kinds
//!   that are only ever items, the way repeaters share the tool items' ids.
//!
//! Only state that has to survive a save lives here. Derived state (the power
//! a redstone wire carries, whether a redstone torch is lit) is recomputed by
//! `redstone.rs` and kept out of the world.
//!
//! Plain data with no dependencies beyond the kind constants, so the host
//! tests include this file as it is.

use crate::{
    BED, BUTTON, DOOR_C, FENCE_GATE, LADDER, LEVER, LODESTONE, PISTON, PISTON_HEAD, PLATE_S, PLATE_W, RAIL,
    REPEATER, RSTORCH, SIGN, STICKY, TORCH,
};

/// First id past the kinds.
pub const EXT0: u8 = 128;
/// Signs that can stand at once; the cell state picks one of this many slots.
pub const SIGN_STATES: u8 = 16;
/// Rail states: 0 legacy unoriented flat (all four ports), 1 flat NS,
/// 2 flat EW, 3..6 ascending toward +Z/+X/-Z/-X.
pub const RAIL_STATES: u8 = 7;
/// Gate states: bit 0 open, bits 1..2 facing (the way the closed gate's
/// panel spans across, i.e. the placer's look direction).
pub const GATE_STATES: u8 = 8;
/// Repeater states: bits 0..1 facing (the way the signal goes), bits 2..3 the
/// delay less one, in redstone ticks.
pub const REPEATER_STATES: u8 = 16;
/// Button states: the wall it is on, as the way it faces out.
pub const BUTTON_STATES: u8 = 4;

/// A kind whose cells carry `states` states (state 0 is the kind itself).
#[derive(Copy, Clone)]
pub struct Family {
    pub kind: u8,
    pub states: u8,
}

pub const FAMILIES: [Family; 13] = [
    // bit 0 open, bits 1..2 facing, bit 3 upper half
    // bits 0..2 open/facing, bit 3 upper, bit 4 hinge side (0 legacy/default)
    Family {
        kind: DOOR_C,
        states: 32,
    },
    // bits 0..1 facing (the way from the foot to the head), bit 2 head
    Family {
        kind: BED,
        states: 8,
    },
    // 0 on the floor, 1..4 on a wall facing 0..3
    Family {
        kind: TORCH,
        states: 5,
    },
    Family {
        kind: RSTORCH,
        states: 5,
    },
    // mount (0 floor, 1..4 wall) + 5 when switched on
    Family {
        kind: LEVER,
        states: 10,
    },
    // 0..3 facing (the way the panel looks, away from its wall)
    Family {
        kind: LADDER,
        states: 4,
    },
    // direction (see `piston`) + 6 when extended
    Family {
        kind: PISTON,
        states: 12,
    },
    // the head of an extended piston, by direction
    Family {
        kind: PISTON_HEAD,
        states: 6,
    },
    // sign text slot 0..15
    Family {
        kind: SIGN,
        states: SIGN_STATES,
    },
    // see RAIL_STATES: legacy flat, NS, EW, ascending +Z/+X/-Z/-X
    Family {
        kind: RAIL,
        states: RAIL_STATES,
    },
    // see GATE_STATES: bit 0 open, bits 1..2 facing
    Family {
        kind: FENCE_GATE,
        states: GATE_STATES,
    },
    // see REPEATER_STATES: bits 0..1 facing, bits 2..3 delay - 1
    Family {
        kind: REPEATER,
        states: REPEATER_STATES,
    },
    // 0..3 facing (away from its wall)
    Family {
        kind: BUTTON,
        states: BUTTON_STATES,
    },
];

const NFAM: usize = FAMILIES.len();

/// Families whose ext ids are assigned by hand past the original run, so that
/// appending one never moves an id a save already holds.
const fn by_hand(kind: u8) -> bool {
    matches!(kind, RAIL | FENCE_GATE | REPEATER | BUTTON)
}

/// Number of ext ids in the original contiguous family runs (door states
/// 0..15 + every other family). Kept stable so old save ids never move.
const EXT_BASE_USED: usize = {
    let mut n = 0;
    let mut i = 0;
    while i < NFAM {
        let f = FAMILIES[i];
        if by_hand(f.kind) {
            i += 1;
            continue;
        }
        let s = if f.kind == DOOR_C {
            16
        } else {
            f.states as usize
        };
        n += s - 1;
        i += 1;
    }
    n
};
/// Extra door states 16..31 (the mirrored-hinge half) live after every
/// original ext id, so existing saves keep decoding every cell unchanged.
const DOOR_HINGE_EXTRA: usize = 16;
const DOOR_EXTRA_FIRST: u8 = (EXT0 as usize + EXT_BASE_USED) as u8;
/// Tool item ids 217..=232 live in the inventory item space; the world palette
/// leaves that gap untouched so old v25 tool stacks keep their ids. Rail states
/// 1..6 start after the door-hinge extras + that reserve: 233..=238.
pub const RAIL_EXT_FIRST: u8 = (EXT0 as usize + EXT_BASE_USED + DOOR_HINGE_EXTRA + 16) as u8;
const RAIL_OFF: usize = (RAIL_EXT_FIRST as usize) - (EXT0 as usize);
const RAIL_EXTRA: usize = RAIL_STATES as usize - 1;
/// Gate states 1..7 start after the rails: 239..=245. Like the rails, the
/// family is assigned by hand so a later family appended to `FAMILIES` cannot
/// move it.
pub const GATE_EXT_FIRST: u8 = (RAIL_EXT_FIRST as usize + RAIL_EXTRA) as u8;
const GATE_OFF: usize = (GATE_EXT_FIRST as usize) - (EXT0 as usize);
const GATE_EXTRA: usize = GATE_STATES as usize - 1;
/// Repeater states 1..15 are cells 217..=231: the ids the tool items use. A
/// tool is never a cell and a repeater cell is never an item (its item is the
/// kind), so the two share them; code that takes either has to ask
/// `inventory::is_tool_item` before `kind_of`.
pub const REPEATER_EXT_FIRST: u8 = 217;
const REPEATER_EXTRA: usize = REPEATER_STATES as usize - 1;
/// Button states 1..3. The last tool id, and two of the ids past the gates
/// that no recipe output code (247..=253 and 255, main.rs) uses.
const BUTTON_EXT: [u8; 3] = [232, 246, 254];
/// Number of ext ids in use.
pub const EXT_USED: usize = EXT_BASE_USED
    + DOOR_HINGE_EXTRA
    + RAIL_EXTRA
    + GATE_EXTRA
    + REPEATER_EXTRA
    + BUTTON_EXT.len();
const _: () = assert!(
    REPEATER_EXT_FIRST as usize == EXT0 as usize + EXT_BASE_USED + DOOR_HINGE_EXTRA
        && REPEATER_EXT_FIRST as usize + REPEATER_EXTRA == BUTTON_EXT[0] as usize
        && BUTTON_EXT[1] as usize == GATE_EXT_FIRST as usize + GATE_EXTRA
);
const _: () = assert!(RAIL_OFF + RAIL_EXTRA <= 128);
const _: () = assert!(GATE_OFF + GATE_EXTRA <= 128);
const _: () = assert!(
    EXT0 as usize + EXT_USED <= 256,
    "the palette outgrew a byte"
);

const NONE: u8 = 0xFF;

/// Kinds past the 128 a byte has room for beside the states. Their item is the
/// kind id, but no cell holds it: 128 and up are other blocks' states in a cell.
/// Their cells are the ids below, so a kind and an item share one id space, a
/// cell has its own, and only `kind_of` and `make` cross between them.
pub const KINDS: usize = 133;
/// Low ids that are only ever items (sticks, food, buckets...), used as cells by
/// the kinds past 128: the item is never in the world and the cell is never in
/// a pack. Sticky piston states 0..=11, then the two pressure plates and the
/// lodestone. More are free for later: 45, 76, 78..=83, 86, 87, 89..=92, 94..=101 and 122..=124.
const SHARED: [(u8, u8, u8); 15] = [
    (17, STICKY, 0),
    (19, STICKY, 1),
    (27, STICKY, 2),
    (28, STICKY, 3),
    (29, STICKY, 4),
    (30, STICKY, 5),
    (31, STICKY, 6),
    (34, STICKY, 7),
    (35, STICKY, 8),
    (36, STICKY, 9),
    (37, STICKY, 10),
    (38, STICKY, 11),
    (39, PLATE_S, 0),
    (43, PLATE_W, 0),
    (44, LODESTONE, 0),
];
/// Every item-only id below 128. A save from before v30 can only hold one as a
/// mistake (1.3 put an empty bottle, 78, in the world), and it loads as AIR.
pub const fn item_only(b: u8) -> bool {
    matches!(
        b,
        17 | 19 | 27..=31 | 34..=39 | 43..=45 | 76 | 78..=83 | 86 | 87 | 89..=92 | 94..=101
            | 122..=124
    )
}

/// Per ext id: kind, state; per kind: its family; per family: first ext id.
struct Tables {
    kind: [u8; 128],
    state: [u8; 128],
    fam_of: [u8; 128],
    first: [u8; NFAM],
    /// The same for the low ids: themselves, but for the shared ones.
    low_kind: [u8; 128],
    low_state: [u8; 128],
}

const fn build() -> Tables {
    let mut t = Tables {
        kind: [0; 128],
        state: [0; 128],
        fam_of: [NONE; 128],
        first: [0; NFAM],
        low_kind: [0; 128],
        low_state: [0; 128],
    };
    let mut b = 0;
    while b < 128 {
        t.low_kind[b] = b as u8;
        b += 1;
    }
    let mut i = 0;
    while i < SHARED.len() {
        assert!(item_only(SHARED[i].0));
        t.low_kind[SHARED[i].0 as usize] = SHARED[i].1;
        t.low_state[SHARED[i].0 as usize] = SHARED[i].2;
        i += 1;
    }
    let mut next = EXT0 as usize;
    let mut i = 0;
    while i < NFAM {
        let f = FAMILIES[i];
        if by_hand(f.kind) {
            i += 1;
            continue;
        }
        let base_states = if f.kind == DOOR_C {
            16
        } else {
            f.states as usize
        };
        t.fam_of[f.kind as usize] = i as u8;
        t.first[i] = next as u8;
        let mut s = 1;
        while s < base_states {
            t.kind[next - EXT0 as usize] = f.kind;
            t.state[next - EXT0 as usize] = s as u8;
            next += 1;
            s += 1;
        }
        i += 1;
    }
    let mut s = 16u8;
    while s < 32 {
        t.kind[next - EXT0 as usize] = DOOR_C;
        t.state[next - EXT0 as usize] = s;
        next += 1;
        s += 1;
    }
    // Rail family gets the ids after the door-hinge extras and the 16-id tool
    // item reserve (233..=238).
    let mut i = 0;
    while i < NFAM {
        let f = FAMILIES[i];
        if f.kind == RAIL {
            t.fam_of[f.kind as usize] = i as u8;
            t.first[i] = RAIL_EXT_FIRST;
            let mut s = 1;
            while s < f.states {
                let id = RAIL_EXT_FIRST as usize + s as usize - 1;
                t.kind[id - EXT0 as usize] = f.kind;
                t.state[id - EXT0 as usize] = s as u8;
                s += 1;
            }
            break;
        }
        i += 1;
    }
    // Gates follow the rails (239..=245); repeaters fill the tool items' ids.
    let mut i = 0;
    while i < NFAM {
        let f = FAMILIES[i];
        if f.kind == FENCE_GATE || f.kind == REPEATER {
            let first = if f.kind == REPEATER {
                REPEATER_EXT_FIRST
            } else {
                GATE_EXT_FIRST
            };
            t.fam_of[f.kind as usize] = i as u8;
            t.first[i] = first;
            let mut s = 1;
            while s < f.states {
                let id = first as usize + s as usize - 1;
                t.kind[id - EXT0 as usize] = f.kind;
                t.state[id - EXT0 as usize] = s as u8;
                s += 1;
            }
        }
        i += 1;
    }
    // Buttons take what is left, one id at a time (`make` knows the list).
    let mut s = 0;
    while s < BUTTON_EXT.len() {
        t.kind[(BUTTON_EXT[s] - EXT0) as usize] = BUTTON;
        t.state[(BUTTON_EXT[s] - EXT0) as usize] = s as u8 + 1;
        s += 1;
    }
    t
}

const fn both(low: &[u8; 128], ext: &[u8; 128]) -> [u8; 256] {
    let mut t = [0; 256];
    let mut i = 0;
    while i < 128 {
        t[i] = low[i];
        t[i + 128] = ext[i];
        i += 1;
    }
    t
}

const T: Tables = build();
static KIND: [u8; 256] = both(&T.low_kind, &T.kind);
static STATE: [u8; 256] = both(&T.low_state, &T.state);
static FAM_OF: [u8; 128] = T.fam_of;
static FIRST: [u8; NFAM] = T.first;

/// The kind of a cell: itself for a plain block, else the family it belongs to.
/// An id no family hands out (a corrupt save) answers AIR. Never call it on an
/// item: an item is its own kind (see `SHARED`).
#[inline(always)]
pub fn kind_of(b: u8) -> u8 {
    KIND[b as usize]
}

/// `kind_of` for building tables at compile time.
pub const fn kind_of_c(b: u8) -> u8 {
    if b < EXT0 {
        T.low_kind[b as usize]
    } else {
        T.kind[(b - EXT0) as usize]
    }
}

/// The state of a cell within its kind's family (0 for a plain kind).
#[inline(always)]
pub fn state_of(b: u8) -> u8 {
    STATE[b as usize]
}

/// `state_of` for building tables at compile time.
pub const fn state_of_c(b: u8) -> u8 {
    if b < EXT0 {
        T.low_state[b as usize]
    } else {
        T.state[(b - EXT0) as usize]
    }
}

/// The cell for `kind` in `state`. A kind without a family only has state 0.
#[inline]
pub fn make(kind: u8, state: u8) -> u8 {
    if kind >= EXT0 {
        return shared_cell(kind, state);
    }
    if state == 0 {
        return kind;
    }
    if kind == DOOR_C && state >= 16 {
        return if state < 32 {
            DOOR_EXTRA_FIRST + (state - 16)
        } else {
            kind
        };
    }
    if kind == BUTTON {
        return if state < BUTTON_STATES {
            BUTTON_EXT[state as usize - 1]
        } else {
            kind
        };
    }
    let f = FAM_OF[kind as usize];
    if f == NONE || state >= FAMILIES[f as usize].states {
        return kind;
    }
    FIRST[f as usize] + state - 1
}

/// The cell of a kind past 128: its state 0 for a state it does not have, AIR
/// for a kind there is not.
#[inline(never)]
#[cfg_attr(not(test), optimize(size))]
fn shared_cell(kind: u8, state: u8) -> u8 {
    let mut first = 0;
    let mut i = 0;
    while i < SHARED.len() {
        let (b, k, s) = SHARED[i];
        if k == kind {
            if s == state {
                return b;
            }
            if s == 0 {
                first = b;
            }
        }
        i += 1;
    }
    first
}

/// True when `b` is a cell this palette can hold: not an unassigned ext id and
/// not an id that is only an item.
#[inline]
pub fn valid(b: u8) -> bool {
    if b < EXT0 {
        !item_only(b) || KIND[b as usize] != b
    } else {
        KIND[b as usize] != 0
    }
}

/// Same kind, other state.
#[inline]
pub fn with_state(b: u8, state: u8) -> u8 {
    make(kind_of(b), state)
}

/// What a cell of a save older than VOXS v30 becomes now: id 47 was the
/// one-block open door of the oldest saves and turns into the lower half of an
/// open door, and the ids v30 gave to its new blocks meant nothing.
pub fn migrate_pre30(b: u8) -> u8 {
    if b == BUTTON {
        return door(false, 0, true);
    }
    if item_only(b) || matches!(kind_of(b), BUTTON | REPEATER) {
        return 0;
    }
    migrate(b)
}

/// What a saved cell becomes now: ids this palette does not hold turn to AIR.
pub fn migrate(b: u8) -> u8 {
    if valid(b) {
        b
    } else {
        0
    }
}

// ---- Facing: 0 +Z, 1 +X, 2 -Z, 3 -X (the quarter of the yaw, 0 looks along +Z).

pub const FDX: [i32; 4] = [0, 1, 0, -1];
pub const FDZ: [i32; 4] = [1, 0, -1, 0];

/// The facing a Q12 yaw looks along.
#[inline]
pub fn facing_of_yaw(yaw: u16) -> u8 {
    ((((yaw as i32 & 0x0FFF) + 512) >> 10) & 3) as u8
}

/// The facing that looks the other way.
#[inline]
pub fn opposite(f: u8) -> u8 {
    (f + 2) & 3
}

/// The facing a unit step in x/z is, if it is one.
#[inline]
pub fn facing_of_step(dx: i32, dz: i32) -> Option<u8> {
    match (dx, dz) {
        (0, 1) => Some(0),
        (1, 0) => Some(1),
        (0, -1) => Some(2),
        (-1, 0) => Some(3),
        _ => None,
    }
}

// ---- Door: the closed panel stands on the near edge (the side the placer stands
// on, opposite the facing) and swings to the hinge's edge, the placer's left,
// when open.

/// Door cell state: bit 0 open, bits 1..2 facing, bit 3 upper half.
/// `door` keeps the legacy/default hinge side (0), so old saves and single
/// doors look and behave as before; `door_hinged` adds bit 4 for the
/// mirrored hinge of a double-door leaf.
#[inline]
pub fn door_hinged(upper: bool, facing: u8, open: bool, hinge: bool) -> u8 {
    make(
        DOOR_C,
        open as u8
            | (facing & 3) << 1
            | (upper as u8) << 3
            | (hinge as u8) << 4,
    )
}
#[inline]
pub fn door(upper: bool, facing: u8, open: bool) -> u8 {
    door_hinged(upper, facing, open, false)
}
#[inline]
pub fn is_door(b: u8) -> bool {
    kind_of(b) == DOOR_C
}
#[inline]
pub fn door_open(b: u8) -> bool {
    state_of(b) & 1 != 0
}
#[inline]
pub fn door_facing(b: u8) -> u8 {
    (state_of(b) >> 1) & 3
}
#[inline]
pub fn door_upper(b: u8) -> bool {
    state_of(b) & 8 != 0
}
#[inline]
pub fn door_hinge(b: u8) -> bool {
    state_of(b) & 16 != 0
}

// ---- Bed.

#[inline]
pub fn bed(head: bool, facing: u8) -> u8 {
    make(BED, (facing & 3) | (head as u8) << 2)
}
#[inline]
pub fn is_bed(b: u8) -> bool {
    kind_of(b) == BED
}
#[inline]
pub fn bed_head(b: u8) -> bool {
    state_of(b) & 4 != 0
}
/// The way from the foot half to the head half.
#[inline]
pub fn bed_facing(b: u8) -> u8 {
    state_of(b) & 3
}

// ---- Signs: the state is the text slot index.

#[inline]
pub fn sign(slot: u8) -> u8 {
    make(SIGN, slot % SIGN_STATES)
}
#[inline]
pub fn is_sign(b: u8) -> bool {
    kind_of(b) == SIGN
}
#[inline]
pub fn sign_slot(b: u8) -> u8 {
    state_of(b)
}

// ---- Rails: state 0 is the legacy unoriented flat rail (drawn NS), 1 flat NS,
// 2 flat EW, and 3..6 ascending +Z/+X/-Z/-X. A slope block sits in the lower
// cell and rises toward its direction; its high port is at y+1, its low at y.

#[inline]
pub fn rail(state: u8) -> u8 {
    make(RAIL, state % RAIL_STATES)
}
#[inline]
pub fn is_rail(b: u8) -> bool {
    kind_of(b) == RAIL
}
/// State of a rail cell; 0 for non-rails.
#[inline]
pub fn rail_state(b: u8) -> u8 {
    if kind_of(b) == RAIL {
        state_of(b)
    } else {
        0
    }
}
/// Ascending slope direction (facing index 0 +Z, 1 +X, 2 -Z, 3 -X), if any.
#[inline]
pub fn rail_slope_dir(b: u8) -> Option<u8> {
    let s = rail_state(b);
    if s >= 3 {
        Some((s - 3) & 3)
    } else {
        None
    }
}

// ---- Fence gates: bit 0 open, bits 1..2 facing (the placer's look direction;
// the closed panel spans across it), like a door's lower half without the
// upper/hinge bits.

#[inline]
pub fn gate(open: bool, facing: u8) -> u8 {
    make(FENCE_GATE, (open as u8) | ((facing & 3) << 1))
}
#[inline]
pub fn is_gate(b: u8) -> bool {
    kind_of(b) == FENCE_GATE
}
#[inline]
pub fn gate_open(b: u8) -> bool {
    is_gate(b) && state_of(b) & 1 != 0
}
#[inline]
pub fn gate_facing(b: u8) -> u8 {
    (state_of(b) >> 1) & 3
}

// ---- Pistons: a direction in the order of `crate::DIRS` (+X -X +Y -Y +Z -Z),
// stored from up so that state 0, the kind itself, is a retracted piston facing up.

/// `kind` is PISTON or STICKY.
#[inline]
pub fn piston(kind: u8, dir: u8, extended: bool) -> u8 {
    make(kind, (dir + 4) % 6 + if extended { 6 } else { 0 })
}
#[inline]
pub fn is_piston(b: u8) -> bool {
    matches!(kind_of(b), PISTON | STICKY)
}
#[inline]
pub fn is_plate(b: u8) -> bool {
    matches!(kind_of(b), PLATE_S | PLATE_W)
}
#[inline]
pub fn piston_head(dir: u8) -> u8 {
    make(PISTON_HEAD, (dir + 4) % 6)
}
/// The way a piston or its head faces.
#[inline]
pub fn piston_dir(b: u8) -> u8 {
    (state_of(b) % 6 + 2) % 6
}
#[inline]
pub fn piston_extended(b: u8) -> bool {
    is_piston(b) && state_of(b) >= 6
}

// ---- Repeaters: the signal goes in at the back and out at the front.

/// `delay` is 1..4 redstone ticks.
#[inline]
pub fn repeater(facing: u8, delay: u8) -> u8 {
    make(REPEATER, (facing & 3) | (delay.wrapping_sub(1) & 3) << 2)
}
/// The way the signal leaves.
#[inline]
pub fn repeater_facing(b: u8) -> u8 {
    state_of(b) & 3
}
#[inline]
pub fn repeater_delay(b: u8) -> u8 {
    (state_of(b) >> 2) + 1
}

// ---- Wall-mounted things: torches, levers, buttons, ladders.

/// A button on the wall behind it, facing out.
#[inline]
pub fn button(facing: u8) -> u8 {
    make(BUTTON, facing & 3)
}

/// Mount 0 floor, 1..4 wall with the object facing 0..3 (away from the wall).
#[inline]
pub fn mount_of(b: u8) -> u8 {
    match kind_of(b) {
        TORCH | RSTORCH => state_of(b),
        LEVER => state_of(b) % 5,
        BUTTON => 1 + state_of(b),
        _ => 0,
    }
}
#[inline]
pub fn lever_on(b: u8) -> bool {
    kind_of(b) == LEVER && state_of(b) >= 5
}
#[inline]
pub fn lever(mount: u8, on: bool) -> u8 {
    make(LEVER, mount % 5 + if on { 5 } else { 0 })
}
#[inline]
pub fn ladder_facing(b: u8) -> u8 {
    state_of(b)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_state_round_trips() {
        let mut i = 0;
        while i < FAMILIES.len() {
            let f = FAMILIES[i];
            for s in 0..f.states {
                let b = make(f.kind, s);
                assert_eq!(kind_of(b), f.kind);
                assert_eq!(state_of(b), s);
                assert!(valid(b));
            }
            i += 1;
        }
    }

    #[test]
    fn ext_ids_are_dense_and_distinct() {
        let mut seen = [false; 256];
        for i in 0..FAMILIES.len() {
            let f = FAMILIES[i];
            for s in 1..f.states {
                let b = make(f.kind, s) as usize;
                assert!(b >= EXT0 as usize);
                assert!(!seen[b], "id {b} handed out twice");
                seen[b] = true;
            }
        }
        assert!(valid(RAIL_EXT_FIRST));
        assert!(valid(RAIL_EXT_FIRST + RAIL_STATES - 2));
        assert_eq!(GATE_EXT_FIRST, 239);
        assert!(valid(GATE_EXT_FIRST));
        assert!(valid(GATE_EXT_FIRST + GATE_STATES - 2));
        // Repeaters and buttons fill the tool items' ids to the last one, and
        // the recipe output codes stay out of the palette.
        for b in 217..=231 {
            assert_eq!(kind_of(b), REPEATER);
        }
        for b in [232, 246, 254] {
            assert_eq!(kind_of(b), BUTTON);
        }
        for b in (247..=253).chain([255]) {
            assert!(!valid(b));
            assert_eq!(kind_of(b), 0);
        }
        assert_eq!(seen.iter().filter(|s| **s).count(), EXT_USED);
    }

    #[test]
    fn gate_fields_pack() {
        for open in [false, true] {
            for f in 0..4 {
                let b = gate(open, f);
                assert!(is_gate(b));
                assert_eq!((gate_open(b), gate_facing(b)), (open, f));
                assert_eq!(kind_of(b), FENCE_GATE);
            }
        }
        assert_eq!(gate(false, 0), FENCE_GATE);
        assert!(!gate_open(FENCE_GATE));
        // State 7 is a corner-facing open gate; state 8 wraps to closed.
        assert_eq!(gate(true, 3), GATE_EXT_FIRST + 6);
        assert_eq!(gate(false, 4), gate(false, 0));
        assert_eq!(gate(true, 0), GATE_EXT_FIRST);
    }


    #[test]
    fn rail_states_cover_flat_axes_and_four_slopes() {
        assert_eq!(RAIL, rail(0));
        assert_eq!(RAIL_EXT_FIRST, 233);
        assert_eq!(rail(1), 233);
        assert_eq!(rail(2), 234);
        assert_eq!(rail(3), 235);
        assert_eq!(rail(4), 236);
        assert_eq!(rail(5), 237);
        assert_eq!(rail(6), 238);
        for s in 0..RAIL_STATES {
            let b = rail(s);
            assert!(is_rail(b));
            assert_eq!(rail_state(b), s);
            if s < 3 {
                assert_eq!(rail_slope_dir(b), None);
            } else {
                assert_eq!(rail_slope_dir(b), Some(s - 3));
            }
        }
        assert_eq!(rail(RAIL_STATES), rail(0));
        // 1.0's unnumbered rail and every old ext id keep their exact bytes.
        assert_eq!(make(RAIL, 0), 125);
        assert_eq!(rail_state(125), 0);
    }

    #[test]
    fn door_fields_pack() {
        for upper in [false, true] {
            for f in 0..4 {
                for open in [false, true] {
                    let b = door(upper, f, open);
                    assert!(is_door(b));
                    assert_eq!(
                        (door_upper(b), door_facing(b), door_open(b)),
                        (upper, f, open)
                    );
                }
            }
        }
        assert_eq!(door(false, 0, false), DOOR_C);
        for upper in [false, true] {
            for f in 0..4 {
                for open in [false, true] {
                    let b = door_hinged(upper, f, open, true);
                    assert!(is_door(b));
                    assert!(door_hinge(b));
                    assert_eq!(
                        (door_upper(b), door_facing(b), door_open(b)),
                        (upper, f, open)
                    );
                }
            }
        }
        assert!(!door_hinge(door(false, 0, false)));
    }

    #[test]
    fn original_ext_ids_do_not_move_for_hinged_doors() {
        // New hinge ids live past every original family; old ids keep their
        // exact bytes so v1-v22 saves decode unchanged.
        for i in 0..128u16 {
            let b = EXT0 + i as u8;
            if !valid(b) {
                continue;
            }
            let k = kind_of(b);
            let s = state_of(b);
            if k == DOOR_C && s >= 16 {
                assert_eq!(make(k, s), b);
            }
        }
        // Old first ext ids are unchanged: door state 1 = 128, bed state 1 = 143.
        assert_eq!(make(DOOR_C, 1), EXT0);
        assert_eq!(kind_of(EXT0), DOOR_C);
        assert_eq!(make(BED, 1), 143);
        assert_eq!(kind_of(143), BED);
    }

    #[test]
    fn bed_and_lever_fields_pack() {
        for head in [false, true] {
            for f in 0..4 {
                let b = bed(head, f);
                assert!(is_bed(b));
                assert_eq!((bed_head(b), bed_facing(b)), (head, f));
            }
        }
        for m in 0..5 {
            for on in [false, true] {
                let b = lever(m, on);
                assert_eq!((mount_of(b), lever_on(b)), (m, on));
            }
        }
    }

    #[test]
    fn sign_slots_round_trip() {
        for s in 0..SIGN_STATES {
            let b = sign(s);
            assert!(is_sign(b));
            assert_eq!(sign_slot(b), s);
        }
    }

    #[test]
    fn only_saves_before_v30_hold_the_legacy_open_door() {
        let b = migrate_pre30(47);
        assert!(is_door(b) && door_open(b) && !door_upper(b));
        assert_eq!(migrate_pre30(20), 20);
        assert_eq!(migrate_pre30(gate(true, 3)), gate(true, 3));
        // An id that meant nothing then does not turn into a block now.
        assert_eq!(migrate_pre30(REPEATER), 0);
        assert_eq!(migrate_pre30(217), 0);
        assert_eq!(migrate_pre30(246), 0);
        assert_eq!(migrate_pre30(255), 0);
        assert_eq!(migrate(47), button(0));
        assert_eq!(migrate(217), repeater(1, 1));
        assert_eq!(migrate(255), 0);
    }

    #[test]
    fn shared_ids_are_cells_of_the_new_kinds_and_nothing_else() {
        for (b, k, s) in SHARED {
            assert_eq!((kind_of(b), state_of(b), make(k, s)), (k, s, b));
            assert_eq!((kind_of_c(b), state_of_c(b)), (k, s));
            assert!(valid(b) && k as usize >= 128 && (k as usize) < KINDS);
            assert_eq!(migrate(b), b);
            assert_eq!(migrate_pre30(b), 0, "it was only an item");
        }
        for b in 0..128u8 {
            if !SHARED.iter().any(|x| x.0 == b) {
                assert_eq!((kind_of(b), state_of(b)), (b, 0));
                assert_eq!(valid(b), !item_only(b));
            }
        }
        // The empty bottle 1.3 could put in the world.
        assert_eq!((migrate(78), migrate_pre30(78)), (0, 0));
        for k in [PISTON, STICKY] {
            for d in 0..6 {
                for e in [false, true] {
                    let b = piston(k, d, e);
                    assert!(is_piston(b));
                    assert_eq!((kind_of(b), piston_dir(b), piston_extended(b)), (k, d, e));
                }
            }
        }
        assert_eq!(make(131, 0), 0);
    }

    #[test]
    fn repeater_and_button_fields_pack() {
        for f in 0..4 {
            for d in 1..=4 {
                let b = repeater(f, d);
                assert_eq!(kind_of(b), REPEATER);
                assert_eq!((repeater_facing(b), repeater_delay(b)), (f, d));
            }
            let b = button(f);
            assert_eq!((kind_of(b), mount_of(b)), (BUTTON, 1 + f));
        }
        assert_eq!(repeater(0, 1), REPEATER);
        assert_eq!(button(0), BUTTON);
    }

    #[test]
    fn yaw_quarters() {
        assert_eq!(facing_of_yaw(0), 0);
        assert_eq!(facing_of_yaw(0x400), 1);
        assert_eq!(facing_of_yaw(0x800), 2);
        assert_eq!(facing_of_yaw(0xC00), 3);
        assert_eq!(facing_of_yaw(0xFFF), 0);
    }
}
