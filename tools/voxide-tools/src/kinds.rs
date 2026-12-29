//! The block kinds `bstate.rs` and the tutorial builder name (see `main.rs`).

macro_rules! kinds {
    ($($name:ident = $id:expr),+ $(,)?) => {
        $(#[allow(missing_docs)] pub const $name: u8 = $id;)+
    };
}

kinds! {
    DIRT = 2, STONE = 3, WOOD = 4, LEAVES = 5, WATER = 7, COAL_ORE = 8, IRON_ORE = 9,
    CHEST = 15, PLANK = 16, STICK = 17, FURNACE = 18, BED = 20, WIRE = 21, TORCH = 22,
    PISTON = 23, BREAD = 29, LADDER = 33, COBBLE = 40, RAW_MEAT = 43, DOOR_C = 46,
    BUTTON = 47, FENCE = 62, CRAFT_TABLE = 93, RSTORCH = 102, LEVER = 103,
    PISTON_HEAD = 104, SIGN = 106, RAIL = 125, REPEATER = 126, FENCE_GATE = 127,
    STICKY = 128, PLATE_S = 129, PLATE_W = 130,
}
