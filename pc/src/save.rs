//! Memory-card world save, byte-for-byte compatible with game/src/save.rs.
//!
//! Payload: `VOXS` + u16 version 31, then the player, 36 slot stacks + armor
//! + off-hand, containers, the edits, signs and the optional vehicle tail. v31
//! keeps the edits in compressed pages, read and written by the game's own
//! code; v28 to v30 share an older layout of packed world-box/line/ribbon
//! records. The reader takes v30, v29, v28, v26 and v25 -- v25 stays one release longer than
//! the rolling window because the committed demo snapshots are still v25. v27
//! was never released and rewrote the packed edit section, so it is refused
//! rather than half-read; older saves go through docs/SAVE-CONVERSION.md.

use crate::card::CardFile;
use crate::inventory::{self, CHEST_SLOTS_BYTES, PLAYER_SLOTS_BYTES};
use crate::signs::Signs;
use crate::store::EditStore;
use crate::{bstate, edits::pages::Store, edits::Edits, mode, AIR, BLOCK_KINDS, MAX_CHESTS, MAX_FURNACES, TAMED_CAP};

pub const MAGIC: [u8; 4] = *b"VOXS";
pub const VERSION: u16 = 31;
pub const NAME_BYTES: usize = 8;
pub const MAX_WORLD_SLOTS: usize = 99;
pub const SETTINGS_FILE: &str = "BESLES-00000VOXSET1";
pub const SETTINGS_TITLE: &str = "VoXide Settings";

/// Can this build read a payload written as `ver`? v31 plus the released
/// formats in the window (v30, v29, v28, v26, v25), matching game/src/save.rs.
pub const fn readable(ver: u16) -> bool {
    matches!(ver, 25 | 26 | 28 | 29 | 30 | VERSION)
}

pub fn world_name(slot: u8) -> [u8; psx_mc::MAX_NAME_LEN] {
    let mut out = *b"BESLES-00000VOXIDE00";
    let n = slot as usize + 1;
    out[18] = b'0' + (n / 10) as u8;
    out[19] = b'0' + (n % 10) as u8;
    out
}

pub fn world_slot_of(name: &str) -> Option<u8> {
    let b = name.as_bytes();
    if b.len() != psx_mc::MAX_NAME_LEN || &b[..18] != b"BESLES-00000VOXIDE" {
        return None;
    }
    let d0 = b[18].checked_sub(b'0')?;
    let d1 = b[19].checked_sub(b'0')?;
    if d0 > 9 || d1 > 9 {
        return None;
    }
    let n = d0 as u16 * 10 + d1 as u16;
    if n == 0 || n > MAX_WORLD_SLOTS as u16 {
        None
    } else {
        Some((n - 1) as u8)
    }
}

pub fn default_world_name(slot: u8) -> [u8; NAME_BYTES] {
    let n = slot as usize + 1;
    [
        b'W',
        b'O',
        b'R',
        b'L',
        b'D',
        b' ',
        b'0' + (n / 10) as u8,
        b'0' + (n % 10) as u8,
    ]
}

pub fn clean_name(mut name: [u8; NAME_BYTES]) -> [u8; NAME_BYTES] {
    for b in &mut name {
        if !(0x20..=0x7E).contains(b) {
            *b = b' ';
        }
    }
    name
}

pub fn clean_name_str(name: &[u8; NAME_BYTES]) -> String {
    let n = clean_name(*name);
    String::from_utf8_lossy(&n).trim_end().to_string()
}

/// The label the console's memory-card manager lists a world file under: the
/// world's own eight-character name, trailing spaces trimmed, and the file's
/// two-digit number (GTA2 titles each save with the player's name and a
/// number). Byte-identical to `save::world_title` in game/src/save.rs.
pub fn world_title(name: &[u8; NAME_BYTES], slot: u8) -> String {
    let n = clean_name(*name);
    let mut len = NAME_BYTES;
    while len > 0 && n[len - 1] == b' ' {
        len -= 1;
    }
    let mut out = if len == 0 {
        b"WORLD".to_vec()
    } else {
        n[..len].to_vec()
    };
    let num = slot as u16 + 1;
    out.push(b' ');
    out.push(b'0' + (num / 10) as u8);
    out.push(b'0' + (num % 10) as u8);
    // clean_name keeps every byte printable ASCII, and the number is two digits.
    String::from_utf8_lossy(&out).into_owned()
}

/// The eight-byte world name stored in a payload (spaces for pre-v17 saves).
pub fn payload_name(buf: &[u8]) -> [u8; NAME_BYTES] {
    let mut n = [b' '; NAME_BYTES];
    if buf.len() >= OFF_NAME + NAME_BYTES {
        n.copy_from_slice(&buf[OFF_NAME..OFF_NAME + NAME_BYTES]);
    }
    clean_name(n)
}

#[derive(Copy, Clone, Debug)]
pub struct Wolf {
    pub dim: u8,
    pub hp: i16,
    pub x: i32,
    pub y: i32,
    pub z: i32,
    pub sit: bool,
}
pub const NO_WOLF: Wolf = Wolf {
    dim: 0,
    hp: 1,
    x: 0,
    y: 0,
    z: 0,
    sit: false,
};

#[derive(Copy, Clone)]
pub struct Chest {
    pub x: i32,
    pub y: i32,
    pub z: i32,
    pub dim: u8,
    pub slots: [inventory::ItemStack; inventory::CHEST_SLOTS],
}
impl Chest {
    pub fn blank() -> Self {
        Self {
            x: 0,
            y: 0,
            z: 0,
            dim: 0,
            slots: [inventory::ItemStack::EMPTY; inventory::CHEST_SLOTS],
        }
    }
}

#[derive(Copy, Clone)]
pub struct Furnace {
    pub x: i32,
    pub y: i32,
    pub z: i32,
    pub dim: u8,
    pub input: u8,
    pub output: u8,
    pub input_n: u16,
    pub fuel: u16,
    /// Fuel item id in the reserved pad byte (0/coal/wood/planks; 0 reads as
    /// coal in the game). Kept so PC saves stay byte-compatible with the PS1.
    pub fuel_kind: u8,
    pub output_n: u16,
    pub progress: u16,
}
impl Furnace {
    pub fn blank() -> Self {
        Self {
            x: 0,
            y: 0,
            z: 0,
            dim: 0,
            input: AIR,
            output: AIR,
            input_n: 0,
            fuel: 0,
            fuel_kind: crate::COAL_ORE,
            output_n: 0,
            progress: 0,
        }
    }
}

/// An item id, or nothing if no item has it.
fn normalize_item(item: u8) -> u8 {
    if inventory::is_valid_item(item) {
        item
    } else {
        AIR
    }
}

/// Player state saved on the card, plus the runtime fields the PC game uses.
/// The inventory is the shared real-slot model (`inventory::SlotInventory`):
/// 36 stacks (9 hotbar + 27 storage), 4 armor slots and an off-hand stack.
#[derive(Clone)]
pub struct Player {
    // --- saved ---
    pub x: i32,
    pub y: i32,
    pub z: i32,
    pub yaw: u16,
    pub health: i32,
    pub food: i32,
    pub efficiency: u8,
    pub xp: i32,
    pub sharpness: u8,
    pub protection: u8,
    pub food_items: i32,
    pub saturation: i32,
    pub exhaustion: i32,
    pub stock: inventory::SlotInventory,
    /// Cached item kind of the selected hotbar stack.
    pub selected: u8,
    // --- runtime (not saved, or saved elsewhere) ---
    pub pitch: i16,
    /// Sub-angle fractional accumulator (Q8 fraction), matching PS1 look.
    pub yaw_frac: i32,
    pub pitch_frac: i32,
    pub vy: i32,
    pub on_ground: bool,
    pub fly: bool,
    pub fall_peak: i32,
    pub sneaking: bool,
    pub sprinting: bool,
    pub saturation_default: bool,
    // --- runtime survival / combat (not saved) ---
    pub air: i32,
    pub burn: i32,
    pub hurt_cd: i32,
    pub hazard_t: i32,
    pub last_hurt: i32,
    pub eff_speed: i16,
    pub eff_strength: i16,
    pub eff_regen: i16,
    pub eff_fire: i16,
    pub attack_t: u16,
    pub regen_tick: u16,
    pub heal_frac: i32,
}

impl Player {
    pub fn new_at(x: i32, y: i32, z: i32) -> Self {
        Self {
            x,
            y,
            z,
            yaw: 0,
            health: crate::MAX_HEALTH,
            food: crate::MAX_FOOD,
            efficiency: 0,
            xp: 0,
            sharpness: 0,
            protection: 0,
            food_items: 0,
            saturation: 500,
            exhaustion: 0,
            stock: inventory::SlotInventory::new(),
            selected: AIR,
            pitch: 0,
            yaw_frac: 0,
            pitch_frac: 0,
            vy: 0,
            on_ground: true,
            fly: false,
            fall_peak: y,
            sneaking: false,
            sprinting: false,
            saturation_default: true,
            air: crate::units::secs(15),
            burn: 0,
            hurt_cd: 0,
            hazard_t: 0,
            last_hurt: 0,
            eff_speed: 0,
            eff_strength: 0,
            eff_regen: 0,
            eff_fire: 0,
            attack_t: 0,
            regen_tick: 0,
            heal_frac: 0,
        }
    }

    pub fn held_stack(&self) -> inventory::ItemStack {
        self.stock.selected_stack()
    }

    pub fn held_item(&self) -> u8 {
        self.held_stack().item
    }

    pub fn held_tool(&self) -> (u8, u8) {
        inventory::tool_item_info(self.held_item()).unwrap_or((crate::TOOL_NONE, 0))
    }

    pub fn tool_tier(&self, class: u8) -> u8 {
        let (c, tier) = self.held_tool();
        if c == class {
            tier
        } else {
            0
        }
    }

    pub fn has_tool(&self, class: u8) -> bool {
        self.stock
            .slots
            .iter()
            .any(|s| !s.is_empty() && inventory::tool_item_info(s.item).map_or(false, |(c, _)| c == class))
    }

    pub fn inv_count(&self, item: u8) -> u16 {
        self.stock.count_item(normalize_item(item))
    }

    /// PS1 reset_game_state starter kit.
    pub fn give_starter_kit(&mut self) {
        for (item, n) in [
            (DIRT_NUM, 16u8),
            (SEEDS_NUM, 6),
            (BOW_NUM, 1),
            (ARROW_NUM, 8),
            (BUCKET_NUM, 1),
        ] {
            let _ = self.inv_give(item, n as u16);
        }
        self.stock.set_selected(0);
        self.hotbar_sync();
    }

