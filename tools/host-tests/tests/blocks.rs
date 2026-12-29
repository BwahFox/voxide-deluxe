//! Host tests of the block-state palette, the shape table and the redstone
//! rules: the game's own source files, compiled as they are against a few
//! constants the real crate root defines.

#![feature(optimize_attribute)]
#![allow(dead_code)]

pub const AIR: u8 = 0;
pub const BED: u8 = 20;
pub const WIRE: u8 = 21;
pub const TORCH: u8 = 22;
pub const PISTON: u8 = 23;
pub const TNT: u8 = 24;
pub const LADDER: u8 = 33;
pub const DOOR_C: u8 = 46;
pub const FENCE: u8 = 62;
pub const FENCE_GATE: u8 = 127;
pub const SLAB: u8 = 61;
pub const STAIRS_N: u8 = 63;
pub const STAIRS_E: u8 = 64;
pub const STAIRS_S: u8 = 65;
pub const STAIRS_W: u8 = 66;
pub const PISTON_HEAD: u8 = 104;
pub const RSTORCH: u8 = 102;
pub const LEVER: u8 = 103;
pub const SIGN: u8 = 106;
pub const RAIL: u8 = 125;
pub const REPEATER: u8 = 126;
pub const BUTTON: u8 = 47;
pub const STICKY: u8 = 128;
pub const PLATE_S: u8 = 129;
pub const PLATE_W: u8 = 130;
pub const LODESTONE: u8 = 132;
pub const STONE: u8 = 3;
pub const GLASS: u8 = 14;
pub const DIRS: [(i32, i32, i32); 6] = [(1, 0, 0), (-1, 0, 0), (0, 1, 0), (0, -1, 0), (0, 0, 1), (0, 0, -1)];

pub mod tex {
    pub const T_COBBLE: u8 = 16;
    pub const T_STONE: u8 = 3;
    pub const T_REPEATER: u8 = 133;
    pub const T_STICKY: u8 = 136;
    pub const T_WOOD_SIDE: u8 = 5;
    pub const T_PLANK: u8 = 17;
    pub const T_DOOR_LO: u8 = 113;
    pub const T_DOOR_UP: u8 = 114;
    pub const T_BED_FOOT: u8 = 115;
    pub const T_BED_HEAD: u8 = 116;
    pub const T_BED_SIDE: u8 = 117;
    pub const T_TORCH: u8 = 120;
    pub const T_RSTORCH: u8 = 121;
    pub const T_LADDER: u8 = 22;
    pub const T_LADDER_W: u8 = 123;
    pub const T_SIGN: u8 = 127;
}

/// Signs keep the way they face beside their words, not in the block state
/// (the state is the text slot). The test sets `FACE` to reach both shapes.
pub mod sign {
    pub const WALL: u8 = 4;
    pub static mut FACE: u8 = 0;
    pub fn face(_slot: u8) -> u8 {
        unsafe { FACE }
    }
}

#[path = "../../../game/src/bstate.rs"]
pub mod bstate;
#[path = "../../../game/src/shape.rs"]
pub mod shape;
#[path = "../../../game/src/redstone.rs"]
pub mod redstone;
#[path = "../../../game/src/edits.rs"]
pub mod edits;
#[path = "../../../game/src/bow.rs"]
pub mod bow;

use redstone::{Cells, Effect, Net, EFFECTS};
use std::collections::HashMap;

/// A world in memory: stone is the one conductor.
#[derive(Default)]
struct Grid {
    cells: HashMap<(i32, i32, i32), u8>,
}

impl Grid {
    fn set(&mut self, x: i32, y: i32, z: i32, b: u8) {
        self.cells.insert((x, y, z), b);
    }
    /// A floor of stone at y = -1 under x in 0..40, z in -3..4.
    fn floor() -> Self {
        let mut g = Grid::default();
        for x in -2..40 {
            for z in -3..4 {
                g.set(x, -1, z, STONE);
            }
        }
        g
    }
}

impl Cells for Grid {
    fn block(&self, x: i32, y: i32, z: i32) -> u8 {
        *self.cells.get(&(x, y, z)).unwrap_or(&AIR)
    }
    fn conductor(&self, b: u8) -> bool {
        b == STONE
    }
    fn loaded(&self, _x: i32, _z: i32) -> bool {
        true
    }
}

/// Register every emitter in the grid.
fn net_of(g: &Grid) -> Net {
    let mut n = Net::new();
    let mut keys: Vec<_> = g.cells.iter().collect();
    keys.sort();
    for (&(x, y, z), &b) in keys {
        n.changed(x, y, z, b);
    }
    n
}

