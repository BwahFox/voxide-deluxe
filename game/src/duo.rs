//! Two players on one screen (the `duo` build).
//!
//! The game loop is written for one player. In this build each pass of it
//! belongs to a seat: the pass reads that seat's controller, steps that
//! player, and draws that player's view into half of the frame. What the world
//! does by itself (mobs, fire, water, the clock) runs in the first pass of a
//! frame only. Everything a player has that is not in the loop's locals is in
//! statics; `swap_raw` exchanges those with the other seat's copy.
//!
//! The one-player build has none of this: `ON` is false there and every use
//! folds away.

pub const ON: bool = cfg!(feature = "duo");

/// The most seats there can be: two on the console, more in a PC's online game.
pub const MAX: usize = if ON && cfg!(not(target_arch = "mips")) { 8 } else { 2 };

#[cfg(not(target_arch = "mips"))]
static mut SEATS: usize = 2;

/// Seats taken in this game.
#[inline(always)]
pub fn seats() -> usize {
    #[cfg(not(target_arch = "mips"))]
    if ON {
        return unsafe { SEATS };
    }
    2
}

/// Before a world opens.
#[cfg(not(target_arch = "mips"))]
pub fn set_seats(n: usize) {
    unsafe { SEATS = n.clamp(1, MAX) };
}

/// Every seat but the pass's own.
#[inline(always)]
pub fn others() -> impl Iterator<Item = usize> {
    let me = seat();
    (0..if ON { seats() } else { 0 }).filter(move |s| *s != me)
}

/// The seat this pass belongs to: 0 is the pad in port 1.
static mut SEAT: usize = 0;
/// 0 for the first pass of a frame, `seats() - 1` for the last.
static mut PASS: usize = 1;
/// Side by side rather than one above the other.
static mut SIDE_BY_SIDE: bool = false;
/// The view's size and place in the frame.
static mut VIEW: (i16, i16, i16, i16) = (0, 0, 320, 240);
/// How far the UI is moved to show the part of it that matters.
static mut PAN: (i16, i16) = (0, 0);
/// Feet positions, for whoever asks about a player who is not this pass's.
static mut AT: [(i32, i32, i32); MAX] = [(0, 0, 0); MAX];
/// Not dead: mobs leave a player on the death screen alone.
static mut ALIVE: [bool; MAX] = [true; MAX];
/// The seat of a frame's first pass; the rest follow in order.
static mut START: usize = 0;

#[inline(always)]
pub fn seat() -> usize {
    if ON { unsafe { SEAT } } else { 0 }
}

#[inline(always)]
pub fn last_pass() -> bool {
    !ON || unsafe { PASS == seats() - 1 }
}

/// Is `seat`'s view on this screen? All are, but in an online game, where only
/// one's own is and it has the whole frame, and on a server, where none is.
#[cfg(not(target_arch = "mips"))]
pub fn drawn(seat: usize) -> bool {
    !ON || psx_io::ui::view().is_none_or(|v| v == seat as i32)
}

/// One view, or none, of several players.
#[inline(always)]
pub fn solo() -> bool {
    #[cfg(not(target_arch = "mips"))]
    return ON && psx_io::ui::view().is_some();
    #[cfg(target_arch = "mips")]
    false
}

/// The picture is whole once this pass is drawn.
#[inline(always)]
pub fn last_drawn() -> bool {
    last_pass() || solo()
}

#[inline(always)]
pub fn first_pass() -> bool {
    !ON || unsafe { PASS == 0 }
}

/// The world is about to open: the next pass is seat 0's, a frame's first.
pub fn begin() {
    #[cfg(not(target_arch = "mips"))]
    psx_io::ui::begin_world();
    unsafe {
        SEAT = seats() - 1;
        PASS = seats() - 1;
        ALIVE = [true; MAX];
        BLOW = [(0, 0, 0); MAX];
    }
}

/// Back to the title: one seat, the whole screen, every pass a frame.
pub fn end() {
    unsafe {
        SEAT = 0;
        PASS = seats() - 1;
    }
    full_view();
}

/// Move on to the next pass. `on_top` is the seat whose pause menu covers the
/// frame, if any: it draws last. True if the seats must change places.
pub fn next_pass(on_top: Option<usize>) -> bool {
    unsafe {
        PASS = if last_pass() { 0 } else { PASS + 1 };
        if PASS == 0 {
            START = on_top.map_or(0, |s| (s + 1) % seats());
        }
        change_to((START + PASS) % seats())
    }
}

