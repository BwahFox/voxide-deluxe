//! An online game as the game sees it (PC; docs/PC-ONLINE.md). Every copy, the
//! server's too, plays the same ticks with every player's input. The host's
//! `net.rs` brings the ticks; here a world is opened from the server's save, a
//! server's own is handed over, and what only this player sees is drawn.

extern crate std;
use crate::*;
use psx_io::net::{self, Step};
use std::string::String;

/// Is an online game on, or this a server?
pub fn on() -> bool {
    net::on()
}

/// Sounds of another player's pass are not for these ears.
pub fn deaf() -> bool {
    on() && net::seat() != Some(duo::seat())
}

/// Blocks between the player whose pass this is and the one who listens.
pub fn from_me() -> Option<i32> {
    let (me, them) = (duo::position(net::seat()?), duo::position(duo::seat()));
    let d = (me.0 - them.0).abs().max((me.1 - them.1).abs()).max((me.2 - them.2).abs());
    Some(d / BLOCK)
}

/// Does the next pass's sound happen near this player? `d` is how far off it is
/// from whom it concerns; the answer is how far from the one who listens.
pub fn ear(x: i32, z: i32, d: i32) -> i32 {
    if !on() {
        return d;
    }
    let Some(me) = net::seat() else { return d };
    let p = duo::position(me);
    let mine = ((p.0 - x).abs() + (p.2 - z).abs()) / BLOCK;
    sfx::overhear(mine <= 32);
    mine
}

/// Send off for the game the command line or the SERVERS screen asked for.
/// False: it is off, and `NOTICE` says why.
pub fn open() -> bool {
    let mut mine = [0u8; net::SETTINGS];
    let p = unsafe { SETTINGS_PROFILE };
    let n = p.encode(&mut mine).unwrap_or(0);
    match net::open(VERSION, &mine[..n]) {
        Ok(()) => true,
        Err(why) => {
            notice(why);
            false
        }
    }
}

/// Why a game ended, for the title and the terminal.
pub fn notice(why: &'static str) {
    if !why.is_empty() {
        psx_rt::tty::println(why);
        set_title_notice(&why[..why.len().min(38)]);
    }
}

/// A server's world has just been loaded or made: hand it to the net, with
/// nobody but its owner in it.
pub fn first_save(player: &Player, day: u32) {
    let name = net::name_bytes(&net::owner()).unwrap_or(*b"OWNER   ");
    guests::open(&[name; duo::MAX], player);
    save::set_world(1);
    if let Some(name) = net::name_bytes(&net::world_name()) {
        save::set_world_name(&name);
    }
    keep(player, day);
}

fn keep(player: &Player, day: u32) {
    let buf = save::card_buf();
    let n = save::serialize_into(buf, player, day);
    net::keep(&buf[..n]);
}

/// Open the world the server has sent. False: the game is over.
pub fn enter(player: &mut Player, day: &mut u32, fb: &mut screen::Screen, font: &FontAtlas) -> bool {
    let Some(s) = net::start() else { return false };
    let mut names = [[b' '; settings_menu::NAME]; duo::MAX];
    names.copy_from_slice(&s.names);
    profiles::online(&names, &s.settings);
    duo::set_seats(s.seats);
    save::set_world(1);
    demo_run::restore_world(player, day, fb, font, &s.world, loading::Kind::Load).is_ok()
}

/// Before a frame's first pass: wait for its tick. Some: the loop has to end,
/// and true if there is another world to go on with.
pub fn tick(player: &Player, day: u32) -> Option<bool> {
    loop {
        match net::step() {
            Step::Play => return None,
            Step::Save => keep(player, day),
            end => {
                if net::is_server() {
                    keep(player, day);
                }
                return Some(end == Step::Again);
            }
        }
    }
}

/// The end of a seat's pass: once a second, what the world looks like.
pub fn print(player: &Player, day: u32, dwell: u16) {
    static mut SUM: u32 = 0;
    if !on() || unsafe { SIM_TICK } % 60 != 0 {
        return;
    }
    unsafe {
        SUM = demo_audit::sum(if duo::first_pass() { 0 } else { SUM }, player, day, dwell);
        if duo::last_pass() {
            net::print(SUM);
        }
    }
}

