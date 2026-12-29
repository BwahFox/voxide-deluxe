//! The one piece of `game/src/sign.rs` the shared shape code needs.
//!
//! `game/src/shape.rs` asks `crate::sign::face(slot)` which way a sign faces so
//! its box can stand on the block below or hang on the wall behind it, and
//! `crate::sign::WALL` for the facing bit that selects the wall form. The PS1
//! build keeps a per-slot facing table next to the text slots. Here
//! `crate::signs` reads and writes that facing with the save, so nothing is
//! lost, but the map editor only draws signs from above and draws them all as
//! standing signs facing +Z (facing 0).

/// The facing bit that marks a wall-mounted sign.
pub const WALL: u8 = 4;

/// Which way sign `slot` faces. The map editor draws every one standing.
#[inline]
pub fn face(_slot: u8) -> u8 {
    0
}
