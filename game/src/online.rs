//! An online game as the game sees it (PC; docs/PC-ONLINE.md). Every copy, the
//! server's too, plays the same ticks with every player's input. The host's
//! `net.rs` brings the ticks; here a world is opened from the server's save, a
//! server's own is handed over, and what only this player sees is drawn.

use crate::*;
use psx_io::net::{self, Step};

/// Is an online game on, or this a server?
pub fn on() -> bool {
    net::on()
}

/// Sounds of another player's pass are not for these ears.
pub fn deaf() -> bool {
    on() && net::seat() != Some(duo::seat())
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
    let mut y = 60;
    for (age, line) in net::said() {
        if open || age < 8.0 {
            ui_text(font, 12, y, &line[..line.len().min(37)], (240, 240, 240));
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
}
