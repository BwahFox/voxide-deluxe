//! The fishing rod: cast, watch the float, pull when it dips.
//!
//! Java's rules (minecraft.wiki/w/Fishing): a bite comes 5 to 30 seconds after
//! the cast. For the last moments a wake runs across the water to the float,
//! then the float is pulled under, and the line has to come in before the fish
//! lets go. Two seconds here, Java's one to two.
//!
//! What a line does is kept by seat rather than swapped with the rest of a
//! player (duo.rs), so that each player sees the other's float.

use crate::*;

const SEATS: usize = if duo::ON { duo::MAX } else { 1 };
/// Sim ticks the fish holds on, and the wake before it.
const HOLD: u16 = units::java_ticks(40) as u16;
const WAKE: u16 = units::java_ticks(50) as u16;
/// How far the rod throws, in blocks, and how far off the float may get.
const THROW: i32 = 12;
const LEASH: i32 = 20;

#[derive(Copy, Clone)]
struct Line {
    out: bool,
    bite: bool,
    /// Ticks until the bite, or until the fish lets go.
    left: u16,
    /// Where the wake comes from.
    from: u16,
    /// The float, on the water.
    at: (i32, i32, i32),
}
const IN: Line = Line { out: false, bite: false, left: 0, from: 0, at: (0, 0, 0) };
static mut LINES: [Line; SEATS] = [IN; SEATS];
/// The first cast says what to look for.
static mut TOLD: bool = false;

pub fn reset() {
    unsafe { LINES = [IN; SEATS] };
}

fn say(text: &'static str, ticks: u32) {
    unsafe {
        EQUIP_MSG = text;
        EQUIP_T = ticks as _;
    }
}

fn wait() -> (u16, u16) {
    let r = world_rand();
    (units::java_ticks(100 + (r % 501) as i32) as u16, (r >> 4) as u16 & 4095)
}

fn splash(at: (i32, i32, i32), n: u32, spread: i32) {
    spawn_particles(at.0, at.1 + 8, at.2, (206, 226, 250), n, world_rand(), spread);
}

/// The water the player looks at, no farther than the rod throws.
fn aim(p: &Player) -> Option<(i32, i32, i32)> {
    let (yaw, pitch) = (p.yaw, (p.pitch as i32 & 0x0FFF) as u16);
    let (cp, sp) = (sincos::cos_q12(pitch), sincos::sin_q12(pitch));
    let dir = ((sincos::sin_q12(yaw) * cp) >> 12, sp, (sincos::cos_q12(yaw) * cp) >> 12);
    let mut d = 0;
    while d < THROW * BLOCK {
        let (x, y, z) = (
            p.x + ((dir.0 * d) >> 12),
            p.y + EYE_HEIGHT + ((dir.1 * d) >> 12),
            p.z + ((dir.2 * d) >> 12),
        );
        let (bx, by, bz) = (world_to_block_x(x), world_to_block_y(y), world_to_block_z(z));
        let b = get_block_i32(bx, by, bz);
        if is_water(b) {
            return Some((x, (by + 1) * BLOCK, z));
        }
        if b != AIR && !world::is_cross_plant(b) {
            return None;
        }
        d += 12;
    }
    None
}

/// A frame of the rod: `press` is a fresh press of the use button that nothing
/// else took.
#[inline(never)]
#[optimize(size)]
pub fn update(p: &mut Player, press: bool, ticks: u32) {
    let line = unsafe { &mut LINES[duo::seat() % SEATS] };
    if p.selected != FISHING_ROD {
        *line = IN;
        return;
    }
    if !line.out {
        if press {
            if let Some(at) = aim(p) {
                let (left, from) = wait();
                *line = Line { out: true, bite: false, left, from, at };
                splash(at, 6, 3);
                sfx::splash();
                if !unsafe { TOLD } {
                    unsafe { TOLD = true };
                    say("PULL WHEN THE FLOAT DIPS", 240);
                }
            } else {
                say("AIM AT WATER", 90);
            }
        }
        return;
    }
    let (x, y, z) = line.at;
    let far = (p.x - x).abs().max((p.z - z).abs()) > LEASH * BLOCK;
    if far || !is_water(get_block_i32(world_to_block_x(x), world_to_block_y(y - 1), world_to_block_z(z))) {
        *line = IN;
        return;
    }
    if press {
        if line.bite {
            splash(line.at, 10, 5);
            sfx::pickup();
            inv_give(RAW_FISH, 1);
            wear_item(p, FISHING_ROD);
            say("CAUGHT A FISH", 90);
        } else {
            sfx::blip();
        }
        *line = IN;
        return;
    }
    let mut n = 0;
    while n < ticks {
        n += 1;
        line.left = line.left.saturating_sub(1);
        if line.left == 0 && !line.bite {
            line.bite = true;
            line.left = HOLD;
            splash(line.at, 14, 5);
            sfx::splash();
            say("A BITE! PULL!", HOLD as u32);
        } else if line.left == 0 {
            line.bite = false;
            (line.left, line.from) = wait();
            say("IT GOT AWAY", 90);
        } else if line.bite {
            if line.left % 12 == 0 {
                splash(line.at, 3, 3);
            }
        } else if line.left < WAKE && line.left % 5 == 0 {
            // From three and a half blocks out to the float.
            let r = line.left as i32 * 3 / 2;
            let at = (
                x + ((sincos::sin_q12(line.from) * r) >> 12),
                y,
                z + ((sincos::cos_q12(line.from) * r) >> 12),
            );
            splash(at, 2, 1);
        }
    }
}