/// Where what the seats not in play have is kept: a seat's place, and the place
/// the last change was with. With two seats there is one.
static mut PLACE: [usize; MAX] = [0; MAX];
static mut SWAP: usize = 0;

/// The world is opening in the last seat's place: the others are in order.
pub fn places() {
    unsafe {
        for (s, p) in (*core::ptr::addr_of_mut!(PLACE)).iter_mut().enumerate() {
            *p = s % (MAX - 1);
        }
    }
}

/// The place of the seat that has just been in play, or is to be `place(s)`.
#[inline(always)]
pub fn swapped() -> usize {
    if MAX == 2 { 0 } else { unsafe { SWAP } }
}

/// Aim the exchange at place `p` (a world opening).
pub fn aim(p: usize) {
    unsafe { SWAP = p };
}

/// The seat kept at place `p`.
pub fn seat_at(p: usize) -> Option<usize> {
    others().find(|&s| MAX == 2 || unsafe { PLACE[s] } == p)
}

/// Make the pass `want`'s. True if it was another's: then the caller exchanges
/// everything a player has with the place `swapped`.
pub fn change_to(want: usize) -> bool {
    unsafe {
        if want == SEAT {
            return false;
        }
        if MAX > 2 {
            SWAP = PLACE[want];
            PLACE[SEAT] = SWAP;
        }
        SEAT = want;
        true
    }
}

/// Outside the game loop: poll `seat`'s pad.
pub fn sit(seat: usize) {
    unsafe { SEAT = seat };
}

pub fn set_side_by_side(on: bool) {
    unsafe { SIDE_BY_SIDE = on };
}

pub fn side_by_side() -> bool {
    unsafe { SIDE_BY_SIDE }
}

/// Each seat's SPLIT UI SIZE: a step of `SIZES`.
static mut UI_SIZE: [u8; MAX] = [0; MAX];
const SIZES: [u16; 5] = [256, 224, 192, 160, 128];

pub fn ui_size() -> u8 {
    unsafe { UI_SIZE[seat()] }
}

pub fn set_ui_size(seat: usize, step: u8) {
    unsafe { UI_SIZE[seat % MAX] = step.min(4) };
}

/// The UI's scale in a half: the seat's own, if that is less than the screen's.
/// Nine slots fit a narrow view at 88% and not at 100%.
fn half_scale(narrow: bool) {
    let own = SIZES[ui_size().min(4) as usize];
    crate::ui_scale_cap(if narrow { own.min(224) } else { own });
}

/// Draw into this seat's half of the frame.
pub fn half_view() {
    if solo() {
        return full_view();
    }
    unsafe {
        let s = SEAT as i16;
        let w = crate::frame_w();
        #[cfg(not(target_arch = "mips"))]
        if seats() > 2 {
            // Quarters: for tests, not for playing on one screen.
            VIEW = ((s & 1) * (w / 2), (s >> 1 & 1) * 120, w / 2, 120);
            PAN = (0, 0);
            return half_scale(true);
        }
        VIEW = if SIDE_BY_SIDE { (s * (w / 2), 0, w / 2, 240) } else { (0, s * 120, w, 120) };
        PAN = (0, 0);
    }
    half_scale(side_by_side());
}

/// Draw over the whole frame (the title, the pause menu).
pub fn full_view() {
    unsafe {
        VIEW = (0, 0, crate::frame_w(), 240);
        PAN = (0, 0);
        #[cfg(not(target_arch = "mips"))]
        {
            MENU_PAN = 0;
        }
    }
    crate::ui_scale_cap(256);
}

/// The whole screen for a loading bar in the middle of a pass; `put_back` with
/// what this returns when it is done.
pub fn whole() -> (i16, i16, i16, i16) {
    let was = unsafe { VIEW };
    if ON {
        full_view();
    }
    was
}

pub fn put_back(view: (i16, i16, i16, i16)) {
    if ON {
        unsafe { VIEW = view };
        if view.2 < crate::frame_w() || view.3 < 240 {
            half_scale(view.2 < 320);
        } else {
            crate::ui_scale_cap(256);
        }
    }
}

#[inline(always)]
pub fn width() -> i16 {
    unsafe { VIEW.2 }
}

#[inline(always)]
pub fn height() -> i16 {
    unsafe { VIEW.3 }
}

/// How far player 1's menu was slid down when it was last drawn: the mouse is
/// read before this frame's is.
#[cfg(not(target_arch = "mips"))]
static mut MENU_PAN: i16 = 0;
#[cfg(not(target_arch = "mips"))]
pub fn menu_pan() -> i16 {
    unsafe { MENU_PAN }
}

