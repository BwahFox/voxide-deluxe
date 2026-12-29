//! Plain no_std state snapshot shared between the game source and the host's
//! structured agent I/O server. Agents can inspect this without screenshots
//! and step the game deterministically through pad/mouse actions.

#![no_std]

#[derive(Clone, Copy, Default, PartialEq, Eq)]
pub struct Item {
    pub item: u8,
    pub count: u8,
    pub durability: u16,
}

pub const INV_SLOTS: usize = 36;

#[derive(Clone, Copy)]
pub struct Snapshot {
    pub frame: u32,
    pub in_world: bool,
    pub menu: u8,
    pub menu_sel: u32,
    /// Player feet centre in world units and block coordinates.
    pub px: i32,
    pub py: i32,
    pub pz: i32,
    pub bx: i32,
    pub by: i32,
    pub bz: i32,
    pub yaw: u16,
    pub pitch: i16,
    pub health: i32,
    pub food: i32,
    pub air: i32,
    /// bit0 on_ground, bit1 fly, bit2 sneaking, bit3 sprinting,
    /// bit4 creative, bit5 peaceful
    pub flags: u32,
    pub selected: u8,
    pub xp: i32,
    pub day: u32,
    pub dimension: u8,
    pub slots: [Item; INV_SLOTS],
    /// Active inventory/container grid cursor.
    pub page: u8,
    pub cur_x: u8,
    pub cur_y: u8,
    pub carry: Item,
    pub craft_col: u8,
    pub craft_tier: u8,
    pub opt_page: u32,
    pub opt_cursor: u32,
    /// TEMP: largest committed chunk mesh (faces) this session.
    pub faces_peak: u32,
}

impl Snapshot {
    pub const fn new() -> Self {
        Self {
            frame: 0,
            in_world: false,
            menu: 0,
            menu_sel: 0,
            px: 0,
            py: 0,
            pz: 0,
            bx: 0,
            by: 0,
            bz: 0,
            yaw: 0,
            pitch: 0,
            health: 0,
            food: 0,
            air: 0,
            flags: 0,
            selected: 0,
            xp: 0,
            day: 0,
            dimension: 0,
            slots: [Item {
                item: 0,
                count: 0,
                durability: 0,
            }; INV_SLOTS],
            page: 0,
            cur_x: 0,
            cur_y: 0,
            carry: Item {
                item: 0,
                count: 0,
                durability: 0,
            },
            craft_col: 0,
            craft_tier: 0,
            opt_page: 0,
            opt_cursor: 0,
            faces_peak: 0,
        }
    }
}

impl Default for Snapshot {
    fn default() -> Self {
        Self::new()
    }
}

/// The blocks around the player: a square `VIEW_R` out from the player's own
/// cell on x and z, from `VIEW_DOWN` below the feet up.
pub const VIEW_R: usize = 8;
pub const VIEW_W: usize = VIEW_R * 2 + 1;
pub const VIEW_DOWN: usize = 4;
pub const VIEW_H: usize = 11;
pub const MAX_ENTITIES: usize = 128;

/// `Entity::class`.
pub mod entity {
    pub const MOB: u8 = 0;
    pub const DROP: u8 = 1;
    pub const ARROW: u8 = 2;
    pub const VEHICLE: u8 = 3;
}

#[derive(Clone, Copy)]
pub struct Entity {
    pub class: u8,
    /// The creature or vehicle kind, or the item of a drop.
    pub kind: u8,
    pub count: u16,
    /// World units, 64 to a block.
    pub x: i32,
    pub y: i32,
    pub z: i32,
}

/// What an agent sees instead of a picture (`{"op":"look"}`).
#[derive(Clone)]
pub struct View {
    /// The block under the crosshair, and the free cell a block would go in.
    pub hit: bool,
    pub dist: i32,
    pub at: [i32; 3],
    pub place: [i32; 3],
    pub cell: u8,
    /// The item the recipe under the crafting cursor makes; can it be made?
    pub recipe: Option<(u8, bool)>,
    /// Item and count of each slot of the open chest, or the open furnace's
    /// input, fuel (count in half-smelts) and output.
    pub open: [(u8, u16); 32],
    pub open_count: usize,
    /// Index into `entities` of the creature under the crosshair, or -1.
    pub target_mob: i32,
    pub entities: [Entity; MAX_ENTITIES],
    pub entity_count: usize,
    /// Block coordinates of the first cell; x runs fastest, then z, then y.
    pub origin: [i32; 3],
    pub cells: [u8; VIEW_W * VIEW_W * VIEW_H],
}

impl View {
    pub const fn new() -> Self {
        Self {
            hit: false,
            dist: 0,
            at: [0; 3],
            place: [0; 3],
            cell: 0,
            recipe: None,
            open: [(0, 0); 32],
            open_count: 0,
            target_mob: -1,
            entities: [Entity { class: 0, kind: 0, count: 0, x: 0, y: 0, z: 0 }; MAX_ENTITIES],
            entity_count: 0,
            origin: [0; 3],
            cells: [0; VIEW_W * VIEW_W * VIEW_H],
        }
    }
}

impl Default for View {
    fn default() -> Self {
        Self::new()
    }
}
