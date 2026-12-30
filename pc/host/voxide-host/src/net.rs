//! Online play: the server is the clock (docs/PC-ONLINE.md).
//!
//! The server and every client run the same game. A client sends what its player
//! presses; the server puts everyone's into one tick and sends that to all, and
//! nobody plays a tick that has not come from the server. When somebody joins or
//! leaves, or a copy has gone out of step, everyone starts again from the same
//! save of the world.
//!
//! A message is a kind (1 byte), a length (4) and that many bytes. Whatever comes
//! from the other end is checked before it is used: lengths, counts, seats.

use sha2::{Digest, Sha256};
use std::collections::VecDeque;
use std::io::{Read, Write};
use std::net::{Shutdown, TcpListener, TcpStream, ToSocketAddrs};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::mpsc::{channel, sync_channel, Receiver, RecvTimeoutError, Sender, SyncSender};
use std::sync::Arc;
use std::time::{Duration, Instant};

pub const PORT: u16 = 24640;
pub const SEATS: usize = 8;
pub const NAME: usize = 8;
/// A player's settings, as the game packs them.
pub const SETTINGS: usize = 64;
const MAGIC: &[u8; 8] = b"VOXIDE01";
/// The largest world a server sends.
const WORLD_MAX: usize = 8 << 20;
/// Before a player is let in, nothing longer is read from them.
const SMALL: usize = 512;
const TICK: Duration = Duration::from_nanos(16_666_667);

const HELLO: u8 = 1; // magic, password wanted, salt 16, nonce 32, version
const LOGIN: u8 = 2; // proof 32, name 8, settings, version
const NO: u8 = 3; // why
const START: u8 = 4; // epoch 4, seat, seats, view distance, names, settings, world
const READY: u8 = 5; // epoch 4
const PLAY: u8 = 6; // which seats changed, their inputs
const INPUT: u8 = 7;
const PRINT: u8 = 8; // epoch 4, tick 4, fingerprint 4
const SAY: u8 = 9; // text

/// What a player does in one tick.
#[derive(Clone, Copy, Default, PartialEq, Debug)]
pub struct Input {
    pub buttons: u16,
    /// lx, ly, rx, ry; `STICKS` says whether there are any.
    pub sticks: [u8; 4],
    pub look: (i16, i16),
    pub flags: u8,
    /// The cursor, in the UI's own 320x240.
    pub at: (i16, i16),
    pub wheel: i8,
    pub text: u8,
}
pub const STICKS: u8 = 1;
pub const CURSOR: u8 = 2;
pub const MOVED: u8 = 4;
pub const LEFT: u8 = 8;
pub const RIGHT: u8 = 16;
const INPUT_LEN: usize = 17;

impl Input {
    fn pack(&self) -> [u8; INPUT_LEN] {
        let mut b = [0; INPUT_LEN];
        b[..2].copy_from_slice(&self.buttons.to_le_bytes());
        b[2..6].copy_from_slice(&self.sticks);
        for (i, v) in [self.look.0, self.look.1, self.at.0, self.at.1].into_iter().enumerate() {
            b[6 + i * 2..8 + i * 2].copy_from_slice(&v.to_le_bytes());
        }
        (b[14], b[15], b[16]) = (self.flags, self.wheel as u8, self.text);
        b
    }

    fn unpack(b: &[u8]) -> Option<Input> {
        let b: &[u8; INPUT_LEN] = b.try_into().ok()?;
        let i = |at: usize| i16::from_le_bytes([b[at], b[at + 1]]);
        Some(Input {
            buttons: u16::from_le_bytes([b[0], b[1]]),
            sticks: [b[2], b[3], b[4], b[5]],
            look: (i(6), i(8)),
            at: (i(10), i(12)),
            flags: b[14],
            wheel: b[15] as i8,
            text: b[16],
        })
    }

    /// Nobody at the controls.
    fn idle() -> Input {
        Input { sticks: [128; 4], flags: STICKS, ..Input::default() }
    }

    /// The same buttons again, without what counts only once.
    fn held(&self) -> Input {
        Input { look: (0, 0), wheel: 0, text: 0, flags: self.flags & !(MOVED | LEFT | RIGHT), ..*self }
    }
}

// ---- Messages -------------------------------------------------------------

fn frame(kind: u8, body: &[u8]) -> Arc<[u8]> {
    let mut m = Vec::with_capacity(5 + body.len());
    m.push(kind);
    m.extend_from_slice(&(body.len() as u32).to_le_bytes());
    m.extend_from_slice(body);
    m.into()
}

fn read_frame(s: &mut impl Read, most: usize) -> std::io::Result<(u8, Vec<u8>)> {
    let mut head = [0u8; 5];
    s.read_exact(&mut head)?;
    let n = u32::from_le_bytes([head[1], head[2], head[3], head[4]]) as usize;
    if n > most {
        return Err(std::io::Error::new(std::io::ErrorKind::InvalidData, "message too long"));
    }
    let mut body = vec![0; n];
    s.read_exact(&mut body)?;
    Ok((head[0], body))
}

fn word(b: &[u8], at: usize) -> Option<u32> {
    Some(u32::from_le_bytes(b.get(at..at + 4)?.try_into().ok()?))
}

/// Printable, short, and nothing a terminal would act on.
fn clean(text: &[u8]) -> String {
    text.iter().take(200).map(|&c| if (0x20..0x7F).contains(&c) { c as char } else { '?' }).collect()
}

