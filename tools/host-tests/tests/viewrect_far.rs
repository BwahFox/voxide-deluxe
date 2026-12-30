//! The same as viewrect.rs, with the PC's longest view and its wider numbers.

mod far {
    pub const MAX_BLOCKS: i32 = 128;
    pub type Cell = i16;
    pub type Long = i64;
}
#[path = "../../../game/src/viewrect.rs"]
mod viewrect;
use viewrect::*;
include!("viewrect_check/body.rs");
