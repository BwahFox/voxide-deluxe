//! The players a world remembers (game/src/guests.rs).
#![allow(dead_code)]

mod inventory {
    // Its real size does not matter here: a record is that much longer.
    pub const PLAYER_SLOTS_BYTES: usize = 200;
}

#[path = "../../../game/src/guests.rs"]
mod guests;