/// The floats, among the mobs' packets.
#[inline(never)]
#[optimize(size)]
pub fn render(cam: &Camera, count: &mut usize) {
    let mut s = 0;
    while s < SEATS {
        let line = unsafe { LINES[s] };
        s += 1;
        if !line.out {
            continue;
        }
        let at = float(&line);
        let (Some(low), Some(top)) =
            (project_world(cam, at), project_world(cam, (at.0, at.1 + 12, at.2)))
        else {
            continue;
        };
        if low.z < GTE_NEAR as i32 || low.z >= far::z() || *count + 2 > MAX_MOB_QUADS {
            continue;
        }
        let h = (low.y - top.y).max(4);
        let w = (h / 2).max(2);
        let l = face_tint(2);
        let lit = |c: u32, l: u8| (c * l as u32 / 128).min(255) as u8;
        // In front of the water it floats on.
        let slot = depth_slot((low.z - BLOCK).max(1));
        let mid = low.y - h / 2;
        // With a fish on it only the red tip is above the water.
        let parts = if line.bite {
            [(mid, low.y, (214, 40, 34)), (low.y, low.y, (0, 0, 0))]
        } else {
            [(low.y - h, mid, (214, 40, 34)), (mid, low.y, (236, 236, 236))]
        };
        for (y0, y1, c) in parts {
            let v = [(low.x - w, y0), (low.x + w, y0), (low.x - w, y1), (low.x + w, y1)];
            unsafe {
                let q = &mut MOB_QUADS[RENDER_ARENA][*count];
                *q = QuadFlat::new(v, lit(c.0, l.0), lit(c.1, l.1), lit(c.2, l.2));
                OT[RENDER_ARENA].insert(slot, q as *mut QuadFlat as *mut u32, QuadFlat::WORDS);
            }
            *count += 1;
        }
    }
}

/// The float rides the water, and goes under with a fish on it.
fn float(line: &Line) -> (i32, i32, i32) {
    let t = unsafe { SIM_TICK };
    let ride = if line.bite {
        (sincos::sin_q12((t * 300 & 4095) as u16) >> 10) - 3
    } else {
        sincos::sin_q12((t * 40 & 4095) as u16) >> 11
    };
    (line.at.0, line.at.1 + ride, line.at.2)
}

/// This player's line, from the tip of the rod in their hand to the float.
/// False when it is not out.
#[inline(never)]
#[optimize(size)]
pub fn draw_line(cam: &Camera) -> bool {
    let line = unsafe { LINES[duo::seat() % SEATS] };
    if !line.out {
        return false;
    }
    let at = float(&line);
    let c = camera_space_world(cam, (at.0, at.1 + if line.bite { 5 } else { 10 }, at.2));
    let b = ClipVert { x: c.0, y: c.1, z: c.2, ..EMPTY_CLIP_VERT };
    // The tip on the screen, carried out to just past the near plane.
    let z = GTE_NEAR as i32 + 8;
    let tx = (227 + hand_dx() - screen_w() / 2) as i32;
    // The hand sways (draw_held_item).
    let sway = (sincos::sin_q12((unsafe { SIM_TICK } * 18 & 4095) as u16) >> 9) as i16;
    let ty = (131 + hand_dy() + sway - if duo::ON { duo::height() / 2 } else { 120 }) as i32;
    let a = ClipVert { x: tx * z / PROJ_H, y: ty * z / PROJ_H, z, ..EMPTY_CLIP_VERT };
    if let Some((a, b)) = clip_line_segment(a, b) {
        let (a, b) = (clip_project(&a), clip_project(&b));
        // A little slack, until a fish pulls it straight.
        let sag = if line.bite { 0 } else { ((b.x - a.x).abs() / 10).min(8) + 2 };
        let m = ((a.x + b.x) / 2, (a.y + b.y) / 2 + sag);
        ui_line_raw(a.x, a.y, m.0, m.1, 200, 200, 200);
        ui_line_raw(m.0, m.1, b.x, b.y, 200, 200, 200);
    }
    true
}