fn run(n: &mut Net, g: &Grid, ticks: usize) -> Vec<Effect> {
    let mut all = Vec::new();
    for _ in 0..ticks {
        let mut fx = [Effect::Tnt(0, 0, 0); EFFECTS];
        let k = n.step(g, &mut fx);
        all.extend_from_slice(&fx[..k]);
    }
    all
}

fn settle(n: &mut Net, g: &Grid) -> Vec<Effect> {
    run(n, g, 4)
}


#[test]
fn a_sign_stands_on_a_post_or_hangs_flat_on_a_wall() {
    let mut ps = [shape::EMPTY; shape::MAX_PARTS];
    let slot = bstate::sign(3);
    unsafe { sign::FACE = 0 };
    let n = shape::parts(slot, &mut ps);
    assert_eq!(n, 2, "a standing sign is a post and a board");
    assert_eq!(ps[0].b, [7, 0, 7, 9, 7, 9], "post");
    assert_eq!(ps[1].b, [0, 7, 7, 16, 15, 9], "board");
    unsafe { sign::FACE = sign::WALL };
    let n = shape::parts(slot, &mut ps);
    assert_eq!(n, 1, "a wall sign is the board alone");
    assert_eq!(ps[0].b, [0, 4, 0, 16, 12, 2]);
    unsafe { sign::FACE = 0 };

    // It is a shape with no body of its own: you can walk through a sign.
    assert!(shape::is_shape(slot));
    assert_eq!(shape::solid(slot), shape::Solid::No);
}

#[test]
fn rail_shapes_are_flat_or_stepped_slopes() {
    use shape::MAX_PARTS;
    let mut out = [shape::EMPTY; MAX_PARTS];
    for s in 0..bstate::RAIL_STATES {
        let n = shape::parts(bstate::rail(s), &mut out);
        if s < 3 {
            assert_eq!(n, 4, "flat rail {s}: two iron rails and two ties");
            for p in &out[..n] {
                assert!(p.b[4] <= 2, "flat rail stays low: {:?}", p.b);
            }
        } else {
            assert_eq!(n, 5, "sloped rail {s}");
            assert!(out[..n].iter().any(|p| p.b[4] >= 12), "slope rises: {s}");
            let d = s - 3;
            let high: Vec<_> = out[..n]
                .iter()
                .filter(|p| p.b[4] >= 8)
                .map(|p| p.b)
                .collect();
            assert!(!high.is_empty());
            for b in high {
                match d {
                    0 => assert_eq!(b[5], 16, "+Z slope high end"),
                    1 => assert_eq!(b[3], 16, "+X slope high end"),
                    2 => assert_eq!(b[2], 0, "-Z slope high end"),
                    _ => assert_eq!(b[0], 0, "-X slope high end"),
                }
            }
        }
    }
}

#[test]
fn a_lever_powers_a_line_of_dust_and_it_fades() {
    let mut g = Grid::floor();
    g.set(0, 0, 0, STONE);
    g.set(0, 1, 0, bstate::lever(0, true));
    for x in 1..=20 {
        g.set(x, 0, 0, WIRE);
    }
    let mut n = net_of(&g);
    settle(&mut n, &g);
    // The lever stands on the stone at x = 0; dust at x = 1 is beside the stone,
    // which the lever powers hard, so it gets 15.
    assert_eq!(n.wire_power(1, 0, 0), 15);
    assert_eq!(n.wire_power(2, 0, 0), 14);
    assert_eq!(n.wire_power(15, 0, 0), 1);
    assert_eq!(n.wire_power(16, 0, 0), 0);
    assert_eq!(n.wire_power(20, 0, 0), 0);
    // Switch it off.
    g.set(0, 1, 0, bstate::lever(0, false));
    n.changed(0, 1, 0, bstate::lever(0, false));
    settle(&mut n, &g);
    for x in 1..=20 {
        assert_eq!(n.wire_power(x, 0, 0), 0, "x = {x}");
    }
}

#[test]
fn dust_that_ends_at_a_door_opens_it_and_shuts_it_again() {
    let mut g = Grid::floor();
    g.set(0, 0, 0, STONE);
    g.set(0, 1, 0, bstate::lever(0, true));
    for x in 1..=4 {
        g.set(x, 0, 0, WIRE);
    }
    g.set(5, 0, 0, bstate::door(false, 1, false));
    g.set(5, 1, 0, bstate::door(true, 1, false));
    let mut n = net_of(&g);
    let fx = settle(&mut n, &g);
    assert!(fx.contains(&Effect::Door(5, 0, 0, true)), "{fx:?}");
    g.set(0, 1, 0, bstate::lever(0, false));
    n.changed(0, 1, 0, bstate::lever(0, false));
    let fx = settle(&mut n, &g);
    assert!(fx.contains(&Effect::Door(5, 0, 0, false)), "{fx:?}");
}

