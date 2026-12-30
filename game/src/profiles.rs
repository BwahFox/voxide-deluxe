//! The two players of the splitscreen game: who they are (the PLAYERS screen)
//! and their own settings. Profiles live in the settings file, after its one
//! record; settings_menu.rs reads and writes them there.

use crate::settings_menu::{CardSave, NAME, SLOTS, SLOT};
use crate::*;

type Name = [u8; NAME];

/// Who sits where. Blank until the PLAYERS screen has been through.
static mut WHO: [Name; duo::MAX] = [[b' '; NAME]; duo::MAX];
/// The card's profiles, as its settings file holds them.
static mut LIST: [u8; SLOTS * SLOT] = [0; SLOTS * SLOT];

fn list() -> &'static mut [u8; SLOTS * SLOT] {
    unsafe { &mut *core::ptr::addr_of_mut!(LIST) }
}

fn entry(i: usize) -> Option<&'static [u8]> {
    let e = &list()[i * SLOT..(i + 1) * SLOT];
    (e[0] == 1).then_some(e)
}

fn name_of(i: usize) -> Option<Name> {
    entry(i).map(|e| {
        let mut n = [0u8; NAME];
        n.copy_from_slice(&e[1..1 + NAME]);
        n
    })
}

pub fn names() -> [Name; duo::MAX] {
    unsafe { WHO }
}

/// Seats that nobody chose a profile for, in a game of more than two.
#[cfg(not(target_arch = "mips"))]
pub fn name_the_rest() {
    for s in 2..duo::seats() {
        unsafe {
            if WHO[s] == [b' '; NAME] {
                WHO[s] = *b"PLAYER0 ";
                WHO[s][6] += s as u8 + 1;
            }
        }
    }
}

/// An online game: who sits where, and their settings, from the server.
#[cfg(not(target_arch = "mips"))]
static mut SENT: [[u8; SLOT]; duo::MAX] = [[0; SLOT]; duo::MAX];
#[cfg(not(target_arch = "mips"))]
pub fn online(names: &[Name; duo::MAX], settings: &[[u8; SLOT]; duo::MAX]) {
    unsafe {
        WHO = *names;
        SENT = *settings;
    }
}

/// `seat`'s profile name, without its padding.
pub fn name(seat: usize) -> &'static str {
    let n: &'static Name = unsafe { &(*core::ptr::addr_of!(WHO))[seat % duo::MAX] };
    let len = n.iter().rposition(|&c| c != b' ').map_or(0, |i| i + 1);
    // SAFETY: `name_field` keeps printable ASCII only.
    unsafe { core::str::from_utf8_unchecked(&n[..len]) }
}

fn index(name: &Name) -> Option<usize> {
    (0..SLOTS).find(|&i| name_of(i).is_some_and(|n| n == *name))
}

fn read_card() {
    settings_menu::read_profiles(&mut save::card(), SETTINGS_FILE, list());
}

/// Put the profile's own settings (sticks, toggles) in force for the pass.
pub fn apply(seat: usize) {
    #[cfg(not(target_arch = "mips"))]
    if online_now() {
        // The same on every copy, whatever settings this computer has.
        let sent = unsafe { SENT[seat % duo::MAX] };
        apply_player_settings(&Profile::<5, 0>::decode(&sent).unwrap_or(Profile::new(VOXIDE_ACTIONS)));
        return;
    }
    let mine = unsafe { WHO[seat % duo::MAX] };
    if let Some(p) = index(&mine)
        .and_then(entry)
        .and_then(|e| Profile::<5, 0>::decode(&e[1 + NAME..]).ok())
    {
        apply_player_settings(&p);
        duo::set_ui_size(seat, p.game_bytes[2] >> 1);
    }
}

/// Add or replace one profile on the card. A card with no room for it, or no
/// card, still lets it be played.
fn keep(name: &Name, p: &Profile<5, 0>) -> CardSave {
    let base = unsafe { &*core::ptr::addr_of!(SETTINGS_PROFILE) };
    let got = settings_menu::save_with(
        &mut save::card(),
        SETTINGS_FILE,
        SETTINGS_TITLE,
        base,
        Some((name, Some(p))),
        false,
    );
    if got == CardSave::Saved {
        read_card();
    } else if index(name).is_none() {
        if let Some(i) = (0..SLOTS).find(|&i| entry(i).is_none()) {
            settings_menu::put_profile(&mut list()[i * SLOT..(i + 1) * SLOT], name, p);
        }
    }
    got
}

/// The pass's player has changed settings: `mine` is all of them.
pub fn changed(mine: &Profile<5, 0>) -> (Name, Profile<5, 0>) {
    let who = unsafe { WHO[duo::seat()] };
    if let Some(i) = index(&who) {
        settings_menu::put_profile(&mut list()[i * SLOT..(i + 1) * SLOT], &who, mine);
    }
    (who, *mine)
}

/// The title a profile's row shows for each seat.
const SEAT_INK: [(u8, u8, u8); 2] = [(0x60, 0xE8, 0xF0), (0xD0, 0x58, 0x48)];

