//! Generate the 1.2.0 showcase world: four walled kingdoms joined by rail.
//!
//! A flat creative world whose centre is a four-way grand terminus on the
//! crossing of two double-track lines. NORTH, EAST, SOUTH and WEST each hold a
//! walled town: a curtain wall with eight towers and a gatehouse, a stepped
//! keep, a cathedral, a market plaza with a fountain, and a grid of detailed
//! townhouses (quoins, window frames, balconies, awnings, chimneys and gabled
//! roofs), with gardens and parks where a lot is not built on. Each gate opens
//! onto the line to the hub, with a ballast bed, two tracks and lineside
//! signals.
//!
//! The build then tops the store up with lamps, trees, hedges, benches, wells,
//! market stalls and flower beds on free ground until the 20,000-record store
//! (or the 14-block card budget) is nearly full, so one save shows what the
//! 1.2 edit store can hold.
//!
//! Usage: cargo run --release --example kingdoms -- OUT_CARD [OUT_VOXS]
//!        [SPAWN_X SPAWN_Y SPAWN_Z YAW DAY]   (to look around before shipping)

use std::fs;
use voxide_pc::bstate;
use voxide_pc::card::CardFile;
use voxide_pc::edits::{Edits, CARD_MAX};
use voxide_pc::save::{self, Outcome, Player, WorldSave};
use voxide_pc::vehicle;
use voxide_pc::*;

/// First block layer above the flat world's ground (the grass tops at y=3).
const BASE: i32 = 4;
/// The flat world's top solid layer, which the rail bed replaces.
const GROUND: i32 = 3;
const SEED: i32 = 0;

/// Kingdom half-width: the curtain wall runs at ±KH from the centre.
const KH: i32 = 80;
/// Distance from the hub to each kingdom's centre.
const RING: i32 = 208;

/// Records and bytes kept back so the last few boxes cannot overflow the card.
const RECORD_RESERVE: usize = 60;
const BYTE_RESERVE: usize = 640;
/// The same, but sized for one whole townhouse (about 55 records).
const HOUSE_RESERVE: usize = 90;
const HOUSE_BYTES: usize = 4096;
/// How many records the townhouses and parks may take before the street
/// furniture starts filling the rest of the store. Greedy merging keeps the
/// live count far below this while the lots are being built, so the target
/// only bites when the card has no room left for another house.
const HOUSE_TARGET: usize = 19_300;

#[derive(Copy, Clone)]
struct Pal {
    wall: u8,
    trim: u8,
    roof: u8,
    floor: u8,
}

const PALACES: [Pal; 4] = [
    // North: brick and pale trim.
    Pal {
        wall: BRICK,
        trim: STONE,
        roof: PLANK,
        floor: COBBLE,
    },
    // East: cobble with a dark roof.
    Pal {
        wall: COBBLE,
        trim: WOOD,
        roof: WOOD,
        floor: STONE,
    },
    // South: planks with brick trim.
    Pal {
        wall: PLANK,
        trim: BRICK,
        roof: BRICK,
        floor: COBBLE,
    },
    // West: stone with plank roofs.
    Pal {
        wall: STONE,
        trim: COBBLE,
        roof: PLANK,
        floor: STONE,
    },
];

/// Which side of a kingdom the gate (and so the railway) leaves from.
#[derive(Copy, Clone, PartialEq)]
enum Side {
    North,
    South,
    West,
    East,
}

/// One town lot the shell pass reserved but did not build: the fill pass
/// builds them round-robin across the four kingdoms so no one town takes the
/// whole edit store.
#[derive(Copy, Clone)]
struct Lot {
    kingdom: usize,
    x0: i32,
    z0: i32,
    /// 0 pocket park, 1 cottage, 2 townhouse.
    kind: u8,
}

/// A per-kingdom occupancy grid, one cell per block of the walled interior.
struct Grid {
    x0: i32,
    z0: i32,
    w: i32,
    h: i32,
    used: Vec<bool>,
}

impl Grid {
    fn new(x0: i32, z0: i32, w: i32, h: i32) -> Self {
        Grid {
            x0,
            z0,
            w,
            h,
            used: vec![false; (w * h) as usize],
        }
    }
    fn inside(&self, x: i32, z: i32) -> bool {
        x >= self.x0 && z >= self.z0 && x < self.x0 + self.w && z < self.z0 + self.h
    }
    fn mark(&mut self, x0: i32, z0: i32, x1: i32, z1: i32) {
        let mut x = x0.max(self.x0);
        while x <= x1.min(self.x0 + self.w - 1) {
            let mut z = z0.max(self.z0);
            while z <= z1.min(self.z0 + self.h - 1) {
                self.used[((z - self.z0) * self.w + (x - self.x0)) as usize] = true;
                z += 1;
            }
            x += 1;
        }
    }
    fn free(&self, x: i32, z: i32) -> bool {
        if !self.inside(x, z) {
            return false;
        }
        !self.used[((z - self.z0) * self.w + (x - self.x0)) as usize]
    }
    fn rect_free(&self, x0: i32, z0: i32, x1: i32, z1: i32) -> bool {
        let mut x = x0;
        while x <= x1 {
            let mut z = z0;
            while z <= z1 {
                if !self.free(x, z) {
                    return false;
                }
                z += 1;
            }
            x += 1;
        }
        true
    }
}

struct Gen {
    ed: Edits,
    fails: usize,
}

impl Gen {
    fn room(&self) -> usize {
        self.ed.room()
    }
    fn full(&self) -> bool {
        self.room() <= RECORD_RESERVE
    }
    /// One axis-aligned box, split at the 128-block horizontal extent limit of
    /// a single edit record.
    fn b(&mut self, x0: i32, y0: i32, z0: i32, x1: i32, y1: i32, z1: i32, blk: u8) -> bool {
        if x0 > x1 || y0 > y1 || z0 > z1 {
            return true;
        }
        if self.full() {
            self.fails += 1;
            return false;
        }
        if x1 - x0 > 127 {
            let a = self.b(x0, y0, z0, x0 + 127, y1, z1, blk);
            let c = self.b(x0 + 128, y0, z0, x1, y1, z1, blk);
            return a && c;
        }
        if z1 - z0 > 127 {
            let a = self.b(x0, y0, z0, x1, y1, z0 + 127, blk);
            let c = self.b(x0, y0, z0 + 128, x1, y1, z1, blk);
            return a && c;
        }
        if self.ed.record_box(0, x0, y0, z0, x1, y1, z1, blk) {
            true
        } else {
            self.fails += 1;
            false
        }
    }
    fn p(&mut self, x: i32, y: i32, z: i32, blk: u8) {
        self.b(x, y, z, x, y, z, blk);
    }

