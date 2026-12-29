//! The tutorial world (`assets/worlds/TUTORIAL.VXS`): a fenced path over flat
//! ground with a stop for each thing worth knowing, written as an ordinary
//! VOXS v30 save. The game carries the file (2 KB) and restores it like any
//! other world, so there is no tutorial code to keep in step with the game.
//!
//! The path runs toward +Z, the way a yaw of 0 looks. Ground is at y = 3 (the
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
    chests: Vec<(i32, i32, Vec<(u8, u8)>)>,
    furnaces: Vec<(i32, i32)>,
    carts: Vec<(i32, i32)>,
}

impl World {
    fn set(&mut self, x: i32, y: i32, z: i32, b: u8) {
        assert!(self.edits.record(0, x, y, z, b), "the edit store is full");
    }

    /// A sign beside the path, facing whoever walks up to it.
    fn sign(&mut self, x: i32, z: i32, text: [&'static str; 4]) {
        for line in text {
            assert!(line.len() <= 16, "too long for a sign: {line}");
        }
        let slot = self.signs.len() as u8;
        assert!(slot < bstate::SIGN_STATES, "too many signs");
        self.set(x, Y, z, bstate::sign(slot));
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

const LAST: i32 = 92;

fn build() -> World {
    let mut w = World {
        edits: Box::new(Edits::new()),
        signs: Vec::new(),
        chests: Vec::new(),
        furnaces: Vec::new(),
        carts: Vec::new(),
    };

    // The path and the fence that keeps it.
    for z in 0..=LAST {
        for x in MID - 1..=MID + 1 {
            w.set(x, Y - 1, z, PLANK);
        }
        w.set(LEFT - 1, Y, z, FENCE);
        w.set(RIGHT + 1, Y, z, FENCE);
    }
    for x in LEFT..=RIGHT {
        w.set(x, Y, 0, FENCE);
        w.set(x, Y, LAST, FENCE);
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
    w.sign(MID + 2, 29, ["HOLD R2 ON A", "TREE FOR WOOD", "3 LOGS WILL DO", ""]);
    w.tree(LEFT + 1, 32);
    w.tree(RIGHT - 1, 34);
    w.sign(MID + 2, 37, ["SQUARE: CRAFT", "LOGS TO PLANKS,", "THEN PLANKS TO A", "CRAFTING TABLE"]);
    w.sign(MID - 2, 40, ["PUT IT DOWN WITH", "L2, L2 AGAIN TO", "OPEN IT. STICKS,", "THEN A PICKAXE"]);
    w.sign(MID + 2, 42, ["HOLD THE PICKAXE", "L1 AND R1 SWITCH", "DIG THE STONE", "WITH R2"]);
    w.wall(44, 3, STONE);
    w.lights(44, Y + 3);

    // Containers and smelting.
    w.sign(MID + 2, 46, ["L2 OPENS CHEST", "AND FURNACE.", "SMELT THE ORE", "WITH THE COAL"]);
    w.set(LEFT, Y, 49, CHEST);
    w.chests.push((
        LEFT,
        49,
        vec![(IRON_ORE, 3), (COAL_ORE, 4), (STICK, 4), (BREAD, 3), (TORCH, 8), (RAW_MEAT, 2)],
    ));
    w.set(RIGHT, Y, 49, FURNACE);
    w.furnaces.push((RIGHT, 49));
    w.set(RIGHT, Y, 50, CRAFT_TABLE);

    // Food and sleep.
    w.sign(MID + 2, 52, ["HOLD FOOD AND L2", "TO EAT. AT NIGHT", "L2 ON A BED", "SKIPS TO MORNING"]);
    w.set(LEFT + 1, Y, 54, bstate::bed(false, NORTH));
    w.set(LEFT + 1, Y, 55, bstate::bed(true, NORTH));

    // A button.
    w.sign(MID + 2, 56, ["L2 ON THE BUTTON", "OPENS THE DOOR", "FOR A SECOND.", "BE QUICK!"]);
    w.door_wall(58);
    w.set(MID + 1, Y + 1, 57, bstate::button(SOUTH));

    // Pressure plates, one each side of the door.
    w.sign(MID + 2, 61, ["PRESSURE PLATE:", "STEP ON IT TO", "OPEN THE DOOR", ""]);
    w.door_wall(64);
    w.set(MID, Y, 63, bstate::make(PLATE_S, 0));
    w.set(MID, Y, 65, bstate::make(PLATE_S, 0));

    // Two sticky pistons in the wall hold the way shut while the lever is on.
    w.sign(MID - 2, 68, ["FLIP THE LEVER", "WITH L2: STICKY", "PISTONS PULL THE", "STONES ASIDE"]);
    w.wall(70, 3, COBBLE);
    w.lights(70, Y + 3);
    let west = 1; // bstate.rs: a piston's direction, -X
    for y in [Y, Y + 1] {
        w.set(MID, y, 70, STONE);
        w.set(MID + 1, y, 70, bstate::piston_head(west));
        w.set(MID + 2, y, 70, bstate::piston(STICKY, west, true));
    }
    // The lever powers the block it is on, that one the piston beside it and
    // the dust under it, and the dust the lower piston.
    w.set(MID + 3, Y + 1, 69, bstate::lever(1 + SOUTH, true));
    w.set(MID + 3, Y, 70, WIRE);

    // A line of dust with two slow repeaters.
    w.sign(MID + 2, 72, ["DUST CARRIES THE", "POWER. REPEATERS", "SLOW IT DOWN: L2", "SETS HOW MUCH"]);
    w.set(MID, Y, 74, bstate::lever(0, false));
    w.set(MID, Y, 75, WIRE);
    w.set(MID, Y, 76, bstate::repeater(NORTH, 4));
    w.set(MID, Y, 77, WIRE);
    w.set(MID, Y, 78, bstate::repeater(NORTH, 4));
    w.set(MID, Y, 79, WIRE);
    w.door_wall(80);

    // A minecart over a small hill.
    w.sign(MID + 2, 82, ["L2 GETS IN THE", "CART. PUSH THE", "LEFT STICK UP.", "CIRCLE GETS OUT"]);
    for z in 83..=89 {
        let (y, state) = match z {
            85 => (Y, 3),
            86 => (Y + 1, 1),
            87 => (Y, 5),
            _ => (Y, 1),
        };
        if z == 86 {
            w.set(MID, Y, z, COBBLE);
        }
        w.set(MID, y, z, bstate::rail(state));
    }
    w.carts.push((MID, 83));

    // The way out.
    w.sign(MID + 2, 90, ["WELL DONE! NOW", "CREATE A WORLD", "OF YOUR OWN.", "START SAVES IT"]);
    w.set(MID, Y, LAST, bstate::gate(false, NORTH));
    w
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

    let place = |b: &mut Vec<u8>, x: i32, z: i32, tail: u8| {
        for v in [x, Y, z] {
            b.extend((v as i16).to_le_bytes());
        }
        b.extend([0, tail]);
    };
    for (x, z, items) in &w.chests {
        place(&mut b, *x, *z, 0);
        let mut slots = [0u8; 27 * 4];
        for (i, &(item, n)) in items.iter().enumerate() {
            slots[i * 4] = item;
            slots[i * 4 + 1] = n;
        }
        b.extend(slots);
    }
    for &(x, z) in &w.furnaces {
        place(&mut b, x, z, COAL_ORE);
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
    b.push(w.carts.len() as u8);
    for &(x, z) in &w.carts {
        b.extend([0, 1, 0, 0]);
        for v in [x * BLOCK + BLOCK / 2, Y * BLOCK, z * BLOCK + BLOCK / 2] {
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