    /// Kept as a no-op: every item now goes to the first free slot itself.
    pub fn hotbar_add(&mut self, _item: u8) {}

    pub fn hotbar_sync(&mut self) {
        self.selected = self.stock.selected_stack().item;
    }

    /// Add items into real stacks; returns how many did not fit (the caller
    /// drops overflow on the ground).
    pub fn inv_give(&mut self, item: u8, n: u16) -> u16 {
        if n == 0 {
            return 0;
        }
        let item = normalize_item(item);
        if item == AIR || !inventory::is_valid_item(item) {
            return n;
        }
        let max = inventory::item_max_stack(item) as u16;
        if max == 0 {
            return n;
        }
        let mut left = n;
        while left > 0 {
            let take = left.min(max) as u8;
            let rem = self.stock.add_stack(inventory::ItemStack::new(item, take));
            let placed = take as u16 - rem.count as u16;
            left -= placed;
            if placed == 0 {
                break;
            }
        }
        crate::shim::note_dirty();
        left
    }

    /// Add a stack preserving durability; returns the leftover stack.
    pub fn inv_give_stack(&mut self, st: inventory::ItemStack) -> inventory::ItemStack {
        if st.is_empty() {
            return inventory::ItemStack::EMPTY;
        }
        crate::shim::note_dirty();
        self.stock.add_stack(st)
    }

    pub fn inv_take(&mut self, item: u8) -> bool {
        if mode::creative() {
            return true;
        }
        let item = normalize_item(item);
        if item != AIR && self.stock.remove_item(item, 1) > 0 {
            self.hotbar_sync();
            crate::shim::note_dirty();
            true
        } else {
            false
        }
    }

    /// Damage the held durable item by one use. Returns true when it broke.
    pub fn damage_held_item(&mut self, uses: u16) -> bool {
        let mut st = self.stock.selected_stack();
        if st.is_empty() {
            return false;
        }
        let broke = st.damage(uses);
        *self.stock.selected_stack_mut() = if broke {
            inventory::ItemStack::EMPTY
        } else {
            st
        };
        self.hotbar_sync();
        broke
    }
}

const DIRT_NUM: u8 = 2;
const SEEDS_NUM: u8 = 27;
const BOW_NUM: u8 = 30;
const ARROW_NUM: u8 = 31;
const BUCKET_NUM: u8 = 34;

/// Everything in one memory-card world file.
pub struct WorldSave {
    pub player: Player,
    pub dim: u8,
    pub dragon_slain: bool,
    pub seed: i32,
    pub respawn_bx: i32,
    pub respawn_bz: i32,
    pub day: u32,
    pub wolves: [Wolf; TAMED_CAP],
    pub n_wolves: usize,
    pub weather_flags: u8,
    pub rain_t: u32,
    pub thunder_t: u32,
    pub clear_t: u32,
    pub save_seq: u32,
    pub regions: u8,
    pub region: u8,
    pub table: [u8; 6],
    pub name: [u8; NAME_BYTES],
    pub flags: u8,
    pub chests: Vec<Chest>,
    pub furnaces: Vec<Furnace>,
    /// On the heap: the tooling moves whole `WorldSave`s around.
    pub edits: EditStore,
    pub signs: Signs,
    pub vehicles: Vec<crate::vehicle::Vehicle>,
}

impl WorldSave {
    pub fn new(player: Player, seed: i32, respawn_bx: i32, respawn_bz: i32) -> Self {
        Self {
            player,
            dim: 0,
            dragon_slain: false,
            seed,
            respawn_bx,
            respawn_bz,
            day: 0,
            wolves: [NO_WOLF; TAMED_CAP],
            n_wolves: 0,
            weather_flags: 0,
            rain_t: 0,
            thunder_t: 0,
            clear_t: 0,
            save_seq: 0,
            regions: 0,
            region: 0,
            table: [0; 6],
            name: *b"WORLD   ",
            flags: 0,
            chests: Vec::new(),
            furnaces: Vec::new(),
            edits: EditStore::new(),
            signs: Signs::new(),
            vehicles: Vec::new(),
        }
    }
}

// ---------------------------------------------------------------------------
// Layout constants (kept identical to game/src/save.rs)
// ---------------------------------------------------------------------------
const OFF_HOTBAR_SEL: usize = 41;
const OFF_HOTBAR: usize = 42;
const OFF_INV: usize = 52;
const OFF_EXTRA: usize = OFF_INV + BLOCK_KINDS * 2; // 308
const OFF_WORLD: usize = OFF_EXTRA + 40; // 348
const OFF_WOLVES: usize = OFF_WORLD + 20; // 368
const WOLF_REC: usize = 16;
const WORLD_BYTES: usize = 20 + TAMED_CAP * WOLF_REC; // 84
const OFF_WEATHER: usize = OFF_WORLD + WORLD_BYTES; // 432
const WEATHER_BYTES: usize = 20;
const OFF_EQUIP: usize = OFF_WEATHER + WEATHER_BYTES; // 452
const EQUIP_BYTES: usize = 24;
const OFF_REGION: usize = OFF_EQUIP + EQUIP_BYTES; // 476
const REGION_BYTES: usize = 8;
const OFF_NAME: usize = OFF_REGION + REGION_BYTES; // 484
const OFF_FLAGS: usize = OFF_NAME + NAME_BYTES; // 492
const CHEST_BITS: usize = BLOCK_KINDS / 8;
const FILES: usize = 6;
const REGIONS_MAX: usize = 4;
const FLAT_MAX_EDITS: usize = 1024;
const EDIT_STRIDE: usize = 8;
// Same budget as game/src/save.rs: the largest store the packed card layout
// can represent (24 slot chests or 16 legacy packed ones, whichever is bigger,
// every furnace, CARD_MAX of edits, every sign) plus the fixed header. It fits
// one 14-block card file on both builds.
const LEGACY_MAX_CHESTS: usize = 16;
const SLOT_CHEST_BYTES: usize = MAX_CHESTS * (CUR.pos + CHEST_SLOTS_BYTES);
const LEGACY_CHEST_BYTES: usize = LEGACY_MAX_CHESTS * (CUR.pos + BLOCK_KINDS * 2 + CHEST_BITS);
const SIGN_SAVE_MAX: usize = 1 + crate::signs::MAX_SIGNS * (2 + crate::signs::MAX_TEXT);
const MAX_PAYLOAD: usize = CUR.hdr
    + if SLOT_CHEST_BYTES > LEGACY_CHEST_BYTES {
        SLOT_CHEST_BYTES
    } else {
        LEGACY_CHEST_BYTES
    }
    + MAX_FURNACES * furn_rec(CUR)
    + crate::edits::pages::LIMIT
    + SIGN_SAVE_MAX;

#[derive(Copy, Clone)]
struct Layout {
    extras: bool,
    dim: bool,
    flags: bool,
    counts: usize,
    hdr: usize,
    pos: usize,
    half_fuel: bool,
    hunger: bool,
    durability: bool,
    world: bool,
    weather: bool,
    equip: bool,
    grouped: bool,
    packed: bool,
    signs: bool,
    slots: bool,
}

const fn layout(version: u16) -> Layout {
    let extras = version >= 3;
    let hunger = version >= 8;
    let durability = version >= 9;
    let world = version >= 10;
    let weather = version >= 11;
    let equip = version >= 12;
    let grouped = version >= 13;
    let counts = OFF_EXTRA
        + if extras { 8 } else { 0 }
        + if hunger { 8 } else { 0 }
        + if durability { 24 } else { 0 }
        + if world { WORLD_BYTES } else { 0 }
        + if weather { WEATHER_BYTES } else { 0 }
        + if equip { EQUIP_BYTES } else { 0 }
        + if version >= 15 { REGION_BYTES } else { 0 }
        + if version >= 17 { NAME_BYTES } else { 0 }
        + if version >= 18 { 1 } else { 0 };
    Layout {
        extras,
        dim: version >= 5,
        flags: version >= 6,
        counts,
        hdr: counts + 4,
        pos: if version >= 4 { 8 } else { 6 },
        half_fuel: version >= 7,
        hunger,
        durability,
        world,
        weather,
        equip,
        grouped,
        packed: version >= 15,
        signs: version >= 19,
        slots: version >= 25,
    }
}

const CUR: Layout = layout(VERSION);

fn get_u16(b: &[u8], o: usize) -> u16 {
    u16::from_le_bytes([b[o], b[o + 1]])
}
fn get_i16(b: &[u8], o: usize) -> i16 {
    i16::from_le_bytes([b[o], b[o + 1]])
}
fn get_i32(b: &[u8], o: usize) -> i32 {
    i32::from_le_bytes([b[o], b[o + 1], b[o + 2], b[o + 3]])
}
fn put_u16(b: &mut [u8], o: usize, v: u16) {
    b[o..o + 2].copy_from_slice(&v.to_le_bytes());
}
fn put_i16(b: &mut [u8], o: usize, v: i16) {
    b[o..o + 2].copy_from_slice(&v.to_le_bytes());
}
fn put_i32(b: &mut [u8], o: usize, v: i32) {
    b[o..o + 4].copy_from_slice(&v.to_le_bytes());
}

#[inline]
fn kind(b: u8) -> u8 {
    if (b as usize) < BLOCK_KINDS {
        b
    } else {
        AIR
    }
}

const fn furn_rec(l: Layout) -> usize {
    l.pos + 10
}
const fn chest_len_packed(pos: usize, bits: &[u8], held: usize) -> usize {
    pos + bits.len() + held * 2
}

/// The length of a save's edits: pages, or the records older saves have.
fn edits_len(src: &[u8]) -> Option<usize> {
    Store::check(src).or_else(|| Edits::validate_packed(src))
}

fn check_signs(src: &[u8]) -> Option<usize> {
    Signs::validate(src)
}