/// A profile's name: capitals, digits and a few signs, padded with spaces.
pub fn name_of(text: &str) -> Option<[u8; NAME]> {
    let t = text.trim().to_ascii_uppercase();
    let ok = |c: u8| c.is_ascii_uppercase() || c.is_ascii_digit() || b" -_.!?".contains(&c);
    if t.is_empty() || t.len() > NAME || !t.bytes().all(ok) {
        return None;
    }
    let mut n = [b' '; NAME];
    n[..t.len()].copy_from_slice(t.as_bytes());
    Some(n)
}

fn shown(name: &[u8; NAME]) -> String {
    clean(name).trim_end().to_string()
}

// ---- The password ---------------------------------------------------------

fn random<const N: usize>() -> [u8; N] {
    let mut b = [0; N];
    getrandom::fill(&mut b).expect("the system gives random numbers");
    b
}

/// A password for a server whose host gave none: 12 letters and digits that are
/// not mistaken for one another.
pub fn new_password() -> String {
    const SET: &[u8; 32] = b"abcdefghjkmnpqrstuvwxyz23456789x";
    let b: [u8; 12] = random();
    b.iter().map(|c| SET[*c as usize % 32] as char).collect()
}

/// For a new world nobody gave a seed for.
pub fn random_seed() -> i32 {
    i32::from_le_bytes(random()) | 1
}

/// Slow on purpose: whoever listened to a login could try passwords against it.
fn key(password: &str, salt: &[u8; 16]) -> [u8; 32] {
    let mut k: [u8; 32] = Sha256::new().chain_update(salt).chain_update(password).finalize().into();
    for _ in 0..200_000 {
        k = Sha256::new().chain_update(k).chain_update(salt).finalize().into();
    }
    k
}

/// HMAC-SHA256 (RFC 2104) over the parts, one after the other.
fn hmac(key: &[u8; 32], parts: &[&[u8]]) -> [u8; 32] {
    let pad = |x: u8| {
        let mut b = [x; 64];
        for (b, k) in b.iter_mut().zip(key) {
            *b ^= k;
        }
        b
    };
    let mut inner = Sha256::new().chain_update(pad(0x36));
    for p in parts {
        inner.update(p);
    }
    Sha256::new().chain_update(pad(0x5C)).chain_update(inner.finalize()).finalize().into()
}

/// Equal, in a time that does not tell where they differ.
fn same(a: &[u8; 32], b: &[u8]) -> bool {
    b.len() == 32 && a.iter().zip(b).fold(0, |d, (x, y)| d | (x ^ y)) == 0
}

// ---- What the game sees ---------------------------------------------------

/// A world to play, the same for everyone.
pub struct Start {
    pub world: Vec<u8>,
    pub seats: usize,
    /// One's own; None on the server.
    pub seat: Option<usize>,
    pub names: [[u8; NAME]; SEATS],
    pub settings: [[u8; SETTINGS]; SEATS],
    pub distance: u8,
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Step {
    /// `Net::now` holds the tick to play.
    Play,
    /// Server: hand over a save of the world (`keep`), then go on.
    Save,
    /// Leave the world for the next `start`; a server hands over a save first.
    Again,
    /// The game is over: `why`. A server hands over a save first.
    Over,
}

pub struct Net {
    pub now: [Input; SEATS],
    /// A server about to save for a new start: close every menu.
    pub closing: bool,
    /// Ticks waiting to be played: draw less.
    pub behind: usize,
    pub why: String,
    /// What has been said, newest last, and when it came.
    pub said: VecDeque<(Instant, String)>,
    epoch: u32,
    tick: u32,
    role: Role,
}

enum Role {
    Server(Server),
    Client(Client),
}

impl Net {
    fn new(role: Role) -> Net {
        Net {
            now: [Input::idle(); SEATS],
            closing: false,
            behind: 0,
            why: String::new(),
            said: VecDeque::new(),
            epoch: 0,
            tick: 0,
            role,
        }
    }

    pub fn is_server(&self) -> bool {
        matches!(self.role, Role::Server(_))
    }

    fn note(&mut self, text: String) {
        if self.is_server() {
            println!("{text}");
        }
        self.said.push_back((Instant::now(), text));
        while self.said.len() > 8 {
            self.said.pop_front();
        }
    }

    /// Wait for a world to play; None when there will be none (`why`). `idle`
    /// runs now and then and stops the wait by returning false.
    pub fn start(&mut self, idle: &mut dyn FnMut() -> bool) -> Option<Start> {
        self.now = [Input::idle(); SEATS];
        self.tick = 0;
        self.closing = false;
        let start = match self.role {
            Role::Server(_) => self.server_start(idle),
            Role::Client(_) => self.client_start(idle),
        };
        self.behind = 0;
        start
    }

    /// The next tick, when it is time for it. `mine` is what one's own player
    /// does, for a later one.
    pub fn step(&mut self, mine: Input, idle: &mut dyn FnMut() -> bool) -> Step {
        match self.role {
            Role::Server(_) => self.server_step(),
            Role::Client(_) => self.client_step(mine, idle),
        }
    }

    /// A fingerprint of the world after this many ticks.
    pub fn print(&mut self, print: u32) {
        let (epoch, tick) = (self.epoch, self.tick);
        match &mut self.role {
            // Only the server closes the menus in the tick before a new start.
            Role::Server(_) if self.closing => {}
            Role::Server(s) => {
                s.prints.push_back((tick, print));
                if s.prints.len() > 32 {
                    s.prints.pop_front();
                }
            }
            Role::Client(c) => {
                let mut b = [0; 12];
                for (i, v) in [epoch, tick, print].into_iter().enumerate() {
                    b[i * 4..i * 4 + 4].copy_from_slice(&v.to_le_bytes());
                }
                c.send(PRINT, &b);
            }
        }
    }

