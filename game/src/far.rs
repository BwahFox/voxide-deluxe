//! How far the view reaches, and the ring of chunks that takes.
//!
//! On the PlayStation both are constants (`DRAW_BLOCKS`). On the PC the player
//! chooses, and these are the values in force: a world changes them only while
//! no chunk is loaded (`settle`, from `world::prepare_new_world`), because a
//! chunk's slot depends on the ring's width. A demo always plays and records at
//! the console's distance: which chunks are loaded decides what grows and
//! spawns, and a take has to come out the same on both.

use crate::{BLOCK, DRAW_BLOCKS};

/// The farthest there is room for.
pub const MAX_BLOCKS: i32 = if cfg!(target_arch = "mips") { DRAW_BLOCKS } else { 128 };
pub const MAX_Z: i32 = MAX_BLOCKS * BLOCK;

/// For viewrect.rs: a cell counted from the camera, and a product of two
/// lengths. The longest view needs more bits than the console's.
#[cfg(target_arch = "mips")]
mod width {
    pub type Cell = i8;
    pub type Long = i32;
}
#[cfg(not(target_arch = "mips"))]
mod width {
    pub type Cell = i16;
    // psx-numeric-allow-next-line: not in the PlayStation build
    pub type Long = i64;
}
pub use width::{Cell, Long};

#[cfg(target_arch = "mips")]
#[inline(always)]
pub const fn blocks() -> i32 {
    DRAW_BLOCKS
}

#[cfg(not(target_arch = "mips"))]
static mut BLOCKS: i32 = DRAW_BLOCKS;
/// A take's snapshot is being loaded.
#[cfg(not(target_arch = "mips"))]
static mut TAKE: bool = false;

#[cfg(not(target_arch = "mips"))]
#[inline(always)]
pub fn blocks() -> i32 {
    unsafe { BLOCKS }
}

/// The distance the next world should have.
#[cfg(not(target_arch = "mips"))]
fn wanted() -> i32 {
    if unsafe { TAKE } || crate::demo_run::playing() || crate::demo_run::recording() {
        return DRAW_BLOCKS;
    }
    // The setting is for one player; the halves of a splitscreen see as much
    // less here as they do on the PlayStation.
    let n = psx_io::ui::render_distance() * DRAW_BLOCKS / 16;
    n.clamp(DRAW_BLOCKS.min(8), if crate::duo::ON { 96 } else { MAX_BLOCKS })
}

#[cfg(not(target_arch = "mips"))]
pub fn settle() {
    unsafe { BLOCKS = wanted() };
}

#[cfg(not(target_arch = "mips"))]
pub fn stale() -> bool {
    blocks() != wanted()
}

/// While this lives, worlds load at the console's distance.
#[cfg(not(target_arch = "mips"))]
pub struct Take;
#[cfg(not(target_arch = "mips"))]
impl Take {
    pub fn begin() -> Take {
        unsafe { TAKE = true };
        Take
    }
}
#[cfg(not(target_arch = "mips"))]
impl Drop for Take {
    fn drop(&mut self) {
        unsafe { TAKE = false };
    }
}

#[cfg(target_arch = "mips")]
macro_rules! reach {
    ($($(#[$m:meta])* $n:ident: $t:ty = $e:expr;)*) => {
        $($(#[$m])* #[inline(always)] pub const fn $n() -> $t { $e })*
    };
}
#[cfg(not(target_arch = "mips"))]
macro_rules! reach {
    ($($(#[$m:meta])* $n:ident: $t:ty = $e:expr;)*) => {
        $($(#[$m])* #[inline(always)] pub fn $n() -> $t { $e })*
    };
}
reach! {
    /// The far plane.
    z: i32 = blocks() * BLOCK;
    /// Where the terrain's side faces stop, two blocks before its tops. On the PC
    /// there is no need to save them.
    side_z: i32 = if cfg!(target_arch = "mips") || blocks() == DRAW_BLOCKS { z() - 2 * BLOCK } else { z() };
    /// How near a missing chunk has to start to be a hole the player could see.
    see: i32 = blocks() - 2;
    /// Chunks meshed each way of the player's own.
    ring: i32 = (blocks() + 15) / 16;
    /// The loaded square's side: the ring's.
    grid: i32 = 2 * ring() + 1;
}