fn check_contents(buf: &[u8], l: Layout) -> bool {
    if buf.len() < l.hdr {
        return false;
    }
    let chests = buf[l.counts] as usize;
    let furnaces = buf[l.counts + 1] as usize;
    let edits = get_u16(buf, l.counts + 2) as usize;
    if chests > MAX_CHESTS || furnaces > MAX_FURNACES {
        return false;
    }
    let mut at = l.hdr;
    for _ in 0..chests {
        if l.slots {
            let len = l.pos + CHEST_SLOTS_BYTES;
            if at + len > buf.len() {
                return false;
            }
            at += len;
        } else if l.packed {
            if at + l.pos + CHEST_BITS > buf.len() {
                return false;
            }
            let held: usize = buf[at + l.pos..at + l.pos + CHEST_BITS]
                .iter()
                .map(|b| b.count_ones() as usize)
                .sum();
            let len = l.pos + CHEST_BITS + held * 2;
            if at + len > buf.len() {
                return false;
            }
            at += len;
        } else {
            let len = l.pos + BLOCK_KINDS * 2;
            if at + len > buf.len() {
                return false;
            }
            at += len;
        }
    }
    let flen = furn_rec(l);
    if at + furnaces * flen > buf.len() {
        return false;
    }
    at += furnaces * flen;
    let edit_len = if l.packed {
        match edits_len(buf.get(at..).unwrap_or(&[])) {
            Some(n) => n,
            None => return false,
        }
    } else if l.grouped {
        match Edits::validate_card(buf.get(at..).unwrap_or(&[])) {
            Some(n) => n,
            None => return false,
        }
    } else {
        if edits > FLAT_MAX_EDITS || buf.len() < at + edits * EDIT_STRIDE {
            return false;
        }
        edits * EDIT_STRIDE
    };
    if l.signs {
        if check_signs(buf.get(at + edit_len..).unwrap_or(&[])).is_none() {
            return false;
        }
    }
    true
}

/// Encode a save payload in the current format (version 31), max capacity
/// `MAX_PAYLOAD` (the same budget as game/src/save.rs).
pub fn serialize(ws: &WorldSave) -> Vec<u8> {
    let p = &ws.player;
    let mut buf = vec![0u8; MAX_PAYLOAD];
    buf[..4].copy_from_slice(&MAGIC);
    put_u16(&mut buf, 4, VERSION);
    buf[6] = ws.dim;
    buf[7] = ws.dragon_slain as u8;
    put_i32(&mut buf, 8, p.x);
    put_i32(&mut buf, 12, p.y);
    put_i32(&mut buf, 16, p.z);
    put_u16(&mut buf, 20, p.yaw);
    buf[22] = 0;
    buf[23] = 0;
    put_i32(&mut buf, 24, p.health);
    put_i32(&mut buf, 28, p.food);
    buf[32] = 0;
    buf[33] = p.efficiency;
    put_i32(&mut buf, 34, p.xp);
    buf[38] = 0;
    buf[39] = 0;
    buf[40] = 0;
    buf[OFF_HOTBAR_SEL] = p.stock.selected;
    for b in &mut buf[OFF_HOTBAR..OFF_INV] {
        *b = 0;
    }
    let _ = inventory::write_player_slots(&p.stock, &mut buf[OFF_INV..]);
    for b in &mut buf[OFF_INV + PLAYER_SLOTS_BYTES..OFF_EXTRA] {
        *b = 0;
    }
    buf[OFF_EXTRA] = p.sharpness;
    buf[OFF_EXTRA + 1] = p.protection;
    put_u16(&mut buf, OFF_EXTRA + 2, 0);
    put_i32(&mut buf, OFF_EXTRA + 4, p.food_items);
    put_i32(&mut buf, OFF_EXTRA + 8, p.saturation);
    put_i32(&mut buf, OFF_EXTRA + 12, p.exhaustion);
    for k in 0..4 {
        put_u16(&mut buf, OFF_EXTRA + 16 + k * 2, 0);
        put_u16(&mut buf, OFF_EXTRA + 24 + k * 2, 0);
    }
    for k in 0..3 {
        put_u16(&mut buf, OFF_EXTRA + 32 + k * 2, 0);
    }
    put_u16(&mut buf, OFF_EXTRA + 38, 0);
    put_i32(&mut buf, OFF_WORLD, ws.seed);
    put_i32(&mut buf, OFF_WORLD + 4, ws.respawn_bx);
    put_i32(&mut buf, OFF_WORLD + 8, ws.respawn_bz);
    put_i32(&mut buf, OFF_WORLD + 12, ws.day as i32);
    buf[OFF_WORLD + 16] = ws.n_wolves as u8;
    buf[OFF_WORLD + 17..OFF_WORLD + 20].fill(0);
    for w in 0..TAMED_CAP {
        let o = OFF_WOLVES + w * WOLF_REC;
        let r = ws.wolves[w];
        buf[o] = r.dim;
        buf[o + 1] = r.sit as u8;
        put_i16(&mut buf, o + 2, r.hp);
        put_i32(&mut buf, o + 4, r.x);
        put_i32(&mut buf, o + 8, r.y);
        put_i32(&mut buf, o + 12, r.z);
    }
    buf[OFF_WEATHER] = ws.weather_flags;
    buf[OFF_WEATHER + 1..OFF_WEATHER + 4].fill(0);
    put_i32(&mut buf, OFF_WEATHER + 4, ws.rain_t as i32);
    put_i32(&mut buf, OFF_WEATHER + 8, ws.thunder_t as i32);
    put_i32(&mut buf, OFF_WEATHER + 12, ws.clear_t as i32);
    put_i32(&mut buf, OFF_WEATHER + 16, ws.save_seq.wrapping_add(1) as i32);
    buf[OFF_EQUIP..OFF_EQUIP + EQUIP_BYTES].fill(0);
    buf[OFF_REGION] = ws.regions;
    buf[OFF_REGION + 1] = ws.region;
    buf[OFF_REGION + 2..OFF_REGION + 2 + FILES].copy_from_slice(&ws.table);
    buf[OFF_NAME..OFF_NAME + NAME_BYTES].copy_from_slice(&clean_name(ws.name));
    buf[OFF_FLAGS] = ws.flags;
    let mut off = CUR.hdr;
    let chests = ws.chests.len().min(MAX_CHESTS);
    let furnaces = ws.furnaces.len().min(MAX_FURNACES);
    for i in 0..chests {
        let c = &ws.chests[i];
        put_i16(&mut buf, off, c.x as i16);
        put_i16(&mut buf, off + 2, c.y as i16);
        put_i16(&mut buf, off + 4, c.z as i16);
        buf[off + 6] = c.dim;
        buf[off + 7] = 0;
        let at = off + CUR.pos;
        let _ = inventory::write_chest_slots(&c.slots, &mut buf[at..at + CHEST_SLOTS_BYTES]);
        off = at + CHEST_SLOTS_BYTES;
    }
    for i in 0..furnaces {
        let f = &ws.furnaces[i];
        put_i16(&mut buf, off, f.x as i16);
        put_i16(&mut buf, off + 2, f.y as i16);
        put_i16(&mut buf, off + 4, f.z as i16);
        buf[off + 6] = f.dim;
        buf[off + 7] = if f.fuel_kind == crate::WOOD || f.fuel_kind == crate::PLANK {
            f.fuel_kind
        } else {
            crate::COAL_ORE
        };
        let o = off + CUR.pos;
        buf[o] = f.input;
        buf[o + 1] = f.output;
        put_u16(&mut buf, o + 2, f.input_n);
        put_u16(&mut buf, o + 4, f.fuel);
        put_u16(&mut buf, o + 6, f.output_n);
        put_u16(&mut buf, o + 8, f.progress);
        off += furn_rec(CUR);
    }
    buf[CUR.counts] = chests as u8;
    buf[CUR.counts + 1] = furnaces as u8;
    put_u16(&mut buf, CUR.counts + 2, ws.edits.len().min(u16::MAX as usize) as u16);
    if ws.regions < 2 {
        // Nothing at all if a card could not hold them: `save_world` asks first.
        let section = ws.edits.section().unwrap_or_default();
        buf[off..off + section.len()].copy_from_slice(&section);
        off += section.len();
    } else {
        put_u16(&mut buf, off, 0);
        off += 2;
    }
    off += ws.signs.encode(&mut buf[off..]);
    off += crate::vehicle::encode_tail(&ws.vehicles, &mut buf[off..]);
    buf.truncate(off);
    buf
}

pub fn readable_seq(buf: &[u8]) -> Option<u32> {
    let len = buf.len();
    if len < 6 || buf[..4] != MAGIC {
        return None;
    }
    let ver = get_u16(buf, 4);
    if !readable(ver) {
        return None;
    }
    let l = layout(ver);
    if len < l.hdr {
        return None;
    }
    Some(get_i32(buf, OFF_WEATHER + 16) as u32)
}