    /// Four walls of a rectangular ring, from `y0` to `y1`.
    fn ring(&mut self, x0: i32, z0: i32, x1: i32, z1: i32, y0: i32, y1: i32, blk: u8) {
        self.b(x0, y0, z0, x1, y1, z0, blk);
        self.b(x0, y0, z1, x1, y1, z1, blk);
        self.b(x0, y0, z0, x0, y1, z1, blk);
        self.b(x1, y0, z0, x1, y1, z1, blk);
    }

    /// Crenellations: one trim block every other block along a run.
    fn merlons_x(&mut self, xa: i32, xb: i32, za: i32, zb: i32, y: i32, blk: u8) {
        let mut x = xa;
        while x <= xb {
            self.b(x, y, za, x, y, zb, blk);
            x += 2;
        }
    }
    fn merlons_z(&mut self, za: i32, zb: i32, xa: i32, xb: i32, y: i32, blk: u8) {
        let mut z = za;
        while z <= zb {
            self.b(xa, y, z, xb, y, z, blk);
            z += 2;
        }
    }

    // ---- town furniture -------------------------------------------------

    fn lamp(&mut self, x: i32, z: i32) {
        self.b(x, BASE, z, x, BASE + 3, z, FENCE);
        self.p(x, BASE + 4, z, LUMISTONE);
    }

    fn tree(&mut self, x: i32, z: i32) {
        let h = 4 + ((x * 7 + z * 13).rem_euclid(3));
        self.b(x, BASE, z, x, BASE + h - 1, z, WOOD);
        self.b(
            x - 2,
            BASE + h - 1,
            z - 2,
            x + 2,
            BASE + h + 2,
            z + 2,
            LEAVES,
        );
    }

    fn bench(&mut self, x: i32, z: i32, along_x: bool) {
        if along_x {
            self.b(x, BASE, z, x + 2, BASE, z, SLAB);
            self.p(x, BASE + 1, z, FENCE);
            self.p(x + 2, BASE + 1, z, FENCE);
        } else {
            self.b(x, BASE, z, x, BASE, z + 2, SLAB);
            self.p(x, BASE + 1, z, FENCE);
            self.p(x, BASE + 1, z + 2, FENCE);
        }
    }

    fn well(&mut self, x: i32, z: i32, body: u8) {
        self.ring(x - 2, z - 2, x + 2, z + 2, BASE, BASE + 1, body);
        self.b(x - 1, BASE, z - 1, x + 1, BASE, z + 1, WATER);
        self.b(x - 2, BASE + 3, z - 2, x + 2, BASE + 3, z + 2, PLANK);
        self.p(x - 2, BASE + 2, z - 2, FENCE);
        self.p(x + 2, BASE + 2, z + 2, FENCE);
    }

    fn stall(&mut self, x: i32, z: i32, cloth: u8) {
        self.p(x, BASE, z, FENCE);
        self.p(x + 3, BASE, z + 3, FENCE);
        self.p(x + 3, BASE, z, FENCE);
        self.p(x, BASE, z + 3, FENCE);
        self.b(x - 1, BASE + 3, z - 1, x + 4, BASE + 3, z + 4, cloth);
        self.b(x, BASE, z + 1, x + 2, BASE, z + 2, PLANK);
    }

    fn flower_bed(&mut self, x0: i32, z0: i32, x1: i32, z1: i32) {
        self.b(x0, BASE, z0, x1, BASE, z1, FLOWER_R);
        self.b(x0, BASE, z1, x1, BASE, z1, FLOWER_Y);
    }

    fn hedge(&mut self, x0: i32, z0: i32, x1: i32, z1: i32) {
        self.b(x0, BASE, z0, x1, BASE + 1, z1, LEAVES);
    }

    // ---- buildings ------------------------------------------------------

    /// A 10x9 two-storey townhouse, front to the south (-Z), with quoins,
    /// framed windows, a balcony, an awning and a gabled roof.
    fn townhouse(&mut self, x0: i32, z0: i32, pal: Pal, cloth: u8) {
        let x1 = x0 + 9;
        let z1 = z0 + 8;
        let top = BASE + 7;
        // Walls, one record a side.
        self.b(x0, BASE + 1, z0, x1, top, z0, pal.wall);
        self.b(x0, BASE + 1, z1, x1, top, z1, pal.wall);
        self.b(x0, BASE + 1, z0, x0, top, z1, pal.wall);
        self.b(x1, BASE + 1, z0, x1, top, z1, pal.wall);
        // Corner quoins: alternating pale blocks up each corner.
        let mut y = BASE + 1;
        while y <= top {
            self.p(x0, y, z0, pal.trim);
            self.p(x1, y, z0, pal.trim);
            self.p(x0, y, z1, pal.trim);
            self.p(x1, y, z1, pal.trim);
            y += 2;
        }
        // Floor band between the storeys.
        self.b(x0, BASE + 4, z0, x1, BASE + 4, z0, pal.trim);
        self.b(x0, BASE + 4, z1, x1, BASE + 4, z1, pal.trim);
        // Door and its lintel, a step and a lantern.
        self.b(x0 + 4, BASE + 1, z0, x0 + 5, BASE + 3, z0, AIR);
        self.b(x0 + 3, BASE + 4, z0, x0 + 6, BASE + 4, z0, pal.trim);
        self.b(x0 + 4, BASE, z0 - 2, x0 + 5, BASE, z0 - 1, SLAB);
        self.p(x0 + 2, BASE + 4, z0, LUMISTONE);
        // Ground-floor shop window either side of the door.
        self.b(x0 + 1, BASE + 1, z0, x0 + 2, BASE + 3, z0, GLASS);
        self.b(x0 + 7, BASE + 1, z0, x0 + 8, BASE + 3, z0, GLASS);
        // Upper windows with shutters.
        self.b(x0 + 2, BASE + 5, z0, x0 + 3, BASE + 6, z0, GLASS);
        self.b(x0 + 6, BASE + 5, z0, x0 + 7, BASE + 6, z0, GLASS);
        self.b(x0 + 2, BASE + 5, z0 - 1, x0 + 2, BASE + 6, z0 - 1, pal.trim);
        self.b(x0 + 7, BASE + 5, z0 - 1, x0 + 7, BASE + 6, z0 - 1, pal.trim);
        self.b(x0 + 2, BASE + 5, z1, x0 + 3, BASE + 6, z1, GLASS);
        self.b(x0 + 6, BASE + 5, z1, x0 + 7, BASE + 6, z1, GLASS);
        self.b(x0, BASE + 5, z0 + 2, x0, BASE + 6, z0 + 3, GLASS);
        self.b(x1, BASE + 5, z0 + 5, x1, BASE + 6, z0 + 6, GLASS);
        // A balcony over the door.
        self.b(x0 + 2, BASE + 4, z0 - 1, x0 + 7, BASE + 4, z0 - 1, pal.trim);
        self.b(x0 + 2, BASE + 5, z0 - 1, x0 + 7, BASE + 5, z0 - 1, FENCE);
        // Awning over the shop front.
        self.b(x0 + 1, BASE + 4, z0 - 2, x0 + 8, BASE + 4, z0 - 1, cloth);
        // Gabled roof, stepped over the short axis, with eaves.
        self.b(x0 - 1, top, z0 - 1, x1 + 1, top, z1 + 1, pal.roof);
        let mut k = 1;
        while k <= 4 {
            let xa = x0 - 1 + k;
            let xb = x1 + 1 - k;
            if xa <= xb {
                self.b(xa, top + k, z0 - 1, xb, top + k, z1 + 1, pal.roof);
            }
            k += 1;
        }
        // Chimney and its cap.
        self.b(x0 + 7, top + 1, z0 + 6, x0 + 8, top + 4, z0 + 7, pal.wall);
        self.b(x0 + 7, top + 5, z0 + 6, x0 + 8, top + 5, z0 + 7, pal.trim);
    }

