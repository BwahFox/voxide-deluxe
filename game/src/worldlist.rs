//! The unified WORLDS screen: saved worlds (with names) plus CREATE NEW WORLD,
//! and the create screen with name, seed and world options. The 128x128 size
//! choice is a leftover from the abandoned finite-region experiment; the
//! supported direction is the endless streaming world with RESET CHUNK... to
//! reset edits in loaded chunks.

use crate::save::NAME_BYTES;
use crate::*;
use crate::osk::{Action as OskAction, Direction, Keyboard};

#[cfg(not(target_arch = "mips"))]
mod to_ps1;

/// What the worlds menu chose.
pub enum Action {
    None,
    Load(u8),
    Create(WorldCreate),
    /// A hidden recorded demo picked from the Triangle DEMOS list.
    PlayDemo(u8),
}

/// Last world loaded or saved this session, so the list opens on it.
static mut LAST_SLOT: i16 = -1;

#[optimize(size)]
pub fn note_world(slot: u8) {
    unsafe { LAST_SLOT = slot as i16 };
}

pub struct WorldCreate {
    pub name: [u8; NAME_BYTES],
    pub seed: i32,
    pub regions: u8,
    pub flags: u8,
}

const MODES: [(u8, &str); 2] = [(0, "ENDLESS"), (1, "128 X 128")];
const GAME_MODES: [&str; 2] = ["SURVIVAL", "CREATIVE"];
const DIFFICULTIES: [&str; 2] = ["NORMAL", "PEACEFUL"];
/// 1.3's terrain rows, in menu order: V2 is the retuned generator and the
/// default for new worlds; FLAT and SKY ISLANDS are the special worlds; V1 is
/// 1.2's generator, kept last so old cards load the terrain they were saved
/// with (and anyone can still pick it). The row was labelled ALPHA / CLASSIC
/// while 1.3 was in development; the code and the save bit still spell them
/// `mode::alpha()` / `mode::FLAG_ALPHA` (bit 6), and that must not move -- a
/// card's bit is its terrain identity.
const WORLD_TYPES: [&str; 4] = ["V2", "FLAT", "SKY ISLANDS", "V1"];
/// The mode flags each row sets, in `WORLD_TYPES` order. V1 sets none: the
/// generator bit absent means 1.2's terrain (see `mode::FLAG_ALPHA`).
const WORLD_TYPE_FLAGS: [u8; 4] =
    [mode::FLAG_ALPHA, mode::FLAG_FLAT, mode::FLAG_SKY, 0];

#[optimize(size)]
fn text(font: &FontAtlas, y: i16, line: &str, color: (u8, u8, u8)) {
    let x = (SCREEN_W as i16 - line.len() as i16 * 8) / 2;
    crate::text_now(font, x, y, line, color);
}

// ---------------------------------------------------------------------------
// Painting: the pause menu's own look, drawn immediately.
//
// These screens run their own loop and write straight to the GPU (the pause
// menu's display list belongs to the world frame), so each piece here is the
// immediate twin of the pause menu's: `panel_now` is `menu_panel`,
// `badge_now` is `ui_badge`, `row_button_now` is `mc_button`. Same panel,
// bevels, badge hints and ink, so WORLDS, CREATE NEW WORLD and the demo list
// read as part of the game's menus instead of a dark-brown tool screen.
// ---------------------------------------------------------------------------

/// The world-list dialog. Taller than the pause panel so a full page of worlds
/// fits above the selected entry's details.
const LIST_X: i16 = 24;
const LIST_Y: i16 = 6;
const LIST_W: i16 = 272;
const LIST_H: i16 = crate::MENU_PANEL_TALL_H; // to y=220
const LIST_ROW_H: i16 = 14;
const LIST_ROWS_Y: i16 = 44;
/// A page of nine rows: ten would reach the details lines, which must stay
/// clear of the foot hints under them.
const LIST_PAGE: usize = 9;
const LIST_DETAIL_Y: i16 = 176;
const LIST_FOOT_Y: i16 = 200;
/// The create form: six values, two buttons, and a line for the seed error.
const CREATE_H: i16 = 176;
const CREATE_MSG_Y: i16 = 164;
/// A yes/no confirmation: the question, its consequence, two buttons.
const CONFIRM_H: i16 = 112;
const CONFIRM_BTN_Y: i16 = 88;

#[optimize(size)]
fn list_row_y(r: usize) -> i16 {
    LIST_ROWS_Y + r as i16 * LIST_ROW_H
}

#[optimize(size)]
fn list_top(sel: usize) -> usize {
    if sel >= LIST_PAGE {
        sel + 1 - LIST_PAGE
    } else {
        0
    }
}

/// True while the list on screen was opened from the title. Only the title
/// passes `allow_create` to [`menu`]; the pause menu's LOAD WORLD goes through
/// [`pick_load`] with `false`. The screens nested inside the list inherit it.
static mut FROM_TITLE: bool = false;

/// The frame the dialog sits on. On the title it repaints the title's sky, so
/// the clouds and the sun keep moving behind the panel (as they do behind
/// CONTROLS and SETTINGS) instead of freezing on the last title frame. Over a
/// world it lays the opaque wash: the world is not redrawn under this loop, so
/// a per-frame blend would compound and fade to black.
#[optimize(size)]
fn backdrop() {
    if unsafe { FROM_TITLE } {
        crate::title_sky_frame();
    } else {
        crate::wash_now();
    }
}

/// The menu dialog: light panel, black outline, inset bevel, centred title.
#[optimize(size)]
fn panel_frame(font: &FontAtlas, title: &str) {
    panel_frame_h(font, title, LIST_H);
}

/// The same dialog at another height, for screens that do not need the full
/// page (the create form).
#[optimize(size)]
fn panel_frame_h(font: &FontAtlas, title: &str, h: i16) {
    crate::panel_frame_now(font, LIST_X, LIST_Y, LIST_W, h, title);
}

/// One control hint on the panel face.
#[optimize(size)]
fn hint(
    font: &FontAtlas,
    x: i16,
    y: i16,
    key: &str,
    tint: (u8, u8, u8),
    action: &str,
) -> i16 {
    crate::hint_now(font, x, y, key, tint, action)
}

