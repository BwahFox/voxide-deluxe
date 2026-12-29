//! What an agent playing the PC port sees instead of a picture: the block or
//! creature under the crosshair, the blocks around the player and every live
//! creature, dropped item, arrow and vehicle. PC only, read only, and filled
//! only while an agent is connected (`--agent-listen`). To remove it, delete
//! this file and its call in `agent_publish_frame`'s caller.

use crate::*;
use voxide_agent::{entity, Entity, View, VIEW_DOWN, VIEW_H, VIEW_R, VIEW_W};

static mut VIEW: View = View::new();

fn add(v: &mut View, class: u8, kind: u8, count: u16, x: i32, y: i32, z: i32) {
    if v.entity_count < v.entities.len() {
        v.entities[v.entity_count] = Entity { class, kind, count, x, y, z };
        v.entity_count += 1;
    }
}

pub(crate) fn publish(
    player: &Player,
    pick: &Pick,
    target: Option<usize>,
    menu: u8,
    open: usize,
) {
    if !psx_io::agent::active() {
        return;
    }
    let v = unsafe { &mut *core::ptr::addr_of_mut!(VIEW) };
    v.entity_count = 0;
    v.target_mob = -1;
    let mut i = 0;
    while i < mob::CAP {
        let m = mob::get(i);
        if m.alive {
            if target == Some(i) {
                v.target_mob = v.entity_count as i32;
            }
            add(v, entity::MOB, m.kind, 1, m.x, m.y, m.z);
        }
        i += 1;
    }
    i = 0;
    while i < MAX_DROPS {
        unsafe {
            if DROP_ITEM[i] != AIR && DROP_FLY[i] == 0 {
                add(v, entity::DROP, DROP_ITEM[i], DROP_N[i], DROP_X[i] >> 2, DROP_Y[i] >> 2, DROP_Z[i] >> 2);
            }
        }
        i += 1;
    }
    i = 0;
    while i < mob::arrow_cap() {
        let (alive, x, y, z) = mob::arrow_view(i);
        if alive {
            add(v, entity::ARROW, 0, 1, x, y, z);
        }
        i += 1;
    }
    i = 0;
    while let Some(found) = vehicle::agent_get(i) {
        if let Some((kind, x, y, z)) = found {
            add(v, entity::VEHICLE, kind, 1, x, y, z);
        }
        i += 1;
    }

    let mut slot = 0u8;
    while slot < bstate::SIGN_STATES {
        let l = |i| sign::line(slot, i);
        psx_io::agent::set_sign(bstate::sign(slot), &[l(0), l(1), l(2), l(3)]);
        slot += 1;
    }

    v.recipe = if menu == 1 { craft::agent_recipe(player) } else { None };
    v.open_count = 0;
    let mut put = |item: u8, count: u16| {
        v.open[v.open_count] = (item, count);
        v.open_count += 1;
    };
    unsafe {
        if menu == 2 && open < MAX_CHESTS {
            let mut k = 0;
            while k < inventory::CHEST_SLOTS {
                put(CHEST_INV[open][k].item, CHEST_INV[open][k].count as u16);
                k += 1;
            }
        } else if menu == 3 && open < MAX_FURNACES {
            // Input, fuel left in half-smelts, output.
            put(FURN_IN[open], FURN_IN_N[open]);
            put(FURN_FUEL_KIND[open], FURN_FUEL[open]);
            put(FURN_OUT[open], FURN_OUT_N[open]);
        }
    }

    v.hit = pick.hit;
    v.dist = pick.dist;
    v.at = [pick.bx, pick.by, pick.bz];
    v.place = [pick.px, pick.py, pick.pz];
    v.cell = if pick.hit { get_block_i32(pick.bx, pick.by, pick.bz) } else { AIR };

    v.origin = [
        world_to_block_x(player.x) - VIEW_R as i32,
        world_to_block_y(player.y) - VIEW_DOWN as i32,
        world_to_block_z(player.z) - VIEW_R as i32,
    ];
    let mut n = 0;
    let mut y = 0;
    while y < VIEW_H as i32 {
        let mut z = 0;
        while z < VIEW_W as i32 {
            let mut x = 0;
            while x < VIEW_W as i32 {
                v.cells[n] = get_block_i32(v.origin[0] + x, v.origin[1] + y, v.origin[2] + z);
                n += 1;
                x += 1;
            }
            z += 1;
        }
        y += 1;
    }
    psx_io::agent::publish_view(v);
}

/// While an agent plays, its sticks go through the demo codec exactly as
/// `make-demo` will put them (tools/voxide-tools), so the play and the demo
/// made of it are the same, frame for frame.
pub(crate) fn take_sticks(l: (i16, i16), r: (i16, i16)) -> ((i16, i16), (i16, i16)) {
    if !psx_io::agent::active() {
        return (l, r);
    }
    demo::FrameState::from_raw_sticks(0, l.0, l.1, r.0, r.1, 18, 12, 1).stick_vectors()
}

/// Names for every item and every cell value, once, before the first frame.
pub(crate) fn names() {
    let mut id = 0usize;
    while id < 256 {
        let b = id as u8;
        if inventory::is_valid_item(b) {
            psx_io::agent::set_item_name(b, block_name(b));
        }
        if bstate::valid(b) {
            psx_io::agent::set_cell_name(b, block_name(kind_of(b)), bstate::state_of(b));
        }
        id += 1;
    }
}
