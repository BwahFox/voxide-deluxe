//! The game's duo.rs as the shared modules here see it: one player.

pub const ON: bool = false;

pub fn seat() -> usize {
    0
}

pub fn first_pass() -> bool {
    true
}

pub fn position(_seat: usize) -> (i32, i32, i32) {
    (0, 0, 0)
}

pub fn alive(_seat: usize) -> bool {
    true
}

pub fn nearest(_x: i32, _z: i32) -> usize {
    0
}

pub fn arrow_hits(_from: usize, _at: (i32, i32, i32), _v: (i32, i32), _damage: i32) -> bool {
    false
}