/// One row of a list: the pause menu's bevelled button under a label, with an
/// optional right-aligned value (the card cost, a setting).
#[optimize(size)]
fn list_row(font: &FontAtlas, y: i16, label: &str, right: &str, sel: bool) {
    crate::row_button_now(y, sel);
    let color = if sel { crate::MC_LABEL_SEL } else { crate::MC_LABEL };
    crate::text_now(font, crate::MENU_TEXT_X, y + 3, label, color);
    if !right.is_empty() {
        let x = crate::MENU_BTN_X + crate::MENU_BTN_W - 8 - right.len() as i16 * 8;
        crate::text_now(font, x, y + 3, right, color);
    }
}

/// Scroll marks down the right edge of the page.
#[optimize(size)]
fn scroll_marks(font: &FontAtlas, top: usize, rows: usize, vis: usize) {
    // In the panel's gutter, right of the buttons and clear of their values.
    let x = crate::MENU_BTN_X + crate::MENU_BTN_W + 1;
    if top > 0 {
        crate::text_now(font, x, LIST_ROWS_Y, "^", crate::MC_INK);
    }
    if top + vis < rows {
        crate::text_now(font, x, list_row_y(vis - 1), "v", crate::MC_INK);
    }
}

/// Put the "reading card" dialog up before the synchronous card walk that
/// fills the WORLDS list, so the screen does not just freeze silently.
#[inline(never)]
#[optimize(size)]
fn show_card_reading(font: &FontAtlas, fb: &mut screen::Screen) {
    crate::settle_gpu();
    backdrop();
    panel_frame(font, "MEMORY CARD");
    text(font, 92, "READING SLOT 1...", crate::MC_INK);
    crate::draw_brightness_now();
    gpu::draw_sync();
    fb.swap();
}

#[optimize(size)]
fn put_dec(buf: &mut [u8], at: &mut usize, v: usize) {
    let mut digits = [0u8; psx_math::fmt::I32_DEC_MAX];
    let s = psx_math::fmt::i32_dec(&mut digits, v as i32).as_bytes();
    let mut i = 0;
    while i < s.len() {
        buf[*at] = s[i];
        *at += 1;
        i += 1;
    }
}

#[optimize(size)]
fn put_bytes(buf: &mut [u8], at: &mut usize, bytes: &[u8]) {
    let mut i = 0;
    while i < bytes.len() {
        buf[*at] = bytes[i];
        *at += 1;
        i += 1;
    }
}

#[optimize(size)]
fn name_str(name: &[u8; NAME_BYTES]) -> &str {
    let mut n = NAME_BYTES;
    while n > 0 && (name[n - 1] == b' ' || name[n - 1] == 0) {
        n -= 1;
    }
    if n == 0 {
        return "WORLD";
    }
    unsafe { core::str::from_utf8_unchecked(&name[..n]) }
}

#[optimize(size)]
fn allowed_name(c: u8) -> bool {
    (0x20..=0x7E).contains(&c)
}

#[optimize(size)]
fn allowed_seed(c: u8) -> bool {
    c == b'-' || c.is_ascii_digit()
}

#[optimize(size)]
fn seed_value(bytes: &[u8], entropy: i32) -> Result<i32, ()> {
    if bytes.is_empty() {
        return Ok(entropy);
    }
    let (neg, start) = if bytes[0] == b'-' {
        (true, 1)
    } else {
        (false, 0)
    };
    if start >= bytes.len() {
        return Err(());
    }
    let mut v: i32 = 0;
    let mut i = start;
    while i < bytes.len() {
        let d = bytes[i];
        if !d.is_ascii_digit() {
            return Err(());
        }
        v = v.checked_mul(10).ok_or(())?;
        v = v.checked_add((d - b'0') as i32).ok_or(())?;
        i += 1;
    }
    if neg {
        v.checked_neg().ok_or(())
    } else {
        Ok(v)
    }
}

/// Ask for a profile's name.
#[cfg(feature = "duo")]
pub fn ask_name(font: &FontAtlas, fb: &mut screen::Screen, label: &str) -> Option<[u8; NAME_BYTES]> {
    let (b, len) = edit_field(font, fb, label, b"", NAME_BYTES, allowed_name)?;
    Some(crate::demo::name_field(&b[..len]))
}

/// Edit one text field with the on-screen keyboard; returns None on cancel.
#[optimize(size)]
fn edit_field(
    font: &FontAtlas,
    fb: &mut screen::Screen,
    label: &str,
    initial: &[u8],
    max: usize,
    allowed: fn(u8) -> bool,
) -> Option<([u8; 12], usize)> {
    let mut buf = [0u8; 12];
    let mut len = initial.len().min(max);
    let mut i = 0;
    while i < len {
        buf[i] = initial[i];
        i += 1;
    }
    let mut kb = Keyboard::new();
    let mut prev = poll_pad().buttons;
    let (mut rl, mut rr, mut ru, mut rd) = (0u16, 0u16, 0u16, 0u16);
    #[cfg(not(target_arch = "mips"))]
    psx_io::ui::set_text_mode(true);
    loop {
        sfx::tick();
        music::tick();
        let pad = poll_pad().buttons;
        #[cfg(not(target_arch = "mips"))]
        loop {
            let code = psx_io::ui::take_text();
            if code == 0 {
                break;
            }
            match code {
                8 => {
                    if len > 0 {
                        len -= 1;
                        sfx::blip();
                    }
                }
                10 => {
                    psx_io::ui::set_text_mode(false);
                    sfx::confirm();
                    return Some((buf, len));
                }
                27 => {
                    psx_io::ui::set_text_mode(false);
                    sfx::blip();
                    return None;
                }
                c if (0x20..=0x7E).contains(&c) => {
                    if allowed(c as u8) && len < max {
                        buf[len] = c as u8;
                        len += 1;
                        sfx::blip();
                    }
                }
                _ => {}
            }
        }
        if pad.pressed_since(prev, button::CIRCLE) {
            #[cfg(not(target_arch = "mips"))]
            psx_io::ui::set_text_mode(false);
            sfx::blip();
            return None;
        }
        if crate::nav_repeat(pad.is_held(button::LEFT), &mut rl) {
            kb.step(Direction::Left);
            sfx::blip();
        }
        if crate::nav_repeat(pad.is_held(button::RIGHT), &mut rr) {
            kb.step(Direction::Right);
            sfx::blip();
        }
        if crate::nav_repeat(pad.is_held(button::UP), &mut ru) {
            kb.step(Direction::Up);
            sfx::blip();
        }
        if crate::nav_repeat(pad.is_held(button::DOWN), &mut rd) {
            kb.step(Direction::Down);
            sfx::blip();
        }
        let action = if pad.pressed_since(prev, button::CROSS) {
            Some(kb.activate())
        } else {
            kb.shortcut(pad, prev)
        };
        if let Some(action) = action {
            match action {
                OskAction::Insert(c) => {
                    if allowed(c) && len < max {
                        buf[len] = c;
                        len += 1;
                    }
                    sfx::blip();
                }
                OskAction::Backspace => {
                    if len > 0 {
                        len -= 1;
                    }
                    sfx::blip();
                }
                OskAction::Commit => {
                    #[cfg(not(target_arch = "mips"))]
                    psx_io::ui::set_text_mode(false);
                    return Some((buf, len));
                }
                OskAction::None => sfx::blip(),
            }
        }
        prev = pad;
        // The keyboard screen keeps its own dark look: the field is the label
        // and the text being typed, nothing else.
        let white = (0xF0, 0xF0, 0xF0);
        gpu::draw_rect_flat(0, 0, crate::screen_w() as u16, 240, 0x18, 0x14, 0x10);
        text(font, 28, label, white);
        let mut shown = [0u8; 13];
        let mut sn = 0;
        put_bytes(&mut shown, &mut sn, &buf[..len]);
        shown[sn] = b'_';
        sn += 1;
        let val = unsafe { core::str::from_utf8_unchecked(&shown[..sn]) };
        text(font, 52, val, white);
        kb.draw(font, "X: TYPE  O: CANCEL  []: DEL");
        draw_brightness_now();
        gpu::draw_sync();
        fb.swap();
    }
}