    /// A 7x6 one-storey cottage with a steep roof and a kitchen garden.
    fn cottage(&mut self, x0: i32, z0: i32, pal: Pal) {
        let x1 = x0 + 6;
        let z1 = z0 + 5;
        let top = BASE + 4;
        self.ring(x0, z0, x1, z1, BASE + 1, top, pal.wall);
        self.b(x0 + 3, BASE + 1, z0, x0 + 4, BASE + 2, z0, AIR);
        self.b(x0 + 1, BASE + 2, z0, x0 + 2, BASE + 2, z0, GLASS);
        self.b(x0 + 4, BASE + 2, z1, x0 + 5, BASE + 2, z1, GLASS);
        self.b(x0 - 1, top, z0 - 1, x1 + 1, top, z1 + 1, pal.roof);
        let mut k = 1;
        while k <= 3 {
            let xa = x0 - 1 + k;
            let xb = x1 + 1 - k;
            if xa <= xb {
                self.b(xa, top + k, z0 - 1, xb, top + k, z1 + 1, pal.roof);
            }
            k += 1;
        }
        self.p(x0 + 5, top + 2, z0 + 4, pal.wall);
        // Kitchen garden: fenced beds behind the cottage.
        self.b(x0, BASE, z1 + 2, x1, BASE, z1 + 2, FENCE);
        self.b(x0, BASE, z1 + 2, x0, BASE, z1 + 4, FENCE);
        self.b(x1, BASE, z1 + 2, x1, BASE, z1 + 4, FENCE);
        self.b(x0 + 1, BASE, z1 + 3, x1 - 1, BASE, z1 + 4, WHEAT_RIPE);
    }

    /// A round-ish corner tower: a 9x9 ring with battlements and a beacon.
    fn tower(&mut self, cx: i32, cz: i32, top: i32, pal: Pal) {
        let x0 = cx - 4;
        let z0 = cz - 4;
        let x1 = cx + 4;
        let z1 = cz + 4;
        self.ring(x0, z0, x1, z1, BASE, top, pal.wall);
        // Arrow slits.
        let mid = (BASE + top) / 2;
        for &(x, z) in &[(x0, cz), (x1, cz), (cx, z0), (cx, z1)] {
            self.p(x, mid, z, pal.trim);
        }
        // Battlement ring on a wider cap.
        self.b(x0 - 1, top, z0 - 1, x1 + 1, top, z1 + 1, pal.trim);
        self.merlons_x(x0 - 1, x1 + 1, z0 - 1, z0, top + 1, pal.wall);
        self.merlons_x(x0 - 1, x1 + 1, z1, z1 + 1, top + 1, pal.wall);
        self.merlons_z(z0 - 1, z1 + 1, x0 - 1, x0, top + 1, pal.wall);
        self.merlons_z(z0 - 1, z1 + 1, x1, x1 + 1, top + 1, pal.wall);
        // Beacon.
        self.p(cx, top + 1, cz, LUMISTONE);
        self.b(cx - 1, top + 2, cz - 1, cx + 1, top + 2, cz + 1, pal.roof);
    }

    /// A stepped keep: three shrinking tiers, battlements on each, a spire.
    fn keep(&mut self, x0: i32, z0: i32, pal: Pal) {
        let tiers = [
            (x0, z0, x0 + 26, z0 + 26, BASE + 12),
            (x0 + 4, z0 + 4, x0 + 22, z0 + 22, BASE + 20),
            (x0 + 8, z0 + 8, x0 + 18, z0 + 18, BASE + 27),
        ];
        for (i, &(xa, za, xb, zb, top)) in tiers.iter().enumerate() {
            let y0 = if i == 0 { BASE } else { tiers[i - 1].4 + 1 };
            self.ring(xa, za, xb, zb, y0, top, pal.wall);
            // Corner quoins.
            let mut y = y0;
            while y <= top {
                self.p(xa, y, za, pal.trim);
                self.p(xb, y, za, pal.trim);
                self.p(xa, y, zb, pal.trim);
                self.p(xb, y, zb, pal.trim);
                y += 3;
            }
            // Window band.
            let wy = (y0 + top) / 2;
            let mut x = xa + 3;
            while x < xb - 2 {
                self.b(x, wy, za, x + 1, wy + 1, za, GLASS);
                self.b(x, wy, zb, x + 1, wy + 1, zb, GLASS);
                x += 4;
            }
            // Battlements on the tier's cap.
            self.b(xa - 1, top, za - 1, xb + 1, top, zb + 1, pal.trim);
            self.merlons_x(xa - 1, xb + 1, za - 1, za, top + 1, pal.wall);
            self.merlons_x(xa - 1, xb + 1, zb, zb + 1, top + 1, pal.wall);
            self.merlons_z(za - 1, zb + 1, xa - 1, xa, top + 1, pal.wall);
            self.merlons_z(za - 1, zb + 1, xb, xb + 1, top + 1, pal.wall);
        }
        // Spire with a beacon at the peak.
        let cx = x0 + 13;
        let cz = z0 + 13;
        self.p(cx, BASE + 28, cz, LUMISTONE);
        self.b(cx - 1, BASE + 29, cz - 1, cx + 1, BASE + 29, cz + 1, pal.roof);
        self.p(cx, BASE + 30, cz, pal.trim);
    }