    /// Say something to everyone.
    pub fn say(&mut self, text: &str) {
        if let Role::Client(c) = &mut self.role {
            c.send(SAY, clean(text.as_bytes()).as_bytes());
        }
    }

    /// Server: the world as it is now, for the next start and for the file.
    pub fn keep(&mut self, world: &[u8]) {
        if let Role::Server(s) = &mut self.role {
            s.world = world.to_vec();
            s.saved = Instant::now();
            if !(s.write)(&s.world) {
                println!("THE WORLD COULD NOT BE SAVED. Trying again in a minute.");
                s.saved = Instant::now() - s.every.saturating_sub(Duration::from_secs(60));
            }
        }
    }

    /// Server: is there a world yet?
    pub fn has_world(&self) -> bool {
        matches!(&self.role, Role::Server(s) if !s.world.is_empty())
    }
}

// ---- Client ---------------------------------------------------------------

struct Client {
    /// Closes the connection when dropped.
    socket: TcpStream,
    out: SyncSender<Arc<[u8]>>,
    inbox: Receiver<(u8, Vec<u8>)>,
    queue: VecDeque<(u8, Vec<u8>)>,
    heard: Instant,
}

impl Drop for Client {
    fn drop(&mut self) {
        let _ = self.socket.shutdown(Shutdown::Both);
    }
}

impl Client {
    fn send(&mut self, kind: u8, body: &[u8]) {
        // A full queue is a dead line; `step` will find out.
        let _ = self.out.try_send(frame(kind, body));
    }

    fn pump(&mut self) -> bool {
        loop {
            match self.inbox.try_recv() {
                Ok(m) => {
                    self.heard = Instant::now();
                    self.queue.push_back(m);
                }
                Err(std::sync::mpsc::TryRecvError::Empty) => return true,
                Err(_) => return false,
            }
        }
    }
}

/// A line that writes what it is given, in its own thread.
fn writer(mut s: TcpStream) -> SyncSender<Arc<[u8]>> {
    let (out, inbox) = sync_channel::<Arc<[u8]>>(4096);
    std::thread::spawn(move || {
        while let Ok(m) = inbox.recv() {
            if s.write_all(&m).is_err() {
                break;
            }
        }
        let _ = s.shutdown(Shutdown::Both);
    });
    out
}

/// `host` or `host:port`, also `[v6]:port`.
fn addresses(host: &str) -> std::io::Result<Vec<std::net::SocketAddr>> {
    let host = host.trim();
    match host.to_socket_addrs() {
        Ok(a) => Ok(a.collect()),
        Err(_) => Ok((host.trim_matches(['[', ']']), PORT).to_socket_addrs()?.collect()),
    }
}

/// Join the server at `host`. The error is for the player to read.
pub fn join(host: &str, password: &str, name: [u8; NAME], settings: [u8; SETTINGS], version: &str) -> Result<Net, String> {
    let list = addresses(host).map_err(|_| "NO SUCH ADDRESS".to_string())?;
    let mut s = list
        .iter()
        .take(4)
        .find_map(|a| TcpStream::connect_timeout(a, Duration::from_secs(5)).ok())
        .ok_or("NO SERVER ANSWERS THERE")?;
    let lost = |_| "THE SERVER HUNG UP".to_string();
    s.set_nodelay(true).map_err(lost)?;
    s.set_read_timeout(Some(Duration::from_secs(10))).map_err(lost)?;
    s.set_write_timeout(Some(Duration::from_secs(10))).map_err(lost)?;
    let (kind, b) = read_frame(&mut s, SMALL).map_err(lost)?;
    if kind == NO {
        return Err(clean(&b));
    }
    if kind != HELLO || b.len() < 57 || b[..8] != *MAGIC {
        return Err("THAT IS NOT A VOXIDE SERVER".into());
    }
    let theirs = clean(&b[57..]);
    if theirs != version {
        return Err(format!("THE SERVER RUNS {theirs}"));
    }
    if b[8] != 0 && password.is_empty() {
        return Err("PASSWORD NEEDED".into());
    }
    let salt: [u8; 16] = b[9..25].try_into().unwrap();
    let proof = if b[8] != 0 { hmac(&key(password, &salt), &[&b[25..57], &name]) } else { [0; 32] };
    let mut m = proof.to_vec();
    m.extend_from_slice(&name);
    m.extend_from_slice(&settings);
    m.extend_from_slice(version.as_bytes());
    s.write_all(&frame(LOGIN, &m)).map_err(lost)?;
    let first = read_frame(&mut s, WORLD_MAX + 4096).map_err(lost)?;
    if first.0 == NO {
        return Err(clean(&first.1));
    }
    s.set_read_timeout(None).map_err(lost)?;
    let mut rd = s.try_clone().map_err(lost)?;
    let (tx, inbox) = channel();
    std::thread::spawn(move || {
        while let Ok(m) = read_frame(&mut rd, WORLD_MAX + 4096) {
            if tx.send(m).is_err() {
                break;
            }
        }
    });
    let out = writer(s.try_clone().map_err(lost)?);
    Ok(Net::new(Role::Client(Client {
        socket: s,
        out,
        inbox,
        queue: VecDeque::from([first]),
        heard: Instant::now(),
    })))
}

const HEAD: usize = 7 + SEATS * (NAME + SETTINGS);

fn pack_start(epoch: u32, seat: u8, s: &Start) -> Arc<[u8]> {
    let mut b = epoch.to_le_bytes().to_vec();
    b.extend_from_slice(&[seat, s.seats as u8, s.distance]);
    b.extend(s.names.iter().flatten());
    b.extend(s.settings.iter().flatten());
    b.extend_from_slice(&s.world);
    frame(START, &b)
}

fn read_start(b: &[u8]) -> Option<(u32, Start)> {
    let (seat, seats) = (*b.get(4)? as usize, *b.get(5)? as usize);
    if b.len() <= HEAD || seats == 0 || seats > SEATS || seat >= seats {
        return None;
    }
    let mut names = [[b' '; NAME]; SEATS];
    let mut settings = [[0; SETTINGS]; SEATS];
    for i in 0..SEATS {
        let n = &b[7 + i * NAME..][..NAME];
        names[i] = name_of(std::str::from_utf8(n).ok()?).unwrap_or(names[i]);
        settings[i].copy_from_slice(&b[7 + SEATS * NAME + i * SETTINGS..][..SETTINGS]);
    }
    if names[..seats].contains(&[b' '; NAME]) {
        return None;
    }
    let start = Start { world: b[HEAD..].to_vec(), seats, seat: Some(seat), names, settings, distance: b[6] };
    Some((word(b, 0)?, start))
}

impl Net {
    fn over(&mut self, why: &str) {
        if self.why.is_empty() {
            self.why = why.into();
        }
    }