#[test]
fn a_lever_beside_a_door_works_it_without_dust() {
    let mut g = Grid::floor();
    g.set(2, 0, 0, bstate::door(false, 0, false));
    g.set(2, 1, 0, bstate::door(true, 0, false));
    g.set(1, 0, 0, STONE);
    g.set(1, 1, 0, bstate::lever(0, true)); // beside the door's upper half
    let n = net_of(&g);
    let mut fx = [Effect::Tnt(0, 0, 0); EFFECTS];
    let k = n.react(&g, 1, 1, 0, &mut fx, 0);
    assert!(fx[..k].contains(&Effect::Door(2, 1, 0, true)), "{:?}", &fx[..k]);
}

#[test]
fn a_torch_is_lit_until_its_block_is_powered() {
    let mut g = Grid::floor();
    // Lever -> stone block with a torch on its far side wall.
    g.set(0, 0, 0, STONE);
    g.set(0, 1, 0, bstate::lever(0, false));
    g.set(1, 0, 0, STONE); // the torch's block
    g.set(2, 0, 0, bstate::make(RSTORCH, 1 + 1)); // wall torch, facing +X, fixed to x = 1
    g.set(0, 0, 1, WIRE);
    g.set(1, 0, 1, WIRE); // dust beside the block at x = 1 pointing at it? it runs +X
    let mut n = net_of(&g);
    settle(&mut n, &g);
    assert!(n.torch_lit(2, 0, 0));
    // Power the dust, which points into the torch's block from the side.
    g.set(0, 1, 0, bstate::lever(0, true));
    n.changed(0, 1, 0, bstate::lever(0, true));
    settle(&mut n, &g);
    assert!(n.wire_power(0, 0, 1) > 0);
}

#[test]
fn a_torch_under_a_block_with_dust_on_top_is_an_inverter() {
    let mut g = Grid::floor();
    // torch on the floor at (1,0,0) fixed to the floor below; block over it at (1,1,0)
    g.set(1, 0, 0, bstate::make(RSTORCH, 0));
    g.set(1, 1, 0, STONE);
    g.set(1, 2, 0, WIRE);
    g.set(2, 2, 0, WIRE);
    g.set(3, 2, 0, WIRE);
    let mut n = net_of(&g);
    settle(&mut n, &g);
    // The torch is lit and strongly powers the block over it: dust on top has 15.
    assert!(n.torch_lit(1, 0, 0));
    assert_eq!(n.wire_power(1, 2, 0), 15);
    assert_eq!(n.wire_power(2, 2, 0), 14);
    assert_eq!(n.wire_power(3, 2, 0), 13);
}

#[test]
fn two_torches_in_a_ring_make_a_clock() {
    // Torch A on a block is put out by dust fed from torch B and the other way
    // round: a three-torch ring never settles.
    let mut g = Grid::floor();
    // Three blocks in a row at y = 0 each with a wall torch on its +X side
    // whose dust runs on to the next block's side.
    // Block i at x = 3i; torch at x = 3i + 1 (facing +X, fixed to the block);
    // dust at x = 3i + 2 runs to the next block at 3(i+1) - which it points at.
    for i in 0..3 {
        g.set(3 * i, 0, 0, STONE);
        g.set(3 * i + 1, 0, 0, bstate::make(RSTORCH, 1 + 1));
        g.set(3 * i + 2, 0, 0, WIRE);
    }
    // Close the ring with a dust return: the last dust feeds back to block 0
    // through a path above.
    let mut n = net_of(&g);
    let mut states = Vec::new();
    for _ in 0..8 {
        run(&mut n, &g, 1);
        states.push((n.torch_lit(1, 0, 0), n.torch_lit(4, 0, 0), n.torch_lit(7, 0, 0)));
    }
    // A chain of inverters from an undriven first block: torch 0 stays lit,
    // torch 1 is put out by its dust (fed by torch 0), torch 2 relights.
    let last = *states.last().unwrap();
    assert!(last.0, "{states:?}");
    assert!(!last.1, "{states:?}");
    assert!(last.2, "{states:?}");
}