/// Decode a VOXS payload into a WorldSave.
pub fn deserialize(buf: &[u8]) -> Option<WorldSave> {
    let seq = readable_seq(buf)?;
    let ver = get_u16(buf, 4);
    let l = layout(ver);
    if !check_contents(buf, l) {
        return None;
    }
    let mut p = Player::new_at(0, 0, 0);
    p.x = get_i32(buf, 8);
    p.y = get_i32(buf, 12);
    p.z = get_i32(buf, 16);
    p.yaw = get_u16(buf, 20) & 0x0FFF;
    p.health = get_i32(buf, 24).clamp(0, crate::MAX_HEALTH);
    p.food = get_i32(buf, 28).clamp(0, crate::MAX_FOOD);
    p.efficiency = buf[33];
    p.xp = get_i32(buf, 34);
    p.sharpness = buf[OFF_EXTRA];
    p.protection = buf[OFF_EXTRA + 1];
    p.food_items = get_i32(buf, OFF_EXTRA + 4);
    p.saturation = get_i32(buf, OFF_EXTRA + 8).clamp(0, p.food * 100);
    p.exhaustion = get_i32(buf, OFF_EXTRA + 12).max(0);
    if l.slots {
        let inv = inventory::read_player_slots(
            buf.get(OFF_INV..OFF_INV + PLAYER_SLOTS_BYTES)?,
            buf[OFF_HOTBAR_SEL],
        )?;
        p.stock = inv;
        p.selected = p.stock.selected_stack().item;
    } else {
        let mut legacy = inventory::LegacyPlayer {
            counts: [0; BLOCK_KINDS],
            hotbar: [AIR; inventory::HOTBAR_SLOTS],
            selected: (buf[OFF_HOTBAR_SEL] as usize % inventory::HOTBAR_SLOTS) as u8,
            tool_tiers: [buf[22], buf[38], buf[39], buf[40]],
            tool_dur: [0; 4],
            worn: [AIR; inventory::ARMOR_SLOTS],
            armor_dur: [0; inventory::ARMOR_SLOTS],
            offhand: kind(buf[OFF_EQUIP + 4]),
            item_dur: [0; 3],
        };
        for k in 0..4 {
            legacy.tool_dur[k] = get_u16(buf, OFF_EXTRA + 16 + k * 2);
            legacy.armor_dur[k] = get_u16(buf, OFF_EXTRA + 24 + k * 2);
        }
        for k in 0..3 {
            legacy.item_dur[k] = get_u16(buf, OFF_EXTRA + 32 + k * 2);
        }
        for k in 0..inventory::HOTBAR_SLOTS {
            legacy.hotbar[k] = kind(buf[OFF_HOTBAR + k]);
        }
        for k in 0..BLOCK_KINDS {
            legacy.counts[k] = get_u16(buf, OFF_INV + k * 2);
        }
        for k in 0..4 {
            let w = buf[OFF_EQUIP + k];
            legacy.worn[k] = match crate::armor_piece(w) {
                Some((_, slot)) if slot == k => w,
                _ => AIR,
            };
            if legacy.worn[k] == AIR || legacy.armor_dur[k] == 0 {
                legacy.worn[k] = AIR;
                legacy.armor_dur[k] = 0;
            }
        }
        let (inv, _) = inventory::migrate_legacy(&legacy);
        p.stock = inv;
        // Restore old spare armor durability onto matching inventory stacks.
        for si in 0..inventory::INV_SLOTS {
            let st = p.stock.slots[si];
            if let Some((tier, slot)) = crate::armor_piece(st.item) {
                let idx = (st.item - crate::ARMOR0) as usize;
                let sp = get_u16(buf, OFF_EQUIP + 8 + idx * 2);
                if sp > 0 && sp < crate::ARMOR_DUR[tier][slot] {
                    p.stock.slots[si].durability = sp;
                }
            }
        }
        p.selected = p.stock.selected_stack().item;
    }

    let dim = if l.dim && buf[6] <= 2 { buf[6] } else { 0 };
    let dragon_slain = l.flags && (buf[7] & 1 != 0);
    let mut ws = WorldSave::new(p, 0, 0, 0);
    ws.dim = dim;
    ws.dragon_slain = dragon_slain;
    ws.save_seq = seq;

    if l.world {
        ws.seed = get_i32(buf, OFF_WORLD);
        ws.respawn_bx = get_i32(buf, OFF_WORLD + 4);
        ws.respawn_bz = get_i32(buf, OFF_WORLD + 8);
        ws.day = get_i32(buf, OFF_WORLD + 12) as u32;
        ws.n_wolves = (buf[OFF_WORLD + 16] as usize).min(TAMED_CAP);
        for w in 0..ws.n_wolves {
            let o = OFF_WOLVES + w * WOLF_REC;
            ws.wolves[w] = Wolf {
                dim: buf[o].min(2),
                hp: get_i16(buf, o + 2).max(1),
                x: get_i32(buf, o + 4),
                y: get_i32(buf, o + 8),
                z: get_i32(buf, o + 12),
                sit: buf[o + 1] & 1 != 0,
            };
        }
    }
    if l.weather {
        ws.weather_flags = buf[OFF_WEATHER] & 3;
        ws.rain_t = get_i32(buf, OFF_WEATHER + 4) as u32;
        ws.thunder_t = get_i32(buf, OFF_WEATHER + 8) as u32;
        ws.clear_t = get_i32(buf, OFF_WEATHER + 12) as u32;
    }
    if ver >= 16 && buf.len() >= OFF_REGION + REGION_BYTES {
        ws.regions = buf[OFF_REGION];
        ws.region = buf[OFF_REGION + 1];
        ws.table.copy_from_slice(&buf[OFF_REGION + 2..OFF_REGION + 2 + FILES]);
        if ws.regions as usize > REGIONS_MAX {
            ws.regions = 0;
            ws.region = 0;
            ws.table = [0; FILES];
        }
    }
    if ver >= 17 && buf.len() >= OFF_NAME + NAME_BYTES {
        let mut n = [0u8; NAME_BYTES];
        n.copy_from_slice(&buf[OFF_NAME..OFF_NAME + NAME_BYTES]);
        ws.name = clean_name(n);
    } else {
        ws.name = default_world_name(0);
    }
    if ver >= 18 && buf.len() > OFF_FLAGS {
        ws.flags = buf[OFF_FLAGS] & crate::mode::FLAG_MASK;
        if ver < 25 && ws.flags & crate::mode::FLAG_CREATIVE_INV != 0 {
            ws.flags &= !crate::mode::FLAG_CREATIVE_INV;
        }
    }

    // Containers.
    let mut off = l.hdr;
    let chests = buf[l.counts] as usize;
    for _ in 0..chests {
        let mut c = Chest::blank();
        c.x = get_i16(buf, off) as i32;
        c.y = get_i16(buf, off + 2) as i32;
        c.z = get_i16(buf, off + 4) as i32;
        c.dim = if l.pos > 6 { buf[off + 6] } else { 0 };
        if l.slots {
            c.slots = inventory::read_chest_slots(
                buf.get(off + l.pos..off + l.pos + CHEST_SLOTS_BYTES)?,
            )?;
            off += l.pos + CHEST_SLOTS_BYTES;
        } else {
            let mut counts = [0u16; BLOCK_KINDS];
            let mut held = off + l.pos + CHEST_BITS;
            for k in 0..BLOCK_KINDS {
                counts[k] = if !l.packed {
                    get_u16(buf, off + l.pos + k * 2)
                } else if buf[off + l.pos + k / 8] & (1 << (k % 8)) != 0 {
                    let v = get_u16(buf, held);
                    held += 2;
                    v
                } else {
                    0
                };
            }
            let (slots, _) = inventory::migrate_legacy_chest(&counts);
            c.slots = slots;
            off += if l.packed {
                let held_n: usize = buf[off + l.pos..off + l.pos + CHEST_BITS]
                    .iter()
                    .map(|b| b.count_ones() as usize)
                    .sum();
                chest_len_packed(l.pos, &buf[off + l.pos..off + l.pos + CHEST_BITS], held_n)
            } else {
                l.pos + BLOCK_KINDS * 2
            };
        }
        ws.chests.push(c);
    }
    let furnaces = buf[l.counts + 1] as usize;
    for _ in 0..furnaces {
        let mut f = Furnace::blank();
        f.x = get_i16(buf, off) as i32;
        f.y = get_i16(buf, off + 2) as i32;
        f.z = get_i16(buf, off + 4) as i32;
        f.dim = if l.pos > 6 { buf[off + 6] } else { 0 };
        let o = off + l.pos;
        f.input = kind(buf[o]);
        f.output = kind(buf[o + 1]);
        f.input_n = get_u16(buf, o + 2);
        f.fuel = get_u16(buf, o + 4);
        if !l.half_fuel {
            f.fuel = f.fuel.saturating_mul(2);
        }
        let fk = buf[off + 7];
        f.fuel_kind = if fk == crate::WOOD || fk == crate::PLANK {
            fk
        } else {
            crate::COAL_ORE
        };
        f.output_n = get_u16(buf, o + 6);
        f.progress = get_u16(buf, o + 8);
        off += furn_rec(l);
        ws.furnaces.push(f);
    }
    let edit_total = get_u16(buf, l.counts + 2) as usize;
    // Before v30 the cells a repeater or a sticky piston uses now meant nothing.
    let fix: fn(u8) -> u8 = if ver < 30 {
        bstate::migrate_pre30
    } else {
        bstate::migrate
    };
    if l.grouped {
        let src = &buf[off..];
        let n = ws.edits.read(src, fix)?;
        if l.signs {
            let mut s = Signs::new();
            let sign_len = Signs::validate(&src[n..]).unwrap_or(0);
            s.decode(&src[n..]);
            ws.signs = s;
            let tail = src.get(n + sign_len..).unwrap_or(&[]);
            ws.vehicles = crate::vehicle::decode_tail(tail);
        }
    } else {
        let n = edit_total.min(FLAT_MAX_EDITS).min((buf.len() - off) / EDIT_STRIDE);
        for i in 0..n {
            let o = off + i * EDIT_STRIDE;
            ws.edits.record(
                buf[o + 7].min(2),
                get_i16(buf, o) as i32,
                get_i16(buf, o + 2) as i32,
                get_i16(buf, o + 4) as i32,
                fix(buf[o + 6]),
            );
        }
    }
    Some(ws)
}

// ---------------------------------------------------------------------------
// Card-level operations (same file names and titles as the PS1 game)
// ---------------------------------------------------------------------------
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum Outcome {
    Saved,
    NeedFormat,
    CardChanged,
    NoCard,
    Full,
    TooManyEdits,
    Failed,
}

#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum Probe {
    Save,
    NoCard,
    NoSave,
}

pub fn probe(card: &mut CardFile) -> Probe {
    match card.is_formatted() {
        Err(_) => return Probe::NoCard,
        Ok(false) => return Probe::NoSave,
        Ok(true) => {}
    }
    match card.list() {
        Ok(list) => {
            if list
                .iter()
                .any(|e| world_slot_of(e.name()).is_some())
            {
                Probe::Save
            } else {
                Probe::NoSave
            }
        }
        Err(psx_mc::Error::NoCard) => Probe::NoCard,
        Err(_) => Probe::NoSave,
    }
}

#[derive(Clone)]
pub struct WorldEntry {
    pub slot: u8,
    pub blocks: u8,
    pub name: [u8; NAME_BYTES],
    pub summary: Option<WorldSummary>,
}

#[derive(Copy, Clone, Debug)]
pub struct WorldSummary {
    pub version: u16,
    pub day: u32,
    pub dim: u8,
    pub health: i32,
    pub edits: usize,
    pub flags: u8,
}

/// List saved worlds on the card (all valid VOXIDE slots).
pub fn worlds(card: &mut CardFile) -> Vec<WorldEntry> {
    let mut out = Vec::new();
    let Ok(list) = card.list() else {
        return out;
    };
    for e in list {
        let Some(slot) = world_slot_of(e.name()) else {
            continue;
        };
        let mut name = default_world_name(slot);
        let mut summary = None;
        if let Ok(payload) = card.read(e.name()) {
            if let Some(seq) = readable_seq(&payload) {
                let _ = seq;
                let ver = if payload.len() >= 6 && payload[..4] == MAGIC {
                    get_u16(&payload, 4)
                } else {
                    1
                };
                if ver >= 17 && payload.len() >= OFF_NAME + NAME_BYTES {
                    let mut n = [0u8; NAME_BYTES];
                    n.copy_from_slice(&payload[OFF_NAME..OFF_NAME + NAME_BYTES]);
                    name = clean_name(n);
                }
                if let Some(ws) = deserialize(&payload) {
                    summary = Some(WorldSummary {
                        version: ver,
                        day: ws.day,
                        dim: ws.dim,
                        health: ws.player.health,
                        edits: ws.edits.len(),
                        flags: ws.flags,
                    });
                }
            }
        }
        out.push(WorldEntry {
            slot,
            blocks: e.blocks,
            name,
            summary,
        });
    }
    out.sort_by_key(|e| e.slot);
    out
}