    /// The next message, waiting for it.
    fn client_next(&mut self, idle: &mut dyn FnMut() -> bool) -> Option<(u8, Vec<u8>)> {
        loop {
            let Role::Client(c) = &mut self.role else { return None };
            let alive = c.pump();
            if let Some(m) = c.queue.pop_front() {
                self.behind = c.queue.iter().filter(|m| m.0 == PLAY).count();
                match m.0 {
                    SAY => {
                        self.note(clean(&m.1));
                        continue;
                    }
                    NO => {
                        self.over(&clean(&m.1));
                        return None;
                    }
                    _ => return Some(m),
                }
            }
            if !alive || c.heard.elapsed() > Duration::from_secs(20) {
                self.over("THE CONNECTION WAS LOST");
                return None;
            }
            if !idle() {
                return None;
            }
            match c.inbox.recv_timeout(Duration::from_millis(4)) {
                Ok(m) => {
                    c.heard = Instant::now();
                    c.queue.push_back(m);
                }
                Err(RecvTimeoutError::Timeout) => {}
                Err(_) => {
                    self.over("THE CONNECTION WAS LOST");
                    return None;
                }
            }
        }
    }

    fn client_start(&mut self, idle: &mut dyn FnMut() -> bool) -> Option<Start> {
        loop {
            // Ticks of the world before are of no use now.
            let (kind, b) = self.client_next(idle)?;
            if kind != START {
                continue;
            }
            // Only the newest start counts.
            if let Role::Client(c) = &mut self.role {
                if c.queue.iter().any(|m| m.0 == START) {
                    continue;
                }
            }
            let Some((epoch, start)) = read_start(&b) else {
                self.over("THE SERVER SENT NONSENSE");
                return None;
            };
            self.epoch = epoch;
            return Some(start);
        }
    }

    fn client_step(&mut self, mine: Input, idle: &mut dyn FnMut() -> bool) -> Step {
        let epoch = self.epoch.to_le_bytes();
        let first = self.tick == 0;
        if let Role::Client(c) = &mut self.role {
            if first {
                c.send(READY, &epoch);
            }
            c.send(INPUT, &mine.pack());
        }
        loop {
            let Some((kind, b)) = self.client_next(idle) else { return Step::Over };
            match kind {
                START => {
                    if let Role::Client(c) = &mut self.role {
                        c.queue.push_front((kind, b));
                    }
                    return Step::Again;
                }
                PLAY => {
                    if !self.read_play(&b) {
                        self.over("THE SERVER SENT NONSENSE");
                        return Step::Over;
                    }
                    self.tick += 1;
                    return Step::Play;
                }
                _ => {}
            }
        }
    }

    fn read_play(&mut self, b: &[u8]) -> bool {
        let Some(&mask) = b.first() else { return false };
        if b.len() != 1 + mask.count_ones() as usize * INPUT_LEN {
            return false;
        }
        let mut at = 1;
        for (s, now) in self.now.iter_mut().enumerate() {
            *now = now.held();
            if mask >> s & 1 != 0 {
                let Some(i) = Input::unpack(&b[at..at + INPUT_LEN]) else { return false };
                *now = i;
                at += INPUT_LEN;
            }
        }
        true
    }
}

// ---- Server ---------------------------------------------------------------

pub struct Rules {
    pub port: u16,
    /// Players at once.
    pub most: usize,
    /// None: whoever finds the server may play.
    pub password: Option<String>,
    pub distance: u8,
    /// Between two saves.
    pub every: Duration,
    pub version: String,
    /// Times as fast as a game is; for tests.
    pub speed: u32,
}

/// What a connection's reader tells the game.
enum Event {
    Join(Member),
    Input(u32, Input),
    Ready(u32, u32),
    Print(u32, u32, u32, u32),
    Say(u32, String),
    Gone(u32),
    /// A line typed at the server.
    Order(String),
}

struct Member {
    id: u32,
    name: [u8; NAME],
    settings: [u8; SETTINGS],
    /// Whose they are in this world; None until the next start.
    seat: Option<usize>,
    out: SyncSender<Arc<[u8]>>,
    socket: TcpStream,
    /// What has come and is not played yet.
    queue: VecDeque<Input>,
    last: Input,
    /// Ticks since anything came.
    silent: u32,
    ready: bool,
    said: u32,
}

impl Member {
    /// Hang up, saying why if there is a reason. The line closes once that is out.
    fn drop(self, why: Option<&str>) {
        if let Some(w) = why {
            let _ = self.out.try_send(frame(NO, w.as_bytes()));
        }
        // Without a sender the writer ends after what it has and closes the
        // line. One that is stuck is closed from here.
        let socket = self.socket;
        drop(self.out);
        std::thread::spawn(move || {
            std::thread::sleep(Duration::from_secs(2));
            let _ = socket.shutdown(Shutdown::Both);
        });
    }

