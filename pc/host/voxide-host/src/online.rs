//! Between the game and `net.rs`: whose input a pass reads, the clock, the small
//! menu of an online game, and where a server keeps its world.

use crate::net::{self, Input, Net, Start, Step, SEATS};
use crate::{build_pad, host, pump_events, take_mouse_look, worlds, Host};
use std::path::PathBuf;
use std::sync::atomic::Ordering;
use std::time::Duration;

/// `voxide-server`: what its host asked for.
#[derive(Clone, Debug)]
pub struct Serve {
    pub port: u16,
    pub most: usize,
    pub password: Option<String>,
    pub distance: u8,
    pub every: Duration,
    /// The folder its worlds are in.
    pub dir: PathBuf,
    pub slot: u8,
    pub name: String,
    /// Who gets the character of a world that was played alone.
    pub owner: String,
    /// For tests: times the ordinary speed.
    pub speed: u32,
}

#[derive(Clone, Debug)]
pub struct Connect {
    pub host: String,
    pub password: String,
    pub name: String,
}

/// What one's own keys do to the menu over an online game.
#[derive(Default)]
pub struct Overlay {
    pub open: bool,
    /// A line being typed for everyone.
    pub typing: Option<String>,
    talk_held: bool,
    held: u16,
    /// The game has a menu of its own open: START belongs to that.
    pub game_menu: bool,
    /// The cursor, in the UI's own 320x240, for the next tick.
    pub cursor: Option<Cursor>,
}
#[derive(Clone, Copy)]
pub struct Cursor {
    pub at: Option<(i16, i16)>,
    pub moved: bool,
    pub left: bool,
    pub right: bool,
    pub wheel: i32,
}

const START: u16 = 0x8;
const CROSS: u16 = 0x4000;
const CIRCLE: u16 = 0x2000;
const TRIANGLE: u16 = 0x1000;
/// Every world starts at this tick of the clock, on every copy.
const FIRST: u32 = 1000;

/// In an online game, or a server's.
pub fn on() -> bool {
    host().net.is_some()
}

/// Is this program to be one, once it has started?
pub fn wanted() -> bool {
    let h = host();
    h.net.is_none() && (h.cfg.serve.is_some() || h.cfg.connect.is_some())
}

/// Open the door, or knock. Err: what to tell the player.
pub fn open(version: &str, settings: &[u8]) -> Result<(), &'static str> {
    open_as(version, settings).map_err(kept)
}

/// The game's title keeps a `&'static str`: some bytes for each game that ends.
fn kept(why: String) -> &'static str {
    why.leak()
}

fn open_as(version: &str, settings: &[u8]) -> Result<(), String> {
    let h = host();
    let version = version.trim();
    let net = if let Some(s) = h.cfg.serve.clone() {
        let rules = net::Rules {
            port: s.port,
            most: s.most.clamp(1, SEATS),
            password: s.password.clone(),
            distance: s.distance,
            every: s.every,
            version: version.into(),
            speed: s.speed.max(1),
        };
        let write = Box::new(move |w: &[u8]| worlds::write(&s.dir, s.slot, &s.name, w));
        net::serve(rules, Vec::new(), write).map_err(|e| format!("CANNOT OPEN PORT: {e}"))?
    } else if let Some(c) = h.cfg.connect.take() {
        let name = net::name_of(&c.name).ok_or("A NAME OF 1 TO 8 LETTERS IS NEEDED")?;
        let mut mine = [0; net::SETTINGS];
        let n = settings.len().min(mine.len());
        mine[..n].copy_from_slice(&settings[..n]);
        net::join(&c.host, &c.password, name, mine, version)?
    } else {
        return Err(String::new());
    };
    h.net = Some(net);
    h.overlay = Overlay::default();
    h.offline_clock = (h.cfg.fixed_ticks, h.cfg.view);
    h.cfg.fixed_ticks = true;
    Ok(())
}

pub fn owner() -> String {
    host().cfg.serve.as_ref().map_or(String::new(), |s| s.owner.clone())
}

pub fn world_name() -> String {
    host().cfg.serve.as_ref().map_or(String::new(), |s| s.name.clone())
}

pub fn is_server() -> bool {
    host().net.as_ref().is_some_and(|n| n.is_server())
}

pub fn has_world() -> bool {
    host().net.as_ref().is_some_and(|n| n.has_world())
}

pub fn keep(world: &[u8]) {
    if let Some(n) = &mut host().net {
        n.keep(world);
    }
}

