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

/// The seat this pass belongs to: 0 is the pad in port 1.
static mut SEAT: usize = 0;
/// 0 for the first pass of a frame, 1 for the last.
static mut PASS: usize = 1;
/// Side by side rather than one above the other.
static mut SIDE_BY_SIDE: bool = false;
/// The view's size and place in the frame.
static mut VIEW: (i16, i16, i16, i16) = (0, 0, 320, 240);
/// How far the UI is moved to show the part of it that matters.
static mut PAN: (i16, i16) = (0, 0);
/// Feet positions, for whoever asks about a player who is not this pass's.
static mut AT: [(i32, i32, i32); 2] = [(0, 0, 0); 2];
/// Not dead: mobs leave a player on the death screen alone.
static mut ALIVE: [bool; 2] = [true; 2];

#[inline(always)]
pub fn seat() -> usize {
    if ON { unsafe { SEAT } } else { 0 }
}

#[inline(always)]
pub fn last_pass() -> bool {
    !ON || unsafe { PASS == 1 }
}

#[inline(always)]
pub fn first_pass() -> bool {
    !ON || unsafe { PASS == 0 }
}

/// The world is about to open: the next pass is seat 0's, a frame's first.
pub fn begin() {
    unsafe {
        SEAT = 1;
        PASS = 1;
        ALIVE = [true; 2];
    }
}

/// Back to the title: one seat, the whole screen, every pass a frame.
pub fn end() {
    unsafe {
        SEAT = 0;
        PASS = 1;
    }
    full_view();
}

/// Move on to the next pass. `on_top` is the seat whose pause menu covers the
/// frame, if any: it draws last. True if the seats must change places.
pub fn next_pass(on_top: Option<usize>) -> bool {
    unsafe {
        PASS ^= 1;
        let want = if PASS == 1 {
            SEAT ^ 1
        } else {
            on_top.map_or(0, |s| s ^ 1)
        };
        let change = want != SEAT;
        SEAT = want;
        change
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

/// Draw into this seat's half of the frame.
pub fn half_view() {
    unsafe {
        let s = SEAT as i16;
        VIEW = if SIDE_BY_SIDE { (s * 160, 0, 160, 240) } else { (0, s * 120, 320, 120) };
        PAN = (0, 0);
    }
    // Nine slots fit a narrow view at 88% and not at 100%.
    crate::ui_scale_cap(if side_by_side() { 224 } else { 256 });
}

/// Draw over the whole frame (the title, the pause menu).
pub fn full_view() {
    unsafe {
        VIEW = (0, 0, 320, 240);
        PAN = (0, 0);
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
        crate::ui_scale_cap(if view.2 < 320 { 224 } else { 256 });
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

/// What the UI size setting leaves free at the top and bottom of a whole screen,
/// but for a few lines: 12 at 88%, nothing at 100%.
fn inner_margin() -> i16 {
    let scale = unsafe { crate::UI_SCALE_Q8 } as i32;
    (120 - (120 * scale >> 8) - 3).max(0) as i16
}

/// The UI is laid out on 320x240 and centred on the view. Slide it so that its
/// bottom edge (the hotbar) or its top edge meets the view's.
pub fn pan_to_bottom() {
    // The upper view ends in the middle of the screen, which every television
    // shows: no margin needed there.
    let (_, y, _, h) = unsafe { VIEW };
    let margin = if y == 0 && h < 240 { inner_margin() } else { 0 };
    unsafe { PAN = (0, (h - 240) / 2 + margin) };
}

pub fn pan_to_top() {
    let (_, y, _, h) = unsafe { VIEW };
    let margin = if y != 0 { inner_margin() } else { 0 };
    unsafe { PAN = (0, (240 - h) / 2 - margin) };
}

/// A black line along the lower or right view's edge: GP0(60h), a rectangle.
pub fn divider() -> [u32; 3] {
    let (_, _, w, h) = unsafe { VIEW };
    let (w, h) = if w < 320 { (1, h) } else { (w, 1) };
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
        AT[seat & 1] = at;
        ALIVE[seat & 1] = alive;
    }
}

pub fn position(seat: usize) -> (i32, i32, i32) {
    unsafe { AT[seat & 1] }
}

pub fn alive(seat: usize) -> bool {
    unsafe { ALIVE[seat & 1] }
}

/// The seat nearest to (x, z) among those alive.
pub fn nearest(x: i32, z: i32) -> usize {
    let far = |s: usize| {
        let p = position(s);
        // Out of i32's reach once squared: the larger axis is near enough.
        (p.0 - x).abs().max((p.2 - z).abs())
    };
    match (alive(0), alive(1)) {
        (true, false) => 0,
        (false, true) => 1,
        _ => (far(1) < far(0)) as usize,
    }
}

const POOL: usize = 512;
static mut OTHER: [u32; POOL] = [0; POOL];
static mut CURSOR: usize = 0;
static mut CLONING: bool = false;

/// Start a pass over the per-seat statics. `cloning` gives the other seat a
/// copy of this one's instead of exchanging them.
pub fn swap_begin(cloning: bool) {
    unsafe {
        CURSOR = 0;
        CLONING = cloning;
    }
}

/// Exchange `n` bytes at `p` with the other seat's. Every pass must name the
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
        let q = (core::ptr::addr_of_mut!(OTHER) as *mut u32).add(at) as *mut u8;
        if CLONING {
            core::ptr::copy_nonoverlapping(p, q, n);
        } else {
            core::ptr::swap_nonoverlapping(p, q, n);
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