    /// A cathedral: buttressed nave with a steep gable, twin west towers.
    fn cathedral(&mut self, x0: i32, z0: i32, pal: Pal) {
        let w = 22;
        let d = 34;
        let x1 = x0 + w - 1;
        let z1 = z0 + d - 1;
        let top = BASE + 12;
        self.ring(x0, z0, x1, z1, BASE, top, pal.wall);
        // Buttresses down both long sides.
        let mut z = z0 + 3;
        while z < z1 - 1 {
            self.b(x0 - 1, BASE, z, x0 - 1, BASE + 8, z, pal.trim);
            self.b(x1 + 1, BASE, z, x1 + 1, BASE + 8, z, pal.trim);
            z += 5;
        }
        // Tall lancet windows between the buttresses.
        let mut z = z0 + 4;
        while z < z1 - 2 {
            self.b(x0, BASE + 3, z, x0, BASE + 9, z + 1, GLASS);
            self.b(x1, BASE + 3, z, x1, BASE + 9, z + 1, GLASS);
            z += 5;
        }
        // West door and rose window.
        self.b(x0 + 9, BASE, z0, x0 + 12, BASE + 4, z0, AIR);
        self.b(x0 + 9, BASE + 5, z0, x0 + 12, BASE + 5, z0, pal.trim);
        self.b(x0 + 8, BASE + 7, z0, x0 + 13, BASE + 9, z0, GLASS);
        // Gable roof, ridge along z.
        self.b(x0 - 1, top, z0, x1 + 1, top, z1, pal.roof);
        let mut k = 1;
        while k <= 5 {
            let xa = x0 - 1 + k * 2;
            let xb = x1 + 1 - k * 2;
            if xa <= xb {
                self.b(xa, top + k, z0, xb, top + k, z1, pal.roof);
            }
            k += 1;
        }
        // Twin towers on the west front.
        for &tx in &[x0 - 2, x1 - 5] {
            let t = BASE + 24;
            self.ring(tx, z0 - 2, tx + 6, z0 + 4, BASE, t, pal.wall);
            // Belfry openings.
            self.b(tx + 2, t - 4, z0 - 2, tx + 4, t - 2, z0 - 2, GLASS);
            self.b(tx + 2, t - 4, z0 + 4, tx + 4, t - 2, z0 + 4, GLASS);
            self.b(tx, t - 4, z0, tx, t - 2, z0 + 2, GLASS);
            self.b(tx + 6, t - 4, z0, tx + 6, t - 2, z0 + 2, GLASS);
            // Pyramid spire.
            self.b(tx - 1, t, z0 - 3, tx + 7, t, z0 + 5, pal.trim);
            let mut k = 1;
            while k <= 4 {
                self.b(
                    tx - 1 + k,
                    t + k,
                    z0 - 3 + k,
                    tx + 7 - k,
                    t + k,
                    z0 + 5 - k,
                    pal.roof,
                );
                k += 1;
            }
            self.p(tx + 3, t + 5, z0 + 1, LUMISTONE);
        }
    }

    /// The market square: brick paving, a fountain, a well, four stalls.
    fn plaza(&mut self, cx: i32, cz: i32, pal: Pal) {
        self.b(cx - 12, BASE, cz - 12, cx + 12, BASE, cz + 12, BRICK);
        // Fountain.
        self.ring(cx - 4, cz - 4, cx + 4, cz + 4, BASE, BASE + 1, STONE);
        self.b(cx - 3, BASE, cz - 3, cx + 3, BASE, cz + 3, WATER);
        self.b(cx - 1, BASE + 1, cz - 1, cx + 1, BASE + 1, cz + 1, STONE);
        self.p(cx, BASE + 2, cz, STONE);
        self.p(cx, BASE + 3, cz, WATER);
        // Stalls in the corners and lamps on the corners.
        for (i, &(sx, sz)) in [
            (cx - 11, cz - 11),
            (cx + 7, cz - 11),
            (cx - 11, cz + 7),
            (cx + 7, cz + 7),
        ]
        .iter()
        .enumerate()
        {
            let cloth = [RED_WOOL, PLANK, BLUE_WOOL, WOOL][i % 4];
            self.stall(sx, sz, cloth);
        }
        for &(lx, lz) in &[
            (cx - 10, cz - 1),
            (cx + 10, cz - 1),
            (cx - 1, cz - 10),
            (cx - 1, cz + 10),
        ] {
            self.lamp(lx, lz);
        }
        self.well(cx + 8, cz + 8, pal.wall);
    }

    // ---- the kingdom ----------------------------------------------------