/// Compress a world payload into the v2 stream the console writes (the same
/// `fastlz_v2::compress_v2_stream` and `psx_mc::Codec::V2`), or None when it
/// would not be strictly smaller and the payload should go verbatim.
pub fn pack_payload(src: &[u8]) -> Option<Vec<u8>> {
    if src.is_empty() {
        return None;
    }
    let mut tables = crate::fastlz::Tables::new();
    let mut dst = vec![0u8; src.len()];
    match crate::fastlz_v2::compress_v2_stream(src, &mut dst, &mut tables) {
        Some(n) if n < src.len() => {
            dst.truncate(n);
            Some(dst)
        }
        _ => None,
    }
}

/// Save a world, following the PS1 two-step blank-card confirmation:
/// `format_ok` must be false on the first press (returns NeedFormat on a blank
/// card and touches nothing), true on the confirmed second press.
/// `slot` is 0..=98, or `None` to pick the first free slot.
pub fn save_world(
    card: &mut CardFile,
    ws: &mut WorldSave,
    slot: Option<u8>,
    format_ok: bool,
) -> Outcome {
    let formatted = match card.is_formatted() {
        Ok(f) => f,
        Err(psx_mc::Error::NoCard) => return Outcome::NoCard,
        Err(_) => return Outcome::Failed,
    };
    match (formatted, format_ok) {
        (true, false) => {}
        (false, false) => return Outcome::NeedFormat,
        (false, true) => {
            if card.format().is_err() {
                return Outcome::Failed;
            }
        }
        (true, true) => return Outcome::CardChanged,
    }
    let target = match slot {
        Some(s) if s < MAX_WORLD_SLOTS as u8 => s,
        _ => {
            let existing: Vec<u8> = card
                .list()
                .unwrap_or_default()
                .iter()
                .filter_map(|e| world_slot_of(e.name()))
                .collect();
            match (0u8..MAX_WORLD_SLOTS as u8).find(|s| !existing.contains(s)) {
                Some(s) => s,
                None => return Outcome::Full,
            }
        }
    };
    // Edits a card cannot hold is refused before
    // touching the card, exactly as the console does.
    if ws.edits.section().is_none() {
        return Outcome::TooManyEdits;
    }
    let payload = serialize(ws);
    let name_bytes = world_name(target);
    let name = std::str::from_utf8(&name_bytes).unwrap();
    let title = world_title(&ws.name, target);
    let stored = pack_payload(&payload);
    match card.write_packed(
        name,
        &title,
        &payload,
        stored.as_deref().unwrap_or(&[]),
        psx_mc::Codec::V2,
    ) {
        Ok(()) => {
            ws.save_seq = ws.save_seq.wrapping_add(1);
            ws.regions = ws.regions.min(1);
            ws.table = [0; FILES];
            if let Err(e) = card.save() {
                eprintln!("voxide-pc: could not write card image: {e}");
                return Outcome::Failed;
            }
            Outcome::Saved
        }
        Err(psx_mc::Error::NoSpace) => Outcome::Full,
        Err(_) => Outcome::Failed,
    }
}

/// Copy a saved world into the first free slot, preserving the original
/// payload bytes and card icon (PS1 Select on the WORLDS screen).
pub fn copy_world(card: &mut CardFile, slot: u8) -> Result<u8, &'static str> {
    let formatted = match card.is_formatted() {
        Ok(true) => true,
        Ok(false) => false,
        Err(psx_mc::Error::NoCard) => return Err("NO MEMORY CARD IN SLOT 1"),
        Err(_) => return Err("COPY FAILED"),
    };
    if !formatted {
        return Err("COPY FAILED");
    }
    let src_name = world_name(slot);
    let src_name = std::str::from_utf8(&src_name).map_err(|_| "COPY FAILED")?;
    let payload = card.read(src_name).map_err(|e| match e {
        psx_mc::Error::NoCard => "NO MEMORY CARD IN SLOT 1",
        _ => "COPY FAILED",
    })?;
    let parsed = deserialize(&payload).ok_or("COPY FAILED")?;
    if parsed.regions > 1 {
        return Err("SPLIT WORLD");
    }
    let used: Vec<u8> = card
        .list()
        .unwrap_or_default()
        .iter()
        .filter_map(|e| world_slot_of(e.name()))
        .collect();
    let target = (0u8..MAX_WORLD_SLOTS as u8)
        .find(|s| !used.contains(s))
        .ok_or("MEMORY CARD FULL")?;
    let name_bytes = world_name(target);
    let name = std::str::from_utf8(&name_bytes).map_err(|_| "COPY FAILED")?;
    let title = world_title(&parsed.name, target);
    let stored = pack_payload(&payload);
    card.write_packed(
        name,
        &title,
        &payload,
        stored.as_deref().unwrap_or(&[]),
        psx_mc::Codec::V2,
    )
    .map_err(|e| match e {
        psx_mc::Error::NoSpace => "MEMORY CARD FULL",
        _ => "COPY FAILED",
    })?;
    card.save().map_err(|_| "COPY FAILED")?;
    Ok(target)
}

/// Delete a world slot (PS1 Square + confirm).
pub fn delete_world(card: &mut CardFile, slot: u8) -> Result<(), &'static str> {
    let name_bytes = world_name(slot);
    let name = std::str::from_utf8(&name_bytes).map_err(|_| "DELETE FAILED")?;
    card.delete(name).map_err(|e| match e {
        psx_mc::Error::NoCard => "NO MEMORY CARD IN SLOT 1",
        _ => "DELETE FAILED",
    })?;
    card.save().map_err(|_| "DELETE FAILED")?;
    Ok(())
}

pub fn load_world(card: &mut CardFile, slot: u8) -> Result<WorldSave, &'static str> {
    let name_bytes = world_name(slot);
    let name = std::str::from_utf8(&name_bytes).unwrap();
    match card.read(name) {
        Ok(payload) => deserialize(&payload).ok_or("SAVE CANNOT BE READ"),
        Err(psx_mc::Error::NotFound | psx_mc::Error::NotFormatted) => Err("NO SAVE ON THIS CARD"),
        Err(_) => Err("SAVE CANNOT BE READ"),
    }
}

// ---------------------------------------------------------------------------
// Hidden VXDM demo files (`BESLES-00000VXDEMO01..99`, title `VOXIDE DEMO`)
// ---------------------------------------------------------------------------
pub const MAX_DEMO_SLOTS: usize = 99;
pub const DEMO_TITLE: &str = "VOXIDE DEMO";

pub fn demo_name(slot: u8) -> [u8; psx_mc::MAX_NAME_LEN] {
    let mut out = *b"BESLES-00000VXDEMO00";
    let n = slot as usize + 1;
    out[18] = b'0' + (n / 10) as u8;
    out[19] = b'0' + (n % 10) as u8;
    out
}

pub fn demo_slot_of(name: &str) -> Option<u8> {
    let b = name.as_bytes();
    if b.len() != psx_mc::MAX_NAME_LEN || &b[..18] != b"BESLES-00000VXDEMO" {
        return None;
    }
    let d0 = b[18].checked_sub(b'0')?;
    let d1 = b[19].checked_sub(b'0')?;
    if d0 > 9 || d1 > 9 {
        return None;
    }
    let n = d0 as u16 * 10 + d1 as u16;
    if n == 0 || n > MAX_DEMO_SLOTS as u16 {
        None
    } else {
        Some((n - 1) as u8)
    }
}

pub fn is_demo_file(name: &[u8]) -> bool {
    name.len() >= 20 && &name[..18] == b"BESLES-00000VXDEMO"
}

/// One hidden recorded demo file on the card.
#[derive(Copy, Clone, Debug)]
pub struct DemoEntry {
    pub slot: u8,
    pub blocks: u8,
    pub name: [u8; NAME_BYTES],
    pub frames: u32,
    pub sim_ticks: u32,
    pub valid: bool,
}

pub const DEMO_CAP: usize = 15;

#[derive(Clone)]
pub struct Demos {
    pub card: bool,
    pub count: usize,
    pub entries: [DemoEntry; DEMO_CAP],
    pub free: usize,
}

/// List the hidden demo files and validate each VXDM payload/snapshot.
pub fn demos(card: &mut CardFile) -> Demos {
    let mut out = Demos {
        card: false,
        count: 0,
        entries: [DemoEntry {
            slot: 0,
            blocks: 0,
            name: *b"BAD DEMO",
            frames: 0,
            sim_ticks: 0,
            valid: false,
        }; DEMO_CAP],
        free: 0,
    };
    match card.is_formatted() {
        Ok(true) => {}
        _ => return out,
    }
    out.card = true;
    let Ok(list) = card.list() else {
        out.card = false;
        return out;
    };
    let mut used = 0usize;
    for e in list {
        used += e.blocks as usize;
        let Some(slot) = demo_slot_of(e.name()) else {
            continue;
        };
        if out.count >= DEMO_CAP {
            continue;
        }
        let mut entry = DemoEntry {
            slot,
            blocks: e.blocks,
            name: *b"BAD DEMO",
            frames: 0,
            sim_ticks: 0,
            valid: false,
        };
        if let Ok(buf) = card.read(e.name()) {
            if let Some(h) = crate::demo::parse_file(&buf) {
                let at = crate::demo::HEADER_LEN
                    + h.input_len as usize
                    + h.sim_len as usize
                    + h.audio_len as usize;
                let end = at + h.snapshot_len as usize;
                if end == buf.len() && payload_valid(&buf[at..end]) {
                    entry.name = h.world_name;
                    entry.frames = h.frame_count;
                    entry.sim_ticks = h.sim_ticks;
                    entry.valid = true;
                }
            }
        }
        out.entries[out.count] = entry;
        out.count += 1;
    }
    out.free = psx_mc::DATA_BLOCKS.saturating_sub(used);
    out
}