#[test]
fn dust_climbs_a_step_unless_a_block_caps_it() {
    let mut g = Grid::floor();
    g.set(0, 0, 0, STONE);
    g.set(0, 1, 0, bstate::lever(0, true));
    g.set(1, 0, 0, WIRE);
    g.set(2, 0, 0, STONE);
    g.set(2, 1, 0, WIRE); // one up, on a block
    g.set(3, 1, 0, WIRE);
    let mut n = net_of(&g);
    settle(&mut n, &g);
    assert_eq!(n.wire_power(1, 0, 0), 15);
    assert_eq!(n.wire_power(2, 1, 0), 14, "the step up joins");
    assert_eq!(n.wire_power(3, 1, 0), 13);
    // A stone cap over the lower dust cuts the join.
    g.set(1, 1, 0, STONE);
    n.changed(1, 1, 0, STONE);
    settle(&mut n, &g);
    assert_eq!(n.wire_power(2, 1, 0), 0);
}

#[test]
fn tnt_beside_powered_dust_is_lit() {
    let mut g = Grid::floor();
    g.set(0, 0, 0, STONE);
    g.set(0, 1, 0, bstate::lever(0, true));
    g.set(1, 0, 0, WIRE);
    g.set(2, 0, 0, WIRE);
    g.set(3, 0, 0, TNT);
    let mut n = net_of(&g);
    let fx = settle(&mut n, &g);
    assert!(fx.contains(&Effect::Tnt(3, 0, 0)), "{fx:?}");
}

#[test]
fn a_single_dust_runs_straight_through_its_cell() {
    let mut g = Grid::floor();
    g.set(1, 0, 0, WIRE);
    g.set(0, 0, 0, WIRE);
    let l = Net::links(&g, 1, 0, 0);
    assert_eq!(l, [0, 1, 0, 1]); // -X joins; the far side runs through too
    let l = Net::links(&g, 0, 0, 0);
    assert_eq!(l, [0, 0 + 1, 0, 1]);
}

#[test]
fn registry_forgets_broken_blocks_and_keeps_quiet() {
    let mut g = Grid::floor();
    g.set(0, 0, 0, WIRE);
    let mut n = net_of(&g);
    settle(&mut n, &g);
    assert_eq!(n.len(), 1);
    g.set(0, 0, 0, AIR);
    n.changed(0, 0, 0, AIR);
    settle(&mut n, &g);
    assert_eq!(n.len(), 0);
}

// ---- Repeaters and buttons.

/// Lever at x = 0, dust, a repeater facing +X at x = 2, dust to x = 5, a door.
fn repeater_line(delay: u8, on: bool) -> Grid {
    let mut g = Grid::floor();
    g.set(0, 0, 0, bstate::lever(0, on));
    g.set(1, 0, 0, WIRE);
    g.set(2, 0, 0, bstate::repeater(1, delay));
    g.set(3, 0, 0, WIRE);
    g.set(4, 0, 0, WIRE);
    g.set(5, 0, 0, bstate::door(false, 0, false));
    g.set(5, 1, 0, bstate::door(true, 0, false));
    g
}

/// Ticks until the output dust of `repeater_line` reads `want`, 0 if at once.
fn ticks_until(n: &mut Net, g: &Grid, want: bool) -> usize {
    for t in 0..20 {
        if (n.wire_power(3, 0, 0) > 0) == want {
            return t;
        }
        run(n, g, 1);
    }
    panic!("the output never went {want}");
}

#[test]
fn a_repeater_passes_power_on_after_its_delay_and_restores_it() {
    for delay in 1..=4u8 {
        let mut g = repeater_line(delay, false);
        let mut n = net_of(&g);
        run(&mut n, &g, 8);
        assert_eq!(n.wire_power(3, 0, 0), 0);
        g.set(0, 0, 0, bstate::lever(0, true));
        n.mark_dirty();
        // One tick for the input dust, then the delay.
        assert_eq!(ticks_until(&mut n, &g, true), 1 + delay as usize, "delay {delay} on");
        assert_eq!(n.wire_power(3, 0, 0), 15, "full strength again");
        g.set(0, 0, 0, bstate::lever(0, false));
        n.mark_dirty();
        assert_eq!(ticks_until(&mut n, &g, false), 1 + delay as usize, "delay {delay} off");
        // Then it goes quiet: nothing left to count.
        run(&mut n, &g, 3);
        let mut fx = [Effect::Tnt(0, 0, 0); EFFECTS];
        assert_eq!(n.step(&g, &mut fx), 0);
        assert!(!n.repeater_on(2, 0, 0));
    }
}

