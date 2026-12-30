//! Online play, for `game/src/online.rs`.

pub use voxide_host::net::{Input, Start, Step, CURSOR, LEFT, MOVED, RIGHT, SETTINGS};
pub use voxide_host::online::{
    ask, book, close, closing, keep_book, distance, has_world, input, is_server, keep, on, open, overlay, owner, print, said, seat, start,
    step, wanted, world_name, Book, Connect, Cursor,
};

pub fn name_bytes(name: &str) -> Option<[u8; 8]> {
    voxide_host::net::name_of(name)
}