/// The CREATE NEW WORLD form.
#[inline(never)]
#[optimize(size)]
fn create_screen(font: &FontAtlas, fb: &mut screen::Screen, entropy: i32) -> Option<WorldCreate> {
    let mut name = *b"WORLD   ";
    let mut seed = [0u8; 12];
    let mut seed_len = 0usize;
    let mut game_mode = 0usize;
    let mut difficulty = 0usize;
    let mut world_type = 0usize;
    let mut size = 0usize;
    let mut sel = 0usize;
    // One row more on the PC, before the buttons: whose limits the world has.
    #[cfg(not(target_arch = "mips"))]
    let mut ps1_mode = !psx_io::ui::worlds_folder();
    const MORE: usize = !cfg!(target_arch = "mips") as usize;
    const CREATE: usize = 6 + MORE;
    let mut error = false;
    let mut prev = poll_pad().buttons;
    loop {
        sfx::tick();
        music::tick();
        #[cfg(not(target_arch = "mips"))]
        crate::ui_poll_mouse(true);
        let mut pad = poll_pad().buttons;
        #[cfg(not(target_arch = "mips"))]
        {
            let ui = crate::ui_mouse();
            if let Some((mx, my)) = ui.logical() {
                let mut hit = None;
                if mx >= crate::MENU_BTN_X && mx < crate::MENU_BTN_X + crate::MENU_BTN_W {
                    let mut r = 0usize;
                    while r < 8 + MORE {
                        let y = list_row_y(r);
                        if my >= y && my < y + 13 {
                            hit = Some(r);
                            break;
                        }
                        r += 1;
                    }
                }
                if let Some(r) = hit {
                    if (ui.moved || ui.left || ui.right) && sel != r {
                        sel = r;
                        error = false;
                        sfx::blip();
                    }
                    if ui.left {
                        pad = ButtonState::from_bits(pad.bits() | button::CROSS);
                    }
                    if ui.right {
                        pad = ButtonState::from_bits(pad.bits() | button::CIRCLE);
                    }
                } else if ui.right {
                    pad = ButtonState::from_bits(pad.bits() | button::CIRCLE);
                }
                if ui.wheel > 0 {
                    sel = if sel == 0 { 7 + MORE } else { sel - 1 };
                    error = false;
                    sfx::blip();
                } else if ui.wheel < 0 {
                    sel = (sel + 1) % (8 + MORE);
                    error = false;
                    sfx::blip();
                }
            } else if ui.right {
                pad = ButtonState::from_bits(pad.bits() | button::CIRCLE);
            }
        }
        if pad.pressed_since(prev, button::CIRCLE) {
            sfx::blip();
            return None;
        }
        if pad.pressed_since(prev, button::UP) {
            sel = if sel == 0 { 7 + MORE } else { sel - 1 };
            error = false;
            sfx::blip();
        }
        if pad.pressed_since(prev, button::DOWN) {
            sel = (sel + 1) % (8 + MORE);
            error = false;
            sfx::blip();
        }
        let left = pad.pressed_since(prev, button::LEFT);
        let right = pad.pressed_since(prev, button::RIGHT);
        if (left || right) && (2..=5 + MORE).contains(&sel) {
            let flip = |v: &mut usize| {
                if left && !right {
                    *v = 1 - *v;
                } else if right && !left {
                    *v = 1 - *v;
                }
            };
            match sel {
                2 => flip(&mut size),
                3 => {
                    let n = WORLD_TYPES.len();
                    if left && !right {
                        world_type = (world_type + n - 1) % n;
                    } else if right && !left {
                        world_type = (world_type + 1) % n;
                    }
                }
                4 => flip(&mut difficulty),
                #[cfg(not(target_arch = "mips"))]
                6 => ps1_mode = !(ps1_mode && psx_io::ui::worlds_folder()),
                _ => flip(&mut game_mode),
            }
            error = false;
            sfx::blip();
        }
        if pad.pressed_since(prev, button::CROSS) {
            match sel {
                0 => {
                    let mut n = NAME_BYTES;
                    while n > 0 && name[n - 1] == b' ' {
                        n -= 1;
                    }
                    if let Some((b, len)) = edit_field(font, fb, "WORLD NAME (8 CHARS)", &name[..n], NAME_BYTES, allowed_name) {
                        name = [b' '; NAME_BYTES];
                        let mut i = 0;
                        while i < len {
                            name[i] = b[i];
                            i += 1;
                        }
                    }
                    prev = poll_pad().buttons;
                    continue;
                }
                1 => {
                    if let Some((b, len)) = edit_field(font, fb, "SEED (BLANK = RANDOM)", &seed[..seed_len], 11, allowed_seed) {
                        seed = b;
                        seed_len = len;
                    }
                    error = false;
                    prev = poll_pad().buttons;
                    continue;
                }
                2 => size = 1 - size,
                3 => world_type = (world_type + 1) % WORLD_TYPES.len(),
                4 => difficulty = 1 - difficulty,
                5 => game_mode = 1 - game_mode,
                #[cfg(not(target_arch = "mips"))]
                6 => ps1_mode = !(ps1_mode && psx_io::ui::worlds_folder()),
                CREATE => match seed_value(&seed[..seed_len], entropy) {
                    Ok(v) => {
                        let (regions, _) = MODES[size];
                        let mut flags = 0u8;
                        if game_mode == 1 {
                            flags |= mode::FLAG_CREATIVE;
                        }
                        if difficulty == 1 {
                            flags |= mode::FLAG_PEACEFUL;
                        }
                        flags |= WORLD_TYPE_FLAGS[world_type];
                        #[cfg(not(target_arch = "mips"))]
                        if !ps1_mode {
                            flags |= mode::FLAG_PC;
                        }
                        return Some(WorldCreate {
                            name,
                            seed: v,
                            regions,
                            flags,
                        });
                    }
                    Err(()) => error = true,
                },
                _ => return None,
            }
            sfx::blip();
        }
        prev = pad;

        backdrop();
        panel_frame_h(font, "CREATE NEW WORLD", CREATE_H + MORE as i16 * LIST_ROW_H);
        let x = hint(font, LIST_X + 18, 26, "X", crate::PS_CROSS, "CHANGE");
        let x = hint(font, x, 26, "<>", crate::PS_KEY, "ADJUST");
        let _ = hint(font, x, 26, "O", crate::PS_CIRCLE, "BACK");
        let mut line = [0u8; 32];
        let mut put_row = |r: usize, label: &[u8], value: &[u8]| {
            let mut n = 0;
            put_bytes(&mut line, &mut n, label);
            put_bytes(&mut line, &mut n, value);
            let s = unsafe { core::str::from_utf8_unchecked(&line[..n]) };
            list_row(font, list_row_y(r), s, "", sel == r);
        };
        put_row(0, b"NAME: ", name_str(&name).as_bytes());
        let seed_s: &[u8] = if seed_len == 0 {
            b"RANDOM"
        } else {
            &seed[..seed_len]
        };
        put_row(1, b"SEED: ", seed_s);
        put_row(2, b"WORLD SIZE: ", MODES[size].1.as_bytes());
        put_row(3, b"WORLD TYPE: ", WORLD_TYPES[world_type].as_bytes());
        put_row(4, b"DIFFICULTY: ", DIFFICULTIES[difficulty].as_bytes());
        put_row(5, b"GAME MODE: ", GAME_MODES[game_mode].as_bytes());
        #[cfg(not(target_arch = "mips"))]
        put_row(6, b"PS1 MODE: ", if ps1_mode { b"ON" } else { b"OFF" });
        list_row(font, list_row_y(CREATE), "CREATE WORLD", "", sel == CREATE);
        list_row(font, list_row_y(CREATE + 1), "BACK", "", sel == CREATE + 1);
        if error {
            text(font, CREATE_MSG_Y + MORE as i16 * LIST_ROW_H, "SEED MUST BE A NUMBER", crate::WARN_INK);
        }
        draw_brightness_now();
        gpu::draw_sync();
        fb.swap();
    }
}