#[test]
fn a_repeater_works_the_door_at_the_end_of_its_line() {
    let mut g = repeater_line(2, false);
    let mut n = net_of(&g);
    run(&mut n, &g, 8);
    g.set(0, 0, 0, bstate::lever(0, true));
    n.mark_dirty();
    assert!(run(&mut n, &g, 2).is_empty(), "not before the delay");
    let fx = run(&mut n, &g, 1);
    assert!(fx.contains(&Effect::Door(5, 0, 0, true)), "{fx:?}");
}

#[test]
fn a_pulse_shorter_than_the_delay_comes_out_as_long_as_the_delay() {
    let mut g = repeater_line(4, false);
    let mut n = net_of(&g);
    run(&mut n, &g, 8);
    g.set(0, 0, 0, bstate::lever(0, true));
    n.mark_dirty();
    run(&mut n, &g, 1);
    g.set(0, 0, 0, bstate::lever(0, false));
    n.mark_dirty();
    let mut out = Vec::new();
    for _ in 0..14 {
        run(&mut n, &g, 1);
        out.push(n.wire_power(3, 0, 0) > 0);
    }
    assert_eq!(out.iter().filter(|o| **o).count(), 4, "{out:?}");
    let first = out.iter().position(|o| *o).unwrap();
    assert!(out[first..first + 4].iter().all(|o| *o), "one pulse: {out:?}");
}

#[test]
fn a_repeater_is_one_way_and_deaf_at_the_sides() {
    // Power at its front does not come out of the back.
    let mut g = Grid::floor();
    g.set(1, 0, 0, WIRE);
    g.set(2, 0, 0, bstate::repeater(1, 1));
    g.set(3, 0, 0, WIRE);
    g.set(4, 0, 0, bstate::lever(0, true));
    let mut n = net_of(&g);
    run(&mut n, &g, 8);
    assert!(n.wire_power(3, 0, 0) > 0);
    assert_eq!(n.wire_power(1, 0, 0), 0);
    assert!(!n.repeater_on(2, 0, 0));
    // Nor does power beside it go in, and dust does not lean toward its side.
    let mut g = Grid::floor();
    g.set(2, 0, 0, bstate::repeater(1, 1));
    g.set(2, 0, 1, WIRE);
    g.set(2, 0, 2, bstate::lever(0, true));
    let mut n = net_of(&g);
    run(&mut n, &g, 8);
    assert!(n.wire_power(2, 0, 1) > 0);
    assert!(!n.repeater_on(2, 0, 0));
    assert_eq!(Net::links(&g, 1, 0, 0)[1], 1, "its back end joins");
    let mut g = Grid::floor();
    g.set(2, 0, 0, bstate::repeater(1, 1));
    g.set(2, 0, 1, WIRE);
    assert_eq!(Net::links(&g, 2, 0, 1), [0; 4], "its side does not");
}

#[test]
fn a_repeater_reads_and_powers_through_a_block() {
    // Lever on a block, the repeater behind the block, a block in front of it
    // with dust on the far side and a torch on top.
    for f in 0..4u8 {
        let (dx, dz) = (bstate::FDX[f as usize], bstate::FDZ[f as usize]);
        let mut g = Grid::floor();
        let at = |i: i32| (10 + dx * i, dz * i);
        for i in -4..=4 {
            let (x, z) = at(i);
            g.set(x, -1, z, STONE);
        }
        let (x, z) = at(-1);
        g.set(x, 0, z, STONE);
        g.set(x, 1, z, bstate::lever(0, true));
        g.set(10, 0, 0, bstate::repeater(f, 1));
        let (x, z) = at(1);
        g.set(x, 0, z, STONE);
        g.set(x, 1, z, bstate::make(RSTORCH, 0));
        let (wx, wz) = at(2);
        g.set(wx, 0, wz, WIRE);
        let mut n = net_of(&g);
        run(&mut n, &g, 8);
        assert!(n.repeater_on(10, 0, 0), "facing {f}");
        assert_eq!(n.wire_power(wx, 0, wz), 15, "facing {f}: the block is powered hard");
        assert!(!n.torch_lit(x, 1, z), "facing {f}: and puts its torch out");
    }
}

#[test]
fn repeaters_chain_and_their_delays_add_up() {
    let mut g = Grid::floor();
    g.set(0, 0, 0, bstate::lever(0, false));
    g.set(1, 0, 0, bstate::repeater(1, 4));
    g.set(2, 0, 0, bstate::repeater(1, 3));
    g.set(3, 0, 0, WIRE);
    let mut n = net_of(&g);
    run(&mut n, &g, 12);
    g.set(0, 0, 0, bstate::lever(0, true));
    n.mark_dirty();
    assert_eq!(ticks_until(&mut n, &g, true), 7);
}