pub fn delete_demo(card: &mut CardFile, slot: u8) -> Result<(), &'static str> {
    if slot as usize >= MAX_DEMO_SLOTS {
        return Err("DELETE FAILED");
    }
    let name = demo_name(slot);
    let name = std::str::from_utf8(&name).map_err(|_| "DELETE FAILED")?;
    card.delete(name).map_err(|e| match e {
        psx_mc::Error::NoCard => "NO MEMORY CARD IN SLOT 1",
        _ => "DELETE FAILED",
    })?;
    card.save().map_err(|_| "DELETE FAILED")?;
    Ok(())
}

/// Write an assembled VXDM file into the first free hidden demo slot.
pub fn write_demo(card: &mut CardFile, mut data: Vec<u8>) -> Result<u8, &'static str> {
    match card.is_formatted() {
        Ok(true) => {}
        Ok(false) => return Err("INSERT A FORMATTED MEMORY CARD"),
        Err(_) => return Err("NO MEMORY CARD IN SLOT 1"),
    }
    let used: Vec<u8> = card
        .list()
        .unwrap_or_default()
        .iter()
        .filter_map(|e| demo_slot_of(e.name()))
        .collect();
    let slot = (0u8..MAX_DEMO_SLOTS as u8)
        .find(|s| !used.contains(s))
        .ok_or("MEMORY CARD FULL")?;
    if !crate::demo::patch_slot(&mut data, slot) {
        return Err("DEMO SAVE FAILED");
    }
    let name = demo_name(slot);
    let name = std::str::from_utf8(&name).map_err(|_| "DEMO SAVE FAILED")?;
    card.write(name, DEMO_TITLE, &data).map_err(|e| match e {
        psx_mc::Error::NoSpace => "MEMORY CARD FULL",
        _ => "DEMO SAVE FAILED",
    })?;
    card.save().map_err(|_| "DEMO SAVE FAILED")?;
    Ok(slot)
}

/// Read one card demo file (validated by the caller via parse_file).
pub fn read_demo(card: &mut CardFile, slot: u8) -> Result<Vec<u8>, &'static str> {
    let name = demo_name(slot);
    let name = std::str::from_utf8(&name).map_err(|_| "BAD DEMO")?;
    match card.read(name) {
        Ok(buf) => Ok(buf),
        Err(psx_mc::Error::NoCard) => Err("NO MEMORY CARD IN SLOT 1"),
        Err(_) => Err("BAD DEMO"),
    }
}

/// Whether a VOXS payload slice is a save this build can read, without
/// changing the live world or the edit store.
pub fn payload_valid(buf: &[u8]) -> bool {
    let len = buf.len();
    if len < 6 || buf[..4] != MAGIC {
        return false;
    }
    let ver = get_u16(buf, 4);
    if !readable(ver) {
        return false;
    }
    let l = layout(ver);
    len >= l.hdr && check_contents(buf, l)
}

/// Prune a packed VOXS snapshot in place to edits whose bounding box touches
/// a kept chunk, moving the sign/vehicle tail and updating the edit count.
/// Returns the new payload length; None leaves the caller to use the full
/// snapshot. Only the current packed format (v21+) is pruned.
pub fn prune_payload_in_place(
    buf: &mut [u8],
    keep: impl FnMut(u8, i32, i32) -> bool,
) -> Option<usize> {
    let len = buf.len();
    if len < 6 || buf[..4] != MAGIC {
        return None;
    }
    let ver = get_u16(buf, 4);
    if !readable(ver) {
        return None;
    }
    let l = layout(ver);
    if len < l.hdr {
        return None;
    }
    let chests = buf[l.counts] as usize;
    let furnaces = buf[l.counts + 1] as usize;
    let mut at = l.hdr;
    for _ in 0..chests {
        if l.slots {
            at += l.pos + CHEST_SLOTS_BYTES;
        } else if l.packed {
            if at + l.pos + CHEST_BITS > len {
                return None;
            }
            let held: usize = buf[at + l.pos..at + l.pos + CHEST_BITS]
                .iter()
                .map(|b| b.count_ones() as usize)
                .sum();
            at += chest_len_packed(l.pos, &buf[at + l.pos..at + l.pos + CHEST_BITS], held);
        } else {
            at += l.pos + BLOCK_KINDS * 2;
        }
    }
    at += furnaces * furn_rec(l);
    let edit_off = at;
    if edit_off > len {
        return None;
    }
    let edit_len = edits_len(&buf[edit_off..])?;
    let sign_off = edit_off + edit_len;
    let sign_len = Signs::validate(buf.get(sign_off..)?)?;
    if sign_off + sign_len > len {
        return None;
    }
    let tail_off = sign_off + sign_len;
    let tail_len = (len - tail_off).min(1 + 1 + crate::vehicle::MAX_VEH * crate::vehicle::REC_BYTES);
    let section = &mut buf[edit_off..edit_off + edit_len];
    let pr = if ver >= 31 {
        Store::prune(section, keep)?
    } else {
        Edits::prune_packed_in_place(section, keep)?
    };
    let new_sign_off = edit_off + pr.len;
    if new_sign_off != sign_off && sign_len != 0 {
        buf.copy_within(sign_off..sign_off + sign_len, new_sign_off);
    }
    let new_tail = new_sign_off + sign_len;
    if tail_len > 0 && new_tail != tail_off {
        buf.copy_within(tail_off..tail_off + tail_len, new_tail);
    }
    put_u16(buf, l.counts + 2, pr.records.min(u16::MAX as usize) as u16);
    Some(new_tail + tail_len)
}