/// Two metadata lines for the highlighted save, drawn under the scrolling list
/// on the panel face. `notice` takes the first line: the outcome of the last
/// card operation is more urgent than the world's mode.
#[inline(never)]
#[optimize(size)]
fn draw_details(font: &FontAtlas, e: &save::WorldEntry, notice: bool) {
    let mut l1 = [0u8; 40];
    let mut n1 = 0;
    put_bytes(&mut l1, &mut n1, if e.flags & mode::FLAG_CREATIVE != 0 { b"CREATIVE" } else { b"SURVIVAL" });
    put_bytes(&mut l1, &mut n1, b"  ");
    if e.flags & mode::FLAG_FLAT != 0 {
        put_bytes(&mut l1, &mut n1, b"FLAT");
    } else if e.flags & mode::FLAG_SKY != 0 {
        put_bytes(&mut l1, &mut n1, b"SKY ISLANDS");
    } else if e.flags & mode::FLAG_ALPHA != 0 {
        put_bytes(&mut l1, &mut n1, b"V2 WORLD");
    } else {
        put_bytes(&mut l1, &mut n1, b"V1 WORLD");
    }
    put_bytes(&mut l1, &mut n1, b"  ");
    put_bytes(&mut l1, &mut n1, if e.flags & mode::FLAG_PEACEFUL != 0 { b"PEACEFUL" } else { b"NORMAL" });
    let s1 = unsafe { core::str::from_utf8_unchecked(&l1[..n1]) };
    if !notice {
        text(font, LIST_DETAIL_Y, s1, crate::MC_INK);
    }
    let mut l2 = [0u8; 40];
    let mut n2 = 0;
    put_bytes(&mut l2, &mut n2, b"DAY ");
    put_dec(&mut l2, &mut n2, (e.day / DAY_LEN) as usize);
    put_bytes(&mut l2, &mut n2, b"  EDITS ");
    put_dec(&mut l2, &mut n2, e.edits as usize);
    // The save's count stops there; the PC's worlds go on.
    #[cfg(not(target_arch = "mips"))]
    if e.edits == u16::MAX {
        put_bytes(&mut l2, &mut n2, b"+");
    }
    put_bytes(&mut l2, &mut n2, b"  ");
    put_bytes(
        &mut l2,
        &mut n2,
        match e.dim {
            1 => b"INFERNO",
            2 => b"VOID",
            _ => b"OVERWORLD",
        },
    );
    let s2 = unsafe { core::str::from_utf8_unchecked(&l2[..n2]) };
    text(font, LIST_DETAIL_Y + 10, s2, crate::MC_INK);
}