    fn kingdom(
        &mut self,
        kingdom: usize,
        cx: i32,
        cz: i32,
        gate: Side,
        pal: Pal,
        cloth: u8,
        grid: &mut Grid,
        lots: &mut Vec<Lot>,
    ) {
        let (x0, z0, x1, z1) = (cx - KH, cz - KH, cx + KH, cz + KH);
        // Paved interior: one record for the whole floor.
        self.b(x0 + 2, BASE, z0 + 2, x1 - 2, BASE, z1 - 2, pal.floor);

        // Curtain wall: two blocks thick, twelve high, with battlements.
        let top = BASE + 12;
        self.ring(x0, z0, x1, z1, BASE, top, pal.wall);
        self.ring(x0 + 1, z0 + 1, x1 - 1, z1 - 1, BASE, top, pal.wall);
        // Wall walk: a one-block lip inside the cap.
        self.b(x0, top, z0, x1, top, z0 + 1, pal.trim);
        self.b(x0, top, z1 - 1, x1, top, z1, pal.trim);
        self.b(x0, top, z0, x0 + 1, top, z1, pal.trim);
        self.b(x1 - 1, top, z0, x1, top, z1, pal.trim);
        self.merlons_x(x0, x1, z0, z0 + 1, top + 1, pal.trim);
        self.merlons_x(x0, x1, z1 - 1, z1, top + 1, pal.trim);
        self.merlons_z(z0, z1, x0, x0 + 1, top + 1, pal.trim);
        self.merlons_z(z0, z1, x1 - 1, x1, top + 1, pal.trim);
        // Arrow-walk rail along the inside face.
        self.b(x0 + 2, top + 1, z0 + 2, x1 - 2, top + 1, z0 + 2, FENCE);
        // Corner towers and mid-wall towers.
        let tower_top = BASE + 20;
        let mid = match gate {
            Side::South => (cx, z1 - 2),
            Side::North => (cx, z0 + 2),
            Side::West => (x0 + 2, cz),
            Side::East => (x1 - 2, cz),
        };
        for &(tx, tz) in &[
            (x0 + 2, z0 + 2),
            (x1 - 2, z0 + 2),
            (x0 + 2, z1 - 2),
            (x1 - 2, z1 - 2),
            (cx, z0 + 2),
            (cx, z1 - 2),
            (x0 + 2, cz),
            (x1 - 2, cz),
        ] {
            // The gatehouse takes the mid-wall tower's place on the side the
            // road leaves from, so the gate is not walled in behind it.
            if (tx, tz) == mid {
                continue;
            }
            self.tower(tx, tz, tower_top, pal);
        }
        // Gatehouse: a road-width arch in the wall facing the hub.
        let (gx, gz) = match gate {
            Side::South => (cx, z1),
            Side::North => (cx, z0),
            Side::West => (x0, cz),
            Side::East => (x1, cz),
        };
        match gate {
            Side::North | Side::South => {
                let (za, zb) = if gate == Side::South {
                    (gz - 1, gz)
                } else {
                    (gz, gz + 1)
                };
                self.b(gx - 4, BASE, za, gx + 4, BASE + 6, zb, AIR);
                self.b(gx - 4, BASE + 7, gz - 1, gx + 4, BASE + 7, gz, pal.trim);
                self.b(gx - 5, BASE + 8, gz - 2, gx + 5, BASE + 8, gz + 2, pal.roof);
                // Gate towers either side.
                for &tx in &[gx - 8, gx + 8] {
                    self.ring(tx - 3, gz - 4, tx + 3, gz + 4, BASE, BASE + 16, pal.wall);
                    self.b(tx - 2, BASE + 17, gz - 3, tx + 2, BASE + 17, gz + 3, pal.trim);
                    self.merlons_x(tx - 3, tx + 3, gz - 4, gz - 3, BASE + 18, pal.wall);
                    self.merlons_x(tx - 3, tx + 3, gz + 3, gz + 4, BASE + 18, pal.wall);
                    self.p(tx, BASE + 18, gz, LUMISTONE);
                }
                // Cobbled apron outside the gate.
                let (za, zb) = if gate == Side::South {
                    (gz, gz + 8)
                } else {
                    (gz - 8, gz)
                };
                self.b(gx - 5, GROUND, za, gx + 5, GROUND, zb, COBBLE);
            }
            Side::West | Side::East => {
                self.b(gx, BASE, gz - 4, gx, BASE + 6, gz + 4, AIR);
                if gate == Side::West {
                    self.b(gx + 1, BASE, gz - 4, gx + 1, BASE + 6, gz + 4, AIR);
                    self.b(gx, BASE + 7, gz - 4, gx + 1, BASE + 7, gz + 4, pal.trim);
                } else {
                    self.b(gx - 1, BASE, gz - 4, gx - 1, BASE + 6, gz + 4, AIR);
                    self.b(gx - 1, BASE + 7, gz - 4, gx, BASE + 7, gz + 4, pal.trim);
                }
                self.b(gx - 2, BASE + 8, gz - 5, gx + 2, BASE + 8, gz + 5, pal.roof);
                for &tz in &[gz - 8, gz + 8] {
                    self.ring(gx - 4, tz - 3, gx + 4, tz + 3, BASE, BASE + 16, pal.wall);
                    self.b(gx - 3, BASE + 17, tz - 2, gx + 3, BASE + 17, tz + 2, pal.trim);
                    self.merlons_z(tz - 3, tz + 3, gx - 4, gx - 3, BASE + 18, pal.wall);
                    self.merlons_z(tz - 3, tz + 3, gx + 3, gx + 4, BASE + 18, pal.wall);
                    self.p(gx, BASE + 18, tz, LUMISTONE);
                }
                let (xa, xb) = if gate == Side::East {
                    (gx, gx + 8)
                } else {
                    (gx - 8, gx)
                };
                self.b(xa, GROUND, gz - 5, xb, GROUND, gz + 5, COBBLE);
            }
        }

        // The grand avenue from the gate to the plaza; no house fronts onto
        // it, so the whole run stays open.
        match gate {
            Side::North => {
                self.b(cx - 3, BASE, z0 + 2, cx + 3, BASE, cz, STONE);
                grid.mark(cx - 4, z0, cx + 4, cz);
            }
            Side::South => {
                self.b(cx - 3, BASE, cz, cx + 3, BASE, z1 - 2, STONE);
                grid.mark(cx - 4, cz, cx + 4, z1);
            }
            Side::West => {
                self.b(x0 + 2, BASE, cz - 3, cx, BASE, cz + 3, STONE);
                grid.mark(x0, cz - 4, cx, cz + 4);
            }
            Side::East => {
                self.b(cx, BASE, cz - 3, x1 - 2, BASE, cz + 3, STONE);
                grid.mark(cx, cz - 4, x1, cz + 4);
            }
        }

        // Plaza, keep and cathedral, laid out opposite the gate.
        self.plaza(cx, cz, pal);
        grid.mark(cx - 14, cz - 14, cx + 14, cz + 14);
        let (kx, kz) = match gate {
            Side::North => (cx - 32, cz + 14),
            Side::South => (cx - 32, cz - 40),
            Side::West => (cx + 14, cz - 32),
            Side::East => (cx - 40, cz - 32),
        };
        self.keep(kx, kz, pal);
        grid.mark(kx - 2, kz - 2, kx + 28, kz + 28);
        let (cx0, cz0) = match gate {
            Side::North => (cx + 20, cz - 8),
            Side::South => (cx + 20, cz - 26),
            Side::West => (cx - 12, cz + 18),
            Side::East => (cx - 34, cz + 18),
        };
        self.cathedral(cx0, cz0, pal);
        grid.mark(cx0 - 3, cz0 - 4, cx0 + 25, cz0 + 35);

        // Town lots on a grid, front doors facing the plaza axis. The shell
        // pass only reserves them; `fill_lots` builds them round-robin so all
        // four kingdoms get furnished before the store runs out.
        let mut lz = z0 + 6;
        let mut row = 0i32;
        while lz + 8 < z1 - 4 {
            let mut lx = x0 + 6;
            let mut col = 0i32;
            while lx + 9 < x1 - 4 {
                if grid.rect_free(lx - 1, lz - 1, lx + 11, lz + 9) {
                    let h = ((lx * 73 + lz * 151) as u32)
                        .wrapping_mul(2654435761)
                        .wrapping_add((col * 17 + row * 31) as u32);
                    let (kind, x0l, z0l) = if h % 9 == 0 {
                        grid.mark(lx, lz, lx + 9, lz + 7);
                        (0u8, lx, lz)
                    } else if h % 5 == 0 {
                        grid.mark(lx, lz, lx + 8, lz + 8);
                        (1, lx + 1, lz + 1)
                    } else {
                        grid.mark(lx - 1, lz - 2, lx + 10, lz + 9);
                        (2, lx, lz)
                    };
                    lots.push(Lot {
                        kingdom,
                        x0: x0l,
                        z0: z0l,
                        kind,
                    });
                }
                lx += 13;
                col += 1;
            }
            lz += 11;
            row += 1;
        }

        // Street lamps along the avenue.
        match gate {
            Side::North => {
                let mut z = cz - 12;
                while z > z0 + 6 {
                    self.lamp(cx + 5, z);
                    self.lamp(cx - 5, z);
                    z -= 14;
                }
            }
            Side::South => {
                let mut z = cz + 12;
                while z < z1 - 6 {
                    self.lamp(cx + 5, z);
                    self.lamp(cx - 5, z);
                    z += 14;
                }
            }
            Side::West => {
                let mut x = cx - 12;
                while x > x0 + 6 {
                    self.lamp(x, cz + 5);
                    self.lamp(x, cz - 5);
                    x -= 14;
                }
            }
            Side::East => {
                let mut x = cx + 12;
                while x < x1 - 6 {
                    self.lamp(x, cz + 5);
                    self.lamp(x, cz - 5);
                    x += 14;
                }
            }
        }
    }

