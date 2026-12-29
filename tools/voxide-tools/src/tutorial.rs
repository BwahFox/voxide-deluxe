//! The tutorial world (`assets/worlds/TUTORIAL.VXS`): THE BIG CONSOLE, written
//! as an ordinary VOXS v30 save. It is a file on the disc and is restored like
//! any other world, so there is no tutorial code to keep in step with the game.
//!
//! The first lessons are along the cable of a giant controller. The controller
//! is the middle of an open world: the console (redstone, inside, and a cart
//! ride on its disc), a memory card with fifteen chests, a round lake, and a
//! button better left alone. Four coloured blocks are hidden about it, for the
//! four holes in the controller's buttons.
//!
//! The cable runs toward +Z, the way a yaw of 0 looks. Ground is at y = 3 (the
//! flat generator's grass), so things stand at y = 4.

use crate::bstate;
use crate::edits::Edits;
use crate::kinds::*;

const VERSION: u16 = 30;
const BLOCK: i32 = 64;
const BLOCK_KINDS: usize = 128;
const OFF_INV: usize = 52;
const OFF_EXTRA: usize = OFF_INV + BLOCK_KINDS * 2;
const OFF_WORLD: usize = OFF_EXTRA + 40;
/// World block, tamed wolves, weather and equipment: see `save.rs`.
const OFF_WEATHER: usize = OFF_WORLD + 20 + crate::save::TAMED_CAP * 16;
const OFF_REGION: usize = OFF_WEATHER + 20 + 24;
const OFF_NAME: usize = OFF_REGION + 8;
const OFF_FLAGS: usize = OFF_NAME + 8;
const OFF_COUNTS: usize = OFF_FLAGS + 1;
const FLAG_FLAT: u8 = 2;
const FLAG_PEACEFUL: u8 = 4;

/// The player walks on this level.
const Y: i32 = 4;
/// The middle of the path, and its first and last columns.
const MID: i32 = 4;
const LEFT: i32 = 1;
const RIGHT: i32 = 7;
/// Facings (bstate.rs).
const NORTH: u8 = 0;
const SOUTH: u8 = 2;