/// Is it one of the card's worlds, listed behind the folder's (PC)? Those are
/// played and copied from here, never changed.
#[inline(always)]
fn on_card(_e: &save::WorldEntry) -> bool {
    #[cfg(not(target_arch = "mips"))]
    return save::folder::card_slot(_e.slot).is_some();
    #[cfg(target_arch = "mips")]
    false
}

/// Reload the card's world list after a delete/copy and keep the selection valid.
#[inline(never)]
#[optimize(size)]
fn reload_worlds(
    font: &FontAtlas,
    fb: &mut screen::Screen,
    list: &mut save::Worlds,
    sel: &mut usize,
    extra: usize,
) {
    show_card_reading(font, fb);
    *list = save::worlds();
    if *sel >= list.count + extra {
        *sel = (list.count + extra).saturating_sub(1);
    }
}

/// Run a world copy or rename to completion behind the memory-card screen.
/// `refused` is what starting it returned. Returns None when it succeeded,
/// otherwise the message to show.
#[inline(never)]
#[optimize(size)]
fn copy_screen(
    font: &FontAtlas,
    fb: &mut screen::Screen,
    refused: Option<&'static str>,
) -> Option<&'static str> {
    if refused.is_some() {
        return refused;
    }
    loop {
        sfx::tick();
        music::tick();
        if let Some(msg) = save::copy_poll() {
            crate::clear_saving_screen();
            return if msg.is_empty() { None } else { Some(msg) };
        }
        crate::present_saving(fb, font);
    }
}

/// Rows above the saved worlds: CREATE NEW WORLD and TUTORIAL WORLD.
const NEW_ROWS: usize = 2;