/// Over everything: what has been said, and the menu.
pub fn draw(font: &FontAtlas) {
    if !on() {
        return;
    }
    let open = net::overlay().open;
    if let Some(line) = &net::overlay().typing {
        // The end of a long one: that is where the typing is.
        let from = line.len().saturating_sub(34);
        rect(8, 176, 304, 14, 24, 24, 24);
        ui_text(font, 12, 179, &std::format!("> {}_", &line[from..]), (240, 240, 240));
    }
    let mut y = 60;
    for (age, line) in net::said() {
        // Two rows are enough for the longest line anyone can type.
        for part in line.as_bytes().chunks(37).take(2).filter(|_| !open && age < 8.0) {
            ui_text(font, 12, y, core::str::from_utf8(part).unwrap_or(""), (240, 240, 240));
            y += 10;
        }
    }
    if !open {
        return;
    }
    let h = 58 + duo::seats() as i16 * 11;
    rect(68, 28, 184, h, 24, 24, 24);
    rect(70, 30, 180, h - 4, 198, 198, 198);
    ui_text(font, 132, 36, "PLAYERS", MC_INK);
    for s in 0..duo::seats() {
        let ink = if net::seat() == Some(s) { (0x10, 0x60, 0x20) } else { MC_INK };
        ui_text(font, 80, 50 + s as i16 * 11, profiles::name(s), ink);
    }
    let y = 30 + h - 30;
    let x = ui_badge(font, 78, y, "O", PS_CIRCLE) + 3;
    ui_text(font, x, y, "BACK TO GAME", MC_INK);
    let x = ui_badge(font, 78, y + 12, "/\\", PS_TRIANGLE) + 3;
    ui_text(font, x, y + 12, "LEAVE SERVER", MC_INK);
    ui_text(font, 176, 36, "T: TALK", MC_INK);
}

/// Type a line: with the keyboard, or with a pad on the keys on the screen.
/// `max` is at most 36.
fn ask(font: &FontAtlas, fb: &mut screen::Screen, label: &str, first: &str, max: usize, ok: fn(u8) -> bool) -> Option<String> {
    let mut text = String::from(first);
    let mut kb = osk::Keyboard::new();
    let mut held = [0u16; 4];
    let mut prev = poll_pad().buttons;
    psx_io::ui::set_text_mode(true);
    let done = loop {
        sfx::tick();
        music::tick();
        let pad = poll_pad().buttons;
        let mut end = None;
        let mut put = |c: u8, text: &mut String| {
            if ok(c) && text.len() < max {
                text.push(c as char);
            }
            sfx::blip();
        };
        loop {
            match psx_io::ui::take_text() {
                0 => break,
                8 => drop(text.pop()),
                10 => end = Some(true),
                27 => end = Some(false),
                c => put(c as u8, &mut text),
            }
        }
        use osk::{Action, Direction};
        let dirs = [
            (button::LEFT, Direction::Left),
            (button::RIGHT, Direction::Right),
            (button::UP, Direction::Up),
            (button::DOWN, Direction::Down),
        ];
        for (i, (b, d)) in dirs.into_iter().enumerate() {
            if nav_repeat(pad.is_held(b), &mut held[i]) {
                kb.step(d);
                sfx::blip();
            }
        }
        let action = if pad.pressed_since(prev, button::CROSS) { Some(kb.activate()) } else { kb.shortcut(pad, prev) };
        match action {
            Some(Action::Insert(c)) => put(c, &mut text),
            Some(Action::Backspace) => drop(text.pop()),
            Some(Action::Commit) => end = Some(true),
            _ => {}
        }
        if pad.pressed_since(prev, button::CIRCLE) {
            end = Some(false);
        }
        if let Some(yes) = end {
            break yes;
        }
        prev = pad;
        gpu::draw_rect_flat(0, 0, screen_w() as u16, 240, 0x18, 0x14, 0x10);
        text_now(font, 16, 28, label, (0xF0, 0xF0, 0xF0));
        text_now(font, 16, 52, &std::format!("{text}_"), (0xF0, 0xF0, 0xF0));
        kb.draw(font, "X: TYPE  O: CANCEL  []: DEL");
        draw_brightness_now();
        gpu::draw_sync();
        fb.swap();
    };
    psx_io::ui::set_text_mode(false);
    sfx::confirm();
    done.then_some(text)
}

fn address_letter(c: u8) -> bool {
    c.is_ascii_alphanumeric() || b".-:[]_".contains(&c)
}

fn password_letter(c: u8) -> bool {
    (0x21..=0x7E).contains(&c)
}

fn name_letter(c: u8) -> bool {
    c.is_ascii_alphanumeric() || b" -_.!?".contains(&c)
}

