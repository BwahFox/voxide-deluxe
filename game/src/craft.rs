//! Crafting, Legacy Console style: the current tab's recipes as a strip of
//! icons on the inventory grid's columns. LEFT/RIGHT choose the recipe; tools
//! and armour come in tiers, grouped into one column by their CRAFT_* output,
//! and UP/DOWN walk the tiers (the column rolls, the chosen tier on the
//! strip). A needs box shows the ingredients as icons, red when short.
//! The same pad grammar as every container screen (hand.rs): X crafts one
//! (hold to keep crafting), TRIANGLE crafts as many as the ingredients allow
//! (quick move), SELECT hides what you cannot make, CIRCLE closes.

use crate::inv::{frame, number, slot, tabs};
use crate::*;

const X0: i16 = HOTBAR_X0;
const STRIP_Y: i16 = 72;
const SLOT: i16 = 18;
const COLS: usize = 9;
const CURSOR: (u8, u8, u8) = (0xFF, 0xE0, 0x40);
const LABEL: (u8, u8, u8) = (0xE0, 0xE0, 0xE0);
const GREY: (u8, u8, u8) = (0xA8, 0xA8, 0xA8);
const GREEN: (u8, u8, u8) = (0x50, 0xB0, 0x50);
const RED: (u8, u8, u8) = (0xE0, 0x60, 0x60);

const RECIPE_CAP: usize = crate::layout::RECIPE_CAP;

/// Set when a recipe was laid in the grid: the caller opens the player page.
static mut TO_GRID: bool = false;

/// Back to a fresh menu: no carried recipe, cursor or held-button repeat.
#[inline(never)]
#[optimize(size)]
pub(crate) fn reset() {
    unsafe {
        TO_GRID = false;
        COL = 0;
        TIER = 0;
        HOLD_T = 0;
        HOLD_RI = 0;
        NAV_T = [0; 4];
    }
}

/// True once after the list filled the grid.
#[optimize(size)]
pub fn take_to_grid() -> bool {
    unsafe {
        let t = TO_GRID;
        TO_GRID = false;
        t
    }
}

/// Column and tier under the cursor.
static mut COL: usize = 0;
static mut TIER: usize = 0;
/// Frames CROSS has been held (hold to keep crafting).
static mut HOLD_T: u16 = 0;
/// The recipe a held CROSS is crafting.
static mut HOLD_RI: usize = 0;
static mut NAV_T: [u16; 4] = [0; 4];

#[optimize(size)]
fn tiered(out: u8) -> bool {
    is_tool_recipe(out) || armor_recipe_slot(out).is_some()
}

#[optimize(size)]
fn reachable(i: usize) -> bool {
    (unsafe { AT_BENCH }) || !needs_bench(i)
}

/// Makeable now: affordable and reachable here. Tools and armor are real
/// items now, so any tier can be crafted again even if you own a better one.
#[optimize(size)]
fn makeable(i: usize, _p: &Player) -> bool {
    craftable_here(i)
}

/// The recipes of one column: every tier of a tiered output (in layout
/// order, which is tier order), or the single recipe.
#[optimize(size)]
fn tiers_of(head: usize, out: &mut [u8; 4]) -> usize {
    let o = crate::layout::recipe(head).out;
    if !tiered(o) {
        out[0] = head as u8;
        return 1;
    }
    let mut n = 0;
    let mut i = head;
    let count = crate::layout::recipe_count();
    while i < count && n < 4 {
        if crate::layout::recipe(i).out == o && reachable(i) {
            out[n] = i as u8;
            n += 1;
        }
        i += 1;
    }
    n
}

/// The current tab's columns, as the first recipe of each. The can-make
/// filter keeps a column when any of its tiers can be made.
#[optimize(size)]
fn columns(p: &Player, out: &mut [u8; RECIPE_CAP]) -> usize {
    let (tab, hide) = unsafe { (CRAFT_TAB, CRAFT_HIDE) };
    let mut n = 0;
    let mut i = 0;
    let count = crate::layout::recipe_count();
    while i < count {
        let o = crate::layout::recipe(i).out;
        // A tiered output's column starts at its first reachable recipe.
        let mut head = true;
        if tiered(o) {
            let mut k = 0;
            while k < i {
                if crate::layout::recipe(k).out == o && reachable(k) {
                    head = false;
                }
                k += 1;
            }
        }
        if head && recipe_tab(i) == tab && reachable(i) {
            let mut t = [0u8; 4];
            let nt = tiers_of(i, &mut t);
            let mut any = false;
            let mut k = 0;
            while k < nt {
                any |= makeable(t[k] as usize, p);
                k += 1;
            }
            if !hide || any {
                out[n] = i as u8;
                n += 1;
            }
        }
        i += 1;
    }
    n
}