/// Open the worlds menu. With `allow_create`, the first row creates a new
/// world and the second opens the tutorial; saved worlds load on Cross, copy/backup on Select,
/// rename on Start and delete on Square.
#[inline(never)]
#[optimize(size)]
pub fn menu(font: &FontAtlas, fb: &mut screen::Screen, entropy: i32, allow_create: bool) -> Action {
    // Only the title passes `allow_create`; that is also what says the sky,
    // not a world, is behind this dialog.
    unsafe { FROM_TITLE = allow_create };
    crate::settle_gpu();
    show_card_reading(font, fb);
    let mut list = save::worlds();
    let mut sel = 0usize;
    {
        let preferred = save::current_slot().map(|s| s as i16).unwrap_or(unsafe { LAST_SLOT });
        if preferred >= 0 {
            let mut i = 0usize;
            while i < list.count {
                if list.entries[i].slot as i16 == preferred {
                    sel = i + if allow_create { NEW_ROWS } else { 0 };
                    break;
                }
                i += 1;
            }
        }
    }
    let mut confirm = false;
    let mut failed = false;
    let mut notice: &'static str = "";
    let mut prev = poll_pad().buttons;
    loop {
        let create_rows = if allow_create { NEW_ROWS } else { 0 };
        let rows = list.count + create_rows;
        if rows == 0 {
            return Action::None;
        }
        if sel >= rows {
            sel = rows - 1;
        }
        sfx::tick();
        music::tick();
        #[cfg(not(target_arch = "mips"))]
        crate::ui_poll_mouse(true);
        let pad = poll_pad().buttons;
        #[cfg(not(target_arch = "mips"))]
        let (mouse_cross, mouse_back, mouse_demos) = {
            let ui = crate::ui_mouse();
            let mut mcross = false;
            let mut mback = false;
            let mut mdemos = false;
            if confirm {
                if ui.right {
                    mback = true;
                }
            } else if let Some((mx, my)) = ui.logical() {
                let vis = LIST_PAGE;
                let top = list_top(sel);
                let mut hit = None;
                if mx >= crate::MENU_BTN_X && mx < crate::MENU_BTN_X + crate::MENU_BTN_W {
                    let mut r = top;
                    while r < rows && r < top + vis {
                        let y = list_row_y(r - top);
                        if my >= y - 1 && my < y + 12 {
                            hit = Some(r);
                            break;
                        }
                        r += 1;
                    }
                }
                if let Some(r) = hit {
                    if (ui.moved || ui.left || ui.right) && sel != r {
                        sel = r;
                        notice = "";
                        sfx::blip();
                    }
                    if ui.left {
                        mcross = true;
                    }
                    if ui.right {
                        mback = true;
                    }
                } else {
                    // The TRIANGLE DEMOS badge at the foot of the panel.
                    if ui.left
                        && rows > 0
                        && my >= LIST_FOOT_Y - 3
                        && my < LIST_FOOT_Y + 11
                        && mx >= LIST_X + 96
                        && mx < LIST_X + 200
                    {
                        mdemos = true;
                    }
                    if ui.right {
                        mback = true;
                    }
                }
                if ui.wheel > 0 && rows > 0 {
                    sel = if sel == 0 { rows - 1 } else { sel - 1 };
                    notice = "";
                    sfx::blip();
                } else if ui.wheel < 0 && rows > 0 {
                    sel = (sel + 1) % rows;
                    notice = "";
                    sfx::blip();
                }
            } else if ui.right {
                mback = true;
            }
            (mcross, mback, mdemos)
        };
        #[cfg(target_arch = "mips")]
        let (mouse_cross, mouse_back, mouse_demos) = (false, false, false);
        if confirm {
            if pad.pressed_since(prev, button::CIRCLE) || mouse_back {
                confirm = false;
                failed = false;
                notice = "";
                sfx::blip();
            } else if pad.pressed_since(prev, button::CROSS) {
                let slot = list.entries[sel - create_rows].slot;
                if save::delete_world(slot) {
                    confirm = false;
                    failed = false;
                    notice = "";
                    reload_worlds(font, fb, &mut list, &mut sel, create_rows);
                    sfx::blip();
                } else {
                    failed = true;
                    sfx::blip();
                }
            }
        } else if pad.pressed_since(prev, button::CIRCLE) || mouse_back {
            sfx::blip();
            return Action::None;
        } else if pad.pressed_since(prev, button::UP) {
            sel = if sel == 0 { rows - 1 } else { sel - 1 };
            notice = "";
            sfx::blip();
        } else if pad.pressed_since(prev, button::DOWN) {
            sel = (sel + 1) % rows;
            notice = "";
            sfx::blip();
        } else if !crate::duo::ON && (pad.pressed_since(prev, button::TRIANGLE) || mouse_demos) {
            notice = "";
            if let Some(slot) = demos_menu(font, fb) {
                sfx::confirm();
                return Action::PlayDemo(slot);
            }
            prev = poll_pad().buttons;
            reload_worlds(font, fb, &mut list, &mut sel, create_rows);
            continue;
        } else if pad.pressed_since(prev, button::CROSS) || mouse_cross {
            notice = "";
            if allow_create && sel == 0 {
                if let Some(w) = create_screen(font, fb, entropy) {
                    sfx::confirm();
                    return Action::Create(w);
                }
                prev = poll_pad().buttons;
                continue;
            }
            if sel < create_rows {
                return Action::Load(save::TUTORIAL);
            }
            let slot = list.entries[sel - create_rows].slot;
            return Action::Load(slot);
        } else if pad.pressed_since(prev, button::SELECT) && sel >= create_rows {
            let slot = list.entries[sel - create_rows].slot;
            failed = false;
            match copy_screen(font, fb, save::copy_world(slot)) {
                None => {
                    notice = "COPIED";
                    reload_worlds(font, fb, &mut list, &mut sel, create_rows);
                    sfx::confirm();
                }
                Some(msg) => {
                    notice = msg;
                    sfx::blip();
                }
            }
        } else if cfg!(not(target_arch = "mips")) && pad.pressed_since(prev, button::R1) && sel >= create_rows {
            #[cfg(not(target_arch = "mips"))]
            if save::folder::card_slot(list.entries[sel - create_rows].slot).is_none() && psx_io::ui::worlds_folder() {
                sfx::confirm();
                notice = to_ps1::run(font, fb, list.entries[sel - create_rows].slot).unwrap_or("");
                prev = poll_pad().buttons;
                continue;
            }
        } else if pad.pressed_since(prev, button::START) && sel >= create_rows {
            notice = "";
            failed = false;
            sfx::blip();
            let e = list.entries[sel - create_rows];
            let mut n = NAME_BYTES;
            while n > 0 && e.name[n - 1] == b' ' {
                n -= 1;
            }
            if let Some((b, len)) =
                edit_field(font, fb, "WORLD NAME (8 CHARS)", &e.name[..n], NAME_BYTES, allowed_name)
            {
                let name = crate::demo::name_field(&b[..len]);
                if name != e.name {
                    show_card_reading(font, fb);
                    match copy_screen(font, fb, save::rename_world(&e, &name)) {
                        None => {
                            notice = "RENAMED";
                            reload_worlds(font, fb, &mut list, &mut sel, create_rows);
                            sfx::confirm();
                        }
                        Some(msg) => {
                            notice = msg;
                            sfx::blip();
                        }
                    }
                }
            }
            prev = poll_pad().buttons;
            continue;
        } else if pad.pressed_since(prev, button::SQUARE) && sel >= create_rows && on_card(&list.entries[sel - create_rows]) {
            notice = "THAT ONE IS ON THE MEMORY CARD";
            sfx::blip();
        } else if pad.pressed_since(prev, button::SQUARE) && sel >= create_rows {
            confirm = true;
            failed = false;
            notice = "";
            sfx::blip();
        }
        prev = pad;

        if confirm {
            backdrop();
            panel_frame_h(font, "DELETE WORLD", CONFIRM_H);
            let name = name_str(&list.entries[sel - create_rows].name);
            let mut line = [0u8; 32];
            let mut n = 0;
            put_bytes(&mut line, &mut n, b"DELETE ");
            put_bytes(&mut line, &mut n, name.as_bytes());
            put_bytes(&mut line, &mut n, b"?");
            let title = unsafe { core::str::from_utf8_unchecked(&line[..n]) };
            text(font, 46, title, crate::MC_INK);
            text(font, 60, "THIS CANNOT BE UNDONE.", crate::WARN_INK);
            if failed {
                text(font, 74, "COULD NOT DELETE.", crate::WARN_INK);
            }
            let x = hint(font, LIST_X + 18, CONFIRM_BTN_Y, "X", crate::PS_CROSS, "DELETE");
            let _ = hint(font, x, CONFIRM_BTN_Y, "O", crate::PS_CIRCLE, "BACK");
        } else {
            backdrop();
            panel_frame(font, "WORLDS");
            let on_create = allow_create && sel == 0;
            let x = hint(
                font,
                LIST_X + 18,
                26,
                "X",
                crate::PS_CROSS,
                if on_create { "CREATE" } else { "LOAD" },
            );
            let x = if sel < create_rows || on_card(&list.entries[sel - create_rows]) {
                x
            } else {
                hint(font, x, 26, "[]", crate::PS_SQUARE, "DELETE")
            };
            let _x = hint(font, x, 26, "O", crate::PS_CIRCLE, "BACK");
            #[cfg(not(target_arch = "mips"))]
            if sel >= create_rows && psx_io::ui::worlds_folder()
                && save::folder::card_slot(list.entries[sel - create_rows].slot).is_none()
            {
                let _ = hint(font, _x, 26, "R1", crate::PS_KEY, "PS1");
            }
            let vis = LIST_PAGE;
            let top = list_top(sel);
            let mut r = top;
            while r < rows && r < top + vis {
                let y = list_row_y(r - top);
                if allow_create && r == 0 {
                    list_row(font, y, "CREATE NEW WORLD", "", r == sel);
                } else if r < create_rows {
                    list_row(font, y, "TUTORIAL WORLD", "", r == sel);
                } else {
                    let slot = r - create_rows;
                    let e = &list.entries[slot];
                    let mut line = [0u8; 32];
                    let mut n = 0;
                    let num = e.slot as usize + 1;
                    #[cfg(not(target_arch = "mips"))]
                    let on_card = save::folder::card_slot(e.slot);
                    #[cfg(not(target_arch = "mips"))]
                    let num = on_card.map_or(num, |s| s as usize + 1);
                    line[n] = b'0' + (num / 10) as u8;
                    line[n + 1] = b'0' + (num % 10) as u8;
                    line[n + 2] = b' ';
                    n += 3;
                    put_bytes(&mut line, &mut n, name_str(&e.name).as_bytes());
                    let left = unsafe { core::str::from_utf8_unchecked(&line[..n]) };
                    let mut right = [0u8; 16];
                    let mut rn = 0;
                    put_dec(&mut right, &mut rn, e.blocks as usize);
                    // Most worlds are one block now that saves are packed, so
                    // "1 BLOCKS" would be the common case on the card list.
                    let unit: &[u8] = if e.blocks == 1 { b" BLOCK" } else { b" BLOCKS" };
                    put_bytes(&mut right, &mut rn, unit);
                    #[cfg(not(target_arch = "mips"))]
                    if on_card.is_some() {
                        rn = 0;
                        put_bytes(&mut right, &mut rn, b"MEMORY CARD");
                    } else if e.over {
                        rn = 0;
                        put_bytes(&mut right, &mut rn, b"PC ONLY");
                    }
                    let right = unsafe { core::str::from_utf8_unchecked(&right[..rn]) };
                    list_row(font, y, left, right, r == sel);
                }
                r += 1;
            }
            scroll_marks(font, top, rows, vis);
            // Metadata for the highlighted save, or the last card operation.
            let details = sel >= create_rows;
            if details {
                draw_details(font, &list.entries[sel - create_rows], !notice.is_empty());
            }
            if !notice.is_empty() {
                text(font, LIST_DETAIL_Y, notice, crate::WARN_INK);
            }
            if list.count == 0 {
                let none = "NO SAVE ON THIS CARD";
                #[cfg(not(target_arch = "mips"))]
                let none = if psx_io::ui::worlds_folder() { "NO WORLDS YET" } else { none };
                text(font, 100, none, crate::MC_INK);
            }
            // The secondary actions: copying a world, the demo list, renaming.
            if list.count != 0 {
                let x = hint(font, LIST_X + 18, LIST_FOOT_Y, "SEL", crate::PS_KEY, "COPY");
                let x = if crate::duo::ON { x } else { hint(font, x, LIST_FOOT_Y, "/\\", crate::PS_TRIANGLE, "DEMOS") };
                let _ = hint(font, x, LIST_FOOT_Y, "START", crate::PS_KEY, "RENAME");
            }
        }
        draw_brightness_now();
        gpu::draw_sync();
        fb.swap();
    }
}

