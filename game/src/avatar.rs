//! The other player, seen from this one's view: the inventory's figure
//! (equip.rs) as a model of eleven boxes, turned to where they look.
//!
//! Each box is one depth slot: a convex box needs no order among its own faces
//! once the far ones are culled. Lengths are in half texels of the model, 64 to
//! its height, as in the figure.

// Nothing here is `optimize(size)`: that sends LLVM's delay-slot filler into a
// crash on this module.
use crate::*;

/// What the other seat's view needs to know about a player.
#[derive(Copy, Clone)]
struct Look {
    at: P,
    yaw: u16,
    pitch: i16,
    walk: u32,
    amp: u16,
    swing: u32,
    sneaking: bool,
    riding: bool,
    hurt: bool,
    held: u8,
    /// Tier + 1 of the helmet, chestplate, leggings and boots; 0 for none.
    armor: [u8; 4],
}

const NOBODY: Look = Look {
    at: (0, 0, 0),
    yaw: 0,
    pitch: 0,
    walk: 0,
    amp: 0,
    swing: 0,
    sneaking: false,
    riding: false,
    hurt: false,
    held: AIR,
    armor: [0; 4],
};
static mut LOOKS: [Look; 2] = [NOBODY; 2];

const FLATS: usize = 48;
const TEXTURED: usize = 4;
static mut FLAT: [[QuadFlat; FLATS]; RENDER_ARENAS] =
    [[EMPTY_FLAT; FLATS]; RENDER_ARENAS];
static mut TEX: [[QuadTexturedMaterial; TEXTURED]; RENDER_ARENAS] = [[EMPTY_QUAD; TEXTURED]; RENDER_ARENAS];
static mut FLAT_N: usize = 0;
static mut TEX_N: usize = 0;

type Rgb = (u8, u8, u8);
type P = (i32, i32, i32);
const SKIN: Rgb = (196, 142, 104);
const HAIR: Rgb = (74, 50, 30);
/// Seat 0 wears the figure's shirt; seat 1 a red one, to tell them apart.
const SHIRT: [Rgb; 2] = [(0, 150, 160), (184, 60, 52)];
const PANTS: Rgb = (58, 52, 140);
const SHOE: Rgb = (84, 84, 90);
const METAL: [Rgb; 2] = [(176, 176, 186), (84, 214, 204)];

/// World units in a half texel, Q8: 115 units (1.8 blocks) to 64.
const SCALE: i32 = 115 * 256 / 64;

/// Keep this pass's player for the other seat's view.
#[inline(never)]

pub fn publish(p: &Player, swing: u32) {
    let mut armor = [0u8; 4];
    let mut i = 0;
    while i < 4 {
        let st = unsafe { STOCK.armor[i] };
        if let (false, Some((tier, _))) = (st.is_empty(), armor_piece(st.item)) {
            armor[i] = tier as u8 + 1;
        }
        i += 1;
    }
    unsafe {
        LOOKS[duo::seat()] = Look {
            at: (p.x, p.y, p.z),
            yaw: p.yaw,
            pitch: p.pitch,
            walk: p.bob,
            amp: p.bob_amp,
            swing,
            sneaking: p.sneaking,
            riding: vehicle::riding() >= 0,
            hurt: p.hurt_cd > 0,
            held: p.selected,
            armor,
        };
    }
}

/// Still flinching from the last hit, as of that seat's last pass.
pub fn hurt(seat: usize) -> bool {
    unsafe { LOOKS[seat & 1].hurt }
}

/// A part's place: the joint it turns about, and by how much.
#[derive(Copy, Clone)]
struct Joint {
    x: i32,
    y: i32,
    z: i32,
    /// Sine and cosine (Q12) of the lift: positive swings what hangs below the
    /// joint forward, and what is in front of it up.
    s: i32,
    c: i32,
}