/// Where the view starts in the frame. Only the PC's mouse asks.
#[cfg(not(target_arch = "mips"))]
pub fn corner() -> (i16, i16) {
    unsafe { (VIEW.0, VIEW.1) }
}

#[inline(always)]
pub fn pan() -> (i16, i16) {
    if ON { unsafe { PAN } } else { (0, 0) }
}

/// The three GP0 words that aim drawing at the view, in the buffer at row `y0`.
pub fn env(y0: i16) -> [u32; 3] {
    let (x, y, w, h) = unsafe { VIEW };
    let y = y + y0;
    let at = |x: i16, y: i16| x as u32 & 0x3FF | (y as u32 & 0x1FF) << 10;
    [
        0xE300_0000 | at(x, y),
        0xE400_0000 | at(x + w - 1, y + h - 1),
        0xE500_0000 | x as u32 & 0x7FF | (y as u32 & 0x7FF) << 11,
    ]
}

/// What the UI's scale leaves free above and below it, and so how far to slide
/// it to a view's edge. At the edge of the screen the UI SAFE AREA stays free;
/// at one in the middle, which every television shows, only a few lines.
fn margin(inner: bool) -> i16 {
    let free = |scale: u16| 120 - (120 * scale as i32 >> 8);
    #[cfg(feature = "duo")]
    let safe = free(unsafe { crate::UI_SCALE_SET });
    #[cfg(not(feature = "duo"))]
    let safe = 0;
    let keep = if inner { 3 } else { safe };
    (free(unsafe { crate::UI_SCALE_Q8 }) - keep).max(0) as i16
}

/// The UI is laid out on 320x240 and centred on the view. Slide it so that its
/// bottom edge (the hotbar) or its top edge meets the view's.
pub fn pan_to_bottom() {
    let (_, y, _, h) = unsafe { VIEW };
    let margin = margin(y == 0 && h < 240);
    unsafe { PAN = (0, (h - 240) / 2 + margin) };
}

pub fn pan_to_top() {
    let (_, y, _, h) = unsafe { VIEW };
    let margin = margin(y != 0);
    unsafe { PAN = (0, (240 - h) / 2 - margin) };
}

/// A black line along the lower or right view's edge: GP0(60h), a rectangle.
pub fn divider() -> [u32; 3] {
    let (_, _, w, h) = unsafe { VIEW };
    let (w, h) = if w < crate::frame_w() { (1, h) } else { (w, 1) };
    [0x6000_0000, 0, w as u32 | (h as u32) << 16]
}

pub fn pan_centre() {
    unsafe { PAN = (0, 0) };
}

/// The slot screens in a wide view are this tall, in UI units about the middle
/// (`wide`): slide them to the middle of the screen, off the television's edge.
pub fn pan_to_middle() {
    let (_, y, _, h) = unsafe { VIEW };
    let tall = 116 * unsafe { crate::UI_SCALE_Q8 } as i32 >> 8;
    let room = if h < 240 { (h - tall as i16).max(2) / 2 - 1 } else { 0 };
    unsafe { PAN = (0, if y == 0 { room } else { -room }) };
    #[cfg(not(target_arch = "mips"))]
    if seat() == 0 {
        unsafe { MENU_PAN = PAN.1 };
    }
}

/// One view above the other: menus lie on their side.
#[inline(always)]
pub fn wide() -> bool {
    ON && height() < 240
}

/// Side by side: menus stand up, 178 UI units across.
#[inline(always)]
pub fn tall() -> bool {
    ON && width() < 320
}

pub fn note_position(seat: usize, at: (i32, i32, i32), alive: bool) {
    unsafe {
        AT[seat % MAX] = at;
        ALIVE[seat % MAX] = alive;
    }
}

pub fn position(seat: usize) -> (i32, i32, i32) {
    unsafe { AT[seat % MAX] }
}

pub fn alive(seat: usize) -> bool {
    unsafe { ALIVE[seat % MAX] }
}

/// Damage and sideways push (Q8 blocks a Java tick) on its way to each seat from
/// the other player.
static mut BLOW: [(i32, i32, i32); MAX] = [(0, 0, 0); MAX];
/// Java's knockback: 0.4 blocks a tick away from the attacker and up.
const BLOW_PUSH: i32 = 102;
pub const BLOW_LIFT: i32 = 102;