    /// Build one reserved lot: a pocket park, a cottage or a townhouse.
    fn build_lot(&mut self, lot: &Lot, pal: Pal, cloth: u8) {
        let (lx, lz) = (lot.x0, lot.z0);
        match lot.kind {
            0 => {
                self.b(lx, BASE, lz, lx + 9, BASE, lz + 7, GRASS);
                self.tree(lx + 2, lz + 2);
                self.tree(lx + 7, lz + 5);
                self.lamp(lx + 4, lz + 6);
                self.bench(lx + 1, lz + 4, true);
                self.flower_bed(lx + 5, lz + 1, lx + 8, lz + 1);
            }
            1 => self.cottage(lx, lz, pal),
            _ => self.townhouse(lx, lz, pal, cloth),
        }
    }

    // ---- the rail network -----------------------------------------------

    /// A double-track line on a cobble bed, with signals every 24 blocks.
    fn line(&mut self, along_z: bool, fixed: i32, a: i32, b: i32) {
        let (lo, hi) = if a <= b { (a, b) } else { (b, a) };
        if along_z {
            self.b(fixed - 2, GROUND, lo, fixed + 2, GROUND, hi, COBBLE);
            self.b(fixed - 1, BASE, lo, fixed - 1, BASE, hi, bstate::rail(1));
            self.b(fixed + 1, BASE, lo, fixed + 1, BASE, hi, bstate::rail(1));
            self.b(fixed - 2, BASE, lo, fixed - 2, BASE, hi, FENCE);
            self.b(fixed + 2, BASE, lo, fixed + 2, BASE, hi, FENCE);
            let mut z = lo + 8;
            while z < hi {
                self.p(fixed + 2, BASE + 1, z, FENCE);
                self.p(fixed + 2, BASE + 2, z, LUMISTONE);
                z += 24;
            }
        } else {
            self.b(lo, GROUND, fixed - 2, hi, GROUND, fixed + 2, COBBLE);
            self.b(lo, BASE, fixed - 1, hi, BASE, fixed - 1, bstate::rail(2));
            self.b(lo, BASE, fixed + 1, hi, BASE, fixed + 1, bstate::rail(2));
            self.b(lo, BASE, fixed - 2, hi, BASE, fixed - 2, FENCE);
            self.b(lo, BASE, fixed + 2, hi, BASE, fixed + 2, FENCE);
            let mut x = lo + 8;
            while x < hi {
                self.p(x, BASE + 1, fixed + 2, FENCE);
                self.p(x, BASE + 2, fixed + 2, LUMISTONE);
                x += 24;
            }
        }
    }