fn joint(x: i32, y: i32, z: i32, lift: i32) -> Joint {
    let a = (lift & 0x0FFF) as u16;
    Joint { x, y, z, s: sincos::sin_q12(a), c: sincos::cos_q12(a) }
}

/// A quad's outside faces the view (by its diagonals, on screen).
fn toward(v: &[(i16, i16); 4]) -> bool {
    let d = |a: (i16, i16), b: (i16, i16)| (a.0 as i32 - b.0 as i32, a.1 as i32 - b.1 as i32);
    let (a, b) = (d(v[3], v[0]), d(v[2], v[1]));
    a.0 * b.1 - a.1 * b.0 > 0
}

struct Model<'a> {
    cam: &'a Camera,
    at: P,
    sy: i32,
    cy: i32,
    hurt: bool,
}

impl Model<'_> {
    /// Where the point (x, y, z) from `j` is in the model.
    fn turn(j: &Joint, (x, y, z): P) -> P {
        (
            j.x + x,
            j.y + ((y * j.c + z * j.s) >> 12),
            j.z + ((z * j.c - y * j.s) >> 12),
        )
    }

    fn project(&self, j: &Joint, p: P) -> Option<Proj> {
        // Four bits more than the model's unit through the turn, so that a
        // slow swing does not step.
        let j16 = Joint { x: j.x * 16, y: j.y * 16, z: j.z * 16, ..*j };
        let (x, y, z) = Self::turn(&j16, (p.0 * 16, p.1 * 16, p.2 * 16));
        let (x, y, z) = ((x * SCALE) >> 8, (y * SCALE) >> 8, (z * SCALE) >> 8);
        let wx = (x * self.cy + z * self.sy) >> 16;
        let wz = (z * self.cy - x * self.sy) >> 16;
        project_world(self.cam, (self.at.0 + wx, self.at.1 + (y >> 4), self.at.2 + wz))
    }

    /// Which of the light's directions the model's face `dir` is nearest.
    fn shade(&self, dir: usize) -> Rgb {
        let along_x = self.sy.abs() > self.cy.abs();
        face_tint(match dir {
            2 | 3 => dir,
            0 | 1 if along_x => 4,
            0 | 1 => 0,
            _ if along_x => 0,
            _ => 4,
        })
    }

    fn tint(&self, c: Rgb, dir: usize) -> Rgb {
        let l = self.shade(dir);
        let m = |a: u8, b: u8| (a as u16 * b as u16 / 128).min(255) as u8;
        let c = if self.hurt { (c.0 / 2 + 120, c.1 / 2, c.2 / 2) } else { c };
        (m(c.0, l.0), m(c.1, l.1), m(c.2, l.2))
    }

    fn flat(&self, v: [(i16, i16); 4], c: Rgb, slot: usize) {
        unsafe {
            if FLAT_N < FLATS {
                let q = &mut FLAT[RENDER_ARENA][FLAT_N];
                *q = QuadFlat::new(v, c.0, c.1, c.2);
                OT[RENDER_ARENA].insert(slot, q as *mut QuadFlat as *mut u32, QuadFlat::WORDS);
                FLAT_N += 1;
            }
        }
    }

    fn textured(&self, v: [(i16, i16); 4], material: u8, tint: Rgb, slot: usize) {
        let bt = unsafe { &BLOCK_TEX };
        let (u, w) = tex::tile_uv(tex::material_tile(material));
        let mat = TextureMaterial::opaque(bt.clut[material as usize], bt.tpage, tint)
            .with_texture_window(TextureWindow::power_of_two_tile(u, w, 16, 16));
        unsafe {
            if TEX_N < TEXTURED {
                let q = &mut TEX[RENDER_ARENA][TEX_N];
                *q = QuadTexturedMaterial::with_material(v, [(0, 0), (16, 0), (0, 16), (16, 16)], mat);
                OT[RENDER_ARENA].insert(
                    slot,
                    q as *mut QuadTexturedMaterial as *mut u32,
                    QuadTexturedMaterial::WORDS,
                );
                TEX_N += 1;
            }
        }
    }

    /// Four points of a plane, and the slot of their mean depth.
    fn patch(&self, j: &Joint, p: [P; 4]) -> Option<([(i16, i16); 4], usize)> {
        let mut v = [(0i16, 0i16); 4];
        let mut z = 0;
        let mut i = 0;
        while i < 4 {
            let q = self.project(j, p[i])?;
            if q.z <= NEAR_Z {
                return None;
            }
            v[i] = (q.x, q.y);
            z += q.z;
            i += 1;
        }
        Some((v, depth_slot(z >> 2)))
    }

    /// A box between two corners, but for the faces in `hidden` (bit d for
    /// direction d). `block` gives it that block's faces instead of the
    /// colour; a `slot` of 0 is its own depth's.
    #[inline(never)]
    
    fn cuboid(&self, j: &Joint, lo: P, hi: P, look: (Rgb, u8), hidden: u8, slot: usize) -> Option<()> {
        let (c, block) = look;
        let mut p = [(0i16, 0i16); 8];
        let mut z = 0;
        let mut i = 0;
        while i < 8 {
            let q = self.project(
                j,
                (
                    if i & 1 == 0 { lo.0 } else { hi.0 },
                    if i & 2 == 0 { lo.1 } else { hi.1 },
                    if i & 4 == 0 { lo.2 } else { hi.2 },
                ),
            )?;
            if q.z <= NEAR_Z {
                return None;
            }
            p[i] = (q.x, q.y);
            z += q.z;
            i += 1;
        }
        let slot = if slot == 0 { depth_slot(z >> 3) } else { slot };
        // Top left, top right, bottom left, bottom right, seen from outside.
        const FACES: [[u8; 4]; 6] = [
            [3, 7, 1, 5],
            [6, 2, 4, 0],
            [6, 7, 2, 3],
            [0, 1, 4, 5],
            [7, 6, 5, 4],
            [2, 3, 0, 1],
        ];
        let mut dir = 0;
        while dir < 6 {
            let f = &FACES[dir];
            let v = [p[f[0] as usize], p[f[1] as usize], p[f[2] as usize], p[f[3] as usize]];
            let d = |a: (i16, i16), b: (i16, i16)| (a.0 as i32 - b.0 as i32, a.1 as i32 - b.1 as i32);
            let (a, b) = (d(v[3], v[0]), d(v[2], v[1]));
            if hidden & (1 << dir) == 0
                && toward(&v)
                && a.0.abs().max(b.0.abs()) < 1000
                && a.1.abs().max(b.1.abs()) < 500
            {
                if block != AIR {
                    self.textured(v, face_material(block, dir), self.shade(dir), slot);
                } else {
                    self.flat(v, self.tint(c, dir), slot);
                }
            }
            dir += 1;
        }
        Some(())
    }
}