/// Read a save directly from a raw payload file or a card image + slot.
pub fn load_payload_file(path: &std::path::Path) -> Result<WorldSave, String> {
    let bytes = std::fs::read(path).map_err(|e| format!("{}: {e}", path.display()))?;
    if bytes.len() == psx_mc::CARD_SIZE {
        let mut card = CardFile::open(path).map_err(|e| e.to_string())?;
        let entries = worlds(&mut card);
        let entry = entries.first().ok_or("no saved world on card")?;
        load_world(&mut card, entry.slot).map_err(|s| s.to_string())
    } else {
        // Accept either a bare VOXS payload or a PMC1 container.
        let payload = if bytes.len() >= 16 && &bytes[..4] == b"PMC1" {
            if bytes.len() < 16 {
                return Err("short PMC1 container".into());
            }
            let raw_len = u32::from_le_bytes([bytes[8], bytes[9], bytes[10], bytes[11]]) as usize;
            let stored_len =
                u32::from_le_bytes([bytes[12], bytes[13], bytes[14], bytes[15]]) as usize;
            if stored_len != raw_len || 16 + stored_len > bytes.len() {
                return Err("unsupported or compressed container".into());
            }
            bytes[16..16 + stored_len].to_vec()
        } else {
            bytes
        };
        deserialize(&payload).ok_or_else(|| "not a readable VoXide save".into())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample() -> WorldSave {
        let mut p = Player::new_at(5 * 64 + 32, 40 * 64, 7 * 64 + 32);
        p.yaw = 1234;
        p.health = 17;
        p.food = 15;
        p.xp = 77;
        p.sharpness = 2;
        p.protection = 1;
        p.food_items = 3;
        p.saturation = 430;
        p.exhaustion = 12;
        use inventory::{ItemStack, ARMOR_SLOTS, INV_SLOTS};
        p.stock = inventory::SlotInventory::new();
        p.stock.slots[0] = ItemStack::new(crate::DIRT, 12);
        p.stock.slots[1] = ItemStack::new(crate::STONE, 64);
        p.stock.slots[2] = ItemStack::new(crate::STONE, 64);
        p.stock.slots[3] = ItemStack::new(crate::TORCH, 2);
        p.stock.slots[4] = ItemStack::new(crate::STONE, 64);
        p.stock.slots[5] = ItemStack::new(crate::STONE, 64);
        p.stock.slots[6] = ItemStack::new(crate::STONE, 64);
        p.stock.slots[7] = ItemStack::new(crate::STONE, 25);
        p.stock.slots[8] = ItemStack::with_durability(crate::BOW, 1, 300);
        p.stock.slots[9] = ItemStack::with_durability(crate::FISHING_ROD, 1, 50);
        p.stock.slots[10] = ItemStack::with_durability(crate::FLINT_STEEL, 1, 40);
        p.stock.slots[11] = ItemStack::with_durability(crate::armor_item(0, 0), 1, 140);
        p.stock.slots[12] = ItemStack::with_durability(
            inventory::tool_item(crate::TOOL_PICK, 2), 1, 120);
        p.stock.slots[13] = ItemStack::with_durability(
            inventory::tool_item(crate::TOOL_AXE, 1), 1, 50);
        p.stock.slots[14] = ItemStack::with_durability(
            inventory::tool_item(crate::TOOL_SHOVEL, 3), 1, 200);
        p.stock.slots[15] = ItemStack::with_durability(
            inventory::tool_item(crate::TOOL_SWORD, 4), 1, 1500);
        p.stock.slots[16] = ItemStack::new(crate::WOOD, 3);
        assert!(ARMOR_SLOTS == 4 && INV_SLOTS == 36);
        p.stock.armor[0] = ItemStack::with_durability(crate::armor_item(0, 0), 1, 160);
        p.stock.armor[2] = ItemStack::with_durability(crate::armor_item(1, 2), 1, 220);
        p.stock.offhand = ItemStack::new(crate::TORCH, 1);
        p.stock.set_selected(3);
        p.hotbar_sync();
        let mut ws = WorldSave::new(p, -1234567, 11, -9);
        ws.dim = 1;
        ws.dragon_slain = true;
        ws.day = 12_345;
        ws.n_wolves = 2;
        ws.wolves[0] = Wolf {
            dim: 0,
            hp: 17,
            x: 640,
            y: 2560,
            z: 700,
            sit: true,
        };
        ws.wolves[1] = Wolf {
            dim: 2,
            hp: 8,
            x: -300,
            y: 2048,
            z: 900,
            sit: false,
        };
        ws.weather_flags = 3;
        ws.rain_t = 900;
        ws.thunder_t = 120;
        ws.clear_t = 55;
        ws.save_seq = 41;
        ws.name = *b"MYWORLD1";
        ws.flags = 3;
        let mut c = Chest::blank();
        c.x = 13;
        c.y = 44;
        c.z = -7;
        c.dim = 2;
        c.slots[0] = ItemStack::new(crate::DIRT, 7);
        c.slots[1] = ItemStack::new(crate::SIGN, 2);
        c.slots[2] = ItemStack::with_durability(
            inventory::tool_item(crate::TOOL_PICK, 4), 1, 900);
        ws.chests.push(c);
        let mut f = Furnace::blank();
        f.x = 1;
        f.y = 33;
        f.z = 2;
        f.input = crate::IRON_ORE;
        f.output = crate::IRON_INGOT;
        f.input_n = 4;
        f.fuel = 10;
        f.fuel_kind = crate::WOOD;
        f.output_n = 2;
        f.progress = 42;
        ws.furnaces.push(f);
        ws.edits.record(0, 5, 40, 7, crate::STONE);
        ws.edits.record(0, 5, 41, 7, crate::PLANK);
        ws.edits.record(1, 1, 20, 1, crate::bstate::door(false, 2, true));
        ws.edits.record(2, 13, 44, -7, crate::SIGN);
        ws.signs.set(3, b"HELLO PC\nLINE TWO");
        ws.vehicles.push(crate::vehicle::Vehicle::new(
            0,
            crate::vehicle::KIND_BOAT,
            32,
            40 * crate::BLOCK,
            96,
            1024,
        ));
        ws.vehicles.push(crate::vehicle::Vehicle::new(
            0,
            crate::vehicle::KIND_CART,
            96,
            41 * crate::BLOCK + 32,
            128,
            0,
        ));
        ws
    }

    #[test]
    fn protected_chunk_flag_round_trips_in_a_save() {
        let mut ws = sample();
        assert!(ws.edits.record(0, 1, 10, 1, 3));
        assert!(ws.edits.set_protected(0, 0, 0, true));
        let b = serialize(&ws);
        let back = deserialize(&b).unwrap();
        assert!(back.edits.is_protected(0, 0, 0));
        assert_eq!(back.edits.get(0, 1, 10, 1), Some(3));
    }

    #[test]
    fn payload_exact_header_matches_ps_layout() {
        let ws = sample();
        let b = serialize(&ws);
        assert_eq!(&b[..4], b"VOXS");
        assert_eq!(get_u16(&b, 4), VERSION);
        assert_eq!(b[6], 1);
        assert_eq!(b[7], 1);
        assert_eq!(get_i32(&b, 8), ws.player.x);
        assert_eq!(b[OFF_HOTBAR_SEL], 3);
        assert!(b[OFF_HOTBAR..OFF_INV].iter().all(|&x| x == 0));
        let inv = inventory::read_player_slots(&b[OFF_INV..OFF_EXTRA], b[OFF_HOTBAR_SEL]).unwrap();
        assert_eq!(inv.slots[0].item, crate::DIRT);
        assert_eq!(inv.slots[0].count, 12);
        assert_eq!(inv.slots[3].item, crate::TORCH);
        assert_eq!(inv.slots[3].count, 2);
        assert_eq!(inv.slots[12].item, inventory::tool_item(crate::TOOL_PICK, 2));
        assert_eq!(inv.slots[12].durability, 120);
        assert_eq!(inv.offhand.item, crate::TORCH);
        assert_eq!(inv.armor[0].item, crate::armor_item(0, 0));
        assert_eq!(inv.armor[0].durability, 160);
        assert_eq!(b[OFF_EXTRA], 2);
        assert_eq!(b[OFF_EXTRA + 1], 1);
        assert!(b[OFF_EXTRA + 16..OFF_EXTRA + 40].iter().all(|&x| x == 0));
        assert_eq!(get_i32(&b, OFF_WORLD), -1234567);
        assert_eq!(get_i32(&b, OFF_WORLD + 4), 11);
        assert_eq!(get_i32(&b, OFF_WORLD + 8), -9);
        assert_eq!(get_i32(&b, OFF_WORLD + 12), 12_345);
        assert_eq!(b[OFF_WORLD + 16], 2);
        assert_eq!(get_i32(&b, OFF_WOLVES + 4), 640);
        assert_eq!(b[OFF_WEATHER], 3);
        assert_eq!(get_i32(&b, OFF_WEATHER + 16), 42);
        assert!(b[OFF_EQUIP..OFF_EQUIP + EQUIP_BYTES].iter().all(|&x| x == 0));
        assert_eq!(&b[OFF_NAME..OFF_NAME + 8], b"MYWORLD1");
        assert_eq!(b[OFF_FLAGS], 3);
        assert_eq!(b[CUR.counts], 1);
        assert_eq!(b[CUR.counts + 1], 1);
        assert_eq!(get_u16(&b, CUR.counts + 2), 4);
        assert_eq!(CUR.counts, 493);
        assert_eq!(CUR.hdr, 497);
    }

    #[test]
    fn sky_and_time_lock_flags_round_trip() {
        let mut ws = sample();
        ws.flags = crate::mode::FLAG_CREATIVE
            | crate::mode::FLAG_SKY
            | crate::mode::FLAG_TIME_LOCK;
        let b = serialize(&ws);
        let d = deserialize(&b).unwrap();
        assert_eq!(d.flags, ws.flags);
        // Unknown high bits are masked off; known new bits survive.
        let mut noisy = b;
        noisy[OFF_FLAGS] = 0xFF;
        assert_eq!(deserialize(&noisy).unwrap().flags, crate::mode::FLAG_MASK);
    }

    #[test]
    fn roundtrip_all_sections() {
        let ws = sample();
        let b = serialize(&ws);
        let mut d = deserialize(&b).expect("decode");
        assert_eq!(d.save_seq, 42);
        assert_eq!(d.player.x, ws.player.x);
        assert_eq!(d.player.stock.slots[0].item, crate::DIRT);
        assert_eq!(d.player.stock.slots[0].count, 12);
        assert_eq!(d.player.inv_count(crate::STONE), 345);
        assert_eq!(d.player.inv_count(crate::TORCH), 2);
        assert_eq!(d.player.stock.selected, 3);
        assert_eq!(d.player.selected, crate::TORCH);
        assert_eq!(d.player.stock.armor, ws.player.stock.armor);
        assert_eq!(d.player.stock.offhand.item, crate::TORCH);
        assert_eq!(d.player.stock.offhand.count, 1);
        assert_eq!(d.player.stock.slots[12].item, inventory::tool_item(crate::TOOL_PICK, 2));
        assert_eq!(d.player.stock.slots[12].durability, 120);
        assert_eq!(d.player.stock.slots[15].item, inventory::tool_item(crate::TOOL_SWORD, 4));
        assert_eq!(d.player.stock.slots[15].durability, 1500);
        assert_eq!(d.player.stock.slots[8].durability, 300);
        assert_eq!(d.player.stock.slots[9].durability, 50);
        assert_eq!(d.player.stock.slots[10].durability, 40);
        assert_eq!(d.player.stock.slots[11].durability, 140);
        assert_eq!(d.seed, -1234567);
        assert_eq!(d.respawn_bx, 11);
        assert_eq!(d.respawn_bz, -9);
        assert_eq!(d.day, 12_345);
        assert_eq!(d.dim, 1);
        assert!(d.dragon_slain);
        assert_eq!(d.n_wolves, 2);
        assert!(d.wolves[0].sit);
        assert!(!d.wolves[1].sit);
        assert_eq!(d.wolves[1].x, -300);
        assert_eq!(d.weather_flags, 3);
        assert_eq!(d.chests.len(), 1);
        assert_eq!(d.chests[0].slots[0].item, crate::DIRT);
        assert_eq!(d.chests[0].slots[0].count, 7);
        assert_eq!(d.chests[0].slots[1].item, crate::SIGN);
        assert_eq!(d.chests[0].slots[1].count, 2);
        assert_eq!(d.chests[0].slots[2].item, inventory::tool_item(crate::TOOL_PICK, 4));
        assert_eq!(d.chests[0].slots[2].durability, 900);
        assert_eq!(d.furnaces.len(), 1);
        assert_eq!(d.furnaces[0].input, crate::IRON_ORE);
        assert_eq!(d.furnaces[0].output, crate::IRON_INGOT);
        assert_eq!(d.furnaces[0].input_n, 4);
        assert_eq!(d.furnaces[0].fuel, 10);
        assert_eq!(d.furnaces[0].fuel_kind, crate::WOOD);
        assert_eq!(d.furnaces[0].output_n, 2);
        assert_eq!(d.furnaces[0].progress, 42);
        assert_eq!(d.edits.len(), 4);
        assert_eq!(d.edits.get(0, 5, 40, 7), Some(crate::STONE));
        assert_eq!(
            d.edits.get(1, 1, 20, 1),
            Some(crate::bstate::door(false, 2, true))
        );
        assert_eq!(d.signs.get(3), Some(&b"HELLO PC\nLINE TWO"[..]));
        assert_eq!(d.vehicles.len(), 2);
        assert_eq!(d.vehicles[0].kind, crate::vehicle::KIND_BOAT);
        assert_eq!(d.vehicles[0].x, 32);
        assert_eq!(d.vehicles[0].y, 40 * crate::BLOCK);
        assert_eq!(d.vehicles[0].z, 96);
        assert_eq!(d.vehicles[0].yaw, 1024);
        assert_eq!(d.vehicles[1].kind, crate::vehicle::KIND_CART);
        assert_eq!(d.vehicles[1].y, 41 * crate::BLOCK + 32);
        assert_eq!(d.name, *b"MYWORLD1");
        assert_eq!(d.flags, 3);
        // The decoded session remembers the payload's sequence number; the
        // next save writes seq+1, so rewind it to compare the same payload.
        d.save_seq = 41;
        assert_eq!(serialize(&d), b);
    }

    #[test]
    fn a_world_growing_on_a_full_card_reports_full_and_keeps_old_save() {
        let dir = std::env::temp_dir().join(format!("voxide-pc-full-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let path = dir.join("card.mcd");
        let mut card = CardFile::open(&path).unwrap();
        let mut ws = sample();
        assert_eq!(save_world(&mut card, &mut ws, Some(0), false), Outcome::NeedFormat);
        assert_eq!(save_world(&mut card, &mut ws, Some(0), true), Outcome::Saved);
        let filler = vec![0u8; 64];
        for i in 0..(psx_mc::DATA_BLOCKS - 1) {
            let name = format!("BESLES-00000FULL{i:02}");
            card.write(&name, "Other game", &filler).unwrap();
        }
        for y in 20..60 {
            for z in 0..16 {
                for x in 0..16 {
                    // Nothing to find a pattern in: the edits are compressed.
                    let mix = (x + 16 * z + 256 * y) as u32;
                    let mix = (mix ^ mix >> 5).wrapping_mul(0x9E37_79B1);
                    let b = [crate::STONE, crate::PLANK, crate::DIRT, crate::WOOD][(mix >> 30) as usize];
                    let _ = ws.edits.record(0, x, y, z, b);
                    let _ = ws.edits.record(0, x + 16, y, z, b ^ (mix >> 29 & 1) as u8);
                }
            }
        }
        assert!(serialize(&ws).len() > 7_936);
        assert_eq!(save_world(&mut card, &mut ws, Some(0), false), Outcome::Full);
        assert_eq!(load_world(&mut card, 0).unwrap().edits.len(), 4);
        card.validate().unwrap();
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn card_file_roundtrip_keeps_filesystem_valid() {
        let dir = std::env::temp_dir().join(format!("voxide-pc-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let path = dir.join("card.mcd");
        let mut card = CardFile::open(&path).unwrap();
        let mut ws = sample();
        assert_eq!(save_world(&mut card, &mut ws, None, false), Outcome::NeedFormat);
        assert!(!path.exists());
        let ws = sample();
        let mut ws2 = sample();
        ws2.name = *b"PCWORLD ";
        assert_eq!(save_world(&mut card, &mut ws2, None, true), Outcome::Saved);
        assert!(path.exists());
        assert_eq!(std::fs::metadata(&path).unwrap().len() as usize, psx_mc::CARD_SIZE);
        card.validate().unwrap();
        let entries = worlds(&mut card);
        assert_eq!(entries.len(), 1);
        assert_eq!(entries[0].slot, 0);
        assert_eq!(clean_name_str(&entries[0].name), "PCWORLD");
        let loaded = load_world(&mut card, 0).unwrap();
        assert_eq!(loaded.player.x, ws.player.x);
        assert_eq!(loaded.edits.len(), 4);
        let _ = std::fs::remove_dir_all(&dir);
    }
    #[test]
    fn reads_v25_and_v26_legacy_packed_saves() {
        for ver in [25u16, 26] {
            let b = legacy_packed_fixture(ver);
            assert_eq!(readable_seq(&b), Some(42), "v{ver}");
            let d = deserialize(&b).expect("old save decodes");
            assert_eq!(d.player.x, 5 * 64 + 32, "v{ver}");
            assert_eq!(d.player.stock.slots[0].item, crate::DIRT, "v{ver}");
            assert_eq!(d.player.stock.slots[0].count, 12, "v{ver}");
            assert_eq!(d.player.stock.selected, 3, "v{ver}");
            assert_eq!(d.chests.len(), 1, "v{ver}");
            assert_eq!(d.chests[0].slots[1].item, crate::SIGN, "v{ver}");
            assert_eq!(d.furnaces.len(), 1, "v{ver}");
            assert_eq!(d.furnaces[0].input, crate::IRON_ORE, "v{ver}");
            assert_eq!(d.edits.len(), 0, "v{ver}");
            assert_eq!(d.name, *b"MYWORLD1", "v{ver}");
            assert_eq!(d.flags, 3, "v{ver}");
            // Re-saving an old payload writes the current format.
            assert_eq!(get_u16(&serialize(&d), 4), VERSION, "v{ver}");
        }
    }

    /// A v25/v26 payload built from the current serializer: the layout is the
    /// same, but the edit section is a legacy two-byte home-chunk count. Empty edits and signs keep
    /// the fixture a valid old save.
    fn legacy_packed_fixture(ver: u16) -> Vec<u8> {
        let mut ws = sample();
        ws.edits = EditStore::new();
        ws.signs = Signs::new();
        ws.vehicles.clear();
        let mut b = serialize(&ws);
        let l = layout(ver);
        assert_eq!(l.hdr, CUR.hdr);
        let mut at = l.hdr;
        at += b[l.counts] as usize * (l.pos + CHEST_SLOTS_BYTES);
        at += b[l.counts + 1] as usize * furn_rec(l);
        // No pages in place of no home chunks: the same two zero bytes.
        let n = edits_len(&b[at..]).unwrap();
        b.splice(at..at + n, [0, 0]);
        put_u16(&mut b, 4, ver);
        b
    }

    /// `ws` as builds before the compressed pages wrote it.
    fn records_payload(ws: &WorldSave, ver: u16) -> Vec<u8> {
        let mut flat = Box::new(Edits::new());
        ws.edits.for_each(|dim, x, y, z, b| assert!(flat.record(dim, x, y, z, b)));
        let mut old = vec![0; crate::edits::CARD_MAX];
        let n = flat.write_packed(&mut old);
        let mut b = serialize(ws);
        let mut at = CUR.hdr;
        at += b[CUR.counts] as usize * (CUR.pos + CHEST_SLOTS_BYTES);
        at += b[CUR.counts + 1] as usize * furn_rec(CUR);
        let len = edits_len(&b[at..]).unwrap();
        b.splice(at..at + len, old[..n].iter().copied());
        put_u16(&mut b, 4, ver);
        b
    }

    /// v28 to v30 have the same layout: such a card reads whole, and the next
    /// save writes this build's.
    #[test]
    fn reads_a_v28_card_and_writes_v31() {
        let b = records_payload(&sample(), 28);
        assert_eq!(readable_seq(&b), Some(42), "v28 is inside the window");
        assert!(payload_valid(&b));
        let mut d = deserialize(&b).expect("a v28 card decodes");
        d.save_seq -= 1; // each save counts one on
        let out = serialize(&d);
        assert_eq!(out, serialize(&sample()), "nothing is lost on the way");
        assert_eq!(get_u16(&out, 4), 31);
    }

    #[test]
    fn refuses_v27_and_versions_outside_the_window() {
        let b = serialize(&sample());
        assert_eq!(get_u16(&b, 4), 31, "this build writes v31");
        for ver in [24u16, 27, 32] {
            let mut bad = b.clone();
            put_u16(&mut bad, 4, ver);
            assert!(readable_seq(&bad).is_none(), "v{ver} must be refused");
            assert!(deserialize(&bad).is_none(), "v{ver} must be refused");
            assert!(!payload_valid(&bad), "v{ver} must be refused");
        }
        for ver in [25u16, 26, 28, 29, 30, 31] {
            let mut ok = b.clone();
            put_u16(&mut ok, 4, ver);
            assert!(readable_seq(&ok).is_some(), "v{ver} must be read");
        }
    }

    /// The tutorial is a console save with signs that face every way.
    #[test]
    fn the_tutorial_world_reads_and_writes_back() {
        let src = include_bytes!("../../assets/worlds/TUTORIAL.VXS");
        let ws = deserialize(src).expect("the PC tools read the tutorial");
        let again = deserialize(&serialize(&ws)).unwrap();
        let (mut a, mut b) = ([0u8; 2048], [0u8; 2048]);
        let (n, m) = (ws.signs.encode(&mut a), again.signs.encode(&mut b));
        assert_eq!(a[..n], b[..m]);
        // Byte for byte what the console wrote.
        assert!(src.windows(n).any(|w| w == &a[..n]));
    }

    #[test]
    fn world_titles_are_the_world_name_and_file_number() {
        assert_eq!(world_title(b"MYWORLD1", 0), "MYWORLD1 01");
        assert_eq!(world_title(b"GREENVAL", 41), "GREENVAL 42");
        assert_eq!(world_title(b"WORLD 09", 98), "WORLD 09 99");
        // Trailing spaces are trimmed, a blank name falls back to WORLD.
        assert_eq!(world_title(b"PCWORLD ", 4), "PCWORLD 05");
        assert_eq!(world_title(b"        ", 4), "WORLD 05");
        // And the payload reader finds the name the title was built from.
        let b = serialize(&sample());
        assert_eq!(world_title(&payload_name(&b), 6), "MYWORLD1 07");
    }

    #[test]
    fn twenty_thousand_edits_round_trip_through_a_card_file() {
        let dir = std::env::temp_dir().join(format!("voxide-pc-edits-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("card.mcd");
        let mut card = CardFile::open(&path).unwrap();
        let mut ws = sample();
        ws.edits = EditStore::new();
        // 15-16 single-cell edits in each of the 1,280 card chunks: the whole
        // 20,000-record store, with cells above y=63 so the v28 high-y form is
        // what the test writes.
        for i in 0..20_000usize {
            let cx = (i % 40) as i32;
            let cz = ((i / 40) % 32) as i32;
            let k = (i / 1280) as i32;
            let x = cx * 16 + (k % 4);
            let z = cz * 16 + (k / 4);
            let y = 30 + 3 * k;
            assert!(ws.edits.record(0, x, y, z, crate::STONE));
        }
        assert_eq!(ws.edits.len(), 20_000);
        assert!(ws.edits.section().is_some());
        let payload = serialize(&ws);
        assert!(payload.len() <= MAX_PAYLOAD);
        // The same budget the console budgets: the largest representable store
        // still fits one 14-block card file (and leaves the settings file room).
        assert_eq!(crate::demo::blocks_for_len(MAX_PAYLOAD), 14);
        assert!(payload.len() <= crate::demo::payload_capacity(14));
        // And it compresses: the console writes the same v2 stream, and the
        // card reader must decode it back byte for byte.
        let stored = pack_payload(&payload).expect("20,000 edits compress");
        assert!(stored.len() < payload.len());
        let mut out = vec![0u8; payload.len()];
        let n = psx_mc::v2::decompress(&stored, &mut out).expect("v2 stream decodes");
        assert_eq!(&out[..n], &payload[..]);

        assert_eq!(save_world(&mut card, &mut ws, None, true), Outcome::Saved);
        let entries = worlds(&mut card);
        assert_eq!(entries.len(), 1);
        assert_eq!(
            entries[0].blocks as usize,
            crate::demo::blocks_for_len(stored.len()),
            "the card stores the compressed stream, not the payload"
        );
        assert!(entries[0].blocks as usize <= 14);
        let back = load_world(&mut card, 0).unwrap();
        assert_eq!(back.edits.len(), ws.edits.len());
        // Low and high (y >= 64) cells survive the packed high-bit forms.
        assert_eq!(back.edits.get(0, 0, 30, 0), Some(crate::STONE));
        assert_eq!(back.edits.get(0, 3, 75, 3), Some(crate::STONE));
        card.validate().unwrap();
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn rejects_truncated_and_corrupt_payloads() {
        let ws = sample();
        let b = serialize(&ws);
        assert!(deserialize(&b[..10]).is_none());
        let mut bad = b.clone();
        bad[..4].copy_from_slice(b"XXXX");
        assert!(deserialize(&bad).is_none());
        let mut bad = b.clone();
        put_u16(&mut bad, 4, 15);
        assert!(deserialize(&bad).is_none());
        // Chest count says more records than exist.
        let mut bad = b.clone();
        bad[CUR.counts] = 99;
        assert!(deserialize(&bad).is_none());
    }

}
