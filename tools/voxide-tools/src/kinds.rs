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
    DIAMOND_ORE = 11, AIR = 0, SAND = 6, GLASS = 14, WOOL = 32,
    OBSIDIAN = 71, LUMISTONE = 74, TNT = 24, JUKEBOX = 105,
    IRON_INGOT = 19, BOW = 30, ARROW = 31, BUCKET = 34,
    FISHING_ROD = 39, SEEDS = 27, BONEMEAL = 38, GUNPOWDER = 45,
    BRICK = 50, BOAT = 123, MINECART = 124, FLOWER_R = 51,
    FLOWER_Y = 52, TALL_GRASS = 53, STAIRS_N = 63, STAIRS_E = 64, STAIRS_S = 65,
    STAIRS_W = 66, ORANGE_WOOL = 107, MAGENTA_WOOL = 108, LIGHT_BLUE_WOOL = 109,
    YELLOW_WOOL = 110, LIME_WOOL = 111, PINK_WOOL = 112, GRAY_WOOL = 113,
    LIGHT_GRAY_WOOL = 114, CYAN_WOOL = 115, PURPLE_WOOL = 116, BLUE_WOOL = 117,
    BROWN_WOOL = 118, CINDERSTONE = 72, FLINT_STEEL = 76,
    GREEN_WOOL = 119, RED_WOOL = 120, BLACK_WOOL = 121,
}