/// What the arm at `j` carries: a block as a small cube, the rest as its icon
/// standing out of the fist.
fn hold(m: &Model, j: &Joint, item: u8) {
    if !held_flat(item) && item != BOW && inventory::tool_item_info(item).is_none() {
        m.cuboid(j, (-5, -29, 3), (5, -19, 13), (SKIN, item), 0, 0);
        return;
    }
    let icon = [(0, -8, 0), (0, -8, 20), (0, -28, 0), (0, -28, 20)];
    if let Some((v, slot)) = m.patch(j, icon) {
        let l = face_tint(2);
        let c = match inventory::tool_item_info(item) {
            Some((_, tier)) => tool_tint(tier),
            None => armor_piece(item).map_or((128, 128, 128), |(t, _)| armor_tint(t)),
        };
        let s = |a: u8, b: u8| (a as u16 * b as u16 / 128).min(255) as u8;
        m.textured(v, icon_material(item), (s(c.0, l.0), s(c.1, l.1), s(c.2, l.2)), slot);
    }
}

/// Where on this view the name over the other player's head goes (the middle of
/// its foot), if it is to be seen.
static mut TAG: Option<(i16, i16)> = None;
/// How far off a name is read, along the ground. Past the view, and through walls:
/// it is how two players find each other.
const TAG_REACH: i32 = 30 * BLOCK;
/// Over the feet: the model's height and a little.
const TAG_UP: i32 = 138;