/// The tier a column opens on: the first one above what you have.
#[optimize(size)]
fn default_tier(_t: &[u8; 4], _nt: usize, _p: &Player) -> usize {
    0
}

#[optimize(size)]
fn set_col(c: usize, cols: &[u8; RECIPE_CAP], p: &Player) {
    let mut t = [0u8; 4];
    let nt = tiers_of(cols[c] as usize, &mut t);
    unsafe {
        COL = c;
        TIER = default_tier(&t, nt, p);
    }
}

/// Step the tab, skipping tabs with nothing in them (the pocket grid reaches
/// only a few recipes, and paging through blank tabs looks broken).
#[optimize(size)]
fn step_tab(dir: usize, p: &Player) {
    let mut cols = [0u8; RECIPE_CAP];
    let mut k = 0;
    while k < CRAFT_TABS {
        unsafe { CRAFT_TAB = (CRAFT_TAB + dir) % CRAFT_TABS };
        if columns(p, &mut cols) > 0 {
            break;
        }
        k += 1;
    }
    if columns(p, &mut cols) > 0 {
        set_col(0, &cols, p);
    }
}

#[optimize(size)]
pub fn craft_open(p: &Player) {
    unsafe {
        HOLD_T = 0;
        NAV_T = [0; 4];
        COL = 0;
        TIER = 0;
    }
    let mut cols = [0u8; RECIPE_CAP];
    if columns(p, &mut cols) == 0 {
        step_tab(1, p);
    } else {
        set_col(0, &cols, p);
    }
}

#[cfg(not(target_arch = "mips"))]
pub(crate) fn agent_state() -> (u8, u8) {
    unsafe { (COL as u8, TIER as u8) }
}

/// What the recipe under the cursor makes, and whether it can be made now.
#[cfg(not(target_arch = "mips"))]
pub(crate) fn agent_recipe(p: &Player) -> Option<(u8, bool)> {
    let (i, ..) = current(p)?;
    let r = crate::layout::recipe(i);
    let tier = r.out_qty as usize;
    let item = if is_tool_recipe(r.out) {
        let class = match r.out {
            CRAFT_AXE => TOOL_AXE,
            CRAFT_SHOVEL => TOOL_SHOVEL,
            CRAFT_SWORD => TOOL_SWORD,
            _ => TOOL_PICK,
        };
        inventory::tool_item(class, tier as u8)
    } else if let Some(slot) = armor_recipe_slot(r.out) {
        armor_item(tier - 1, slot)
    } else {
        r.out
    };
    Some((item, makeable(i, p)))
}

/// The recipe under the cursor, or None on an empty tab.
#[optimize(size)]
fn current(p: &Player) -> Option<(usize, [u8; 4], usize)> {
    let mut cols = [0u8; RECIPE_CAP];
    let n = columns(p, &mut cols);
    if n == 0 {
        return None;
    }
    unsafe {
        if COL >= n {
            COL = n - 1;
        }
    }
    let mut t = [0u8; 4];
    let nt = tiers_of(cols[unsafe { COL }] as usize, &mut t);
    unsafe {
        if TIER >= nt {
            TIER = nt - 1;
        }
    }
    Some((t[unsafe { TIER }] as usize, t, nt))
}