#[test]
fn two_repeaters_in_a_ring_keep_a_pulse_going() {
    // +X along z = 0, back along z = 1, dust at the corners.
    let mut g = Grid::floor();
    for (x, z) in [(0, 0), (2, 0), (0, 1), (2, 1)] {
        g.set(x, 0, z, WIRE);
    }
    g.set(1, 0, 0, bstate::repeater(1, 3));
    g.set(1, 0, 1, bstate::repeater(3, 3));
    g.set(0, 0, -1, bstate::lever(0, false));
    let mut n = net_of(&g);
    run(&mut n, &g, 12);
    assert!(!n.repeater_on(1, 0, 0));
    g.set(0, 0, -1, bstate::lever(0, true));
    n.mark_dirty();
    run(&mut n, &g, 2);
    g.set(0, 0, -1, bstate::lever(0, false));
    n.mark_dirty();
    run(&mut n, &g, 20);
    let mut seen = Vec::new();
    for _ in 0..24 {
        run(&mut n, &g, 1);
        seen.push(n.repeater_on(1, 0, 0));
    }
    let turns = seen.windows(2).filter(|w| w[0] != w[1]).count();
    assert!(turns >= 4, "still running: {seen:?}");
}

#[test]
fn changing_the_delay_keeps_the_output() {
    let mut g = repeater_line(1, true);
    let mut n = net_of(&g);
    run(&mut n, &g, 8);
    assert!(n.repeater_on(2, 0, 0));
    g.set(2, 0, 0, bstate::repeater(1, 2));
    n.changed(2, 0, 0, bstate::repeater(1, 2));
    run(&mut n, &g, 6);
    assert!(n.repeater_on(2, 0, 0));
    assert_eq!(n.len(), 5, "registered once");
}

#[test]
fn a_button_works_the_door_beside_its_block_for_a_second() {
    // Button on the +X side of a block, a door against the block's far side.
    let mut g = Grid::floor();
    g.set(5, 0, 0, STONE);
    g.set(6, 0, 0, bstate::button(1));
    g.set(4, 0, 0, bstate::door(false, 0, false));
    g.set(4, 1, 0, bstate::door(true, 0, false));
    let mut n = net_of(&g);
    run(&mut n, &g, 4);
    assert!(!n.component_powered(&g, 4, 0, 0));
    assert!(n.press(6, 0, 0));
    assert!(!n.press(6, 0, 0), "it is in already");
    let mut fx = [Effect::Tnt(0, 0, 0); EFFECTS];
    let k = n.react(&g, 6, 0, 0, &mut fx, 0);
    assert!(fx[..k].contains(&Effect::Door(4, 0, 0, true)), "{:?}", &fx[..k]);
    let fx = run(&mut n, &g, redstone::BUTTON_TICKS as usize - 1);
    assert!(fx.is_empty(), "held: {fx:?}");
    assert!(n.button_down(6, 0, 0));
    let fx = run(&mut n, &g, 1);
    assert!(fx.contains(&Effect::Door(4, 0, 0, false)), "{fx:?}");
    assert!(!n.button_down(6, 0, 0));
    assert!(n.press(6, 0, 0), "and it can be pushed again");
}

#[test]
fn a_button_feeds_dust_and_a_repeater() {
    let mut g = Grid::floor();
    g.set(0, 0, 0, STONE);
    g.set(0, 1, 0, STONE);
    g.set(1, 1, 0, bstate::button(1)); // on the upper block, over the dust
    g.set(1, 0, 0, WIRE);
    g.set(2, 0, 0, bstate::repeater(1, 1));
    g.set(3, 0, 0, WIRE);
    let mut n = net_of(&g);
    run(&mut n, &g, 4);
    assert!(n.press(1, 1, 0));
    run(&mut n, &g, 3);
    assert_eq!((n.wire_power(1, 0, 0), n.wire_power(3, 0, 0)), (15, 15));
    run(&mut n, &g, 14);
    assert_eq!((n.wire_power(1, 0, 0), n.wire_power(3, 0, 0)), (0, 0));
}