/// Where the other player is, for the locator bar: along the bar (-256 to 256,
/// its ends being to the side and anywhere behind), blocks up, and near or not.
static mut LOCATOR: Option<(i32, i32, bool)> = None;
/// Nearer than this the locator's mark is the large one.
const LOCATOR_NEAR: i32 = 48;

/// Work out `LOCATOR`. It hides whoever sneaks, as the name does.
#[inline(never)]
fn find_locator(cam: &Camera, l: &Look) {
    if l.sneaking || world::dim_of(world_to_block_x(l.at.0)) != world::dimension() {
        return;
    }
    let (mut dx, mut dz) = (l.at.0 - cam.x, l.at.2 - cam.z);
    // Far apart the turn below would not fit 32 bits.
    let far = dx.abs() > 1 << 17 || dz.abs() > 1 << 17;
    if far {
        (dx, dz) = (dx >> 8, dz >> 8);
    }
    let x = (dx * cam.cy - dz * cam.sy) >> 12;
    let z = (dx * cam.sy + dz * cam.cy) >> 12;
    let along = if z > 0 {
        (x << 8) / (x.abs() + z)
    } else if x < 0 {
        -256
    } else {
        256
    };
    let near = !far && dx.abs().max(dz.abs()) < LOCATOR_NEAR * BLOCK;
    // From eye to feet is not a difference in height.
    let up = (l.at.1 + 104 - cam.y) / BLOCK;
    unsafe { LOCATOR = Some((along, up, near)) };
}

/// The locator bar of Minecraft 1.21.6: the other player's mark, in the colour
/// of his shirt, on the experience bar. An arrow if he is well above or below.
#[inline(never)]
pub fn draw_locator() {
    let Some((along, up, near)) = (unsafe { LOCATOR }) else { return };
    let x = HOTBAR_X0 + HOTBAR_W / 2 + (along * (HOTBAR_W as i32 / 2 - 3) / 256) as i16;
    let y = HUD_XP_Y + 1;
    let (cr, cg, cb) = [(60, 220, 230), (250, 90, 80)][duo::seat() ^ 1];
    let h = if near { 2 } else { 1 };
    if up.abs() < 4 {
        rect(x - h - 1, y - h - 1, h * 2 + 3, h * 2 + 3, 0, 0, 0);
        rect(x - h, y - h, h * 2 + 1, h * 2 + 1, cr, cg, cb);
        return;
    }
    // Three steps from the point to the foot.
    let to_foot = if up > 0 { 1 } else { -1 };
    let mut pass = 0;
    while pass < 2 {
        let edge = 1 - pass;
        let mut i = 0i16;
        while i < 3 {
            let cy = y + (i - 1) * 2 * to_foot;
            let (w, c) = (i + edge, if pass == 0 { (0, 0, 0) } else { (cr, cg, cb) });
            rect(x - w, cy - 1 - edge, w * 2 + 1, 2 + edge * 2, c.0, c.1, c.2);
            i += 1;
        }
        pass += 1;
    }
}

