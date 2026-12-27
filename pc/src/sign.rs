//! The one piece of `game/src/sign.rs` the shared shape code needs.
//!
//! `game/src/shape.rs` asks `crate::sign::face(slot)` which way a sign faces so
//! its box can stand on the block below or hang on the wall behind it, and
//! `crate::sign::WALL` for the facing bit that selects the wall form. The PS1
//! build keeps a per-slot facing table next to the text slots; the PC save
//! format does not carry a facing (a loaded sign stands, exactly as on the
//! console), and the map editor/CLI have no way to place a wall sign, so every
//! PC sign is a standing sign facing +Z (facing 0) and the text store in
//! `crate::signs` stays the only sign state.

/// The facing bit that marks a wall-mounted sign.
pub const WALL: u8 = 4;

/// Which way sign `slot` faces. No PC sign is wall-mounted, so this is the
/// standing facing for every slot.
#[inline]
pub fn face(_slot: u8) -> u8 {
    0
}
