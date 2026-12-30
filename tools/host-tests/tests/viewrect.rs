//! viewrect.rs: every point of a plane inside the view is inside its rectangle.

mod far {
    pub const MAX_BLOCKS: i32 = 16;
    pub type Cell = i8;
    pub type Long = i32;
}
#[path = "../../../game/src/viewrect.rs"]
mod viewrect;
use viewrect::*;
include!("viewrect_check/body.rs");