    /// The input for this tick. The queue is kept short: what a late one still
    /// presses goes together, so that no press is lost.
    fn take(&mut self) -> Input {
        let Some(mut i) = self.queue.pop_front() else {
            self.silent += 1;
            self.last = if self.silent > 30 { Input::idle() } else { self.last.held() };
            return self.last;
        };
        self.silent = 0;
        while self.queue.len() > 6 {
            let n = self.queue.pop_front().unwrap();
            i = Input {
                buttons: i.buttons | n.buttons,
                look: (i.look.0.saturating_add(n.look.0), i.look.1.saturating_add(n.look.1)),
                flags: i.flags & (MOVED | LEFT | RIGHT) | n.flags,
                wheel: i.wheel.saturating_add(n.wheel),
                text: if n.text != 0 { n.text } else { i.text },
                ..n
            };
        }
        self.last = i;
        i
    }
}

struct Server {
    rules: Rules,
    events: Receiver<Event>,
    /// Let in. Each keeps a seat until the next start, whoever leaves.
    members: Vec<Member>,
    /// How many are in, or about to be: for the threads at the door.
    count: Arc<AtomicUsize>,
    /// Somebody came or went, or fell out of step.
    changed: bool,
    world: Vec<u8>,
    saved: Instant,
    every: Duration,
    write: Box<dyn Fn(&[u8]) -> bool>,
    next: Instant,
    prints: VecDeque<(u32, u32)>,
    /// Fingerprints compared, and how many were not the same.
    checked: (u32, u32),
    /// The last start for a copy out of step.
    mended: Option<Instant>,
    save_now: bool,
}

/// Set from outside (Ctrl-C): save and stop.
pub static STOP: AtomicBool = AtomicBool::new(false);

/// Open the door. `world` is the save to play, empty if one is to be made;
/// `write` puts one away.
pub fn serve(rules: Rules, world: Vec<u8>, write: Box<dyn Fn(&[u8]) -> bool>) -> std::io::Result<Net> {
    let door = TcpListener::bind(("::", rules.port)).or_else(|_| TcpListener::bind(("0.0.0.0", rules.port)))?;
    let (tx, events) = channel();
    let tx_orders = tx.clone();
    let count = Arc::new(AtomicUsize::new(0));
    let salt: [u8; 16] = random();
    let gate = Arc::new(Gate {
        key: rules.password.as_ref().map(|p| key(p, &salt)),
        salt,
        version: rules.version.clone(),
        most: rules.most,
        count: count.clone(),
        waiting: AtomicUsize::new(0),
    });
    std::thread::spawn(move || {
        let mut id = 0u32;
        for s in door.incoming() {
            let Ok(s) = s else {
                std::thread::sleep(Duration::from_millis(100));
                continue;
            };
            id = id.wrapping_add(1);
            if gate.waiting.fetch_add(1, Ordering::SeqCst) >= 16 {
                gate.waiting.fetch_sub(1, Ordering::SeqCst);
                continue;
            }
            let (gate, tx, id) = (gate.clone(), tx.clone(), id);
            std::thread::spawn(move || {
                let member = gate.admit(s, id);
                gate.waiting.fetch_sub(1, Ordering::SeqCst);
                let Some((member, rd)) = member else { return };
                if tx.send(Event::Join(member)).is_ok() {
                    listen(rd, id, &tx);
                }
                gate.count.fetch_sub(1, Ordering::SeqCst);
            });
        }
    });
    let orders = tx_orders;
    std::thread::spawn(move || {
        for line in std::io::stdin().lines() {
            let Ok(line) = line else { break };
            if orders.send(Event::Order(line)).is_err() {
                break;
            }
        }
    });
    let every = rules.every;
    Ok(Net::new(Role::Server(Server {
        rules,
        events,
        members: Vec::new(),
        count,
        changed: false,
        world,
        saved: Instant::now(),
        every,
        write,
        next: Instant::now(),
        prints: VecDeque::new(),
        checked: (0, 0),
        mended: None,
        save_now: false,
    })))
}

struct Gate {
    key: Option<[u8; 32]>,
    salt: [u8; 16],
    version: String,
    most: usize,
    count: Arc<AtomicUsize>,
    waiting: AtomicUsize,
}

impl Gate {
    fn admit(&self, mut s: TcpStream, id: u32) -> Option<(Member, TcpStream)> {
        let limit = Some(Duration::from_secs(10));
        s.set_nodelay(true).ok()?;
        s.set_read_timeout(limit).ok()?;
        s.set_write_timeout(limit).ok()?;
        let nonce: [u8; 32] = random();
        let mut m = MAGIC.to_vec();
        m.push(self.key.is_some() as u8);
        m.extend_from_slice(&self.salt);
        m.extend_from_slice(&nonce);
        m.extend_from_slice(self.version.as_bytes());
        s.write_all(&frame(HELLO, &m)).ok()?;
        let (kind, b) = read_frame(&mut s, SMALL).ok()?;
        const FIXED: usize = 32 + NAME + SETTINGS;
        if kind != LOGIN || b.len() < FIXED {
            return None;
        }
        let refuse = |s: &mut TcpStream, why: &str| {
            let _ = s.write_all(&frame(NO, why.as_bytes()));
            None
        };
        let raw = &b[32..32 + NAME];
        if let Some(key) = &self.key {
            if !same(&hmac(key, &[&nonce, raw]), &b[..32]) {
                // Guessing takes time.
                std::thread::sleep(Duration::from_secs(1));
                return refuse(&mut s, "WRONG PASSWORD");
            }
        }
        if clean(&b[FIXED..]) != self.version {
            return refuse(&mut s, &format!("THE SERVER RUNS {}", self.version));
        }
        let Some(name) = std::str::from_utf8(raw).ok().and_then(name_of) else {
            return refuse(&mut s, "THAT NAME WILL NOT DO");
        };
        if self.count.fetch_add(1, Ordering::SeqCst) >= self.most {
            self.count.fetch_sub(1, Ordering::SeqCst);
            return refuse(&mut s, "THE SERVER IS FULL");
        }
        let lines = (|| {
            s.set_read_timeout(Some(Duration::from_secs(60))).ok()?;
            Some((s.try_clone().ok()?, s.try_clone().ok()?))
        })();
        let Some((rd, wr)) = lines else {
            self.count.fetch_sub(1, Ordering::SeqCst);
            return None;
        };
        let mut settings = [0; SETTINGS];
        settings.copy_from_slice(&b[32 + NAME..FIXED]);
        let member = Member {
            id,
            name,
            settings,
            seat: None,
            out: writer(wr),
            socket: s,
            queue: VecDeque::new(),
            last: Input::idle(),
            silent: 0,
            ready: false,
            said: 0,
        };
        Some((member, rd))
    }
}

/// Read one player's messages until the line ends or makes no sense.
fn listen(mut s: TcpStream, id: u32, tx: &Sender<Event>) {
    while let Ok((kind, b)) = read_frame(&mut s, SMALL) {
        let e = match kind {
            INPUT => Input::unpack(&b).map(|i| Event::Input(id, i)),
            READY => word(&b, 0).map(|e| Event::Ready(id, e)),
            PRINT => (|| Some(Event::Print(id, word(&b, 0)?, word(&b, 4)?, word(&b, 8)?)))(),
            SAY => Some(Event::Say(id, clean(&b))),
            _ => None,
        };
        let Some(e) = e else { break };
        if tx.send(e).is_err() {
            break;
        }
    }
    let _ = tx.send(Event::Gone(id));
}

impl Net {
    fn server(&mut self) -> &mut Server {
        match &mut self.role {
            Role::Server(s) => s,
            Role::Client(_) => unreachable!("asked of a client"),
        }
    }