    /// The grand terminus at the crossing: platforms on both pair of tracks,
    /// a glazed roof on a colonnade and a clock tower.
    fn terminus(&mut self) {
        // Paving under the whole hall, then the four platforms. The tracks
        // are laid again afterwards so the through lines keep their rails.
        self.b(-26, BASE, -26, 26, BASE, 26, STONE);
        self.b(-1, BASE, -26, -1, BASE, 26, bstate::rail(1));
        self.b(1, BASE, -26, 1, BASE, 26, bstate::rail(1));
        self.b(-26, BASE, -1, 26, BASE, -1, bstate::rail(2));
        self.b(-26, BASE, 1, 26, BASE, 1, bstate::rail(2));
        self.b(-26, BASE + 1, -14, 26, BASE + 1, -12, SLAB);
        self.b(-26, BASE + 1, 12, 26, BASE + 1, 14, SLAB);
        self.b(-14, BASE + 1, -26, -12, BASE + 1, 26, SLAB);
        self.b(12, BASE + 1, -26, 14, BASE + 1, 26, SLAB);
        // Colonnade carrying the roof: posts every 4 blocks on the platform
        // edges, a beam over them and a glass roof above.
        let mut x = -24;
        while x <= 24 {
            for &z in &[-15, 15] {
                self.b(x, BASE + 2, z, x, BASE + 9, z, WOOD);
            }
            x += 4;
        }
        let mut z = -24;
        while z <= 24 {
            for &xx in &[-15, 15] {
                self.b(xx, BASE + 2, z, xx, BASE + 9, z, WOOD);
            }
            z += 4;
        }
        self.b(-26, BASE + 10, -16, 26, BASE + 10, 16, GLASS);
        self.b(-16, BASE + 10, -26, 16, BASE + 10, 26, GLASS);
        // Balustrade round the hall edge, with a gap wherever a line enters.
        self.b(-26, BASE + 2, -26, -3, BASE + 2, -26, FENCE);
        self.b(3, BASE + 2, -26, 26, BASE + 2, -26, FENCE);
        self.b(-26, BASE + 2, 26, -3, BASE + 2, 26, FENCE);
        self.b(3, BASE + 2, 26, 26, BASE + 2, 26, FENCE);
        self.b(-26, BASE + 2, -26, -26, BASE + 2, -3, FENCE);
        self.b(-26, BASE + 2, 3, -26, BASE + 2, 26, FENCE);
        self.b(26, BASE + 2, -26, 26, BASE + 2, -3, FENCE);
        self.b(26, BASE + 2, 3, 26, BASE + 2, 26, FENCE);
        for &(lx, lz) in &[(-24, -24), (24, -24), (-24, 24), (24, 24)] {
            self.lamp(lx, lz);
        }
        // Clock tower on the north-east corner of the hall.
        self.ring(20, -26, 30, -16, BASE, BASE + 24, BRICK);
        self.b(21, BASE + 6, -26, 24, BASE + 9, -26, GLASS);
        self.b(21, BASE + 6, -16, 24, BASE + 9, -16, GLASS);
        self.b(20, BASE + 6, -25, 20, BASE + 9, -22, GLASS);
        self.b(30, BASE + 6, -25, 30, BASE + 9, -22, GLASS);
        self.b(19, BASE + 25, -27, 31, BASE + 25, -15, STONE);
        self.merlons_x(19, 31, -27, -26, BASE + 26, BRICK);
        self.merlons_x(19, 31, -16, -15, BASE + 26, BRICK);
        self.merlons_z(-27, -15, 19, 20, BASE + 26, BRICK);
        self.merlons_z(-27, -15, 30, 31, BASE + 26, BRICK);
        self.p(25, BASE + 26, -21, LUMISTONE);
        // A clock face on each side.
        self.b(24, BASE + 13, -26, 26, BASE + 15, -26, LUMISTONE);
        self.b(24, BASE + 13, -16, 26, BASE + 15, -16, LUMISTONE);
    }
}

fn compact(ed: &mut Edits) {
    let mut buf = vec![0u8; CARD_MAX];
    let n = ed.write_packed(&mut buf);
    assert!(n > 0, "the store does not fit the card");
    let mut next = Edits::new();
    assert_eq!(next.read_packed(&buf[..n], |v| v), Some(n));
    *ed = next;
}