#[inline(never)]
#[optimize(size)]
pub fn craft_input(pad: ButtonState, previous: ButtonState, p: &mut Player) {
    #[cfg(not(target_arch = "mips"))]
    let ui = crate::ui_mouse();
    #[cfg(not(target_arch = "mips"))]
    let mut mouse_tab_changed = false;
    #[cfg(not(target_arch = "mips"))]
    if ui.wheel != 0 {
        step_tab(if ui.wheel > 0 { CRAFT_TABS - 1 } else { 1 }, p);
        sfx::blip();
    }
    #[cfg(not(target_arch = "mips"))]
    if let Some((mx, my)) = ui.logical() {
        // Clickable category tabs (same layout as inv::tabs()).
        let (_, _, tabs_y) = places();
        if my >= tabs_y - 2 && my < tabs_y + 20 {
            let tiles = crate::layout::craft_tabs();
            let n = tiles.len() as i16;
            let total = n * 24 - 2;
            let x0 = (SCREEN_W as i16 - total) / 2;
            if mx >= x0 && mx < x0 + total {
                let i = ((mx - x0) / 24) as usize;
                if i < tiles.len()
                    && (ui.moved || ui.left)
                    && unsafe { CRAFT_TAB } != i
                {
                    unsafe { CRAFT_TAB = i };
                    mouse_tab_changed = true;
                    if ui.left {
                        sfx::blip();
                    }
                }
            }
        }
    }
    let pressed = |b: u16| pad.pressed_since(previous, b);
    if pressed(button::L1) {
        step_tab(CRAFT_TABS - 1, p);
        sfx::blip();
    }
    if pressed(button::R1) {
        step_tab(1, p);
        sfx::blip();
    }
    if pressed(button::SELECT) {
        unsafe { CRAFT_HIDE = !CRAFT_HIDE };
        let mut cols = [0u8; RECIPE_CAP];
        if columns(p, &mut cols) == 0 {
            step_tab(1, p);
        } else {
            set_col(0, &cols, p);
        }
        sfx::blip();
    }
    let mut cols = [0u8; RECIPE_CAP];
    let n = columns(p, &mut cols);
    if n == 0 {
        return;
    }
    #[cfg(not(target_arch = "mips"))]
    let mut mouse_craft = false;
    #[cfg(not(target_arch = "mips"))]
    {
        if mouse_tab_changed {
            set_col(0, &cols, p);
        }
        if let Some((mx, my)) = ui.logical() {
            // Click/hover the 9-column recipe strip.
            let (x0, strip_y, _) = places();
            if my >= strip_y
                && my < strip_y + SLOT
                && mx >= x0
                && mx < x0 + COLS as i16 * SLOT
            {
                let q = ((mx - x0) / SLOT) as usize;
                let start = list_window(n, COLS, unsafe { COL });
                let c = start + q;
                if c < n {
                    let was_current = unsafe { COL } == c;
                    if ui.moved || ui.left {
                        if !was_current {
                            set_col(c, &cols, p);
                            if ui.moved {
                                sfx::blip();
                            }
                        }
                    }
                    if ui.left && was_current {
                        mouse_craft = true;
                    }
                }
            }
        }
    }
    let t = unsafe { &mut NAV_T };
    if nav_repeat(pad.is_held(button::LEFT), &mut t[0]) {
        set_col((unsafe { COL } + n - 1) % n, &cols, p);
        sfx::blip();
    }
    if nav_repeat(pad.is_held(button::RIGHT), &mut t[1]) {
        set_col((unsafe { COL } + 1) % n, &cols, p);
        sfx::blip();
    }
    let Some((ri, _, nt)) = current(p) else {
        return;
    };
    // Away from a table R2 is the recipe book: it lays the recipe's shape in
    // the player page's 2x2 grid, where the output slot does the crafting, as
    // in Java. X still crafts straight from the inventory.
    if pressed(button::R2) && !unsafe { AT_BENCH } && grid::pocket_craftable(crate::layout::recipe(ri).out) {
        if makeable(ri, p) && grid::fill_recipe(crate::layout::recipe(ri).out) {
            unsafe { TO_GRID = true };
            sfx::confirm();
        } else {
            sfx::blip();
        }
        return;
    }
    // TRIANGLE, the quick move: craft as many as the ingredients allow. A
    // tier is one upgrade, so it crafts once.
    if pressed(button::TRIANGLE) {
        if makeable(ri, p) {
            let mut k = 0;
            while k < 64 && makeable(ri, p) {
                craft(ri, p);
                k += 1;
                if tiered(crate::layout::recipe(ri).out) {
                    break;
                }
            }
            sfx::confirm();
        } else {
            sfx::blip();
        }
        return;
    }
    if nav_repeat(pad.is_held(button::UP), &mut t[2]) && unsafe { TIER } > 0 {
        unsafe { TIER -= 1 };
        sfx::blip();
    }
    if nav_repeat(pad.is_held(button::DOWN), &mut t[3]) && unsafe { TIER } + 1 < nt {
        unsafe { TIER += 1 };
        sfx::blip();
    }
    // CROSS crafts once; held, it keeps crafting every few frames after a
    // short delay. Tiers craft on the press only: one is all you need.
    let h = unsafe { &mut HOLD_T };
    #[cfg(not(target_arch = "mips"))]
    let cross_held = pad.is_held(button::CROSS) || mouse_craft;
    #[cfg(target_arch = "mips")]
    let cross_held = pad.is_held(button::CROSS);
    if !cross_held {
        *h = 0;
        return;
    }
    *h = h.saturating_add(1);
    // Repeats stay on the recipe the press chose. The columns are rebuilt
    // every frame, so with CAN MAKE on a craft that makes another recipe
    // affordable slides it under the cursor, and holding CROSS on PLANKS
    // turned two logs into two crafting tables.
    if *h == 1 {
        unsafe { HOLD_RI = ri };
    } else if unsafe { HOLD_RI } != ri {
        return;
    }
    let fire = *h == 1 || (!tiered(crate::layout::recipe(ri).out) && *h > 18 && (*h - 18) % 6 == 0);
    if !fire {
        return;
    }
    if makeable(ri, p) {
        craft(ri, p);
        sfx::confirm();
    } else if *h == 1 {
        sfx::blip();
    }
}