    fn tell(&mut self, text: String) {
        let m = frame(SAY, text.as_bytes());
        for p in &self.server().members {
            let _ = p.out.try_send(m.clone());
        }
        self.note(text);
    }

    fn server_event(&mut self, e: Event) {
        let epoch = self.epoch;
        let s = self.server();
        let at = |s: &Server, id| s.members.iter().position(|m| m.id == id);
        match e {
            Event::Join(m) => {
                if s.members.iter().any(|o| o.name == m.name) {
                    m.drop(Some("THAT NAME IS PLAYING"));
                    return;
                }
                let text = format!("{} JOINED", shown(&m.name));
                s.members.push(m);
                s.changed = true;
                self.tell(text);
            }
            Event::Order(line) => self.order(&line),
            Event::Gone(id) => {
                if let Some(i) = at(s, id) {
                    self.remove(i, None);
                }
            }
            Event::Input(id, input) => {
                if let Some(i) = at(s, id) {
                    let q = &mut s.members[i].queue;
                    // Far more than a client sends: it does not play by the rules.
                    if q.len() < 600 {
                        q.push_back(input);
                    }
                }
            }
            Event::Ready(id, e) => {
                if let (Some(i), true) = (at(s, id), e == epoch) {
                    s.members[i].ready = true;
                }
            }
            Event::Print(id, e, tick, print) => {
                let ours = s.prints.iter().find(|p| p.0 == tick).map(|p| p.1);
                let Some(i) = at(s, id).filter(|_| e == epoch) else { return };
                s.checked.0 += ours.is_some() as u32;
                s.checked.1 += ours.is_some_and(|o| o != print) as u32;
                if ours.is_some_and(|o| o != print) {
                    let recent = s.mended.is_some_and(|t| t.elapsed() < Duration::from_secs(10));
                    if !recent {
                        s.mended = Some(Instant::now());
                        s.changed = true;
                    }
                    println!(
                        "{} was out of step at tick {tick}: everyone starts again",
                        shown(&s.members[i].name)
                    );
                }
            }
            Event::Say(id, text) => {
                let Some(i) = at(s, id) else { return };
                let m = &mut s.members[i];
                m.said += 1;
                if m.said <= 5 && !text.trim().is_empty() {
                    let line = format!("{}: {}", shown(&m.name), text.trim());
                    self.tell(line);
                }
            }
        }
    }