/// Work out `TAG`. Not `project_world`, which ends at the far plane.
#[inline(never)]
fn find_tag(cam: &Camera, l: &Look) {
    if l.sneaking || world::dim_of(world_to_block_x(l.at.0)) != world::dimension() {
        return;
    }
    let (dx, dy, dz) = (l.at.0 - cam.x, l.at.1 + TAG_UP - cam.y, l.at.2 - cam.z);
    if dx.abs() > TAG_REACH || dz.abs() > TAG_REACH || dx * dx + dz * dz > TAG_REACH * TAG_REACH {
        return;
    }
    let x = (dx * cam.cy - dz * cam.sy) >> 12;
    let z1 = (dx * cam.sy + dz * cam.cy) >> 12;
    let y = (dy * cam.cp - z1 * cam.sp) >> 12;
    let z = (dy * cam.sp + z1 * cam.cp) >> 12;
    if z < 2 * NEAR_Z {
        return;
    }
    let a = (cam.roll & 0x0FFF) as u16;
    let (s, c) = (sincos::sin_q12(a), sincos::cos_q12(a));
    let (x, y) = ((c * x + s * y) >> 12, (c * y - s * x) >> 12);
    let px = proj_cx() as i32 + x * PROJ_H / z;
    let py = mid_y() as i32 - y * PROJ_H / z;
    // A name is at most 68 pixels by 12.
    if px > -34 && px < screen_w() as i32 + 34 && py > 0 && py < screen_h() as i32 + 12 {
        unsafe { TAG = Some((px as i16, py as i16)) };
    }
}

/// The other player's name over his head: always whole letters, whatever the
/// distance and the UI's scale, on a dark glass box.
#[inline(never)]
pub fn draw_tag(font: &FontAtlas) {
    let Some((x, y)) = (unsafe { TAG }) else { return };
    let name = profiles::name(duo::seat() ^ 1);
    if name.is_empty() {
        return;
    }
    let w = name.len() as i16 * 8;
    let (l, t) = (x - w / 2, y - 10);
    let mat = TextureMaterial::blended(0, 0, (0, 0, 0), BlendMode::Average);
    ui_packet(&[
        mat.draw_mode_word(),
        mat.texture_window_word(),
        packet::FLAT_QUAD | packet::SEMI_TRANSPARENT,
        xy(l - 2, t - 1),
        xy(l + w + 2, t - 1),
        xy(l - 2, t + 9),
        xy(l + w + 2, t + 9),
    ]);
    let _ = font.emit_text_packets(l, t, name, (128, 128, 128), ui_packet);
}

/// Draw the other seat's player.
#[inline(never)]