/// The picture of a recipe's output: its item icon, or the tool tile in the
/// tier's colour.
#[optimize(size)]
fn draw_output(x: i16, y: i16, i: usize, lum: u8) {
    let r = crate::layout::recipe(i);
    if tiered(r.out) {
        let tile = match r.out {
            CRAFT_AXE => tex::T_AXE,
            CRAFT_SHOVEL => tex::T_SHOVEL,
            CRAFT_SWORD => tex::T_SWORD,
            CRAFT_PICK => tex::T_PICK,
            _ => armor_tile(armor_recipe_slot(r.out).unwrap_or(1)),
        };
        let tint = if armor_recipe_slot(r.out).is_some() {
            armor_tint(r.out_qty as usize - 1)
        } else {
            tool_tint(r.out_qty as u8)
        };
        let s = |c: u8| (c as u16 * lum as u16 / 128) as u8;
        draw_tile(x, y, tile, (s(tint.0), s(tint.1), s(tint.2)));
    } else {
        draw_icon(x, y, r.out, lum);
    }
}

const TIER_WORD: [&str; 5] = ["NONE", "WOOD", "STONE", "IRON", "DIAMOND"];

/// The strip's corner and the tabs' row.
#[inline(always)]
fn places() -> (i16, i16, i16) {
    if crate::duo::wide() { (24, 106, 66) } else { (X0, STRIP_Y, 20) }
}