/// Hidden demo list: Triangle from WORLDS. Cross plays a valid demo, Square
/// deletes one with confirmation, Circle backs out.
#[inline(never)]
#[optimize(size)]
fn demos_menu(font: &FontAtlas, fb: &mut screen::Screen) -> Option<u8> {
    show_card_reading(font, fb);
    let mut list = save::demos();
    let mut sel = 0usize;
    let mut confirm = false;
    let mut failed = false;
    let mut prev = poll_pad().buttons;
    loop {
        if sel >= list.count && sel != 0 {
            sel = list.count - 1;
        }
        sfx::tick();
        music::tick();
        #[cfg(not(target_arch = "mips"))]
        crate::ui_poll_mouse(true);
        let pad = poll_pad().buttons;
        #[cfg(not(target_arch = "mips"))]
        let (mouse_cross, mouse_back) = {
            let ui = crate::ui_mouse();
            let mut mcross = false;
            let mut mback = false;
            if confirm {
                if ui.right {
                    mback = true;
                }
            } else if let Some((mx, my)) = ui.logical() {
                if list.count != 0 && mx >= crate::MENU_BTN_X && mx < crate::MENU_BTN_X + crate::MENU_BTN_W {
                    let vis = LIST_PAGE;
                    let top = list_top(sel);
                    let mut r = top;
                    while r < list.count && r < top + vis {
                        let y = list_row_y(r - top);
                        if my >= y - 1 && my < y + 12 {
                            if (ui.moved || ui.left || ui.right) && sel != r {
                                sel = r;
                                sfx::blip();
                            }
                            if ui.left {
                                mcross = true;
                            }
                            if ui.right {
                                mback = true;
                            }
                            break;
                        }
                        r += 1;
                    }
                    if ui.wheel > 0 {
                        sel = if sel == 0 { list.count - 1 } else { sel - 1 };
                        sfx::blip();
                    } else if ui.wheel < 0 {
                        sel = (sel + 1) % list.count;
                        sfx::blip();
                    }
                }
                if mcross == false && ui.right {
                    mback = true;
                }
            } else if ui.right {
                mback = true;
            }
            (mcross, mback)
        };
        #[cfg(target_arch = "mips")]
        let (mouse_cross, mouse_back) = (false, false);
        if confirm {
            if pad.pressed_since(prev, button::CIRCLE) || mouse_back {
                confirm = false;
                failed = false;
                sfx::blip();
            } else if pad.pressed_since(prev, button::CROSS) {
                if save::delete_demo(list.entries[sel].slot) {
                    confirm = false;
                    failed = false;
                    show_card_reading(font, fb);
                    list = save::demos();
                } else {
                    failed = true;
                }
                sfx::blip();
            }
        } else if pad.pressed_since(prev, button::CIRCLE) || mouse_back {
            sfx::blip();
            return None;
        } else if list.count != 0 {
            if pad.pressed_since(prev, button::UP) {
                sel = if sel == 0 { list.count - 1 } else { sel - 1 };
                sfx::blip();
            } else if pad.pressed_since(prev, button::DOWN) {
                sel = (sel + 1) % list.count;
                sfx::blip();
            } else if pad.pressed_since(prev, button::CROSS) || mouse_cross {
                if list.entries[sel].valid {
                    return Some(list.entries[sel].slot);
                }
                sfx::blip();
            } else if pad.pressed_since(prev, button::SQUARE) {
                confirm = true;
                failed = false;
                sfx::blip();
            } else if pad.pressed_since(prev, button::TRIANGLE) {
                // TRIANGLE renames: the display name lives in the demo header, so
                // two recordings from the same world are otherwise impossible to
                // tell apart in this list.
                sfx::blip();
                failed = false;
                let slot = list.entries[sel].slot;
                let mut initial = [0u8; crate::demo::NAME_BYTES];
                let mut n = 0;
                if list.entries[sel].valid {
                    // Trim only the right padding: a name may contain spaces,
                    // and dropping them on entry would rewrite it by surprise.
                    let mut end = crate::demo::NAME_BYTES;
                    while end > 0 && list.entries[sel].name[end - 1] == b' ' {
                        end -= 1;
                    }
                    let mut i = 0;
                    while i < end {
                        let c = list.entries[sel].name[i];
                        initial[i] = if allowed_name(c) { c } else { b' ' };
                        i += 1;
                    }
                    n = end;
                }
                if let Some((buf, len)) = edit_field(
                    font,
                    fb,
                    "DEMO NAME",
                    &initial[..n],
                    crate::demo::NAME_BYTES,
                    allowed_name,
                ) {
                    let name = crate::demo::name_field(&buf[..len]);
                    if save::rename_demo(slot, &name) {
                        show_card_reading(font, fb);
                        list = save::demos();
                        if sel >= list.count && sel != 0 {
                            sel = list.count - 1;
                        }
                    } else {
                        failed = true;
                    }
                }
            }
        }
        prev = pad;
        if confirm && list.count != 0 {
            backdrop();
            panel_frame_h(font, "DELETE DEMO", CONFIRM_H);
            let e = &list.entries[sel];
            let mut line = [0u8; 32];
            let mut n = 0;
            put_bytes(&mut line, &mut n, b"DELETE DEMO ");
            put_bytes(&mut line, &mut n, name_str(&e.name).as_bytes());
            put_bytes(&mut line, &mut n, b"?");
            let title = unsafe { core::str::from_utf8_unchecked(&line[..n]) };
            text(font, 46, title, crate::MC_INK);
            text(font, 60, "THIS CANNOT BE UNDONE.", crate::WARN_INK);
            if failed {
                text(font, 74, "COULD NOT DELETE.", crate::WARN_INK);
            }
            let x = hint(font, LIST_X + 18, CONFIRM_BTN_Y, "X", crate::PS_CROSS, "DELETE");
            let _ = hint(font, x, CONFIRM_BTN_Y, "O", crate::PS_CIRCLE, "BACK");
        } else {
            backdrop();
            panel_frame(font, "DEMOS");
            let x = hint(font, LIST_X + 8, 26, "X", crate::PS_CROSS, "PLAY");
            let x = hint(font, x, 26, "[]", crate::PS_SQUARE, "DELETE");
            let x = hint(font, x, 26, "/\\", crate::PS_TRIANGLE, "NAME");
            let _ = hint(font, x, 26, "O", crate::PS_CIRCLE, "BACK");
            if list.count == 0 {
                text(font, 100, "NO DEMOS ON THIS CARD", crate::MC_INK);
            } else {
                let vis = LIST_PAGE;
                let top = list_top(sel);
                let mut r = top;
                while r < list.count && r < top + vis {
                    let y = list_row_y(r - top);
                    let e = &list.entries[r];
                    let mut left = [0u8; 24];
                    let mut n = 0;
                    put_dec(&mut left, &mut n, e.slot as usize + 1);
                    put_bytes(&mut left, &mut n, b" ");
                    if e.valid {
                        put_bytes(&mut left, &mut n, name_str(&e.name).as_bytes());
                    } else {
                        put_bytes(&mut left, &mut n, b"BAD DEMO");
                    }
                    let left = unsafe { core::str::from_utf8_unchecked(&left[..n]) };
                    let mut right = [0u8; 24];
                    let mut rn = 0;
                    if e.valid {
                        put_dec(&mut right, &mut rn, (e.sim_ticks / 60) as usize);
                        put_bytes(&mut right, &mut rn, b"S ");
                    }
                    put_dec(&mut right, &mut rn, e.blocks as usize);
                    put_bytes(&mut right, &mut rn, b"B");
                    let right = unsafe { core::str::from_utf8_unchecked(&right[..rn]) };
                    list_row(font, y, left, right, r == sel);
                    r += 1;
                }
                scroll_marks(font, top, list.count, vis);
            }
            if failed {
                // A rename the card refused must say so: the entry looks
                // unchanged and the player would otherwise have no idea why.
                text(font, LIST_DETAIL_Y, "COULD NOT RENAME.", crate::WARN_INK);
            }
        }
        draw_brightness_now();
        gpu::draw_sync();
        fb.swap();
    }
}