fn count_cells(ed: &voxide_pc::store::EditStore) -> usize {
    let mut n = 0usize;
    ed.for_each(|_, _, _, _, _| n += 1);
    n
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let out = args
        .get(1)
        .cloned()
        .unwrap_or_else(|| "/tmp/opencode/kingdoms.mcd".into());
    let voxs_out = args
        .get(2)
        .cloned()
        .unwrap_or_else(|| format!("{out}.voxs"));

    let mut g = Gen {
        ed: Edits::new(),
        fails: 0,
    };

    // Rails first: the four lines run from each gate to the hub.
    let reach = RING - KH - 8;
    g.line(true, 0, -reach, -26);
    g.line(true, 0, 26, reach);
    g.line(false, 0, -reach, -26);
    g.line(false, 0, 26, reach);
    g.terminus();
    println!(
        "terminus and lines: {} records, {} bytes",
        g.ed.len(),
        g.ed.packed_bytes()
    );

    let kingdoms = [
        (0, -RING, Side::South, PALACES[0], WOOL),
        (RING, 0, Side::West, PALACES[1], PLANK),
        (0, RING, Side::North, PALACES[2], BRICK),
        (-RING, 0, Side::East, PALACES[3], WOOL),
    ];
    let mut grids: Vec<Grid> = Vec::new();
    let mut lots: Vec<Lot> = Vec::new();
    for (i, &(cx, cz, gate, pal, cloth)) in kingdoms.iter().enumerate() {
        let mut grid = Grid::new(cx - KH + 2, cz - KH + 2, 2 * KH - 3, 2 * KH - 3);
        g.kingdom(i, cx, cz, gate, pal, cloth, &mut grid, &mut lots);
        grids.push(grid);
        println!(
            "kingdom {} shell: {} records, {} lots",
            i + 1,
            g.ed.len(),
            lots.len()
        );
    }

    // Furnish the four towns a lot at a time, in rotation, so they stay in
    // step: each kingdom gets its share of the store before any one of them
    // is built out.
    let mut per: [Vec<Lot>; 4] = Default::default();
    for lot in lots {
        per[lot.kingdom].push(lot);
    }
    // Build the lots in a scattered order rather than row by row, so a town
    // that runs out of room is riddled with houses all over instead of being
    // built up from one end.
    for list in per.iter_mut() {
        list.sort_by_key(|l| {
            ((l.x0 as u32).wrapping_mul(73) ^ (l.z0 as u32).wrapping_mul(151))
                .wrapping_mul(2654435761)
        });
    }
    let mut cursor = [0usize; 4];
    let mut houses = [0usize; 4];
    let mut placed = 0usize;
    let mut passes = 0usize;
    'fill: loop {
        let mut progress = false;
        for k in 0..4 {
            if cursor[k] >= per[k].len() {
                continue;
            }
            if g.room() <= HOUSE_RESERVE || g.ed.len() >= HOUSE_TARGET {
                break 'fill;
            }
            let lot = per[k][cursor[k]];
            cursor[k] += 1;
            g.build_lot(&lot, kingdoms[k].3, kingdoms[k].4);
            houses[k] += 1;
            placed += 1;
            progress = true;
            // Merge the store back down every so often: greedy merging folds
            // whole walls into one record, so the live count stays well clear
            // of the cap and every lot gets built.
            if placed % 64 == 0 {
                compact(&mut g.ed);
                passes += 1;
                if g.ed.packed_bytes() + HOUSE_BYTES >= CARD_MAX {
                    break 'fill;
                }
            }
        }
        if !progress {
            break;
        }
    }
    println!(
        "houses: {} built ({} / {} / {} / {}), {} records, {} bytes, {} merge passes",
        placed,
        houses[0],
        houses[1],
        houses[2],
        houses[3],
        g.ed.len(),
        g.ed.packed_bytes(),
        passes
    );

    compact(&mut g.ed);
    println!(
        "after compaction: {} records ({} free), {} bytes, {} chunks",
        g.ed.len(),
        g.ed.room(),
        g.ed.packed_bytes(),
        g.ed.chunks()
    );

    // Top up with street furniture and greenery on free ground until the
    // store or the card budget is nearly spent.
    let mut added = [0usize; 8];
    'top: for round in 0..40i32 {
        for (gi, grid) in grids.iter_mut().enumerate() {
            let cx = kingdoms[gi].0;
            let cz = kingdoms[gi].1;
            let pal = kingdoms[gi].3;
            let mut z = cz - KH + 4;
            while z < cz + KH - 4 {
                let mut x = cx - KH + 4;
                while x < cx + KH - 4 {
                    if !grid.free(x, z) || x.abs() < 4 || z.abs() < 4 {
                        x += 1;
                        continue;
                    }
                    let kind = ((x * 7 + z * 13 + round * 5).rem_euclid(8)) as usize;
                    let ok = match kind {
                        0 => {
                            g.tree(x, z);
                            added[kind] += 1;
                            true
                        }
                        1 => {
                            g.lamp(x, z);
                            added[kind] += 1;
                            true
                        }
                        2 => {
                            g.bench(x, z, (x + z) % 2 == 0);
                            added[kind] += 1;
                            true
                        }
                        3 => {
                            g.flower_bed(x, z, x + 2, z);
                            added[kind] += 1;
                            true
                        }
                        4 => {
                            g.hedge(x, z, x + 3, z);
                            added[kind] += 1;
                            true
                        }
                        5 => {
                            g.well(x, z, pal.wall);
                            added[kind] += 1;
                            true
                        }
                        6 => {
                            g.stall(x, z, if round % 2 == 0 { WOOL } else { PLANK });
                            added[kind] += 1;
                            true
                        }
                        _ => {
                            g.p(x, BASE, z, FLOWER_Y);
                            added[kind] += 1;
                            true
                        }
                    };
                    if !ok {
                        break 'top;
                    }
                    // Reserve a patch so decorations do not stack up.
                    grid.mark(x - 1, z - 1, x + 3, z + 3);
                    if g.full() || g.ed.packed_bytes() + BYTE_RESERVE >= CARD_MAX {
                        break 'top;
                    }
                    x += 4;
                }
                z += 4;
            }
        }
    }
    compact(&mut g.ed);

    let records = g.ed.len();
    let chunks = g.ed.chunks();
    let mut cells = 0usize;
    g.ed.for_each(|_, _, _, _, _| cells += 1);
    let bytes = g.ed.packed_bytes();
    println!(
        "showcase: {} records ({} free), {} cells, {} chunks, {} bytes",
        records,
        g.ed.room(),
        cells,
        chunks,
        bytes
    );
    println!(
        "  top-up: {} trees, {} lamps, {} benches, {} flower beds, {} hedges, {} wells, {} stalls, {} tufts",
        added[0], added[1], added[2], added[3], added[4], added[5], added[6], added[7]
    );

    // Spawn just inside the north kingdom's gate, looking up the avenue to
    // the plaza, keep and cathedral.
    let mut start = [0i32, BASE + 1, -192, 2048, 6000];
    if args.len() == 8 {
        for (slot, a) in start.iter_mut().zip(&args[3..]) {
            *slot = a.parse().expect("integer");
        }
    }
    let [sx, sy, sz, yaw, day] = start;
    let mut player = Player::new_at(sx * 64 + 32, sy * 64, sz * 64 + 32);
    player.yaw = yaw as u16;
    for (kind, n) in [
        (MINECART, 8),
        (RAIL, 64),
        (COBBLE, 64),
        (PLANK, 64),
        (GLASS, 64),
        (LUMISTONE, 32),
        (WOOL, 64),
        (BRICK, 64),
    ] {
        player.inv_give(kind, n);
    }
    player.stock.set_selected(0);
    player.hotbar_sync();

    let mut ws = WorldSave::new(player, SEED, sx, sz);
    ws.name = *b"KINGDOMS";
    ws.flags = mode::FLAG_CREATIVE | mode::FLAG_PEACEFUL | mode::FLAG_FLAT;
    ws.day = day as u32;
    ws.respawn_bx = sx;
    ws.respawn_bz = sz;
    ws.edits = g.ed.into();
    // A pair of carts waiting at the terminus, one on each pair of tracks.
    ws.vehicles.push(vehicle::Vehicle::new(
        0,
        vehicle::KIND_CART,
        -64 + 32,
        BASE * 64,
        -18 * 64 + 32,
        0,
    ));
    ws.vehicles.push(vehicle::Vehicle::new(
        0,
        vehicle::KIND_CART,
        18 * 64 + 32,
        BASE * 64,
        64 + 32,
        1024,
    ));

    let payload = save::serialize(&ws);
    fs::write(&voxs_out, &payload).expect("write voxs");
    println!(
        "  payload {} B (V{}) -> {}",
        payload.len(),
        save::VERSION,
        voxs_out
    );

    let _ = fs::remove_file(&out);
    let mut card = CardFile::open(&out).unwrap();
    card.format().unwrap();
    let outcome = save::save_world(&mut card, &mut ws, Some(0), false);
    println!(
        "  save: {}",
        match outcome {
            Outcome::Saved => "SAVED",
            Outcome::Full => "CARD FULL",
            Outcome::TooManyEdits => "EDIT LIMIT",
            _ => "FAILED",
        }
    );
    if let Ok(entries) = card.list() {
        for e in entries {
            let name = std::str::from_utf8(&e.name[..e.name_len as usize]).unwrap_or("?");
            if name.contains("VOXIDE") {
                println!("  card file {name}: {} blocks ({} B)", e.blocks, e.blocks as usize * 8192);
            }
        }
    }

    let mut check = CardFile::open(&out).unwrap();
    let back = save::load_world(&mut check, 0).expect("load showcase");
    println!(
        "  reloaded: {} records, {} cells, name {}, edits match {}",
        back.edits.len(),
        count_cells(&back.edits),
        save::clean_name_str(&back.name),
        back.edits.len() == ws.edits.len()
    );
    if g.fails > 0 {
        println!("  note: {} boxes were refused while the store was full", g.fails);
    }
}