    /// What the host typed.
    fn order(&mut self, line: &str) {
        let (what, rest) = line.trim().split_once(' ').unwrap_or((line.trim(), ""));
        let rest = rest.trim();
        match what.to_ascii_lowercase().as_str() {
            "" => {}
            "list" => {
                let s = self.server();
                let names: Vec<String> = s.members.iter().map(|m| shown(&m.name)).collect();
                println!("{} of {} playing: {}", names.len(), s.rules.most, names.join(", "));
            }
            "kick" => {
                let name = name_of(rest);
                match self.server().members.iter().position(|m| Some(m.name) == name) {
                    Some(i) => self.remove(i, Some("THE HOST SENT YOU AWAY")),
                    None => println!("nobody here is called {rest:?}"),
                }
            }
            "say" if !rest.is_empty() => self.tell(format!("SERVER: {}", clean(rest.as_bytes()))),
            "save" => {
                let s = self.server();
                s.save_now = true;
                println!("saving");
            }
            "stop" => STOP.store(true, Ordering::SeqCst),
            _ => println!("list, kick NAME, say TEXT, save, stop"),
        }
    }

    fn remove(&mut self, i: usize, why: Option<&str>) {
        let s = self.server();
        let m = s.members.remove(i);
        s.changed = true;
        let text = format!("{} LEFT", shown(&m.name));
        m.drop(why);
        self.tell(text);
    }

    fn drain(&mut self) {
        while let Ok(e) = self.server().events.try_recv() {
            self.server_event(e);
        }
    }

    fn server_start(&mut self, idle: &mut dyn FnMut() -> bool) -> Option<Start> {
        loop {
            self.drain();
            if STOP.load(Ordering::SeqCst) || !idle() {
                self.why = "STOPPED".into();
                return None;
            }
            if !self.server().members.is_empty() {
                break;
            }
            std::thread::sleep(Duration::from_millis(20));
        }
        self.epoch += 1;
        let epoch = self.epoch;
        let s = self.server();
        s.changed = false;
        s.prints.clear();
        let mut start = Start {
            world: s.world.clone(),
            seats: s.members.len(),
            seat: None,
            names: [[b' '; NAME]; SEATS],
            settings: [[0; SETTINGS]; SEATS],
            distance: s.rules.distance,
        };
        for (i, m) in s.members.iter_mut().enumerate() {
            (start.names[i], start.settings[i]) = (m.name, m.settings);
            m.seat = Some(i);
            m.ready = false;
            m.queue.clear();
            m.last = Input::idle();
        }
        for (i, m) in s.members.iter().enumerate() {
            let _ = m.out.try_send(pack_start(epoch, i as u8, &start));
        }
        Some(start)
    }

    fn server_step(&mut self) -> Step {
        if self.tick == 0 {
            // Everyone loads the world first. Who takes too long is let go.
            let begun = Instant::now();
            loop {
                self.drain();
                if self.server().changed || self.server().members.iter().all(|m| m.ready || m.seat.is_none()) {
                    break;
                }
                if begun.elapsed() > Duration::from_secs(30) {
                    while let Some(i) = self.server().members.iter().position(|m| !m.ready) {
                        self.remove(i, Some("TOO SLOW TO LOAD THE WORLD"));
                    }
                    break;
                }
                std::thread::sleep(Duration::from_millis(1));
            }
            self.server().next = Instant::now();
        }
        self.drain();
        if STOP.load(Ordering::SeqCst) {
            self.why = "STOPPED".into();
            return Step::Over;
        }
        if self.server().changed && self.closing {
            return Step::Again;
        }
        // One tick with every menu closed comes before the save for a new start.
        self.closing = self.server().changed;
        let s = self.server();
        if core::mem::take(&mut s.save_now) || s.saved.elapsed() > s.every {
            return Step::Save;
        }
        let now = Instant::now();
        if s.next > now {
            std::thread::sleep(s.next - now);
        } else if now - s.next > Duration::from_millis(250) {
            s.next = now; // it stood still: do not race to catch up
        }
        s.next += TICK / s.rules.speed;
        self.drain();
        let tick = self.tick;
        let was = self.now;
        let s = self.server();
        let mut b = vec![0u8];
        let mut now = [Input::idle(); SEATS];
        let mut lost = None;
        for m in s.members.iter_mut() {
            if let Some(i) = m.seat {
                now[i] = m.take();
            }
            if tick % 60 == 0 {
                m.said = m.said.saturating_sub(1);
            }
        }
        for i in 0..SEATS {
            if now[i] != was[i].held() {
                b[0] |= 1 << i;
                b.extend_from_slice(&now[i].pack());
            }
        }
        let f = frame(PLAY, &b);
        for (i, m) in s.members.iter().enumerate() {
            if m.seat.is_some() && m.out.try_send(f.clone()).is_err() {
                lost = Some(i);
            }
        }
        if let Some(i) = lost {
            self.remove(i, None);
        }
        self.now = now;
        self.tick += 1;
        Step::Play
    }

    /// Server: tell everyone it is over and give them a moment to hear it.
    pub fn close(&mut self) {
        if let Role::Server(s) = &mut self.role {
            println!("{} checks of the players' worlds, {} out of step", s.checked.0, s.checked.1);
            for m in s.members.drain(..) {
                m.drop(Some("THE SERVER HAS STOPPED"));
            }
            std::thread::sleep(Duration::from_millis(300));
        }
    }