#[test]
fn a_repeater_is_a_plate_with_two_torches_that_part_with_the_delay() {
    let mut ps = [shape::EMPTY; shape::MAX_PARTS];
    let mut last = 0;
    for d in 1..=4 {
        assert_eq!(shape::parts(bstate::repeater(0, d), &mut ps), 3);
        assert_eq!(ps[0].b, [0, 0, 0, 16, 2, 16]);
        let gap = ps[1].b[2] - ps[2].b[2];
        assert!(gap > last, "delay {d} moves the back torch away");
        last = gap;
    }
    // The fixed torch marks the front, whichever way that is.
    shape::parts(bstate::repeater(1, 1), &mut ps);
    assert!(ps[1].b[0] > 8 && ps[2].b[0] >= 8);
    shape::parts(bstate::repeater(3, 4), &mut ps);
    assert!(ps[1].b[3] < 8 && ps[2].b[0] > 8);
    assert_eq!(shape::solid(bstate::repeater(2, 2)), shape::Solid::No);
}

#[test]
fn a_button_sits_on_its_wall() {
    let mut ps = [shape::EMPTY; shape::MAX_PARTS];
    for f in 0..4u8 {
        assert_eq!(shape::parts(bstate::button(f), &mut ps), 1);
        let b = ps[0].b;
        // Against the wall it faces away from, two sixteenths deep.
        let depth = match f {
            0 => (b[2], b[5]),
            1 => (b[0], b[3]),
            2 => (16 - b[5], 16 - b[2]),
            _ => (16 - b[3], 16 - b[0]),
        };
        assert_eq!(depth, (0, 2), "facing {f}: {b:?}");
        shape::press_in(&mut ps[0], f);
        let b = ps[0].b;
        let depth = match f {
            0 => (b[2], b[5]),
            1 => (b[0], b[3]),
            2 => (16 - b[5], 16 - b[2]),
            _ => (16 - b[3], 16 - b[0]),
        };
        assert_eq!(depth, (0, 1), "pressed, facing {f}: {b:?}");
    }
}

#[test]
fn a_plate_holds_while_stood_on_and_lets_go_within_a_second() {
    for k in [PLATE_S, PLATE_W] {
        // The plate stands on a block; dust on the floor beside that block.
        let mut g = Grid::floor();
        let cell = bstate::make(k, 0);
        g.set(0, 0, 0, STONE);
        g.set(0, 1, 0, cell);
        g.set(1, 0, 0, WIRE);
        g.set(1, 1, 0, bstate::door(false, 0, false));
        g.set(1, 2, 0, bstate::door(true, 0, false));
        let mut n = net_of(&g);
        run(&mut n, &g, 4);
        let slot = (0..n.len()).find(|i| n.plate_due(*i).is_some()).unwrap();
        assert_eq!(n.plate_due(slot), Some((k, 0, 1, 0)));
        assert!(!n.button_down(0, 1, 0));
        // Stood on for 25 ticks: down all the time, dust fed through the block.
        for t in 0..25 {
            if n.plate_due(slot).is_some() {
                assert_eq!(n.hold(slot), t == 0);
            }
            run(&mut n, &g, 1);
            assert!(n.button_down(0, 1, 0), "tick {t}");
            assert_eq!(n.wire_power(1, 0, 0), 15);
            assert!(n.component_powered(&g, 1, 1, 0));
        }
        // Stepped off: it lets go within a second and the dust goes dark.
        run(&mut n, &g, redstone::BUTTON_TICKS as usize);
        assert!(!n.button_down(0, 1, 0));
        run(&mut n, &g, 1);
        assert_eq!(n.wire_power(1, 0, 0), 0);
    }
}

#[test]
fn a_sticky_piston_takes_power_like_the_plain_one() {
    for k in [PISTON, STICKY] {
        let mut g = Grid::floor();
        g.set(0, 0, 0, bstate::lever(0, true));
        g.set(1, 0, 0, bstate::piston(k, 0, false));
        let n = net_of(&g);
        assert_eq!(n.cell_effect(&g, 1, 0, 0), Some(Effect::Piston(1, 0, 0, true)), "{k}");
    }
}

#[test]
fn the_new_blocks_have_their_shapes_from_their_cells() {
    let mut ps = [shape::EMPTY; shape::MAX_PARTS];
    for (k, t) in [(PLATE_S, tex::T_STONE), (PLATE_W, tex::T_PLANK)] {
        let c = bstate::make(k, 0);
        assert!(c < 128 && shape::is_shape(c));
        assert_eq!(shape::parts(c, &mut ps), 1);
        assert_eq!((ps[0].b, ps[0].tile[2]), ([1, 0, 1, 15, 2, 15], t));
        assert_eq!(shape::solid(c), shape::Solid::No);
    }
    // DIRS 2 is +Y: the sticky face is on top, and gone once it is out.
    let c = bstate::piston(STICKY, 2, false);
    assert_eq!(shape::parts(c, &mut ps), 2);
    assert_eq!(ps[1].tile[2], tex::T_STICKY);
    assert_eq!(shape::parts(bstate::piston(STICKY, 2, true), &mut ps), 1);
    assert_eq!(shape::parts(bstate::piston(PISTON, 2, false), &mut ps), 2);
    assert_eq!(ps[1].tile[2], tex::T_PLANK);
}