#[inline(never)]
#[optimize(size)]
pub fn draw_crafting(font: &FontAtlas, p: &Player) {
    let tab = unsafe { CRAFT_TAB };
    let (wide, tall) = (crate::duo::wide(), crate::duo::tall());
    // A wide view: the strip at the left, what it takes and makes at its right.
    let (x0, strip_y, tabs_y) = places();
    inv::window(
        font,
        if unsafe { AT_BENCH } {
            "CRAFTING TABLE"
        } else {
            "CRAFTING"
        },
    );
    let tiles = crate::layout::craft_tabs();
    tabs(font, tabs_y, &tiles, tab);
    let name_at = if wide { (12, 73) } else { (X0, 43) };
    ui_text(font, name_at.0, name_at.1, crate::layout::craft_tab_name(tab), MC_INK);

    let mut cols = [0u8; RECIPE_CAP];
    let n = columns(p, &mut cols);
    let cur = current(p);
    let col = unsafe { COL };
    // Nine columns on screen, scrolled to keep the cursor in view.
    let start = list_window(n, COLS, col);
    if start > 0 {
        ui_text(font, x0 - if tall { 8 } else { 12 }, strip_y + 5, "<", MC_INK);
    }
    if start + COLS < n {
        ui_text(font, x0 + COLS as i16 * SLOT + if tall { 0 } else { 4 }, strip_y + 5, ">", MC_INK);
    }
    let mut q = 0;
    while q < COLS {
        let x = x0 + q as i16 * SLOT;
        slot(x, strip_y);
        let c = start + q;
        if c < n {
            let mut t = [0u8; 4];
            let nt = tiers_of(cols[c] as usize, &mut t);
            let k = if c == col {
                unsafe { TIER }
            } else {
                default_tier(&t, nt, p)
            };
            let i = t[k.min(nt - 1)] as usize;
            draw_output(x + 1, strip_y + 1, i, if makeable(i, p) { 128 } else { 56 });
        }
        q += 1;
    }
    let Some((ri, t, nt)) = cur else {
        ui_text(font, x0, strip_y + 24, "NOTHING YOU CAN MAKE", MC_INK);
        hints(font, false, false, false);
        if !wide && !tall {
            draw_hotbar(hud_tool(p, AIR));
        }
        return;
    };
    // The tier carousel on the chosen column: lower tier above, higher below.
    let sx = x0 + (col - start) as i16 * SLOT;
    let tier = unsafe { TIER };
    let mut k = 0;
    while k < nt {
        let dy = k as i16 - tier as i16;
        if k != tier && (-1..=2).contains(&dy) {
            let y = strip_y + dy * SLOT;
            slot(sx, y);
            let i = t[k] as usize;
            draw_output(sx + 1, y + 1, i, if makeable(i, p) { 128 } else { 56 });
        }
        k += 1;
    }
    if tier >= 2 {
        ui_text(font, sx + 20, strip_y - SLOT + 5, "^", MC_INK);
    }
    if tier + 3 < nt {
        ui_text(font, sx + 20, strip_y + 2 * SLOT + 5, "v", MC_INK);
    }
    frame(sx, strip_y, CURSOR);

    if wide || tall {
        return draw_recipe_small(font, ri, nt, wide);
    }

    // Needs: each ingredient as its icon, have/need, red when short.
    let r = crate::layout::recipe(ri);
    mc_slot(16, 128, 140, 40);
    ui_text(font, 20, 131, "NEEDS", GREY);
    let mut k = 0;
    while k < r.n_in as usize {
        let x = 20 + k as i16 * 66;
        let item = r.in_item[k];
        let have = inv_count(item);
        draw_icon(x, 142, item, 128);
        let mut hb = [0u8; 5];
        let mut nb = [0u8; 5];
        let hs = number(have.min(999), &mut hb);
        let ns = number(r.in_qty[k], &mut nb);
        let c = if have >= r.in_qty[k] { GREEN } else { RED };
        let tx = x + 19;
        ui_text(font, tx, 146, hs, c);
        ui_text(font, tx + hs.len() as i16 * 8, 146, "/", c);
        ui_text(font, tx + (hs.len() as i16 + 1) * 8, 146, ns, c);
        k += 1;
    }

    // What it makes, and what you have now.
    mc_slot(162, 128, 142, 40);
    draw_output(166, 132, ri, 128);
    ui_text(font, 186, 132, crate::layout::recipe_label(ri), LABEL);
    if tiered(r.out) {
        let mut tb = [0u8; 5];
        ui_text(font, 186, 144, "TIER", GREY);
        ui_text(font, 226, 144, number(r.out_qty, &mut tb), GREY);
        if let Some(slot) = armor_recipe_slot(r.out) {
            // A piece, not a tier: how many you hold, worn or not.
            let mut hb = [0u8; 5];
            let kind = armor_item(r.out_qty as usize - 1, slot);
            ui_text(font, 166, 156, "YOU HAVE", GREY);
            ui_text(
                font,
                238,
                156,
                number(inv_count(kind), &mut hb),
                GREY,
            );
        } else {
            ui_text(font, 166, 156, "CRAFT ANY TIME", GREY);
        }
    } else {
        let mut mb = [0u8; 5];
        let mut hb = [0u8; 5];
        ui_text(font, 186, 144, "MAKES", GREY);
        ui_text(font, 234, 144, number(r.out_qty, &mut mb), GREY);
        ui_text(font, 166, 156, "YOU HAVE", GREY);
        ui_text(
            font,
            238,
            156,
            number(inv_count(r.out), &mut hb),
            GREY,
        );
    }
    hints(
        font,
        nt > 1,
        !unsafe { AT_BENCH } && grid::pocket_craftable(r.out),
        !tiered(r.out),
    );
    draw_hotbar(hud_tool(p, AIR));
}