pub fn render(cam: &Camera) {
    unsafe {
        FLAT_N = 0;
        TEX_N = 0;
        TAG = None;
        LOCATOR = None;
    }
    let who = duo::seat() ^ 1;
    if !duo::alive(who) {
        return;
    }
    let l = unsafe { LOOKS[who] };
    find_tag(cam, &l);
    find_locator(cam, &l);
    let (dx, dy, dz) = (l.at.0 - cam.x, l.at.1 - cam.y, l.at.2 - cam.z);
    let reach = FAR_Z + BLOCK;
    if dx.abs() > reach || dz.abs() > reach || dy.abs() > reach * 2 {
        return;
    }
    // Behind the view: nothing to project.
    if (dx * cam.sy + dz * cam.cy) >> 12 < -BLOCK && cam.cp > 2048 {
        return;
    }
    let mut under = mob::get(0);
    under.kind = mob::ZOMBIE;
    (under.x, under.y, under.z) = l.at;
    scene::load_translation(Vec3I32::new(0, 0, 0));
    render_mob_shadow(cam, under, 20);

    let m = Model {
        cam,
        at: l.at,
        sy: sincos::sin_q12(l.yaw & 0x0FFF),
        cy: sincos::cos_q12(l.yaw & 0x0FFF),
        hurt: l.hurt,
    };
    let worn = |i: usize, bare: Rgb| match l.armor[i] {
        0 => bare,
        t => METAL[(t as usize - 1) & 1],
    };
    let (shirt, pants, shoe) = (worn(1, SHIRT[who]), worn(2, PANTS), worn(3, SHOE));

    // The legs step in time with the distance walked; the arms against them.
    let gait = (sincos::sin_q12(((l.walk * 22) & 0x0FFF) as u16) * l.amp as i32 / 256 * 480) >> 12;
    let hip = if l.riding { 12 } else { 24 };
    let lean = if l.sneaking && !l.riding { 340 } else { 0 };
    let hip = if lean != 0 { hip - 3 } else { hip };
    // The back turns about the hips, forward: a lift of its top the other way.
    let back = joint(0, hip, 0, -lean);
    let (_, neck_y, neck_z) = Model::turn(&back, (0, 24, 0));

    let mut k = 0;
    while k < 2 {
        let side = if k == 0 { -1 } else { 1 };
        let x = (4 * side, 12 * side);
        // Legs.
        let lift = if l.riding { 940 } else { gait * side };
        let j = joint(x.0, hip, 0, lift);
        let short = if lean != 0 { 3 } else { 0 };
        m.cuboid(&j, (-4, -18, -4), (4, 0, 4), (pants, AIR), 1 << 3, 0);
        m.cuboid(&j, (-4, -24 + short, -4), (4, -18, 4), (shoe, AIR), 1 << 2, 0);
        // Arms: the right one carries, and strikes.
        let mut lift = -gait * side;
        if side > 0 {
            lift = if l.held != AIR { 200 + lift / 2 } else { lift };
            let t = l.swing.min(SWING_TICKS) * 2048 / SWING_TICKS;
            lift += (sincos::sin_q12(t as u16) * 1000) >> 12;
        }
        let j = joint(x.1, neck_y, neck_z, lift);
        if side > 0 && l.held != AIR {
            hold(&m, &j, l.held);
        }
        m.cuboid(&j, (-4, -24, -4), (4, -18, 4), (SKIN, AIR), 1 << 2, 0);
        m.cuboid(&j, (-4, -18, -4), (4, 0, 4), (shirt, AIR), 1 << 3, 0);
        k += 1;
    }
    m.cuboid(&back, (-8, 0, -4), (8, 24, 4), (shirt, AIR), 0, 0);

    // The head nods with the look. What lies on it goes into its slot first,
    // for the list draws the newest first.
    let neck = joint(0, neck_y, neck_z, i32::from(l.pitch).clamp(-900, 900));
    let hat = worn(0, HAIR);
    let deep = if l.armor[0] != 0 { 8 } else { 11 };
    let Some(mid) = m.project(&neck, (0, 8, 0)) else { return };
    let slot = depth_slot(mid.z);
    let brow = m.patch(&neck, [(8, 16, 8), (-8, 16, 8), (8, 0, 8), (-8, 0, 8)]);
    if brow.is_some_and(|(v, _)| toward(&v)) {
        let mut e = 0;
        while e < 2 {
            let s = if e == 0 { -1 } else { 1 };
            let eye = |a: i32, b: i32| {
                let (a, b) = (a * s, b * s);
                let (l, r) = (a.max(b), a.min(b));
                [(l, 8, 8), (r, 8, 8), (l, 5, 8), (r, 5, 8)]
            };
            if let Some((v, _)) = m.patch(&neck, eye(2, 4)) {
                m.flat(v, m.tint((70, 60, 130), 4), slot);
            }
            if let Some((v, _)) = m.patch(&neck, eye(4, 6)) {
                m.flat(v, m.tint((240, 240, 240), 4), slot);
            }
            e += 1;
        }
        if let Some((v, _)) = m.patch(&neck, [(2, 4, 8), (-2, 4, 8), (2, 3, 8), (-2, 3, 8)]) {
            m.flat(v, m.tint((150, 96, 70), 4), slot);
        }
    }
    m.cuboid(&neck, (-8, deep, -8), (8, 16, 8), (hat, AIR), 1 << 3, slot);
    m.cuboid(&neck, (-8, 0, -8), (8, deep, 8), (SKIN, AIR), 1 << 2, slot);
}