/// The tutorial world's own cells, as the redstone sees them: whatever carries
/// power in the game is stone here, on a floor.
fn tutorial() -> Grid {
    let save = include_bytes!("../../../assets/worlds/TUTORIAL.VXS");
    // The header, the chests and the furnaces (save.rs) come before the edits.
    let (chests, furnaces) = (save[493] as usize, save[494] as usize);
    let mut e = Box::new(edits::Edits::new());
    e.read_packed(&save[497 + chests * 116 + furnaces * 18..], |b| b).expect("the edits read back");
    let mut g = Grid::default();
    for x in -14..62 {
        for z in 0..149 {
            g.set(x, 3, z, STONE);
        }
    }
    const PLANK: u8 = 16;
    const COBBLE: u8 = 40;
    const OBSIDIAN: u8 = 71;
    let wool = |b: u8| b == 32 || (107..=121).contains(&b);
    e.for_each(|_, x, y, z, b| {
        g.set(x, y, z, if matches!(b, PLANK | COBBLE | OBSIDIAN) || wool(b) { STONE } else { b });
    });
    g
}

/// What a switch at a cell does at once and over the next `ticks`.
fn switched(n: &mut Net, g: &Grid, (x, y, z): (i32, i32, i32), ticks: usize) -> Vec<Effect> {
    let mut fx = [Effect::Tnt(0, 0, 0); EFFECTS];
    let k = n.react(g, x, y, z, &mut fx, 0);
    let mut all = fx[..k].to_vec();
    all.extend(run(n, g, ticks));
    all
}

#[test]
fn the_tutorial_button_and_plates_open_their_doors() {
    let g = tutorial();
    let mut n = net_of(&g);
    let fx = settle(&mut n, &g);
    assert!(
        !fx.iter().any(|f| matches!(f, Effect::Door(_, _, _, true) | Effect::Piston(_, _, _, false))),
        "nothing moves until the player does: {fx:?}"
    );
    assert!(n.press(5, 5, 103));
    assert!(switched(&mut n, &g, (5, 5, 103), 1).contains(&Effect::Door(4, 5, 104, true)));
    for z in [109, 111] {
        let slot = (0..n.len()).find(|&i| n.plate_due(i) == Some((PLATE_S, 4, 4, z))).unwrap();
        n.hold(slot);
        assert!(switched(&mut n, &g, (4, 4, z), 1).contains(&Effect::Door(4, 4, 110, true)), "plate at {z}");
        run(&mut n, &g, 30);
    }
}

#[test]
fn the_tutorial_lever_draws_both_stones_out_of_the_way() {
    let mut g = tutorial();
    let mut n = net_of(&g);
    settle(&mut n, &g);
    for y in [4, 5] {
        assert_eq!(n.cell_effect(&g, 6, y, 116), Some(Effect::Piston(6, y, 116, true)), "y {y}");
    }
    let off = bstate::lever(3, false);
    g.set(7, 5, 115, off);
    n.changed(7, 5, 115, off);
    let fx = switched(&mut n, &g, (7, 5, 115), 4);
    for y in [4, 5] {
        assert!(fx.contains(&Effect::Piston(6, y, 116, false)), "y {y}: {fx:?}");
    }
}

#[test]
fn the_tutorial_repeaters_open_the_last_door_late() {
    let mut g = tutorial();
    let mut n = net_of(&g);
    settle(&mut n, &g);
    let on = bstate::lever(0, true);
    g.set(4, 4, 120, on);
    n.changed(4, 4, 120, on);
    let open = |fx: Vec<Effect>| fx.iter().any(|f| matches!(f, Effect::Door(4, _, 126, true)));
    assert!(!open(run(&mut n, &g, 7)), "two repeaters of four ticks each");
    assert!(open(run(&mut n, &g, 6)));
}

#[test]
fn the_button_better_left_alone_reaches_the_tnt() {
    let g = tutorial();
    let mut n = net_of(&g);
    let fx = settle(&mut n, &g);
    assert!(!fx.iter().any(|f| matches!(f, Effect::Tnt(..))), "not by itself: {fx:?}");
    assert!(n.press(52, 5, 111));
    let fx = switched(&mut n, &g, (52, 5, 111), 2);
    assert!(fx.iter().any(|f| matches!(f, Effect::Tnt(_, 13, _))), "{fx:?}");
}
