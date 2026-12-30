//! The compass and the marks on the experience bar. A compass on the hotbar
//! puts a mark there for the world's spawn or, once used on a lodestone, for
//! that. In splitscreen the other player's mark is beside it (avatar.rs).
//!
//! A compass keeps a 16-bit tag of its lodestone's place where a tool keeps its
//! uses, so neither the save nor the pack grew. The place itself is found in the
//! edit store, a few pages a frame, and again now and then: a lodestone that
//! is gone leaves the mark adrift, as the needle is in Java.

use crate::edits::pages::Find;
use crate::*;

/// The tag `FOUND` and `AT` are about.
static mut TAG: u16 = 0;
static mut FOUND: Option<(u8, i32, i32, i32)> = None;
/// The next page to look at.
static mut AT: usize = 0;
/// Frames until the next look.
static mut WAIT: u16 = 0;

#[cfg(feature = "duo")]
pub fn seat_statics() {
    crate::seat_swap!(TAG, FOUND, AT, WAIT);
}

/// Tie the held compass to the lodestone at a cell.
#[inline(never)]
#[optimize(size)]
pub fn bind(x: i32, y: i32, z: i32) {
    let (d, tx) = world::true_x(x);
    unsafe {
        STOCK.selected_stack_mut().durability = bearing::tag(d, tx, y, z);
        EQUIP_MSG = "COMPASS SET";
        EQUIP_T = 90;
    }
    sfx::confirm();
}

/// The tag of the compass in hand, else of the first on the hotbar.
#[inline(never)]
#[optimize(size)]
fn carried() -> Option<u16> {
    let stock = unsafe { &*core::ptr::addr_of!(STOCK) };
    let held = [stock.selected_stack(), stock.offhand];
    held.iter()
        .chain(stock.slots.iter().take(HOTBAR_VIS))
        .find(|s| s.item == COMPASS)
        .map(|s| s.durability)
}

/// Look for the carried compass' lodestone. Not from `draw`: that runs on the
/// scratchpad's small stack, and unpacking a page does not fit there.
#[inline(never)]
#[optimize(size)]
pub fn tick() {
    let Some(tag) = carried() else { return };
    /// Records a frame, and frames between two looks.
    const STEP: usize = 300;
    const REST: u16 = 90;
    unsafe {
        if TAG != tag {
            (TAG, FOUND, AT, WAIT) = (tag, None, 0, 0);
        }
        if WAIT > 0 {
            WAIT -= 1;
        }
        if tag == 0 || WAIT > 0 {
            return;
        }
        let edits = &mut *core::ptr::addr_of_mut!(EDITS);
        let cell = bstate::make(LODESTONE, 0);
        let is = &mut |d, x, y, z| bearing::tag(d, x, y, z) == tag;
        match edits.find_cell(TAG_LODESTONE, cell, AT, STEP, is) {
            Find::At(d, x, y, z) => (FOUND, AT, WAIT) = (Some((d, x, y, z)), 0, REST),
            Find::More(next) => AT = next,
            Find::None => (FOUND, AT, WAIT) = (None, 0, REST),
        }
    }
}

/// Where a mark goes: along the bar (see `bearing::along`), blocks up, near.
pub type Mark = (i32, i32, bool);

#[optimize(size)]
fn compass_mark(p: &Player) -> Option<(Mark, (u8, u8, u8))> {
    let tag = carried()?;
    let (dim, px) = world::true_x(world_to_block_x(p.x));
    let (at, ink) = if tag == 0 {
        // The spawn is a column: no arrow up or down for it.
        let up = p.y / BLOCK;
        (Some((0, unsafe { WORLD_BX }, up, unsafe { WORLD_BZ })), (240, 240, 240))
    } else {
        (unsafe { FOUND }, (255, 200, 40))
    };
    let mark = match at {
        Some((d, x, y, z)) if d == dim => {
            let dx = (x - px) * BLOCK + BLOCK / 2 - p.x.rem_euclid(BLOCK);
            let dz = (z - world_to_block_z(p.z)) * BLOCK + BLOCK / 2 - p.z.rem_euclid(BLOCK);
            let (s, c) = (sincos::sin_q12(p.yaw), sincos::cos_q12(p.yaw));
            (bearing::along(dx, dz, s, c), y - p.y / BLOCK, dx.abs().max(dz.abs()) < NEAR)
        }
        // Another dimension, or no lodestone: adrift, as Java's needle.
        _ => {
            let t = interrupts::vblank_count().wrapping_mul(24) & 0x0FFF;
            (sincos::sin_q12(t as u16) >> 4, 0, true)
        }
    };
    Some((mark, ink))
}

/// Nearer than this (world units) a mark is the large one.
pub const NEAR: i32 = 48 * BLOCK;

/// Both marks, over the kept bars: they move every frame.
#[inline(never)]
#[optimize(size)]
pub fn draw(p: &Player) {
    let mine = compass_mark(p);
    #[cfg(feature = "duo")]
    let any = duo::others().any(|s| avatar::locator(s).is_some());
    #[cfg(not(feature = "duo"))]
    let any = false;
    if crate::mode::creative() && (mine.is_some() || any) {
        rect(HOTBAR_X0, HUD_XP_Y, HOTBAR_W, 2, 24, 40, 24); // no experience bar there
    }
    if let Some((mark, ink)) = mine {
        draw_mark(mark, ink);
    }
    #[cfg(feature = "duo")]
    for (mark, ink) in duo::others().filter_map(avatar::locator) {
        draw_mark(mark, ink);
    }
}

/// A square, or an arrow if the thing is well above or below.
#[inline(never)]
#[optimize(size)]
fn draw_mark((along, up, near): Mark, (cr, cg, cb): (u8, u8, u8)) {
    let x = HOTBAR_X0 + HOTBAR_W / 2 + (along * (HOTBAR_W as i32 / 2 - 3) / 256) as i16;
    let y = HUD_XP_Y + 1;
    let h = if near { 2 } else { 1 };
    if up.abs() < 4 {
        rect(x - h - 1, y - h - 1, h * 2 + 3, h * 2 + 3, 0, 0, 0);
        rect(x - h, y - h, h * 2 + 1, h * 2 + 1, cr, cg, cb);
        return;
    }
    // Three steps from the point to the foot.
    let to_foot = if up > 0 { 1 } else { -1 };
    let mut pass = 0;
    while pass < 2 {
        let edge = 1 - pass;
        let mut i = 0i16;
        while i < 3 {
            let cy = y + (i - 1) * 2 * to_foot;
            let (w, c) = (i + edge, if pass == 0 { (0, 0, 0) } else { (cr, cg, cb) });
            rect(x - w, cy - 1 - edge, w * 2 + 1, 2 + edge * 2, c.0, c.1, c.2);
            i += 1;
        }
        pass += 1;
    }
}