struct World {
    edits: Box<Edits>,
    signs: Vec<(u8, [&'static str; 4])>,
    chests: Vec<(i32, i32, i32, Vec<(u8, u8)>)>,
    furnaces: Vec<(i32, i32)>,
    /// Kind (0 boat, 1 cart), column and level.
    rides: Vec<(u8, i32, i32, i32)>,
}

impl World {
    fn set(&mut self, x: i32, y: i32, z: i32, b: u8) {
        assert!(self.edits.record(0, x, y, z, b), "the edit store is full");
    }

    fn fill(&mut self, x: (i32, i32), y: (i32, i32), z: (i32, i32), b: u8) {
        for y in y.0..=y.1 {
            for z in z.0..=z.1 {
                for x in x.0..=x.1 {
                    self.set(x, y, z, b);
                }
            }
        }
    }

    /// The four walls of a box.
    fn walls(&mut self, x: (i32, i32), y: (i32, i32), z: (i32, i32), b: u8) {
        self.fill(x, y, (z.0, z.0), b);
        self.fill(x, y, (z.1, z.1), b);
        self.fill((x.0, x.0), y, z, b);
        self.fill((x.1, x.1), y, z, b);
    }

    /// Everything of `b` within `r` of a column, from `inner` out.
    fn ring(&mut self, x: i32, y: i32, z: i32, inner: i32, r: i32, b: u8) {
        for dz in -r..=r {
            for dx in -r..=r {
                let d = dx * dx + dz * dz;
                if d <= r * r + r && (inner == 0 || d > inner * inner + inner) {
                    self.set(x + dx, y, z + dz, b);
                }
            }
        }
    }

    fn chest(&mut self, x: i32, y: i32, z: i32, items: Vec<(u8, u8)>) {
        self.set(x, y, z, CHEST);
        self.chests.push((x, y, z, items));
    }

    /// Flat art, one letter a block; the first row is the farthest +Z.
    fn art(&mut self, x: i32, y: i32, z: i32, rows: &[&str], ink: u8) {
        for (i, row) in rows.iter().enumerate() {
            for (j, c) in row.bytes().enumerate() {
                if c == b'#' {
                    self.set(x + j as i32, y, z - i as i32, ink);
                }
            }
        }
    }

    /// A sign, facing whoever comes up the cable.
    fn sign(&mut self, x: i32, z: i32, text: [&'static str; 4]) {
        self.sign_at(x, Y, z, text);
    }

    fn sign_at(&mut self, x: i32, y: i32, z: i32, text: [&'static str; 4]) {
        for line in text {
            assert!(line.len() <= 16, "too long for a sign: {line}");
        }
        let slot = self.signs.len() as u8;
        assert!(slot < bstate::SIGN_STATES, "too many signs");
        self.set(x, y, z, bstate::sign(slot));
        self.signs.push((slot, text));
    }

    /// A wall across the path, `high` blocks tall.
    fn wall(&mut self, z: i32, high: i32, b: u8) {
        for x in LEFT..=RIGHT {
            for y in Y..Y + high {
                self.set(x, y, z, b);
            }
        }
    }

    /// A wall that can only be passed through its shut door, lit from the top.
    fn door_wall(&mut self, z: i32) {
        self.wall(z, 3, COBBLE);
        self.set(MID, Y, z, bstate::door(false, NORTH, false));
        self.set(MID, Y + 1, z, bstate::door(true, NORTH, false));
        self.lights(z, Y + 3);
    }

    fn lights(&mut self, z: i32, y: i32) {
        self.set(LEFT + 1, y, z, TORCH);
        self.set(RIGHT - 1, y, z, TORCH);
    }

    fn tree(&mut self, x: i32, z: i32) {
        for (dy, r) in [(2, 1), (3, 1), (4, 0)] {
            for dx in -1..=1i32 {
                for dz in -1..=1i32 {
                    if r == 1 || dx.abs() + dz.abs() <= 1 {
                        self.set(x + dx, Y + dy, z + dz, LEAVES);
                    }
                }
            }
        }
        for y in Y..Y + 4 {
            self.set(x, y, z, WOOD);
        }
    }
}

/// Where the cable meets the controller.
const LAST: i32 = 59;
/// How much farther along the redstone lessons are than when they stood on the
/// path: they are inside the console now.
const IN: i32 = 50;

fn build() -> World {
    let mut w = World {
        edits: Box::new(Edits::new()),
        signs: Vec::new(),
        chests: Vec::new(),
        furnaces: Vec::new(),
        rides: Vec::new(),
    };

    // The path, with an edge to it. A fence there cost two players 8 fps.
    for z in 0..=LAST {
        for x in MID - 1..=MID + 1 {
            w.set(x, Y - 1, z, if x == MID { GRAY_WOOL } else { BLACK_WOOL });
        }
        w.set(LEFT - 1, Y, z, GRAY_WOOL);
        w.set(RIGHT + 1, Y, z, GRAY_WOOL);
    }
    for x in LEFT..=RIGHT {
        w.set(x, Y, 0, GRAY_WOOL);
    }
    // The plug the cable starts from.
    w.fill((LEFT, RIGHT), (Y - 1, Y - 1), (0, 4), LIGHT_GRAY_WOOL);
    for x in [LEFT + 1, MID, RIGHT - 1] {
        w.set(x, Y - 1, 1, YELLOW_WOOL);
    }

    // Looking and walking.
    w.sign(MID, 6, ["WELCOME!", "LEFT STICK WALKS", "RIGHT ONE LOOKS", "L2 READS A SIGN"]);

    // Jumping.
    w.sign(MID + 2, 10, ["PRESS X TO JUMP", "OVER THE WALL", "", ""]);
    w.wall(12, 1, COBBLE);

    // Digging. The dirt is what the next stop is built with.
    w.sign(MID + 2, 16, ["HOLD R2 TO DIG", "THROUGH THE DIRT", "AND KEEP IT", ""]);
    w.wall(18, 3, DIRT);

    // Placing.
    w.sign(MID + 2, 21, ["L2 PLACES THE", "BLOCK YOU HOLD:", "BRIDGE THE WATER", ""]);
    for z in 23..=26 {
        for x in LEFT..=RIGHT {
            // One deep: a block aimed at the bottom lands level with the path.
            w.set(x, Y - 1, z, WATER);
        }
    }

    // Wood, crafting, tools: two trees give eight logs, three are enough.
    w.sign(MID + 2, 29, ["HOLD R2 ON TREES", "FOR 3 LOGS. THEN", "SQUARE: CRAFT", "LOGS TO PLANKS"]);
    w.tree(LEFT + 1, 32);
    w.tree(RIGHT - 1, 34);
    w.sign(MID - 2, 39, ["CRAFT A TABLE.", "L2 PUTS IT DOWN", "AND OPENS IT:", "STICKS, PICKAXE"]);
    w.sign(MID + 2, 42, ["HOLD THE PICKAXE", "L1 AND R1 SWITCH", "DIG THE STONE", "WITH R2"]);
    w.wall(44, 3, STONE);
    w.lights(44, Y + 3);

    // Containers and smelting.
    w.sign(MID + 2, 46, ["L2 OPENS CHEST", "AND FURNACE.", "SMELT THE ORE", "WITH THE COAL"]);
    w.chest(
        LEFT,
        Y,
        49,
        vec![(IRON_ORE, 3), (COAL_ORE, 4), (STICK, 4), (BREAD, 3), (TORCH, 8), (RAW_MEAT, 2)],
    );
    w.set(RIGHT, Y, 49, FURNACE);
    w.furnaces.push((RIGHT, 49));
    w.set(RIGHT, Y, 50, CRAFT_TABLE);

    // Food and sleep.
    w.sign(MID + 2, 52, ["HOLD FOOD AND L2", "TO EAT. AT NIGHT", "L2 ON A BED", "SKIPS TO MORNING"]);
    w.set(LEFT + 1, Y, 54, bstate::bed(false, NORTH));
    w.set(LEFT + 1, Y, 55, bstate::bed(true, NORTH));

    controller(&mut w);
    console(&mut w);
    memory_card(&mut w);
    lake(&mut w);
    do_not_press(&mut w);
    for (x, z) in [
        (-14, 12), (-9, 27), (-20, 38), (-12, 50), (16, 9), (22, 24), (14, 37), (25, 48), (40, 52), (-36, 50),
        (-32, 96), (-34, 107), (-36, 130), (-26, 146), (33, 106), (36, 128), (32, 145), (70, 74), (68, 100), (-30, 164), (38, 166), (-28, 180), (36, 184), (-16, 146),
    ] {
        w.tree(x, z);
        w.set(x + 2, Y, z - 1, FLOWER_R);
        w.set(x - 2, Y, z + 2, FLOWER_Y);
        w.set(x + 3, Y, z + 2, TALL_GRASS);
    }
    w
}

/// The controller, held from the far side: that is the way its buttons face.
fn controller(w: &mut World) {
    let body = LIGHT_GRAY_WOOL;
    // The body, the two grips, and the shoulder buttons on the near edge.
    w.fill((-21, 29), (Y, Y), (62, 86), body);
    w.fill((-23, -22), (Y, Y), (64, 84), body);
    w.fill((30, 31), (Y, Y), (64, 84), body);
    for (x0, x1) in [(-22, -11), (19, 30)] {
        w.fill((x0, x1), (Y, Y), (87, 97), body);
        w.fill((x0 + 1, x1 - 1), (Y, Y), (98, 99), body);
        w.fill((x0 + 3, x1 - 3), (Y, Y), (100, 100), body);
        w.fill((x0 + 2, x1 - 2), (Y, Y), (61, 61), GRAY_WOOL);
    }
    // Up from the cable, and down again toward the console and the two sides.
    for x in MID - 1..=MID + 1 {
        w.set(x, Y, 61, STAIRS_N);
        w.set(x, Y, 87, STAIRS_S);
        w.fill((x, x), (Y - 1, Y - 1), (60, 61), BLACK_WOOL);
    }
    for z in 73..=75 {
        w.set(-24, Y, z, STAIRS_E);
        w.set(32, Y, z, STAIRS_W);
    }
    // The four buttons: a dark pad each, with its shape and a hole in it.
    let shapes: [(i32, i32, u8, [&str; 7]); 4] = [
        (-9, 66, GREEN_WOOL, ["#######", "#.....#", ".#...#.", ".#...#.", "..#.#..", "..#.#..", "...#..."]),
        (-9, 82, LIGHT_BLUE_WOOL, ["#.....#", ".#...#.", "..#.#..", "...#...", "..#.#..", ".#...#.", "#.....#"]),
        (-1, 74, PINK_WOOL, [".......", ".#####.", ".#...#.", ".#...#.", ".#...#.", ".#####.", "......."]),
        (-17, 74, RED_WOOL, ["..###..", ".#...#.", "#.....#", "#.....#", "#.....#", ".#...#.", "..###.."]),
    ];
    for (x, z, ink, rows) in shapes {
        w.ring(x, Y, z, 0, 4, BLACK_WOOL);
        w.art(x - 3, Y, z + 3, &rows, ink);
        w.set(x, Y, z, AIR);
    }
    // The direction pad, raised.
    w.fill((16, 24), (Y + 1, Y + 1), (73, 75), BLACK_WOOL);
    w.fill((19, 21), (Y + 1, Y + 1), (70, 78), BLACK_WOOL);
    w.set(20, Y + 1, 74, GRAY_WOOL);
    // SELECT and START, and the light that says it is on.
    w.fill((8, 11), (Y, Y), (80, 80), GRAY_WOOL);
    w.fill((8, 11), (Y, Y), (68, 68), GRAY_WOOL);
    w.set(MID + 4, Y, 74, LUMISTONE);
    w.sign_at(MID + 2, Y + 1, 63, ["NOW EXPLORE!", "4 COLOURS ARE", "HIDDEN. FILL THE", "HOLES IN X O ETC"]);
    // Ways out: the console ahead, the lake and the memory card to the sides.
    w.fill((MID - 1, MID + 1), (Y - 1, Y - 1), (88, 103), GREEN_WOOL);
    w.fill((-32, -24), (Y - 1, Y - 1), (73, 75), RED_WOOL);
    w.fill((32, 44), (Y - 1, Y - 1), (73, 75), PINK_WOOL);
    w.fill((51, 53), (Y - 1, Y - 1), (86, 104), LIGHT_BLUE_WOOL);
    for (x, z) in [(MID - 3, 90), (MID + 3, 90), (MID - 3, 97), (MID + 3, 97), (-27, 71), (-27, 77), (37, 71), (37, 77), (49, 95), (55, 95)] {
        w.set(x, Y, z, FENCE);
        w.set(x, Y + 1, z, TORCH);
    }
}

/// The console's box: 45 wide, 33 deep and 8 high, as near as whole blocks
/// come to the real 270 by 188 by 45 mm.
const TOP: i32 = 11;
const CX: (i32, i32) = (-18, 26);
const CZ: (i32, i32) = (104, 136);
/// The middle of the disc.
const DISC_Z: i32 = 119;

/// The console: the redstone lessons are its board, and its lid is up.
fn console(w: &mut World) {
    let ((x0, x1), (z0, z1)) = (CX, CZ);
    w.walls((x0, x1), (Y, TOP - 1), (z0, z1), LIGHT_GRAY_WOOL);
    w.fill((x0, x1), (TOP, TOP), (z0, z1), LIGHT_GRAY_WOOL);
    // The seam between the two halves of the case.
    w.walls((x0, x1), (Y, Y), (z0, z1), GRAY_WOOL);
    w.fill((x0 + 1, x1 - 1), (Y - 1, Y - 1), (z0 + 1, z1 - 1), GREEN_WOOL);
    // The front: two ports, the card slot over each, and the way in between.
    for x in [-14, 14] {
        w.fill((x, x + 8), (Y + 1, Y + 6), (z0, z0), GRAY_WOOL);
        w.fill((x + 1, x + 7), (Y + 1, Y + 2), (z0, z0), BLACK_WOOL);
        w.fill((x + 1, x + 7), (Y + 5, Y + 5), (z0, z0), BLACK_WOOL);
        for pin in [x + 2, x + 4, x + 6] {
            w.set(pin, Y + 1, z0, YELLOW_WOOL);
        }
    }
    // The vents down the sides.
    for z in (z0 + 14..z1 - 2).step_by(2) {
        w.fill((x0, x0), (Y + 2, Y + 5), (z, z), GRAY_WOOL);
        w.fill((x1, x1), (Y + 2, Y + 5), (z, z), GRAY_WOOL);
    }
    // The board: a glass corridor through the middle, chips either side.
    let end = 128;
    for x in [LEFT - 1, RIGHT + 1] {
        w.fill((x, x), (Y, Y), (z0 + 1, end), LIGHT_GRAY_WOOL);
        w.fill((x, x), (Y + 1, Y + 2), (z0 + 1, end), GLASS);
        w.fill((x, x), (Y + 3, Y + 3), (z0 + 1, end), LIGHT_GRAY_WOOL);
    }
    w.fill((LEFT, RIGHT), (Y + 3, Y + 3), (z0 + 1, end), LIGHT_GRAY_WOOL);
    for z in [107, 113, 118, 124] {
        w.set(MID, Y + 3, z, LUMISTONE);
    }
    // The biggest is the processor.
    for (x, z, dx, dz) in [(-12, 107, 6, 4), (-13, 116, 8, 8), (13, 107, 7, 6), (14, 118, 7, 5)] {
        w.fill((x, x + dx), (Y, Y), (z, z + dz), BLACK_WOOL);
        w.set(x + 1, Y, z + dz - 1, WOOL);
        for i in (0..=dz).step_by(2) {
            w.set(x - 1, Y - 1, z + i, YELLOW_WOOL);
            w.set(x + dx + 1, Y - 1, z + i, YELLOW_WOOL);
        }
    }
    w.fill((-11, -7), (Y + 1, Y + 1), (118, 122), LIGHT_GRAY_WOOL);
    w.set(-9, Y + 1, 120, LUMISTONE);
    for (x, z, b) in [(-11, 128, CYAN_WOOL), (-8, 128, CYAN_WOOL), (-5, 128, ORANGE_WOOL), (14, 127, ORANGE_WOOL), (17, 127, ORANGE_WOOL), (20, 127, CYAN_WOOL)] {
        w.fill((x, x), (Y, Y + 2), (z, z), b);
        w.set(x, Y + 3, z, GRAY_WOOL);
    }
    for (x, z) in [(-9, 109), (-4, 114), (-9, 125), (17, 110), (18, 121), (4, 132), (-8, 132), (22, 132)] {
        w.set(x, TOP - 1, z, LUMISTONE);
    }

    // The front door, for a button.
    w.sign(MID + 2, 102, ["L2 ON THE BUTTON", "OPENS THE DOOR", "FOR A SECOND.", "BE QUICK!"]);
    w.fill((MID - 1, MID + 1), (Y, Y + 2), (z0, z0), COBBLE);
    w.set(MID, Y, z0, bstate::door(false, NORTH, false));
    w.set(MID, Y + 1, z0, bstate::door(true, NORTH, false));
    w.set(MID + 1, Y + 1, z0 - 1, bstate::button(SOUTH));
    // From inside, a plate opens it.
    w.set(MID, Y, z0 + 1, bstate::make(PLATE_S, 0));

    // Pressure plates, one each side of the door.
    w.door_wall(60 + IN);
    w.set(MID, Y, 59 + IN, bstate::make(PLATE_S, 0));
    w.set(MID, Y, 61 + IN, bstate::make(PLATE_S, 0));

    // Two sticky pistons in the wall hold the way shut while the lever is on.
    let z = 66 + IN;
    w.sign(MID - 2, z - 3, ["FLIP THE LEVER", "WITH L2: STICKY", "PISTONS PULL THE", "STONES ASIDE"]);
    w.wall(z, 3, COBBLE);
    let west = 1; // bstate.rs: a piston's direction, -X
    for y in [Y, Y + 1] {
        w.set(MID, y, z, STONE);
        w.set(MID + 1, y, z, bstate::piston_head(west));
        w.set(MID + 2, y, z, bstate::piston(STICKY, west, true));
    }
    // The lever powers the block it is on, that one the piston beside it and
    // the dust under it, and the dust the lower piston.
    w.set(MID + 3, Y + 1, z - 1, bstate::lever(1 + SOUTH, true));
    w.set(MID + 3, Y, z, WIRE);

    // A line of dust with two slow repeaters.
    let z = 70 + IN;
    w.sign(MID + 2, z - 2, ["DUST CARRIES THE", "POWER. REPEATERS", "SLOW IT DOWN: L2", "SETS HOW MUCH"]);
    w.set(MID, Y, z, bstate::lever(0, false));
    w.set(MID, Y, z + 1, WIRE);
    w.set(MID, Y, z + 2, bstate::repeater(NORTH, 4));
    w.set(MID, Y, z + 3, WIRE);
    w.set(MID, Y, z + 4, bstate::repeater(NORTH, 4));
    w.set(MID, Y, z + 5, WIRE);
    w.door_wall(z + 6);
    w.fill((LEFT, RIGHT), (Y, Y + 3), (end, end), LIGHT_GRAY_WOOL);
    w.fill((MID - 1, MID + 1), (Y, Y + 2), (end, end), AIR);

    // The back room: stairs to the roof, and a way round to the chips.
    w.fill((16, 18), (TOP, TOP), (131, 133), AIR);
    for i in 0..8 {
        w.fill((12 + i, 12 + i), (Y + i, Y + i), (131, 133), STAIRS_E);
        if i > 0 {
            w.fill((12 + i, 12 + i), (Y, Y + i - 1), (131, 133), STONE);
        }
    }
    w.chest(-16, Y, 106, vec![(GREEN_WOOL, 1), (WIRE, 32), (REPEATER, 6), (LEVER, 4), (STICKY, 4)]);

    // Out of the back by the AV cable: yellow, white and red.
    w.fill((MID - 1, MID + 1), (Y, Y + 2), (z1, z1), AIR);
    for (x, b) in [(MID - 1, YELLOW_WOOL), (MID, WOOL), (MID + 1, RED_WOOL)] {
        w.fill((x, x), (Y - 1, Y - 1), (z1, TV_Z), b);
    }
    roof(w);
    television(w);
    couch(w);
    disc_cases(w);
}

/// The top: POWER and RESET, OPEN, the disc with a cart that goes round it,
/// and the lid standing up behind.
fn roof(w: &mut World) {
    let ((x0, x1), (z0, z1)) = (CX, CZ);
    let (x, z, y) = (MID, DISC_Z, TOP);
    w.ring(x, y, z, 12, 13, GRAY_WOOL);
    let bands = [LIGHT_BLUE_WOOL, CYAN_WOOL, PURPLE_WOOL, MAGENTA_WOOL, PINK_WOOL, WOOL];
    for (i, b) in bands.into_iter().enumerate() {
        let r = 12 - 2 * i as i32;
        w.ring(x, y, z, r - 2, r, b);
    }
    w.set(x, y, z, BLACK_WOOL);
    w.set(x, y + 1, z, JUKEBOX);
    // A square of rails: the corners join all four ways.
    let r = 8;
    for i in -r + 1..r {
        w.set(x + i, y + 1, z - r, bstate::rail(2));
        w.set(x + i, y + 1, z + r, bstate::rail(2));
        w.set(x - r, y + 1, z + i, bstate::rail(1));
        w.set(x + r, y + 1, z + i, bstate::rail(1));
    }
    for (dx, dz) in [(-r, -r), (-r, r), (r, -r), (r, r)] {
        w.set(x + dx, y + 1, z + dz, bstate::rail(0));
    }
    w.rides.push((1, x + r, y + 1, z));

    // POWER with its light, RESET over it, and OPEN on the other side.
    for bx in [-13, 21] {
        w.ring(bx, y, 109, 3, 4, GRAY_WOOL);
        w.ring(bx, y + 1, 109, 0, 3, LIGHT_GRAY_WOOL);
    }
    w.set(-13, y + 1, 109, LIME_WOOL);
    w.ring(-13, y, 117, 1, 2, GRAY_WOOL);
    w.ring(-13, y + 1, 117, 0, 1, LIGHT_GRAY_WOOL);
    w.art(19, y + 1, 111, &[".....", "..#..", ".###.", "#####", "....."], GRAY_WOOL);
    // The grooves toward the back corners.
    for gz in (121..133).step_by(2) {
        w.fill((x0 + 2, -11), (y, y), (gz, gz), GRAY_WOOL);
        if gz < 130 {
            w.fill((19, x1 - 2), (y, y), (gz, gz), GRAY_WOOL);
        }
    }

    // The lid: dark inside, with the four shapes on its back.
    let (ly, lz, lr) = (y + 14, z1 - 2, 13);
    for dy in -lr..=lr {
        for dx in -lr..=lr {
            let d = dx * dx + dy * dy;
            if d <= lr * lr + lr {
                w.set(x + dx, ly + dy, lz, if d > 11 * 11 + 11 { LIGHT_GRAY_WOOL } else { GRAY_WOOL });
                w.set(x + dx, ly + dy, lz + 1, LIGHT_GRAY_WOOL);
            }
        }
    }
    for (dx, dy) in [(0, 0), (-3, 0), (3, 0), (0, 3), (0, -3)] {
        w.fill((x + dx - 1, x + dx + 1), (ly + dy, ly + dy), (lz, lz), BLACK_WOOL);
    }
    let shapes: [(i32, i32, u8, [&str; 5]); 4] = [
        (0, 6, GREEN_WOOL, ["..#..", ".#.#.", ".#.#.", "#...#", "#####"]),
        (0, -6, LIGHT_BLUE_WOOL, ["#...#", ".#.#.", "..#..", ".#.#.", "#...#"]),
        (6, 0, PINK_WOOL, ["#####", "#...#", "#...#", "#...#", "#####"]),
        (-6, 0, RED_WOOL, [".###.", "#...#", "#...#", "#...#", ".###."]),
    ];
    for (dx, dy, ink, rows) in shapes {
        for (i, row) in rows.iter().enumerate() {
            for (j, c) in row.bytes().enumerate() {
                if c == b'#' {
                    w.set(x + dx + j as i32 - 2, ly + dy + 2 - i as i32, lz + 1, ink);
                }
            }
        }
    }

    // Glass round the edge, open where the disc cases come up to it.
    w.walls((x0, x1), (y + 1, y + 1), (z0, z1), GLASS);
    w.fill((x0, x0), (y + 1, y + 1), (117, 120), AIR);
    w.sign_at(22, y + 1, 134, ["TAKE THE DISC", "FOR A SPIN! L2", "GETS IN, STICK", "UP, O GETS OUT"]);
}

const TV_Z: i32 = 156;

/// The television on the other end of the cable. Two are playing on it; the
/// door under the screen goes into the game they play.
fn television(w: &mut World) {
    let (x0, x1, z0, z1, top) = (-14, 24, TV_Z, 172, 22);
    w.walls((x0, x1), (Y, top), (z0, z1), BLACK_WOOL);
    // The screen, seat one over seat two: small enough to be seen whole at the
    // draw distance.
    let (l, r) = (-9, 14);
    w.fill((l - 1, r + 1), (Y + 3, 21), (z0, z0), GRAY_WOOL);
    w.fill((l, r), (15, 20), (z0, z0), LIGHT_BLUE_WOOL);
    w.fill((l, r), (14, 14), (z0, z0), BLACK_WOOL);
    w.fill((l, r), (8, 13), (z0, z0), RED_WOOL);
    // Seat one: hills under a sun, a tree, and seat two's player.
    const HILLS: &[u8; 24] = b"112221110000001122221110";
    for (i, h) in HILLS.iter().enumerate() {
        w.fill((l + i as i32, l + i as i32), (15, 15 + i32::from(h - b'0')), (z0, z0), GREEN_WOOL);
    }
    // The bright parts light the rest of the picture.
    w.fill((11, 12), (19, 20), (z0, z0), LUMISTONE);
    w.fill((-1, 2), (20, 20), (z0, z0), WOOL);
    w.set(-6, 18, z0, BROWN_WOOL);
    w.fill((-7, -5), (19, 20), (z0, z0), LIME_WOOL);
    w.set(4, 18, z0, PINK_WOOL);
    w.set(4, 17, z0, CYAN_WOOL);
    w.set(4, 16, z0, BLUE_WOOL);
    // Seat two: the Inferno, and the portal it came by.
    w.fill((l, r), (8, 8), (z0, z0), ORANGE_WOOL);
    for x in [-7, 0, 13] {
        w.set(x, 8, z0, LUMISTONE);
        w.set(x + 1, 13, z0, LUMISTONE);
    }
    w.fill((6, 10), (9, 13), (z0, z0), BLACK_WOOL);
    w.fill((7, 9), (10, 12), (z0, z0), PURPLE_WOOL);
    w.fill((-4, -3), (9, 10), (z0, z0), GRAY_WOOL);
    // The panel: two knobs and the speaker.
    for y in [15, 19] {
        w.fill((18, 20), (y, y + 1), (z0, z0), GRAY_WOOL);
        w.set(19, y + 1, z0, WOOL);
    }
    for y in [7, 9, 11] {
        w.fill((18, 22), (y, y), (z0, z0), GRAY_WOOL);
    }
    w.set(20, 5, z0, LUMISTONE);
    // The aerial.
    for i in 0..6 {
        w.set(MID - 1 - i, top + 1 + i, z0, LIGHT_GRAY_WOOL);
        w.set(MID + 1 + i, top + 1 + i, z0, LIGHT_GRAY_WOOL);
    }

    // Inside: the Overworld to the right, the Inferno to the left.
    // It has no roof, which cannot be seen from the ground: the daylight in
    // here is the real one.
    w.walls((x0 + 1, x1 - 1), (Y, top), (z0 + 1, z1 - 1), LIGHT_BLUE_WOOL);
    for (x, y) in [(4, 13), (15, 17), (8, 19)] {
        w.fill((x, x + 5), (y, y), (z1 - 1, z1 - 1), WOOL);
        w.fill((x + 1, x + 3), (y + 1, y + 1), (z1 - 1, z1 - 1), WOOL);
    }
    let split = 0;
    for z in [z0 + 1, z1 - 1] {
        w.fill((x0 + 1, split), (Y, top), (z, z), RED_WOOL);
    }
    w.fill((x0 + 1, x0 + 1), (Y, top), (z0 + 1, z1 - 1), RED_WOOL);
    w.fill((x0 + 2, split), (Y - 1, Y - 1), (z0 + 2, z1 - 2), CINDERSTONE);
    // Pillars with a light in each.
    for (x, z, h) in [(-11, 160, 6), (-4, 161, 4), (-3, 168, 7)] {
        w.fill((x, x + 1), (Y, Y + h), (z, z + 1), CINDERSTONE);
        w.fill((x, x + 1), (Y + 2, Y + 2), (z, z + 1), LUMISTONE);
    }
    // For the night.
    for z in [160, 164, 168] {
        w.set(x0 + 1, Y + 2, z, LUMISTONE);
        w.set(x1 - 1, Y + 2, z, LUMISTONE);
    }
    for x in [-10, -4, 12, 20] {
        w.set(x, Y + 2, z0 + 1, LUMISTONE);
        w.set(x, Y + 2, z1 - 1, LUMISTONE);
    }
    // And underfoot: stepping stones to the house and to the portal.
    for (x, z) in [(MID, 160), (8, 161), (12, 162), (17, 162), (20, 160), (4, 165), (12, 167), (-1, 160), (-8, 163), (-11, 164), (-5, 165)] {
        w.set(x, Y - 1, z, LUMISTONE);
    }
    // A portal frame, and in the chest what lights it.
    w.fill((-11, -8), (Y - 1, Y + 3), (168, 168), OBSIDIAN);
    w.fill((-10, -9), (Y, Y + 2), (168, 168), AIR);
    w.chest(-6, Y, 168, vec![(FLINT_STEEL, 1), (OBSIDIAN, 10), (BREAD, 4)]);
    // A house, a pond and trees.
    let (hx, hz) = ((14, 21), (164, 170));
    w.walls(hx, (Y, Y + 2), hz, PLANK);
    for x in [hx.0, hx.1] {
        for z in [hz.0, hz.1] {
            w.fill((x, x), (Y, Y + 2), (z, z), WOOD);
        }
    }
    w.fill((hx.0 + 1, hx.1 - 1), (Y - 1, Y - 1), (hz.0 + 1, hz.1 - 1), PLANK);
    for i in 0..3 {
        w.fill((hx.0 - 1, hx.1 + 1), (Y + 3 + i, Y + 3 + i), (hz.0 + i - 1, (hz.1 - i + 1).min(z1 - 2)), BRICK);
    }
    w.set(17, Y, hz.0, bstate::door(false, NORTH, false));
    w.set(17, Y + 1, hz.0, bstate::door(true, NORTH, false));
    for (x, z) in [(15, hz.0), (19, hz.0), (hx.0, 167), (hx.1, 167)] {
        w.set(x, Y + 1, z, GLASS);
    }
    for (x, b) in [(19, false), (20, false)] {
        w.set(x, Y, 168, bstate::bed(b, NORTH));
        w.set(x, Y, 169, bstate::bed(true, NORTH));
    }
    w.set(15, Y, 169, CRAFT_TABLE);
    w.set(15, Y + 1, 169, TORCH);
    w.chest(16, Y, 169, vec![(BREAD, 6), (WOOD, 16), (SEEDS, 6), (IRON_INGOT, 5)]);
    w.fill((7, 10), (Y - 1, Y - 1), (164, 169), WATER);
    w.tree(8, 160);
    for (x, z, b) in [(11, 160, FLOWER_R), (15, 162, FLOWER_Y), (20, 162, TALL_GRASS), (6, 165, FLOWER_Y), (12, 169, FLOWER_R), (12, 165, TALL_GRASS)] {
        w.set(x, Y, z, b);
    }

    // The way in, under the picture.
    w.fill((MID - 1, MID + 1), (Y, Y + 2), (z0, z0 + 1), AIR);
}

/// A couch to watch it from: high enough to see the whole picture at once, with
/// the cable, and the way through, under it.
fn couch(w: &mut World) {
    let (x0, x1, z0, z1) = (-7, 15, 142, 148);
    w.fill((x0, x1), (Y, Y + 4), (z0, z1), BROWN_WOOL);
    w.fill((x0, x1), (Y + 5, Y + 8), (z0, z0 + 1), BROWN_WOOL);
    for x in [x0, x1 - 1] {
        w.fill((x, x + 1), (Y + 5, Y + 6), (z0 + 2, z1), BROWN_WOOL);
    }
    // Two cushions, one a player.
    w.fill((x0 + 2, MID - 1), (Y + 5, Y + 5), (z0 + 2, z1 - 1), RED_WOOL);
    w.fill((MID + 1, x1 - 2), (Y + 5, Y + 5), (z0 + 2, z1 - 1), LIGHT_BLUE_WOOL);
    w.fill((MID, MID), (Y + 5, Y + 5), (z0 + 2, z1 - 1), BROWN_WOOL);
    w.fill((MID - 1, MID + 1), (Y, Y + 2), (z0, z1), AIR);
    // Stairs up the side, through the arm.
    for i in 0..6 {
        let x = x1 + 6 - i;
        w.fill((x, x), (Y + i, Y + i), (145, 146), STAIRS_W);
        if i > 0 {
            w.fill((x, x), (Y, Y + i - 1), (145, 146), PLANK);
        }
    }
    w.fill((x1 - 1, x1), (Y + 6, Y + 6), (145, 146), AIR);
    w.fill((x1 - 1, x1), (Y + 5, Y + 5), (145, 146), BROWN_WOOL);
}

/// Stacks of disc cases, each one higher than the last: the hard way up.
fn disc_cases(w: &mut World) {
    let ink = [ORANGE_WOOL, WOOL, LIME_WOOL, MAGENTA_WOOL, YELLOW_WOOL, CYAN_WOOL, RED_WOOL, PURPLE_WOOL];
    let at = [(-43, 102), (-43, 107), (-43, 112), (-43, 117), (-38, 117), (-33, 117), (-28, 117), (-23, 117)];
    for (i, (x, z)) in at.into_iter().enumerate() {
        for level in 0..=i {
            // A black spine down one side, as the cases have.
            let y = Y + level as i32;
            w.fill((x, x + 3), (y, y), (z, z + 3), ink[(i + level * 3) % ink.len()]);
            w.fill((x, x), (y, y), (z, z + 3), BLACK_WOOL);
        }
    }
}

/// The memory card: fifteen blocks, so fifteen chests.
fn memory_card(w: &mut World) {
    let (x0, x1, z0, z1) = (45, 61, 62, 85);
    w.walls((x0, x1), (Y, Y + 5), (z0, z1), GRAY_WOOL);
    w.fill((x0, x1), (Y + 6, Y + 6), (z0, z1), GRAY_WOOL);
    w.fill((x0 + 1, x1 - 1), (Y - 1, Y - 1), (z0 + 1, z1 - 1), BLACK_WOOL);
    // The label, on the roof and over the door.
    w.fill((x0 + 3, x1 - 3), (Y + 6, Y + 6), (z0 + 6, z1 - 4), WOOL);
    w.fill((x0 + 3, x1 - 3), (Y + 6, Y + 6), (z0 + 8, z0 + 9), BLUE_WOOL);
    w.fill((x0, x0), (Y + 3, Y + 4), (69, 79), WOOL);
    w.fill((x0, x0), (Y + 3, Y + 3), (69, 79), BLUE_WOOL);
    // Contacts on the near edge.
    for x in (x0 + 2..x1 - 1).step_by(2) {
        w.fill((x, x), (Y, Y + 1), (z0, z0), YELLOW_WOOL);
    }
    // Open to the hub, and to the button.
    w.fill((x0, x0), (Y, Y + 2), (73, 75), AIR);
    w.fill((51, 53), (Y, Y + 2), (z1, z1), AIR);
    w.sign(x0 + 2, 77, ["15 BLOCKS FREE!", "ONE CHEST EACH.", "ONE HAS A COLOUR", ""]);
    let ink = [RED_WOOL, ORANGE_WOOL, YELLOW_WOOL, LIME_WOOL, CYAN_WOOL];
    let mut loot = vec![
        vec![(BREAD, 5)],
        vec![(PLANK, 32)],
        vec![(TORCH, 16)],
        vec![(COBBLE, 32)],
        vec![(IRON_INGOT, 6), (STICK, 4)],
        vec![(BOW, 1), (ARROW, 32)],
        vec![(GLASS, 16)],
        vec![(PINK_WOOL, 1), (WOOL, 8)],
        vec![(FISHING_ROD, 1)],
        vec![(SEEDS, 8), (BONEMEAL, 8)],
        vec![(BOAT, 1), (BUCKET, 1)],
        vec![(RAIL, 32), (MINECART, 1)],
        vec![(JUKEBOX, 1)],
        vec![(BRICK, 32)],
        vec![(DIAMOND_ORE, 3)],
    ]
    .into_iter();
    for row in 0..3 {
        for col in 0..5 {
            let (x, z) = (x0 + 4 + row * 4, 65 + col * 4 + i32::from(col > 2));
            w.fill((x, x + 1), (Y, Y), (z, z + 1), ink[col as usize]);
            w.chest(x, Y + 1, z, loot.next().expect("fifteen"));
        }
    }
    for z in [67, 74, 81] {
        w.set(53, Y + 6, z, LUMISTONE);
    }
}

/// A lake the shape of the round button, with an island in it.
fn lake(w: &mut World) {
    let (x, z) = (-48, 74);
    w.ring(x, Y - 1, z, 16, 17, RED_WOOL);
    w.ring(x, Y - 1, z, 5, 16, WATER);
    w.ring(x, Y - 2, z, 5, 16, SAND);
    w.ring(x, Y - 1, z, 4, 5, SAND);
    w.tree(x, z + 2);
    w.chest(x, Y, z - 2, vec![(RED_WOOL, 1), (BREAD, 2), (FISHING_ROD, 1)]);
    for (dx, dz) in [(3, 0), (-3, 1), (2, -3), (-2, 3)] {
        w.set(x + dx, Y, z + dz, if dx > 0 { FLOWER_R } else { FLOWER_Y });
    }
    // A jetty, and the boat beside it.
    w.fill((x + 12, x + 17), (Y - 1, Y - 1), (z - 1, z + 1), PLANK);
    w.rides.push((0, x + 11, Y - 1, z));
}

/// TNT on a tall pillar, a dish that a blast cannot hurt, and a shelter to
/// set it off from.
fn do_not_press(w: &mut World) {
    let (x, z) = (52, 124);
    w.ring(x, Y - 1, z, 0, 9, OBSIDIAN);
    w.fill((x, x), (Y, Y + 7), (z, z), OBSIDIAN);
    w.fill((x - 1, x + 1), (Y + 8, Y + 8), (z - 1, z + 1), OBSIDIAN);
    w.fill((x - 1, x + 1), (Y + 9, Y + 9), (z - 1, z + 1), TNT);
    // The dust climbs to it from the shelter, one step a block.
    for i in 0..9 {
        let sz = z - 10 + i;
        w.set(x, Y + i, sz, OBSIDIAN);
        w.set(x, Y + i + 1, sz, WIRE);
    }
    w.set(x, Y, z - 11, OBSIDIAN);
    w.set(x, Y + 1, z - 11, WIRE);
    // The shelter: the button is on its far wall, which the dust comes to.
    let near = z - 17;
    w.walls((x - 3, x + 3), (Y, Y + 2), (near, z - 12), OBSIDIAN);
    // A glass roof, to see it by: the blast does not reach this far.
    w.fill((x - 3, x + 3), (Y + 3, Y + 3), (near, z - 12), GLASS);
    w.fill((x - 1, x + 1), (Y, Y + 1), (near, near), AIR);
    w.fill((x - 2, x - 1), (Y + 1, Y + 1), (z - 12, z - 12), GLASS);
    w.fill((x + 1, x + 2), (Y + 1, Y + 1), (z - 12, z - 12), GLASS);
    w.set(x, Y + 1, z - 13, bstate::button(SOUTH));
    w.set(x + 2, Y + 2, z - 13, TORCH);
    w.sign(x + 2, near - 2, ["DO NOT PRESS", "THE BUTTON", "", ""]);
    w.chest(x - 2, Y, z - 15, vec![(LIGHT_BLUE_WOOL, 1), (TNT, 4), (GUNPOWDER, 5)]);
}

fn put_u16(b: &mut [u8], o: usize, v: u16) {
    b[o..o + 2].copy_from_slice(&v.to_le_bytes());
}

fn put_i32(b: &mut [u8], o: usize, v: i32) {
    b[o..o + 4].copy_from_slice(&v.to_le_bytes());
}

/// The whole save, ready for the game to load.
pub fn payload() -> Vec<u8> {
    let mut w = build();
    let mut b = vec![0u8; OFF_COUNTS + 4];
    b[..4].copy_from_slice(b"VOXS");
    put_u16(&mut b, 4, VERSION);
    put_i32(&mut b, 8, MID * BLOCK + BLOCK / 2);
    put_i32(&mut b, 12, Y * BLOCK);
    put_i32(&mut b, 16, 2 * BLOCK + BLOCK / 2);
    put_i32(&mut b, 24, 20);
    // Hungry enough that the bread can be eaten when its sign comes up.
    put_i32(&mut b, 28, 14);
    put_i32(&mut b, OFF_WORLD + 4, MID);
    put_i32(&mut b, OFF_WORLD + 8, 2);
    // Clear for the first hour.
    put_i32(&mut b, OFF_WEATHER + 12, 60 * 60 * 60);
    b[OFF_NAME..OFF_NAME + 8].copy_from_slice(b"TUTORIAL");
    b[OFF_FLAGS] = FLAG_FLAT | FLAG_PEACEFUL;
    b[OFF_COUNTS] = w.chests.len() as u8;
    b[OFF_COUNTS + 1] = w.furnaces.len() as u8;

    let place = |b: &mut Vec<u8>, x: i32, y: i32, z: i32, tail: u8| {
        for v in [x, y, z] {
            b.extend((v as i16).to_le_bytes());
        }
        b.extend([0, tail]);
    };
    for (x, y, z, items) in &w.chests {
        place(&mut b, *x, *y, *z, 0);
        let mut slots = [0u8; 27 * 4];
        for (i, &(item, n)) in items.iter().enumerate() {
            slots[i * 4] = item;
            slots[i * 4 + 1] = n;
            // Things that wear out load as nothing without the uses they have left.
            let uses: u16 = match item {
                BOW => 384,
                FISHING_ROD | FLINT_STEEL => 64,
                _ => 0,
            };
            slots[i * 4 + 2..i * 4 + 4].copy_from_slice(&uses.to_le_bytes());
        }
        b.extend(slots);
    }
    for &(x, z) in &w.furnaces {
        place(&mut b, x, Y, z, COAL_ORE);
        b.extend([0u8; 10]);
    }

    w.edits.compact_for_card();
    put_u16(&mut b, OFF_COUNTS + 2, w.edits.len() as u16);
    let mut packed = vec![0u8; 64 * 1024];
    let n = w.edits.write_packed(&mut packed);
    b.extend(&packed[..n]);

    b.push(w.signs.len() as u8);
    for (slot, lines) in &w.signs {
        let mut text = String::new();
        for line in lines {
            text.push_str(&format!("{line:<16}"));
        }
        let text = text.trim_end();
        b.extend([slot | SOUTH << 4, text.len() as u8]);
        b.extend(text.bytes());
    }
    b.push(w.rides.len() as u8);
    for &(kind, x, y, z) in &w.rides {
        b.extend([0, kind, 0, 0]);
        for v in [x * BLOCK + BLOCK / 2, y * BLOCK, z * BLOCK + BLOCK / 2] {
            b.extend(v.to_le_bytes());
        }
    }
    b
}

#[cfg(test)]
mod tests {
    #[test]
    fn the_committed_world_is_what_the_builder_makes() {
        let made = super::payload();
        crate::save::validate_payload(&made).expect("a readable save");
        let kept = include_bytes!("../../../assets/worlds/TUTORIAL.VXS");
        assert!(made == kept, "stale: run `make tutorial-world`");
    }
}