/// PLAYERS: each pad picks its own profile. False when they went back.
#[inline(never)]
#[optimize(size)]
pub fn choose(font: &FontAtlas, fb: &mut screen::Screen) -> bool {
    settle_gpu();
    title_sky_frame();
    panel_frame_now(font, 24, 6, 272, MENU_PANEL_TALL_H, "PLAYERS");
    text_now(font, 104, 100, "READING CARD...", MC_INK);
    gpu::draw_sync();
    fb.swap();
    read_card();
    let mut sel = [0usize; 2];
    for s in 0..2 {
        sel[s] = index(&unsafe { WHO[s] }).unwrap_or(s);
    }
    let mut ready = [false; 2];
    let mut notice: &'static str = "";
    let poll = |s: usize| {
        duo::sit(s);
        let b = poll_pad().buttons;
        duo::sit(0);
        b
    };
    let mut prev = [poll(0), poll(1)];
    let mut erase: Option<Name> = None;
    loop {
        sfx::tick();
        music::tick();
        // Profiles in order, then NEW PROFILE.
        let mut rows = [SLOTS; SLOTS + 1];
        let mut n = 0;
        for i in 0..SLOTS {
            if entry(i).is_some() {
                rows[n] = i;
                n += 1;
            }
        }
        let count = if n < SLOTS { n + 1 } else { n };
        for s in 0..2 {
            sel[s] = sel[s].min(count - 1);
            let pad = poll(s);
            let hit = |b| pad.pressed_since(prev[s], b);
            if ready[s] {
                if hit(button::CIRCLE) {
                    ready[s] = false;
                    sfx::blip();
                }
            } else if hit(button::UP) || hit(button::DOWN) {
                let d = if hit(button::UP) { count - 1 } else { 1 };
                sel[s] = (sel[s] + d) % count;
                notice = "";
                erase = None;
                sfx::blip();
            } else if hit(button::CIRCLE) {
                sfx::blip();
                return false;
            } else if hit(button::SQUARE) && sel[s] < n {
                let name = name_of(rows[sel[s]]).unwrap_or_default();
                if ready[s ^ 1] && unsafe { WHO[s ^ 1] } == name {
                    notice = "THAT PLAYER IS READY";
                } else if erase == Some(name) {
                    erase = None;
                    let base = unsafe { &*core::ptr::addr_of!(SETTINGS_PROFILE) };
                    let got = settings_menu::save_with(
                        &mut save::card(),
                        SETTINGS_FILE,
                        SETTINGS_TITLE,
                        base,
                        Some((&name, None)),
                        false,
                    );
                    list()[rows[sel[s]] * SLOT] = 0;
                    notice = if got == CardSave::Saved { "DELETED" } else { "NOT ON THIS CARD" };
                } else {
                    erase = Some(name);
                    notice = "SQUARE AGAIN TO DELETE";
                }
                sfx::blip();
            } else if hit(button::CROSS) || hit(button::START) {
                notice = "";
                erase = None;
                if sel[s] < n {
                    let name = name_of(rows[sel[s]]).unwrap_or_default();
                    if ready[s ^ 1] && unsafe { WHO[s ^ 1] } == name {
                        notice = "ALREADY TAKEN";
                        sfx::blip();
                    } else {
                        unsafe { WHO[s] = name };
                        ready[s] = true;
                        sfx::confirm();
                    }
                } else {
                    // The other pad waits while this one types.
                    duo::sit(s);
                    let label = if s == 0 { "PLAYER 1 NAME (8 CHARS)" } else { "PLAYER 2 NAME (8 CHARS)" };
                    let typed = worldlist::ask_name(font, fb, label);
                    duo::sit(0);
                    prev = [poll(0), poll(1)];
                    if let Some(name) = typed {
                        if name == [b' '; NAME] {
                            notice = "A NAME IS NEEDED";
                        } else if index(&name).is_some() {
                            notice = "THAT NAME IS TAKEN";
                        } else {
                            let mut base = unsafe { SETTINGS_PROFILE };
                            // The one-player calibration is the first pad's.
                            if s == 1 {
                                base.game_bytes[3..8].fill(0);
                            }
                            notice = match keep(&name, &base) {
                                CardSave::Saved => "SAVED TO THE CARD",
                                CardSave::BlankCard => "CARD NOT FORMATTED: NOT SAVED",
                                CardSave::Full => "CARD FULL: NOT SAVED",
                                _ => "NO CARD: NOT SAVED",
                            };
                            let at = index(&name).unwrap_or(0);
                            sel[s] = (0..at).filter(|&i| entry(i).is_some()).count();
                        }
                    }
                    sfx::blip();
                    break;
                }
            }
            prev[s] = pad;
        }
        if ready == [true; 2] {
            return true;
        }

        title_sky_frame();
        panel_frame_now(font, 24, 6, 272, MENU_PANEL_TALL_H, "PLAYERS");
        let x = hint_now(font, 42, 26, "X", PS_CROSS, "READY");
        let x = hint_now(font, x, 26, "[]", PS_SQUARE, "DELETE");
        let _ = hint_now(font, x, 26, "O", PS_CIRCLE, "BACK");
        for r in 0..count {
            let y = 44 + r as i16 * 14;
            row_button_now(y, sel[0] == r || sel[1] == r);
            let name = if r < n { name_of(rows[r]).unwrap_or_default() } else { *b"NEW     " };
            // SAFETY: printable ASCII, see `name`.
            text_now(font, MENU_TEXT_X + 48, y + 3, unsafe { core::str::from_utf8_unchecked(&name) }, MC_LABEL);
            for s in 0..2 {
                if sel[s] == r {
                    let x = if s == 0 { MENU_TEXT_X } else { MENU_BTN_X + MENU_BTN_W - 56 };
                    let label = match (s, ready[s]) {
                        (0, false) => "P1 >",
                        (0, true) => "P1 OK",
                        (_, false) => "< P2",
                        _ => "OK P2",
                    };
                    text_now(font, x, y + 3, label, SEAT_INK[s]);
                }
            }
        }
        if !notice.is_empty() {
            text_now(font, (320 - notice.len() as i16 * 8) / 2, 180, notice, WARN_INK);
        }
        let foot = "EACH PLAYER USES THEIR OWN PAD";
        text_now(font, (320 - foot.len() as i16 * 8) / 2, 200, foot, MC_INK);
        draw_brightness_now();
        gpu::draw_sync();
        fb.swap();
    }
}