/// While waiting: the window stays alive.
fn idle() -> bool {
    pump_events();
    true
}

/// Take the net out of the host while it is used: `idle` needs the host too.
fn with<R>(f: impl FnOnce(&mut Net) -> R) -> Option<R> {
    let mut net = host().net.take()?;
    let r = f(&mut net);
    host().net = Some(net);
    Some(r)
}

/// The next world to play. None: the game is over, see `close`.
pub fn start() -> Option<Start> {
    let s = with(|n| n.start(&mut idle))??;
    let h = host();
    h.cfg.view = Some(s.seat.map_or(-1, |s| s as i32));
    h.net_seat = s.seat;
    h.cfg.seats = s.seats as u8;
    h.net_distance = s.distance;
    h.agent_clock = 0;
    h.drawn = 0;
    h.text_mode_now(false);
    Some(s)
}

/// The clock of a world that is about to be played.
pub fn first_tick() -> Option<u32> {
    on().then_some(FIRST)
}

/// T, while no menu is open: say something. Enter sends it, Escape does not.
fn talk(h: &mut Host) {
    let key = !h.text_mode && h.keys[crate::sdl::SC_T as usize];
    let new = key && !h.overlay.talk_held;
    h.overlay.talk_held = key;
    if h.overlay.typing.is_none() {
        if new && !h.overlay.open && !h.overlay.game_menu {
            h.overlay.typing = Some(String::new());
            h.text_mode_now(true);
        }
        return;
    }
    for c in core::mem::take(&mut h.text_queue) {
        let Some(line) = &mut h.overlay.typing else { break };
        match c {
            8 => drop(line.pop()),
            10 | 27 => {
                let line = h.overlay.typing.take().unwrap_or_default();
                if let (10, Some(n)) = (c, &mut h.net) {
                    n.say(line.trim());
                }
                h.text_mode_now(false);
                break;
            }
            // The key that opened it comes as a letter too.
            b't' | b'T' if line.is_empty() && h.overlay.talk_held => {}
            0x20..=0x7E if line.len() < 60 => line.push(c as char),
            _ => {}
        }
    }
}

fn mine(h: &mut Host) -> Input {
    talk(h);
    let raw = h.pad;
    let new = raw.buttons & !h.overlay.held;
    h.overlay.held = raw.buttons;
    if h.overlay.open {
        if new & (START | CROSS | CIRCLE) != 0 {
            h.overlay.open = false;
        } else if new & TRIANGLE != 0 {
            h.leaving = true;
        }
    } else if new & START != 0 && !h.overlay.game_menu {
        h.overlay.open = true;
    }
    let (dx, dy) = take_mouse_look();
    let cursor = h.overlay.cursor.take();
    let text = if h.text_queue.is_empty() { 0 } else { h.text_queue.remove(0) };
    let mut i = Input { sticks: [128; 4], flags: net::STICKS, ..Input::default() };
    if h.overlay.typing.is_some() || h.overlay.open || h.overlay.held & START != 0 && !h.overlay.game_menu {
        return i;
    }
    i.buttons = raw.buttons;
    i.sticks = [raw.lx, raw.ly, raw.rx, raw.ry];
    let small = |v: i32| v.clamp(-32767, 32767) as i16;
    i.look = (small(dx), small(dy));
    i.text = text;
    if let Some(c) = cursor {
        if let Some(at) = c.at {
            i.at = at;
            i.flags |= net::CURSOR;
        }
        for (on, bit) in [(c.moved, net::MOVED), (c.left, net::LEFT), (c.right, net::RIGHT)] {
            i.flags |= if on { bit } else { 0 };
        }
        i.wheel = c.wheel.clamp(-100, 100) as i8;
    }
    i
}

/// Wait for the next tick.
pub fn step() -> Step {
    pump_events();
    if host().pc_menu.open && !is_server() {
        crate::pc_menu_run();
    }
    build_pad();
    let h = host();
    let input = if h.net_seat.is_some() { mine(h) } else { Input::default() };
    if h.leaving {
        h.leaving = false;
        return Step::Over;
    }
    let Some((step, behind)) = with(|n| (n.step(input, &mut idle), n.behind)) else { return Step::Over };
    // Late: play on without drawing, but show something now and then.
    let h = host();
    let skip = behind > 3 && h.drawn < 10;
    h.drawn = if skip { h.drawn + 1 } else { 0 };
    h.cfg.view = Some(if skip { -1 } else { h.net_seat.map_or(-1, |s| s as i32) });
    step
}