/// What the recipe takes and makes, for half a screen: one box beside the
/// strip in a wide view, below it in a narrow one.
#[inline(never)]
#[optimize(size)]
fn draw_recipe_small(font: &FontAtlas, ri: usize, nt: usize, wide: bool) {
    let r = crate::layout::recipe(ri);
    let (x, y) = if wide { (198, 90) } else { (78, 130) };
    mc_slot(x, y, if wide { 111 } else { 164 }, if wide { 71 } else { 60 });
    ui_text(font, x + 3, y + 3, crate::layout::recipe_label(ri), LABEL);
    let mut b = [0u8; 5];
    let made = tiered(r.out);
    ui_text(font, x + 3, y + 14, if made { "TIER" } else { "MAKES" }, GREY);
    ui_text(font, x + 51, y + 14, number(r.out_qty, &mut b), GREY);
    let held = match armor_recipe_slot(r.out) {
        Some(slot) if made => Some(armor_item(r.out_qty as usize - 1, slot)),
        _ if made => None,
        _ => Some(r.out),
    };
    if let Some(item) = held {
        // Beside it in a narrow view, below it in a wide one.
        let (hx, hy) = if wide { (x + 3, y + 25) } else { (x + 82, y + 14) };
        ui_text(font, hx, hy, "HAVE", GREY);
        ui_text(font, hx + 48, hy, number(inv_count(item), &mut b), GREY);
    }
    let mut k = 0;
    while k < r.n_in as usize {
        let (ix, iy) = if wide {
            (x + 3, y + 35 + k as i16 * 17)
        } else {
            (x + 3 + k as i16 * 80, y + 36)
        };
        let item = r.in_item[k];
        let have = inv_count(item);
        draw_icon(ix, iy, item, 128);
        let c = if have >= r.in_qty[k] { GREEN } else { RED };
        let hs = number(have.min(999), &mut b);
        let tx = ix + 19 + hs.len() as i16 * 8;
        ui_text(font, ix + 19, iy + 4, hs, c);
        ui_text(font, tx, iy + 4, "/", c);
        ui_text(font, tx + 8, iy + 4, number(r.in_qty[k], &mut b), c);
        k += 1;
    }
    hints(
        font,
        nt > 1,
        !unsafe { AT_BENCH } && grid::pocket_craftable(r.out),
        !made,
    );
}

#[optimize(size)]
fn hints(font: &FontAtlas, tiers: bool, grid: bool, all: bool) {
    if crate::duo::wide() || crate::duo::tall() {
        let wide = crate::duo::wide();
        let mut x = if wide { 12 } else { 78 };
        let mut y = if wide { 165 } else { 197 };
        let row: [(bool, &str, (u8, u8, u8), &str); 5] = [
            (true, "X", PS_CROSS, "CRAFT"),
            (all, "/\\", PS_TRIANGLE, "ALL"),
            (true, "SEL", PS_KEY, "FILTER"),
            (grid, "R2", PS_KEY, "GRID"),
            (!wide, "O", PS_CIRCLE, "CLOSE"),
        ];
        for (on, key, tint, action) in row {
            if on {
                let w = (key.len() + action.len()) as i16 * 8 + 10;
                if !wide && x > 78 && x + w > 246 {
                    (x, y) = (78, y + 12);
                }
                x = hint_item(font, x, y, key, tint, action);
            }
        }
        return;
    }
    let (y1, y2, y3) = (173, 185, 197);
    let x = hint_item(font, 16, y1, "X", PS_CROSS, "CRAFT");
    let x = if all {
        hint_item(font, x, y1, "/\\", PS_TRIANGLE, "CRAFT ALL")
    } else {
        x
    };
    hint_item(font, x, y1, "O", PS_CIRCLE, "CLOSE");
    let x = hint_item(font, 16, y2, "L1R1", PS_KEY, "TAB");
    let x = hint_item(font, x, y2, "<>", PS_KEY, "ITEM");
    if tiers {
        hint_item(font, x, y2, "^v", PS_KEY, "TIER");
    }
    let x = hint_item(
        font,
        16,
        y3,
        "SEL",
        PS_KEY,
        if unsafe { CRAFT_HIDE } {
            "SHOW ALL"
        } else {
            "CAN MAKE"
        },
    );
    // The recipe book: lay this recipe in the player page's 2x2 grid.
    if grid {
        hint_item(font, x, y3, "R2", PS_KEY, "GRID");
    }
}

/// This seat's half of the screens' state (see duo.rs).
#[cfg(feature = "duo")]
pub fn seat_statics() {
    crate::seat_swap!(TO_GRID, COL, TIER, HOLD_T, HOLD_RI, NAV_T);
}