/// Hurt `seat`, pushing along (dx, dz). The heavier of two at once counts.
pub fn blow(seat: usize, damage: i32, dx: i32, dz: i32, push: i32) {
    let (dx, dz) = (dx >> 4, dz >> 4);
    let far = psx_math::int32::isqrt_i32(dx * dx + dz * dz).max(1);
    unsafe {
        if damage > BLOW[seat % MAX].0 {
            BLOW[seat % MAX] = (damage, dx * push / far, dz * push / far);
        }
    }
}

/// This seat's player hits `to`'s from (x, z). False while the other is still
/// invulnerable from the last hit, as with a mob.
pub fn strike(to: usize, damage: i32, x: i32, z: i32, sprinting: bool) -> bool {
    #[cfg(feature = "duo")]
    if crate::avatar::hurt(to) || crate::mode::creative() {
        return false;
    }
    let at = position(to);
    let push = if sprinting { 2 * BLOW_PUSH } else { BLOW_PUSH };
    blow(to, damage, (at.0 - x) * 16, (at.2 - z) * 16, push);
    true
}

/// An arrow of `from`'s in another player: (x, y, z) and its velocity.
pub fn arrow_hits(from: usize, at: (i32, i32, i32), v: (i32, i32), damage: i32) -> bool {
    let reach = crate::PLAYER_HALF_W + 8;
    for to in (0..seats()).filter(|&to| to != from && alive(to)) {
        let p = position(to);
        if (at.0 - p.0).abs() < reach
            && (at.2 - p.2).abs() < reach
            && at.1 > p.1
            && at.1 < p.1 + crate::PLAYER_HEIGHT
        {
            blow(to, damage, v.0, v.1, BLOW_PUSH / 2);
            return true;
        }
    }
    false
}

pub fn take_blow() -> (i32, i32, i32) {
    unsafe { core::mem::take(&mut BLOW[SEAT]) }
}

/// How far a sound at (x, z) is from who listens, given how far it is from the
/// player it concerns: the same, but in an online game.
#[inline(always)]
pub fn ear(x: i32, z: i32, d: i32) -> i32 {
    #[cfg(all(feature = "duo", not(target_arch = "mips")))]
    return crate::online::ear(x, z, d);
    #[cfg(not(all(feature = "duo", not(target_arch = "mips"))))]
    {
        let _ = (x, z);
        d
    }
}

/// The seat nearest to (x, z) among those alive.
pub fn nearest(x: i32, z: i32) -> usize {
    let far = |s: usize| {
        let p = position(s);
        // Out of i32's reach once squared: the larger axis is near enough.
        (p.0 - x).abs().max((p.2 - z).abs())
    };
    let any = (0..seats()).any(alive);
    let mut best = (0, i32::MAX);
    for s in (0..seats()).filter(|&s| alive(s) || !any) {
        let d = far(s);
        if d < best.1 {
            best = (s, d);
        }
    }
    best.0
}

const POOL: usize = 512;
static mut OTHER: [[u32; POOL]; MAX - 1] = [[0; POOL]; MAX - 1];
static mut CURSOR: usize = 0;
static mut CLONING: bool = false;

/// Start a pass over the per-seat statics. `cloning` gives every other seat a
/// copy of this one's instead of exchanging them.
pub fn swap_begin(cloning: bool) {
    unsafe {
        CURSOR = 0;
        CLONING = cloning;
    }
}

/// Exchange `n` bytes at `p` with those at the place `swapped`. Every pass must name the
/// same statics in the same order: a static's copy is found by its turn.
///
/// # Safety
/// `p` is valid for `n` bytes and nothing else is using them.
#[inline(never)]
pub unsafe fn swap_raw(p: *mut u8, n: usize) {
    unsafe {
        let at = CURSOR;
        CURSOR = at + n.div_ceil(4);
        assert!(CURSOR <= POOL, "duo: POOL");
        let q = |place: usize| (core::ptr::addr_of_mut!(OTHER[place]) as *mut u32).add(at) as *mut u8;
        if CLONING {
            for place in 0..MAX - 1 {
                core::ptr::copy_nonoverlapping(p, q(place), n);
            }
        } else {
            core::ptr::swap_nonoverlapping(p, q(swapped()), n);
        }
    }
}

/// Exchange statics with the other seat's (see `swap_raw`).
#[macro_export]
macro_rules! seat_swap {
    ($($s:ident),* $(,)?) => {
        #[allow(unused_unsafe)]
        unsafe {
            $($crate::duo::swap_raw(
                core::ptr::addr_of_mut!($s) as *mut u8,
                core::mem::size_of_val(&*core::ptr::addr_of!($s)),
            );)*
        }
    };
}