/// The seat whose keyboard this is.
pub fn seat() -> Option<usize> {
    host().net_seat
}

pub fn closing() -> bool {
    host().net.as_ref().is_some_and(|n| n.closing)
}

pub fn print(p: u32) {
    if let Some(n) = &mut host().net {
        n.print(p);
    }
}

/// What the pass's player does in this tick.
pub fn input() -> Option<Input> {
    let h = host();
    h.net.as_ref().map(|n| n.now[h.port2.min(SEATS - 1)])
}

/// One letter typed by the pass's player; 0 if none.
pub fn take_text() -> Option<u32> {
    let h = host();
    let s = h.port2.min(SEATS - 1);
    h.net.as_mut().map(|n| u32::from(core::mem::take(&mut n.now[s].text)))
}

pub fn overlay() -> &'static mut Overlay {
    &mut host().overlay
}

/// The last lines said, newest last, with their age.
pub fn said() -> Vec<(f32, String)> {
    host().net.as_ref().map_or(Vec::new(), |n| n.said.iter().map(|(t, s)| (t.elapsed().as_secs_f32(), s.clone())).collect())
}

/// Leave the game, and say why it ended.
pub fn close() -> &'static str {
    let h = host();
    let Some(mut n) = h.net.take() else { return "" };
    n.close();
    (h.cfg.fixed_ticks, h.cfg.view) = h.offline_clock;
    h.net_seat = None;
    h.cfg.seats = 2;
    h.text_mode_now(false);
    kept(core::mem::take(&mut n.why))
}

/// The world's view distance, if the server decides it.
pub fn distance() -> Option<i32> {
    on().then(|| i32::from(host().net_distance))
}

extern "C" fn stop(_: i32) {
    net::STOP.store(true, Ordering::SeqCst);
}

/// Ctrl-C and a polite kill save the world before the server ends.
pub fn catch_stop() {
    extern "C" {
        fn signal(what: i32, then: extern "C" fn(i32)) -> usize;
    }
    // SAFETY: `stop` only stores to an atomic, which a signal handler may do.
    // SIGINT and SIGTERM have these numbers on Linux, macOS and in Windows' C library.
    unsafe {
        signal(2, stop);
        signal(15, stop);
    }
}

/// The servers a player knows and the name they go by: `servers.conf`, beside
/// the settings. A line is `name`, or `server` with its address and, after a
/// space, its password.
#[derive(Default, Clone, Debug, PartialEq)]
pub struct Book {
    pub name: String,
    pub servers: Vec<(String, String)>,
}

fn read_book(text: &str) -> Book {
    let mut b = Book::default();
    for l in text.lines() {
        if let Some(n) = l.strip_prefix("name ") {
            b.name = n.trim().into();
        } else if let Some(s) = l.strip_prefix("server ") {
            let (host, pass) = s.split_once(' ').unwrap_or((s, ""));
            if !host.is_empty() && b.servers.len() < 9 {
                b.servers.push((host.into(), pass.into()));
            }
        }
    }
    b
}

fn write_book(b: &Book) -> String {
    let mut t = format!("name {}\n", b.name);
    for (h, p) in &b.servers {
        t += format!("server {h} {p}").trim_end();
        t.push('\n');
    }
    t
}

fn book_path() -> PathBuf {
    crate::settings_path().with_file_name("servers.conf")
}

pub fn book() -> Book {
    std::fs::read_to_string(book_path()).map(|t| read_book(&t)).unwrap_or_default()
}

pub fn keep_book(b: &Book) -> bool {
    let path = book_path();
    if let Some(d) = path.parent() {
        let _ = std::fs::create_dir_all(d);
    }
    // Passwords are in it: for this user's eyes.
    let mut o = std::fs::OpenOptions::new();
    o.write(true).create(true).truncate(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut o, 0o600);
    o.open(path).and_then(|mut f| std::io::Write::write_all(&mut f, write_book(b).as_bytes())).is_ok()
}

/// `open` is to join this server.
pub fn ask(c: Connect) {
    host().cfg.connect = Some(c);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_book_of_servers_comes_back_as_it_was() {
        let b = Book { name: "BWAH".into(), servers: vec![("a.example:1".into(), "p w".into()), ("10.0.0.2".into(), "".into())] };
        assert_eq!(read_book(&write_book(&b)), b);
        assert_eq!(read_book("junk\nserver \n"), Book::default());
    }
}