/// The demos on the disc, to play one by hand: SELECT held on the title's
/// ATTRACT MODE. The index `demo_run::AttractDemo::Cd` takes, or None to back out.
#[inline(never)]
#[optimize(size)]
pub fn disc_demos(font: &FontAtlas, fb: &mut screen::Screen) -> Option<usize> {
    unsafe { FROM_TITLE = true };
    crate::settle_gpu();
    let count = crate::music::cd_demo_count();
    let mut sel = 0usize;
    let mut prev = crate::poll_pad().buttons;
    loop {
        sfx::tick();
        crate::music::tick();
        let pad = crate::poll_pad().buttons;
        if pad.pressed_since(prev, button::CIRCLE) {
            sfx::blip();
            return None;
        }
        if pad.pressed_since(prev, button::CROSS) {
            return Some(sel);
        }
        if pad.pressed_since(prev, button::UP) {
            sel = if sel == 0 { count - 1 } else { sel - 1 };
            sfx::blip();
        } else if pad.pressed_since(prev, button::DOWN) {
            sel = (sel + 1) % count;
            sfx::blip();
        }
        prev = pad;
        backdrop();
        panel_frame(font, "DISC DEMOS");
        let x = hint(font, LIST_X + 8, 26, "X", crate::PS_CROSS, "PLAY");
        let _ = hint(font, x, 26, "O", crate::PS_CIRCLE, "BACK");
        let top = list_top(sel);
        let mut r = top;
        while r < count && r < top + LIST_PAGE {
            let (title, file) = (crate::music::cd_demo_title(r), crate::music::cd_demo_name(r));
            list_row(font, list_row_y(r - top), title, file, r == sel);
            r += 1;
        }
        scroll_marks(font, top, count, LIST_PAGE);
        draw_brightness_now();
        gpu::draw_sync();
        fb.swap();
    }
}

/// Pick a saved world to load, or None to back out (the in-game menu path).
#[optimize(size)]
pub fn pick_load(font: &FontAtlas, fb: &mut screen::Screen) -> Option<u8> {
    match menu(font, fb, 0, false) {
        Action::Load(slot) => Some(slot),
        _ => None,
    }
}