/// SERVERS, from the title: join one, or add one. True once a game has begun.
#[inline(never)]
pub fn servers(font: &FontAtlas, fb: &mut screen::Screen) -> bool {
    settle_gpu();
    let mut book = net::book();
    let mut sel = if book.servers.is_empty() { 0 } else { 1 };
    let mut notice = String::new();
    let mut erase = None;
    let mut prev = poll_pad().buttons;
    // Row 0 is the player's name, then the servers, then a new one.
    loop {
        sfx::tick();
        music::tick();
        let n = book.servers.len();
        let rows = n + 1 + (n < 9) as usize;
        sel = sel.min(rows - 1);
        let pad = poll_pad().buttons;
        let hit = |b| pad.pressed_since(prev, b);
        let mut join = None;
        if hit(button::UP) || hit(button::DOWN) {
            sel = (sel + if hit(button::UP) { rows - 1 } else { 1 }) % rows;
            (notice, erase) = (String::new(), None);
            sfx::blip();
        } else if hit(button::CIRCLE) {
            sfx::blip();
            return false;
        } else if hit(button::SQUARE) && (1..=n).contains(&sel) {
            if erase == Some(sel) {
                book.servers.remove(sel - 1);
                net::keep_book(&book);
                (notice, erase) = ("REMOVED".into(), None);
            } else {
                (notice, erase) = ("SQUARE AGAIN TO REMOVE IT".into(), Some(sel));
            }
            sfx::blip();
        } else if hit(button::TRIANGLE) && (1..=n).contains(&sel) {
            join = Some((sel - 1, true));
        } else if hit(button::CROSS) || hit(button::START) {
            if sel == 0 {
                if let Some(t) = ask(font, fb, "YOUR NAME ON SERVERS (8 CHARS)", &book.name, 8, name_letter) {
                    book.name = t.trim().to_ascii_uppercase();
                    net::keep_book(&book);
                }
            } else if sel <= n {
                join = Some((sel - 1, false));
            } else if let Some(t) = ask(font, fb, "SERVER ADDRESS", "", 36, address_letter).filter(|t| !t.is_empty()) {
                book.servers.push((t, String::new()));
                net::keep_book(&book);
            }
            prev = poll_pad().buttons;
            if join.is_none() {
                continue;
            }
        }
        prev = pad;
        if let Some((i, new_password)) = join {
            if net::name_bytes(&book.name).is_none() {
                let t = ask(font, fb, "YOUR NAME ON SERVERS (8 CHARS)", "", 8, name_letter);
                book.name = t.unwrap_or_default().trim().to_ascii_uppercase();
                net::keep_book(&book);
            }
            let mut again = new_password;
            // A second try if it turns out to want a password.
            while net::name_bytes(&book.name).is_some() {
                if again {
                    let Some(p) = ask(font, fb, "PASSWORD", "", 36, password_letter) else { break };
                    book.servers[i].1 = p;
                }
                servers_frame(font, &book, sel, "CONNECTING...");
                gpu::draw_sync();
                fb.swap();
                let (host, password) = book.servers[i].clone();
                net::ask(net::Connect { host, password, name: book.name.clone() });
                if open() {
                    net::keep_book(&book);
                    return true;
                }
                let why = unsafe { core::mem::replace(&mut TITLE_NOTICE_T, 0) };
                notice = if why > 0 { unsafe { TITLE_NOTICE }.into() } else { String::new() };
                if again || notice != "PASSWORD NEEDED" {
                    break;
                }
                again = true;
            }
            prev = poll_pad().buttons;
        }
        servers_frame(font, &book, sel, &notice);
        gpu::draw_sync();
        fb.swap();
    }
}

fn servers_frame(font: &FontAtlas, book: &psx_io::net::Book, sel: usize, notice: &str) {
    title_sky_frame();
    panel_frame_now(font, 24, 6, 272, MENU_PANEL_TALL_H, "SERVERS");
    let n = book.servers.len();
    let row = |r: usize, label: &str| {
        let y = 28 + r as i16 * 14;
        row_button_now(y, sel == r);
        text_now(font, MENU_TEXT_X, y + 3, &label[..label.len().min(28)], MC_LABEL);
    };
    let name = if book.name.is_empty() { "?" } else { &book.name };
    row(0, &std::format!("YOUR NAME: {name}"));
    for (i, (host, _)) in book.servers.iter().enumerate() {
        row(i + 1, host);
    }
    if n < 9 {
        row(n + 1, "ADD A SERVER");
    }
    if !notice.is_empty() {
        let t = &notice[..notice.len().min(32)];
        text_now(font, (320 - t.len() as i16 * 8) / 2, 174, t, WARN_INK);
    }
    let x = hint_now(font, 34, 190, "X", PS_CROSS, if (1..=n).contains(&sel) { "JOIN" } else { "OK" });
    let x = if (1..=n).contains(&sel) {
        let _ = hint_now(font, x, 190, "/\\", PS_TRIANGLE, "PASSWORD");
        hint_now(font, 34, 204, "[]", PS_SQUARE, "REMOVE")
    } else {
        34
    };
    let _ = hint_now(font, x, 204, "O", PS_CIRCLE, "BACK");
    draw_brightness_now();
}