    /// Players in the game now.
    pub fn players(&self) -> usize {
        match &self.role {
            Role::Server(s) => s.count.load(Ordering::SeqCst),
            Role::Client(_) => 0,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hmac_is_the_standard_one() {
        // RFC 4231, test case 2 ("Jefe" is padded with zeros to the key's size).
        let mut k = [0; 32];
        k[..4].copy_from_slice(b"Jefe");
        let h = hmac(&k, &[b"what do ya want ", b"for nothing?"]);
        assert_eq!(h[..4], [0x5b, 0xdc, 0xc1, 0x46]);
        assert_eq!(h[28..], [0x64, 0xec, 0x38, 0x43]);
        assert!(same(&h, &h) && !same(&h, &[0; 32]) && !same(&h, &h[..31]));
    }

    #[test]
    fn inputs_and_names_survive_the_wire() {
        let i = Input {
            buttons: 0x4008,
            sticks: [1, 2, 3, 255],
            look: (-300, 7),
            flags: STICKS | LEFT,
            at: (-5, 200),
            wheel: -2,
            text: b'a',
        };
        assert_eq!(Input::unpack(&i.pack()), Some(i));
        assert!(Input::unpack(&[0; 16]).is_none());
        assert_eq!(name_of("bwah"), Some(*b"BWAH    "));
        assert!(name_of("").is_none() && name_of("ninechars").is_none() && name_of("a\x1b").is_none());
        assert_eq!(clean(b"a\x1b[2Jb"), "a?[2Jb");
    }

    fn server(port: u16, password: Option<&str>) -> Net {
        let rules = Rules {
            port,
            most: 2,
            password: password.map(String::from),
            distance: 16,
            every: Duration::from_secs(300),
            version: "T".into(),
            speed: 1,
        };
        serve(rules, b"WORLD".to_vec(), Box::new(|_| true)).unwrap()
    }

    #[test]
    fn a_server_lets_the_right_ones_in_and_plays_their_ticks() {
        let mut host = server(24651, Some("secret"));
        let go = |pass: &str, name: &str, version: &str| {
            join("127.0.0.1:24651", pass, name_of(name).unwrap(), [7; SETTINGS], version)
        };
        assert_eq!(go("", "A", "T").err().unwrap(), "PASSWORD NEEDED");
        assert_eq!(go("wrong", "A", "T").err().unwrap(), "WRONG PASSWORD");
        assert_eq!(go("secret", "A", "U").err().unwrap(), "THE SERVER RUNS T");
        // `join` returns with the first start, so somebody has to play the server.
        let a = std::thread::spawn(move || {
            let mut a = join("127.0.0.1:24651", "secret", *b"ANNA    ", [7; SETTINGS], "T").unwrap();
            let s = a.start(&mut || true).unwrap();
            assert_eq!((s.seats, s.seat, &s.world[..]), (1, Some(0), &b"WORLD"[..]));
            assert_eq!((s.names[0], s.settings[0][0], s.distance), (*b"ANNA    ", 7, 16));
            let mut seen = Vec::new();
            for n in 0..40u16 {
                let mine = Input { buttons: n, ..Input::idle() };
                assert_eq!(a.step(mine, &mut || true), Step::Play);
                seen.push(a.now[0].buttons);
            }
            a.print(1);
            loop {
                match a.step(Input::idle(), &mut || true) {
                    Step::Play => {}
                    s => return (seen, s),
                }
            }
        });
        assert!(host.start(&mut || true).is_some());
        let mut theirs = Vec::new();
        for _ in 0..40 {
            assert_eq!(host.step(Input::default(), &mut || true), Step::Play);
            theirs.push(host.now[0].buttons);
        }
        host.print(2); // not what the client has: it is out of step
        let mut n = 0;
        while host.step(Input::default(), &mut || true) == Step::Play {
            n += 1;
            assert!(n < 300, "nobody noticed");
        }
        assert!(host.closing);
        host.keep(b"NEXT");
        assert!(host.start(&mut || true).is_some());
        let (seen, last) = a.join().unwrap();
        assert_eq!(seen, theirs);
        assert!(seen.windows(2).all(|w| w[0] <= w[1]) && *seen.last().unwrap() > 20, "{seen:?}");
        assert_eq!(last, Step::Again);
    }

    #[test]
    fn a_host_can_speak_and_send_players_away() {
        let mut host = server(24652, None);
        let a = std::thread::spawn(|| {
            let mut a = join("127.0.0.1:24652", "", *b"ANNA    ", [0; SETTINGS], "T").unwrap();
            assert!(a.start(&mut || true).is_some());
            a.say("hello\x1b[2J");
            while a.step(Input::idle(), &mut || true) == Step::Play {}
            (core::mem::take(&mut a.why), core::mem::take(&mut a.said))
        });
        assert!(host.start(&mut || true).is_some());
        for t in 0..60 {
            host.step(Input::default(), &mut || true);
            match t {
                30 => host.order("say good evening"),
                40 => host.order("kick nobody"),
                50 => host.order("kick anna"),
                _ => {}
            }
        }
        let (why, said) = a.join().unwrap();
        let said: Vec<String> = said.into_iter().map(|s| s.1).collect();
        assert_eq!(why, "THE HOST SENT YOU AWAY");
        assert!(said.contains(&"ANNA: hello?[2J".into()) && said.contains(&"SERVER: good evening".into()), "{said:?}");
    }

    #[test]
    fn junk_does_no_harm() {
        assert!(read_start(&[]).is_none() && read_start(&[0; HEAD]).is_none() && read_start(&[0; HEAD + 9]).is_none());
        let mut n = Net::new(Role::Client(line()));
        assert!(!n.read_play(&[]) && !n.read_play(&[1]) && !n.read_play(&[1; 40]) && n.read_play(&[0]));
        let mut long: &[u8] = &[INPUT, 255, 255, 255, 255, 0];
        assert!(read_frame(&mut long, SMALL).is_err());
    }

    fn line() -> Client {
        let l = TcpListener::bind("127.0.0.1:0").unwrap();
        let s = TcpStream::connect(l.local_addr().unwrap()).unwrap();
        let (_, inbox) = channel();
        Client { out: writer(s.try_clone().unwrap()), socket: s, inbox, queue: VecDeque::new(), heard: Instant::now() }
    }
}
