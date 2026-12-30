//! Memory-card save: persist the player + edited-block deltas to a PS1 memory
//! card through `psx-mc` (SIO0 transport + the standard PS1 filesystem). The
//! save is a named file ("VOXIDE" in the console's card manager), so it lives
//! alongside retail saves instead of clobbering raw frames like the old
//! hand-rolled driver did. Old raw-frame dev saves are orphaned by the switch.
//!
//! Payload: a versioned header (player with its enchant levels and food
//! pouch, hotbar, 16-bit inventory counts),
//! then every chest and furnace, then 8-byte edit-delta records. Version 1
//! saves (one-byte counts, no containers or hotbar) still load.

mod load_error;
#[cfg(not(target_arch = "mips"))]
pub mod folder;
#[cfg(not(target_arch = "mips"))]
pub mod to_ps1;
pub use load_error::LoadError;

use crate::bstate;
use crate::inventory::{
    self, ItemStack, SlotInventory, CHEST_SLOTS, CHEST_SLOTS_BYTES, PLAYER_SLOTS_BYTES,
};
use crate::{
    Player, AIR, BLOCK_KINDS, CHEST, CHEST_D, CHEST_INV, CHEST_USED, CHEST_X, CHEST_Y, CHEST_Z,
    COAL_ORE, EDITS, FURNACE, FURN_D, FURN_FUEL, FURN_FUEL_KIND, FURN_IN, FURN_IN_N, FURN_OUT,
    FURN_OUT_N, FURN_PROG, FURN_USED, FURN_X, FURN_Y, FURN_Z, MAX_CHESTS,
    MAX_FURNACES, STOCK,
};
use psx_math::le::{read_i16 as get_i16, read_i32 as get_i32, read_u16 as get_u16};
use crate::cardjob::{CardJob, Staged};
use psx_mc::{
    queue_frames, Block, Card, Error as McError, HardwareCard, Slot, Step,
    FORMAT_FRAMES, FRAMES_PER_BLOCK, FRAME_SIZE,
};

/// The slot the world list gives for the tutorial, which is not on a card.
pub const TUTORIAL: u8 = u8::MAX;
/// Its file in the disc's root, an ordinary payload (`make tutorial-world`).
pub const TUTORIAL_FILE: &str = "TUTORIAL.VXS";

/// Payload magic. A new layout bumps VERSION and teaches `layout` where its
/// sections moved. Since 1.1.0 (VOXS v26) the reader keeps the current format
/// plus the previous two *released* ones, and refuses anything else at the
/// version field. v27 (unreleased) rewrote only the packed edit section's
/// encoding (edits.rs); v28 adds the y high bits for 128-tall chunks there,
/// with the layout otherwise unchanged.
///
/// v29 changes no byte of the layout: it is a v28 payload with a newer version
/// word, and exists as a fence. A pre-1.3 build reads a v28 card, ignores
/// `mode::FLAG_ALPHA` and generates V1 terrain over a V2 world, and
/// `bstate::migrate` turns the fence-gate block states into AIR; the version
/// field makes such a build refuse the card instead.
///
/// v30 is the same kind of fence: the layout of v29 with repeater and button
/// cells in the edits, which a 1.3 build would turn into AIR.
const MAGIC: [u8; 4] = *b"VOXS";
/// v31 keeps the edits in compressed pages (`edits::pages`).
const VERSION: u16 = 31;
/// Can this build read a payload written as `ver`? v30 plus the released
/// formats in the window (v29, v28, v26, v25). v27 was in development only and
/// rewrote the packed edit section, so it is refused rather than half-read.
/// v25 stays one release longer than the rule would ask: the committed demo
/// snapshots (DEMO1..6, DEMO8) are still v25 and are read through this same
/// reader, and re-recording them on the 1.3 tree is what retires it.
const fn readable(ver: u16) -> bool {
    matches!(ver, 25 | 26 | 28 | 29 | 30 | VERSION)
}
/// The world's display name: eight ASCII bytes, padded with spaces.
pub const NAME_BYTES: usize = 8;
static mut CUR_NAME: [u8; NAME_BYTES] = *b"WORLD   "; 
/// BIOS file names: region+product code + label, 20 ASCII chars max.
/// Worlds use `BESLES-00000VOXIDE01` .. `...99`; old builds used 01/02 as an
/// A/B pair, and both still read as ordinary worlds. Each world is replaced
/// in place, so there is no second copy.
const MAX_WORLD_SLOTS: usize = 99;
#[optimize(size)]
fn world_name(slot: u8) -> [u8; psx_mc::MAX_NAME_LEN] {
    let mut out = *b"BESLES-00000VOXIDE00";
    let n = slot as usize + 1;
    out[18] = b'0' + (n / 10) as u8;
    out[19] = b'0' + (n % 10) as u8;
    out
}
#[optimize(size)]
fn world_slot_of(name: &str) -> Option<u8> {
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
#[optimize(size)]
fn world_name_str(buf: &[u8; psx_mc::MAX_NAME_LEN]) -> &str {
    // SAFETY: world_name writes ASCII digits into an ASCII template.
    unsafe { core::str::from_utf8_unchecked(buf) }
}
const MAX_DEMO_SLOTS: usize = 99;
/// Demo files: `BESLES-00000VXDEMO01` .. `...99`, one hidden file each.
#[optimize(size)]
pub(crate) fn demo_name(slot: u8) -> [u8; psx_mc::MAX_NAME_LEN] {
    let mut out = *b"BESLES-00000VXDEMO00";
    let n = slot as usize + 1;
    out[18] = b'0' + (n / 10) as u8;
    out[19] = b'0' + (n % 10) as u8;
    out
}
#[optimize(size)]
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
#[optimize(size)]
pub(crate) fn demo_name_str(buf: &[u8; psx_mc::MAX_NAME_LEN]) -> &str {
    // SAFETY: demo_name writes ASCII digits into an ASCII template.
    unsafe { core::str::from_utf8_unchecked(buf) }
}
/// The label the console's memory-card manager lists a file under: the world's
/// own eight-character name, trailing spaces trimmed, and the file's two-digit
/// number, so two worlds called the same still read apart (GTA2 titles each
/// save with the player's name and a number).
#[inline]
fn world_title<'a>(
    name: &[u8; NAME_BYTES],
    slot: u8,
    out: &'a mut [u8; NAME_BYTES + 3],
) -> &'a str {
    let mut len = 0;
    while len < NAME_BYTES {
        out[len] = name[len];
        len += 1;
    }
    while len > 0 && out[len - 1] == b' ' {
        len -= 1;
    }
    if len == 0 {
        out[..5].copy_from_slice(b"WORLD");
        len = 5;
    }
    let n = slot as u16 + 1;
    out[len] = b' ';
    out[len + 1] = b'0' + (n / 10) as u8;
    out[len + 2] = b'0' + (n % 10) as u8;
    // SAFETY: clean_name keeps every byte printable ASCII, and the number is
    // two digits.
    unsafe { core::str::from_utf8_unchecked(&out[..len + 3]) }
}
/// Demo files' memory-card title.
pub(crate) const DEMO_TITLE: &str = "VOXIDE DEMO";

// Version 2 layout, all little-endian:
//   0 magic, 4 version u16, 6 reserved u16
//   8 player: x y z i32, yaw u16, pick u8, selected u8, health i32, food i32,
//     armor u8, efficiency u8, xp i32, axe u8, shovel u8, sword u8
//  41 hotbar selection u8, 42 hotbar slots [u8; 9], 51 pad
//  52 inventory counts [u16; BLOCK_KINDS], full 16-bit
// 308 chest count u8, furnace count u8, edit count u16
// 312 chests (CHEST_REC each), then furnaces (FURN_REC), then edits (EDIT_STRIDE;
// grouped by chunk from version 13, see below)
//
// Version 3 inserts the player extras at 308 (sharpness u8, protection u8,
// pad u16, food_items i32), moving the counts to 316 and the records to 320.
// Version 4 adds the dimension to each chest and furnace record, as a byte
// (and a pad byte) after x y z; earlier saves' containers are overworld ones.
// Version 5 puts the player's dimension in byte 6 (was reserved, written 0),
// so a game saved in the Inferno loads there; earlier saves load overworld.
// Version 6 uses byte 7 (pad, written 0) for world flags: bit 0 = the void
// dragon is slain. No earlier version recorded the kill, so their dragon lives.
// Bit 1 (0.2.1 to 0.3.0, same layout version) marked a world the hidden cheat
// menu had been used in; it is written 0 and ignored now.
// Version 7 stores furnace fuel in half smelts (a log or plank burns 1.5
// items); older saves' fuel doubles on load.
// Version 8 appends the hunger state after the extras: saturation i32
// (hundredths) and exhaustion i32 (1/64,000ths). Older saves load with
// saturation 5.0 and no exhaustion, as a respawn does.
// Version 9 appends durability after that: tool uses left [u16; 4] (pick,
// axe, shovel, sword), armour pieces [u16; 4], bow / rod / flint and steel
// [u16; 3], pad u16. Older saves load with every owned tool and armour piece
// at full durability.
// Version 10 appends the world after that: the NEW WORLD seed i32, the
// respawn column (bx i32, bz i32), the day clock u32, then the tamed wolves:
// count u8, pad [u8; 3], and TAMED_CAP records of dimension u8, pad u8,
// health i16, x y z i32. Older saves load as the default world (seed 0) at
// its spawn point at sunrise, with no tamed wolves.
// Version 11 appends the weather and a save counter after the wolves:
// flags u8 (bit 0 raining, bit 1 thundering), pad [u8; 3], then the rain,
// thunder and clear-weather timers u32 in sim ticks (Java's rainTime,
// thunderTime and clearWeatherTime, three sim ticks to a game tick), then the
// save counter u32, which picks the newer file when both names are on the
// card. Older saves load in clear weather, as a level.dat without those
// fields does.
// Version 12 appends the equipment after the weather: the armour kind in each
// of the four slots [u8; 4], the off-hand kind u8, the weapon class u8, pad
// u16, and the worn uses of a taken-off armour piece per kind [u16; 8]. Byte
// 32 (the old whole-set armour tier) is written 0 from here on. A save from
// before it loads wearing the pieces of the tier it had, its wear kept, and
// swinging the sword if it owns one.
// Version 13 stores the edits grouped by chunk (edits.rs): a u16 chunk count,
// then per chunk its dimension u8, chunk x and z i16 and edit count u16, then
// per edit its cell in the chunk u16 and its block u8. That is 3 bytes an edit
// where the flat records took 8, and the store holds 4,096 of them. The edit
// count in the header is the total, for a glance. A block byte is a cell of
// the palette (bstate.rs), so a door's swing and a lever's switch are saved.
// Version 15 packs the two bulky sections. A chest is its position, a bit per
// kind it holds any of (CHEST_BITS bytes), then those counts alone. The edits
// are sorted and run-joined (edits.rs, write_packed).
// Version 19 appends the sign section after the edits: count u8, then each
// used sign as slot u8, length u8 and that many ASCII bytes.
// Version 20 stores each packed chunk's protected flag in the top bit of its
// edit-record count (edits.rs); older saves have that bit clear.
// Version 21 packs edit boxes into the packed edit section (edits.rs); old
// single-cell and run records from versions 15-20 still load.
// Version 22 stores world-coordinate edit boxes (edits.rs): chunk-local
// single/run/box records plus a 6-byte world box record. Version 21 local boxes
// still load, and old versions are rejected by their version field.
// Version 23 adds diagonal line records in the same 6-byte world record (a
// payload top nibble of 0xF marks start/direction/length; boxes stay as v22).
// Version 24 adds diagonal ribbon records in the same 6-byte world record (a
// payload top nibble of 0x1, length 2..128, direction in one of the 8 two-axis
// diagonals, and thickness 2..16 in payload bits 7..10).
// Version 25 stores the slot inventory and 27-slot chests.
// Version 26 keeps the v25 layout and adds the sloped-rail block-state palette
// ids (233..238).
// Version 27 (never released) rewrote the packed edit section (edits.rs): a
// self-describing marker, 5-byte chunk headers and 5-byte world boxes, so a
// 20,000-record store fits one 14-block card file; a separate PC converter
// rewrites those saves.
// Version 28 raises the world to 128 blocks and stores each edit record's
// seventh y bit in form-specific spare bits (edits.rs): the marker becomes
// V28_MARK, runs and chunk-local boxes use their high flag bits, and the
// extended world box grows to 8 bytes.
// Version 29 is byte-identical to v28 apart from the version word (see the
// VERSION comment); it exists to fence 1.3 cards off from 1.2 builds. The
// Version 30 is v29 with the repeater and button cells allowed in the edits. The
// reader parses v25/v26 legacy packed sections and v28..v30; older saves go
// through docs/SAVE-CONVERSION.md.
const OFF_HOTBAR_SEL: usize = 41;
const OFF_HOTBAR: usize = 42;
const OFF_INV: usize = 52;
const OFF_EXTRA: usize = OFF_INV + BLOCK_KINDS * 2;

// Version 16 (14 and 15 were unreleased proofs of concept and are not read)
// is legacy compatibility from the abandoned finite-region experiment. It
// appends, after the equipment, the number of regions (0 for an endless world),
// the one the player is in and a slot per edit file (0 none, 1 file A, 2 file
// B). Endless and one-region worlds keep their edits in this file. A world of
// more keeps the chests and furnaces of all of it here and the edits in files of
// their own, one per region and one each for the Inferno and the Void: "VOXR",
// file u8, 3 pad, seed i32, then the packed edits. This file is the commit: it
// is written after the edit file it names.
const REGIONS_MAX: usize = 4;
/// The Inferno's file, the Void's after it.
const FILE_INFERNO: usize = REGIONS_MAX;
const FILES: usize = REGIONS_MAX + 2;
const REGION_NAMES: [[&str; 2]; FILES] = [
    ["BESLES-00000VOXR0A", "BESLES-00000VOXR0B"],
    ["BESLES-00000VOXR1A", "BESLES-00000VOXR1B"],
    ["BESLES-00000VOXR2A", "BESLES-00000VOXR2B"],
    ["BESLES-00000VOXR3A", "BESLES-00000VOXR3B"],
    ["BESLES-00000VOXNFA", "BESLES-00000VOXNFB"],
    ["BESLES-00000VOXVDA", "BESLES-00000VOXVDB"],
];
const REGION_MAGIC: [u8; 4] = *b"VOXR";
const REGION_HDR: usize = 12;
static mut REGIONS: u8 = 0;
static mut REGION: u8 = 0;
/// The slots the card's main save names, and those the save under way will.
static mut TABLE: [u8; FILES] = [0; FILES];
static mut NEXT: [u8; FILES] = [0; FILES];
/// This session has loaded or saved this world, so the card's files may be its.
static mut OWNED: bool = false;
/// Bytes of the region file in BUF behind the main save; 0 if not written.
static mut REGION_LEN: usize = 0;
/// The plan refused: the card lacks regions this world has saved.
static mut WRONG_CARD: bool = false;
/// The save under way, or the last one, made a new file on a card that did not
/// hold the world.
static mut SAVED_AS_NEW: bool = false;

#[optimize(size)]
pub fn world_regions() -> u8 {
    unsafe { REGIONS }
}
#[optimize(size)]
pub fn region() -> u8 {
    unsafe { REGION }
}
#[optimize(size)]
pub fn set_world(regions: u8) {
    unsafe {
        REGIONS = regions;
        REGION = 0;
        TABLE = [0; FILES];
        NEXT = [0; FILES];
        OWNED = false;
        CUR_SLOT = None;
        TARGET = 0;
        SLOW_SAVE = false;
        CUR_NAME = *b"WORLD   ";
    }
}
/// The edit file that holds `dim`'s edits while the player is in this region.
#[optimize(size)]
fn file_of(dim: u8) -> usize {
    if dim == crate::world::DIM_OVERWORLD {
        unsafe { REGION as usize }
    } else {
        FILE_INFERNO + dim as usize - 1
    }
}

/// The length of the edit section at the start of `buf`, whichever build wrote
/// it, or None if it is damaged.
#[inline(never)]
#[optimize(size)]
fn edits_len(buf: &[u8]) -> Option<usize> {
    crate::edits::pages::Store::check(buf).or_else(|| crate::edits::Edits::validate_packed(buf))
}

#[optimize(size)]
pub fn set_region(region: u8) {
    unsafe { REGION = region };
}

/// What the card's blocks hold, for the new world screen.
#[derive(Copy, Clone)]
pub struct Space {
    /// A card answers in slot 1.
    pub card: bool,
    /// Blocks of other games' files.
    pub other: usize,
    /// Blocks of this game's settings.
    pub settings: usize,
    /// Blocks of this game's saved world, which a new one replaces.
    pub world: usize,
    /// Blocks of this game's recorded demos (hidden from WORLDS).
    pub demos: usize,
}

#[optimize(size)]
fn is_world_file(name: &[u8]) -> bool {
    (name.len() == psx_mc::MAX_NAME_LEN
        && &name[..18] == b"BESLES-00000VOXIDE"
        && name[18].is_ascii_digit()
        && name[19].is_ascii_digit()
        && &name[18..] != b"00")
        || REGION_NAMES.iter().flatten().any(|n| n.as_bytes() == name)
}

#[optimize(size)]
pub(crate) fn is_demo_file(name: &[u8]) -> bool {
    name.len() == psx_mc::MAX_NAME_LEN
        && &name[..18] == b"BESLES-00000VXDEMO"
        && name[18].is_ascii_digit()
        && name[19].is_ascii_digit()
        && &name[18..] != b"00"
}

/// One saved world on the card.
#[derive(Copy, Clone)]
pub struct WorldEntry {
    pub slot: u8,
    pub blocks: u8,
    pub name: [u8; NAME_BYTES],
    /// Version 18 mode flags: bit 0 creative, bit 1 flat, bit 2 peaceful,
    /// bit 3 Sky Islands, bit 4 time-of-day lock, bit 5 materialised creative
    /// demo inventory (`FLAG_CREATIVE_INV`).
    pub flags: u8,
    /// World clock in sim ticks (0 before version 10).
    pub day: u32,
    /// Edit records in the header (0 before version 13).
    pub edits: u16,
    /// Saved dimension (0 before version 5).
    pub dim: u8,
    /// Past the console's limits: it stays on the PC until it is cut down.
    #[cfg(not(target_arch = "mips"))]
    pub over: bool,
}

#[optimize(size)]
pub fn current_slot() -> Option<u8> {
    unsafe { CUR_SLOT }
}

#[optimize(size)]
fn default_world_name(slot: u8) -> [u8; NAME_BYTES] {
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

#[optimize(size)]
fn clean_name(mut name: [u8; NAME_BYTES]) -> [u8; NAME_BYTES] {
    let mut i = 0;
    while i < NAME_BYTES {
        if !(0x20..=0x7E).contains(&name[i]) {
            name[i] = b' ';
        }
        i += 1;
    }
    name
}

#[optimize(size)]
pub fn set_world_name(name: &[u8; NAME_BYTES]) {
    unsafe { CUR_NAME = clean_name(*name) };
}

#[inline(never)]
#[optimize(size)]
pub(crate) fn current_name() -> [u8; NAME_BYTES] {
    unsafe { CUR_NAME }
}

/// All saved worlds the card directory lists, plus its free block count.
pub const WORLD_CAP: usize = if cfg!(target_arch = "mips") { 15 } else { MAX_WORLD_SLOTS + 15 };
pub struct Worlds {
    pub card: bool,
    pub count: usize,
    pub entries: [WorldEntry; WORLD_CAP],
    pub free: usize,
}

/// What the list shows of the `len` byte save in BUF (none: it cannot be read).
#[inline(always)]
fn describe(slot: u8, blocks: u8, len: usize) -> WorldEntry {
    let mut name = default_world_name(slot);
    let mut flags = 0u8;
    let mut day = 0u32;
    let mut edits = 0u16;
    let mut dim = 0u8;
    let buf = unsafe { &mut BUF[..] };
    let len = len.min(buf.len());
    if readable_seq(len).is_some() {
        let ver = get_u16(buf, 4);
        if len >= OFF_NAME + NAME_BYTES {
            name.copy_from_slice(&buf[OFF_NAME..OFF_NAME + NAME_BYTES]);
            name = clean_name(name);
        }
        let l = layout(ver);
        if len >= l.counts + 4 {
            edits = get_u16(buf, l.counts + 2);
        }
        if len > 6 {
            dim = buf[6].min(crate::world::DIM_VOID);
        }
        if len >= OFF_WORLD + 16 {
            day = get_i32(buf, OFF_WORLD + 12) as u32;
        }
        if len > OFF_FLAGS {
            flags = buf[OFF_FLAGS] & crate::mode::FLAG_MASK;
        }
    }
    WorldEntry {
        slot,
        blocks,
        name,
        flags,
        day,
        edits,
        dim,
        #[cfg(not(target_arch = "mips"))]
        over: false,
    }
}

#[inline(never)]
#[optimize(size)]
pub fn worlds() -> Worlds {
    let mut out = Worlds {
        card: false,
        count: 0,
        entries: [WorldEntry {
            slot: 0,
            blocks: 0,
            name: *b"WORLD   ",
            flags: 0,
            day: 0,
            edits: 0,
            dim: 0,
            #[cfg(not(target_arch = "mips"))]
            over: false,
        }; WORLD_CAP],
        free: 0,
    };
    #[cfg(not(target_arch = "mips"))]
    if psx_io::ui::worlds_folder() {
        folder::list(&mut out);
    }
    let mut c = card();
    match c.is_formatted() {
        Ok(true) => {}
        _ => return out,
    }
    out.card = true;
    let mut list = [EMPTY_ENTRY; psx_mc::DATA_BLOCKS];
    let Ok(n) = c.list(&mut list) else {
        out.card = false;
        return out;
    };
    let mut used = 0usize;
    let mut i = 0;
    while i < n {
        used += list[i].blocks as usize;
        if let Some(slot) = world_slot_of(list[i].name()) {
            if out.count < WORLD_CAP {
                let buf = &mut card_buf()[..];
                let len = c.read(list[i].name(), buf).unwrap_or(0);
                out.entries[out.count] = describe(slot, list[i].blocks, len);
                #[cfg(not(target_arch = "mips"))]
                if psx_io::ui::worlds_folder() {
                    out.entries[out.count].slot += folder::CARD;
                }
                out.count += 1;
            }
        }
        i += 1;
    }
    out.free = psx_mc::DATA_BLOCKS.saturating_sub(used);
    out
}

/// One hidden demo file on the card.
#[derive(Copy, Clone)]
pub struct DemoEntry {
    pub slot: u8,
    pub blocks: u8,
    pub name: [u8; NAME_BYTES],
    pub frames: u32,
    pub sim_ticks: u32,
    pub valid: bool,
}

/// All recorder demo files the card directory lists, plus free blocks.
pub const DEMO_CAP: usize = 15;
pub struct Demos {
    pub card: bool,
    pub count: usize,
    pub entries: [DemoEntry; DEMO_CAP],
    pub free: usize,
    /// The card already holds a settings file, so the block reserved for one
    /// is taken and a demo need not leave another.
    pub settings: bool,
}

#[inline(never)]
#[optimize(size)]
pub fn demos() -> Demos {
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
        settings: false,
    };
    let mut c = card();
    match c.is_formatted() {
        Ok(true) => {}
        _ => return out,
    }
    out.card = true;
    let mut list = [EMPTY_ENTRY; psx_mc::DATA_BLOCKS];
    let Ok(n) = c.list(&mut list) else {
        out.card = false;
        return out;
    };
    let mut used = 0usize;
    let mut i = 0;
    while i < n {
        used += list[i].blocks as usize;
        if let Some(slot) = demo_slot_of(list[i].name()) {
            if out.count < DEMO_CAP {
                let mut entry = DemoEntry {
                    slot,
                    blocks: list[i].blocks,
                    name: *b"BAD DEMO",
                    frames: 0,
                    sim_ticks: 0,
                    valid: false,
                };
                // Read through BUF directly and let the borrow end before the
                // loader's reader takes it again: both reach the same static,
                // so the two borrows must not overlap.
                let read = {
                    let buf = &mut card_buf()[..];
                    c.read(list[i].name(), buf).map(|n| n.min(buf.len()))
                };
                // Sharing the loader's reader means a compressed demo is
                // decompressed and validated here too, so the list can only
                // mark valid what playback can actually start.
                if let Ok(len) = read {
                    if let Some((h, logical)) = crate::demo_run::read_demo_header(len) {
                        let buf = unsafe { &BUF[..] };
                        let at = crate::demo::HEADER_LEN
                            + h.input_len as usize
                            + h.sim_len as usize
                            + h.audio_len as usize;
                        let snap_end = at + h.snapshot_len as usize;
                        if h.slot == slot
                            && snap_end == logical
                            && payload_valid(&buf[at..snap_end])
                        {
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
        }
        i += 1;
    }
    out.settings = listed_blocks(&list, n, crate::SETTINGS_FILE) != 0;
    out.free = psx_mc::DATA_BLOCKS.saturating_sub(used);
    out
}

/// Delete one hidden demo file from the card.
#[inline(never)]
#[optimize(size)]
pub fn delete_demo(slot: u8) -> bool {
    if crate::demo_run::playing() || slot as usize >= MAX_DEMO_SLOTS {
        return false;
    }
    let mut c = card();
    match c.is_formatted() {
        Ok(true) => {}
        _ => return false,
    }
    let name = demo_name(slot);
    c.delete(demo_name_str(&name)).is_ok()
}

/// Rename one demo on the card: patch the header's display name, reseal the
/// checksum and rewrite the file in place. The length never changes, so this
/// cannot need a block or lose one.
#[inline(never)]
#[optimize(size)]
pub fn rename_demo(slot: u8, name: &[u8; crate::demo::NAME_BYTES]) -> bool {
    if crate::demo_run::playing() || slot as usize >= MAX_DEMO_SLOTS {
        return false;
    }
    let mut c = card();
    match c.is_formatted() {
        Ok(true) => {}
        _ => return false,
    }
    let file = demo_name(slot);
    let buf = &mut card_buf()[..];
    let len = match c.read(demo_name_str(&file), buf) {
        Ok(len) if len <= MAX_DEMO_LEN => len,
        _ => return false,
    };
    // Only rename a demo this build reads, and only if it really is this slot:
    // a wrong file here would rewrite something the user did not pick. The
    // stored form is enough -- a compressed body needs no decoding to patch a
    // header field, and its checksum is over the bytes as stored.
    match crate::demo::parse_stored(&buf[..len]) {
        Some(h) if h.slot == slot => {}
        _ => return false,
    }
    if !crate::demo::patch_name(&mut buf[..len], name) {
        return false;
    }
    let icon = crate::card_icon::grass_block();
    crate::card_icon::write_in_place_with_icon(
        &mut c,
        demo_name_str(&file),
        DEMO_TITLE,
        &buf[..len],
        &icon,
    )
    .is_ok()
}

/// Delete one saved world from the card.
#[inline(never)]
#[optimize(size)]
pub fn delete_world(slot: u8) -> bool {
    if crate::demo_run::playing() {
        return false;
    }
    #[cfg(not(target_arch = "mips"))]
    if psx_io::ui::worlds_folder() {
        // The card's worlds are not this list's to delete.
        return folder::card_slot(slot).is_none() && psx_io::ui::world_delete(slot);
    }
    let mut c = card();
    match c.is_formatted() {
        Ok(true) => {}
        _ => return false,
    }
    let name = world_name(slot);
    c.delete(world_name_str(&name)).is_ok()
}

/// Statics for a copy in progress, sharing the save job and its staged writer.
static mut JOB_COPY: bool = false;
static mut COPY_DONE: bool = false;
/// The copy goes back over this slot, with a new name in it: a rename.
static mut RENAME: Option<u8> = None;
/// The renamed world is the one in memory, which takes the name when it is done.
static mut RENAME_CUR: bool = false;

/// Start copying a saved world into the first free slot. Returns None when
/// the card job has started, otherwise the message for the refusal. The source
/// save is only read, never modified. Split-region experimental worlds are
/// refused because their region files share global names.
#[inline(never)]
#[optimize(size)]
pub fn copy_world(slot: u8) -> Option<&'static str> {
    if crate::demo_run::playing() || busy() {
        return Some("COPY FAILED");
    }
    let buf = &mut card_buf()[..];
    let len = match read_world(slot, buf) {
        Ok(len) if len <= MAX_PAYLOAD => len,
        Err(McError::NoCard) => return Some("NO MEMORY CARD IN SLOT 1"),
        _ => return Some("COPY FAILED"),
    };
    if !payload_valid(&buf[..len]) {
        return Some("COPY FAILED");
    }
    if len >= OFF_REGION + REGION_BYTES && buf[OFF_REGION] > 1 {
        return Some("SPLIT WORLD");
    }
    begin_copy(len, None);
    None
}

/// Start writing a saved world back under its own number with another name.
/// Returns like [`copy_world`], and [`copy_poll`] finishes it. A save of an
/// older version is stored unpacked by this, so one that would take more blocks
/// than it has is refused; saving it in the game brings it up to date.
#[inline(never)]
#[optimize(size)]
pub fn rename_world(e: &WorldEntry, name: &[u8; NAME_BYTES]) -> Option<&'static str> {
    const FAILED: &str = "COULD NOT RENAME";
    if crate::demo_run::playing() || busy() {
        return Some(FAILED);
    }
    #[cfg(not(target_arch = "mips"))]
    if folder::card_slot(e.slot).is_some() {
        return Some("COPY IT FIRST");
    }
    let buf = &mut card_buf()[..];
    let len = match read_world(e.slot, buf) {
        Ok(len) if len <= MAX_PAYLOAD => len,
        Err(McError::NoCard) => return Some("NO MEMORY CARD IN SLOT 1"),
        _ => return Some(FAILED),
    };
    if !payload_valid(&buf[..len]) {
        return Some(FAILED);
    }
    if layout(get_u16(buf, 4)).hdr < OFF_NAME + NAME_BYTES
        || crate::demo::blocks_for_len(len) > e.blocks as usize
    {
        return Some("LOAD AND SAVE IT FIRST");
    }
    if buf[OFF_REGION] > 1 {
        return Some("SPLIT WORLD");
    }
    let mut old = [b' '; NAME_BYTES];
    old.copy_from_slice(&buf[OFF_NAME..OFF_NAME + NAME_BYTES]);
    // The list was read before the keyboard: another card may be in by now.
    if clean_name(old) != e.name || get_i32(buf, OFF_WORLD + 12) as u32 != e.day {
        return Some("CARD CHANGED");
    }
    unsafe {
        RENAME_CUR = OWNED
            && CUR_SLOT == Some(e.slot)
            && clean_name(old) == CUR_NAME
            && get_i32(buf, OFF_WORLD) == crate::world::seed_extra();
    }
    buf[OFF_NAME..OFF_NAME + NAME_BYTES].copy_from_slice(&clean_name(*name));
    begin_copy(len, Some(e.slot));
    None
}

/// Read the save of `slot` into `buf` (BUF).
#[inline(always)]
fn read_world(slot: u8, buf: &mut [u8]) -> psx_mc::Result<usize> {
    #[cfg(not(target_arch = "mips"))]
    let slot = if psx_io::ui::worlds_folder() {
        match folder::card_slot(slot) {
            Some(slot) => slot,
            None => return folder::read(slot).ok_or(McError::NotFound),
        }
    } else {
        slot
    };
    let name = world_name(slot);
    card().read(world_name_str(&name), buf)
}

/// Hand the `len` bytes in BUF to the card job, for a free slot or for `over`.
#[optimize(size)]
fn begin_copy(len: usize, over: Option<u8>) {
    unsafe {
        RENAME = over;
        PREP = false;
        PREP_SPLIT = 0;
        PREP_DONE = 0;
        PAYLOAD = len;
        JOB_COPY = true;
        COPY_DONE = false;
        WRONG_CARD = false;
        WRITING = false;
        FORMAT_OK = false;
        JOB.begin();
    }
}

/// One frame of a copy in progress. Some("") when it copied, Some(message)
/// when it failed, None while still running.
#[optimize(size)]
pub fn copy_poll() -> Option<&'static str> {
    let out = pump();
    unsafe {
        if COPY_DONE {
            COPY_DONE = false;
            return Some("");
        }
        match out {
            None => None,
            Some(Outcome::Full) => Some("MEMORY CARD FULL"),
            Some(Outcome::NoCard) | Some(Outcome::Removed) => Some("NO MEMORY CARD IN SLOT 1"),
            Some(_) => Some("COULD NOT WRITE THE CARD"),
        }
    }
}

#[inline(never)]
#[optimize(size)]
pub fn space(settings_file: &str) -> Space {
    let mut out = Space {
        card: true,
        other: 0,
        settings: 0,
        world: 0,
        demos: 0,
    };
    let mut c = card();
    match c.is_formatted() {
        Err(_) => {
            out.card = false;
            return out;
        }
        // The first save formats it.
        Ok(false) => return out,
        Ok(true) => {}
    }
    let mut list = [EMPTY_ENTRY; psx_mc::DATA_BLOCKS];
    let Ok(n) = c.list(&mut list) else {
        out.card = false;
        return out;
    };
    for e in &list[..n] {
        let blocks = e.blocks as usize;
        if e.name() == settings_file {
            out.settings += blocks;
        } else if is_world_file(e.name().as_bytes()) {
            out.world += blocks;
        } else if is_demo_file(e.name().as_bytes()) {
            out.demos += blocks;
        } else {
            out.other += blocks;
        }
    }
    out
}

const EMPTY_ENTRY: psx_mc::Entry = psx_mc::Entry {
    name: [0; psx_mc::MAX_NAME_LEN + 1],
    name_len: 0,
    blocks: 0,
};

/// Where a supported layout version keeps its sections. v25 introduced the
/// slot inventory/chest records, v26 kept that layout with the sloped-rail
/// palette states and v28 the 128-tall edit records; the section offsets are
/// the same in every readable version.
#[derive(Copy, Clone)]
struct Layout {
    counts: usize,
    hdr: usize,
    /// Where x,y,z end in a container record (8 since v4).
    pos: usize,
}

const fn layout(_version: u16) -> Layout {
    let counts = OFF_EXTRA
        + 8     // extras
        + 8     // hunger
        + 24    // durability
        + WORLD_BYTES
        + WEATHER_BYTES
        + EQUIP_BYTES
        + REGION_BYTES
        + NAME_BYTES
        + 1;    // flags
    Layout {
        counts,
        hdr: counts + 4,
        pos: 8,
    }
}

const OFF_WORLD: usize = OFF_EXTRA + 40;
const OFF_WOLVES: usize = OFF_WORLD + 20;
const WOLF_REC: usize = 16;
const WORLD_BYTES: usize = 20 + crate::mob::TAMED_CAP * WOLF_REC;
const OFF_WEATHER: usize = OFF_WORLD + WORLD_BYTES;
const WEATHER_BYTES: usize = 20;
const OFF_EQUIP: usize = OFF_WEATHER + WEATHER_BYTES;
const EQUIP_BYTES: usize = 24;
const OFF_REGION: usize = OFF_EQUIP + EQUIP_BYTES;
const REGION_BYTES: usize = 8;
const OFF_NAME: usize = OFF_REGION + REGION_BYTES;
/// Version 18: mode flags (bit 0 creative, bit 1 flat, bit 2 peaceful,
/// bit 3 Sky Islands, bit 4 time-of-day lock, bit 5 materialised creative
/// demo inventory).
const OFF_FLAGS: usize = OFF_NAME + NAME_BYTES;

/// What a save says about the world itself, for the caller to rebuild it.
pub struct WorldMeta {
    /// The NEW WORLD seed (0 = the default world).
    pub seed: i32,
    /// Respawn column; None (the world spawn) for saves before version 10.
    pub respawn: Option<(i32, i32)>,
    /// Day clock; 0 (sunrise, as a new world starts) before version 10.
    pub day: u32,
    /// Weather; None (clear) before version 11.
    pub weather: Option<crate::weather::Saved>,
    /// Version 18 mode flags; 0 (survival, normal terrain, normal difficulty)
    /// before. New bits (3 Sky Islands, 4 time lock, 5 materialised creative
    /// demo inventory) are masked on load.
    pub flags: u8,
}

impl WorldMeta {
    /// What a save that predates a field gets for it: the default world at
    /// its spawn point at sunrise in clear weather, which is what Java gives
    /// a level.dat missing SpawnX/Z, DayTime and the weather tags.
    const DEFAULT: WorldMeta = WorldMeta {
        seed: 0,
        respawn: None,
        day: 0,
        weather: None,
        flags: 0,
    };
}

/// An id read off the card, kept inside the item tables: a corrupt byte used
/// to index INV out of range and hang the game.
#[inline]
#[optimize(size)]
fn kind(b: u8) -> u8 {
    if (b as usize) < BLOCK_KINDS {
        b
    } else {
        AIR
    }
}

const CUR: Layout = layout(VERSION);
/// The length of the chest record at `at`, or None if the file ends inside it.
/// A chest is its position (8 B since v4) then 27 stacks.
#[inline(never)]
#[optimize(size)]
fn chest_len(buf: &[u8], at: usize, l: Layout) -> Option<usize> {
    let len = l.pos + CHEST_SLOTS_BYTES;
    (at + len <= buf.len()).then_some(len)
}
/// Position as above, then input u8, output u8, input count, fuel, output
/// count, progress u16.
const fn furn_rec(l: Layout) -> usize {
    l.pos + 10
}
// Slot chests are fixed records (position + 27 stacks). Budgeting exactly
// MAX_CHESTS of them keeps BUF and the card-job queue as small as the save
// itself allows.
const MAX_PAYLOAD: usize =
    CUR.hdr
        + MAX_CHESTS * (CUR.pos + CHEST_SLOTS_BYTES)
        + MAX_FURNACES * furn_rec(CUR)
        + crate::edits::pages::ROOM
        + crate::sign::SAVE_MAX
        + crate::guests::MAX;

/// The largest demo file the recorder can hold: every card data block but the
/// settings file's. A take lives in `BUF` until the stop screen writes it, and
/// the card list and rename read it back through the same buffer.
pub(crate) const MAX_DEMO_LEN: usize = crate::demo::payload_capacity(crate::demo::MAX_BLOCKS);

// Serialization scratch (BSS, not stack: the payload is ~12.5 KiB at most).
// A demo file can be as large as the card allows, so this is the larger of a
// world payload and a full-size take.
const BUF_LEN: usize = if MAX_PAYLOAD + REGION_HDR > MAX_DEMO_LEN {
    MAX_PAYLOAD + REGION_HDR
} else {
    MAX_DEMO_LEN
};
#[cfg(target_arch = "mips")]
const _: () = assert!(MAX_PAYLOAD <= MAX_DEMO_LEN, "a full world has to fit the card");
static mut BUF: [u8; BUF_LEN] = [0; BUF_LEN];

/// Use one card type for everything read, with or without a bar, so the guest
/// links one filesystem reader (5.7 KB each).
pub(super) fn card() -> Card<PacedCard<'static>> {
    Card::new(PacedCard { dev: HardwareCard::new(Slot::One), frames: 0, total: 0, last_draw: 0, tick: None })
}

/// A card whose frame reads report progress, so the loading screen keeps
/// turning while a big world comes back. `Card::read` spins the drive frame by
/// frame with nothing drawn between them, and a still screen for a
/// fourteen-block read reads as a crash.
pub(super) struct PacedCard<'a> {
    dev: HardwareCard,
    frames: u32,
    total: u32,
    last_draw: u32,
    /// None: nothing is drawn.
    tick: Option<&'a mut dyn FnMut(usize, usize)>,
}

impl<'a> PacedCard<'a> {
    fn new(tick: &'a mut dyn FnMut(usize, usize)) -> Self {
        Self {
            dev: HardwareCard::new(Slot::One),
            frames: 0,
            total: 0,
            last_draw: psx_rt::interrupts::vblank_count().wrapping_sub(PACE_DRAW_VBLANKS),
            tick: Some(tick),
        }
    }

    /// Size the bar for a file of `blocks` blocks before it is read.
    fn expect(&mut self, blocks: usize) {
        let frames = (blocks * FRAMES_PER_BLOCK).saturating_sub(2);
        self.frames = 0;
        self.total = (frames * FRAME_SIZE).max(1) as u32;
    }

    /// Report how far the read has got, at most every few vblanks: each report
    /// costs a whole frame flip, and the read itself is slower than that.
    fn note(&mut self) {
        let Some(tick) = self.tick.as_mut() else { return };
        self.frames += 1;
        let now = psx_rt::interrupts::vblank_count();
        if now.wrapping_sub(self.last_draw) < PACE_DRAW_VBLANKS {
            return;
        }
        self.last_draw = now;
        let done = (self.frames * FRAME_SIZE as u32).min(self.total);
        tick(done as usize, self.total as usize);
    }
}

impl Block for PacedCard<'_> {
    #[inline]
    #[optimize(size)]
    fn read_frame(&mut self, frame: u16, out: &mut [u8; FRAME_SIZE]) -> psx_mc::Result<()> {
        self.dev.read_frame(frame, out)?;
        self.note();
        Ok(())
    }

    #[inline]
    #[optimize(size)]
    fn write_frame(&mut self, frame: u16, data: &[u8; FRAME_SIZE]) -> psx_mc::Result<()> {
        self.dev.write_frame(frame, data)
    }
}

/// Size the loading bar from the block chain of `name`, before the read that
/// fills it; the read looks the file up again, a score of frames against the
/// hundreds it will spend.
#[inline]
#[optimize(size)]
fn size_bar(card: &mut Card<PacedCard<'_>>, name: &str) {
    if let Ok(Some(first)) = card.find(name.as_bytes()) {
        if let Ok(chain) = card.chain(first) {
            card.device().expect(chain.len);
        }
    }
}

#[inline]
#[optimize(size)]
fn put_i32(b: &mut [u8], o: usize, v: i32) {
    b[o..o + 4].copy_from_slice(&v.to_le_bytes());
}
#[inline]
#[optimize(size)]
fn put_u16(b: &mut [u8], o: usize, v: u16) {
    b[o..o + 2].copy_from_slice(&v.to_le_bytes());
}
#[inline]
#[optimize(size)]
fn put_i16(b: &mut [u8], o: usize, v: i16) {
    b[o..o + 2].copy_from_slice(&v.to_le_bytes());
}

/// What the card holds for the title screen's LOAD WORLD row.
#[derive(Copy, Clone, PartialEq, Eq)]
pub enum Probe {
    /// A save file is on the card (one that may still not read back).
    Save,
    /// No card answers in slot 1.
    NoCard,
    /// A card, formatted or not, with none of this game's world files.
    NoSave,
}

/// Look at the card's directory for a world file, reading none of it: the
/// title screen decides from this whether LOAD WORLD can be chosen.
#[inline(never)]
#[optimize(size)] // card I/O dominates; keep the bytes
pub fn probe() -> Probe {
    #[cfg(not(target_arch = "mips"))]
    if folder::any() {
        return Probe::Save;
    }
    let mut c = card();
    match c.is_formatted() {
        Err(_) => return Probe::NoCard,
        Ok(false) => return Probe::NoSave,
        Ok(true) => {}
    }
    let mut list = [psx_mc::Entry {
        name: [0; psx_mc::MAX_NAME_LEN + 1],
        name_len: 0,
        blocks: 0,
    }; psx_mc::DATA_BLOCKS];
    let n = match c.list(&mut list) {
        Ok(n) => n,
        Err(McError::NoCard) => return Probe::NoCard,
        Err(_) => return Probe::NoSave,
    };
    let mut i = 0;
    while i < n {
        if world_slot_of(list[i].name()).is_some() {
            return Probe::Save;
        }
        i += 1;
    }
    Probe::NoSave
}

/// Lay player, inventory, hotbar, world, weather, chests, furnaces and edit
/// deltas into any slice as one save payload; returns its length.
#[inline(never)]
#[optimize(size)] // card I/O dominates; keep the bytes
pub(crate) fn serialize_into(buf: &mut [u8], p: &Player, day: u32) -> usize {
    serialize_into_with(buf, p, day, &mut |_| {})
}

/// `serialize_into` with a tick call per page packed, so the saving screen can
/// keep moving. 0 if the edits do not fit.
#[inline(never)]
#[optimize(size)] // card I/O dominates; keep the bytes
fn serialize_into_with(
    buf: &mut [u8],
    p: &Player,
    day: u32,
    tick: &mut dyn FnMut(usize),
) -> usize {
    buf[..4].copy_from_slice(&MAGIC);
    put_u16(buf, 4, VERSION);
    let (dim, _) = crate::world::true_x(crate::world_to_block_x(p.x));
    buf[6] = dim;
    // Bit 1 marked a world the cheats had touched (0.2.1 to 0.3.0); Java keeps
    // no such mark, so it is written 0 and ignored.
    buf[7] = crate::mob::dragon_slain() as u8;
    put_i32(buf, 8, p.x - crate::world::off(dim) * crate::BLOCK);
    put_i32(buf, 12, p.y);
    put_i32(buf, 16, p.z);
    put_u16(buf, 20, p.yaw);
    buf[22] = 0;
    buf[23] = 0;
    put_i32(buf, 24, p.health);
    put_i32(buf, 28, p.food);
    buf[32] = 0;
    buf[33] = p.efficiency;
    put_i32(buf, 34, p.xp);
    buf[38] = 0;
    buf[39] = 0;
    buf[40] = 0;
    unsafe {
        let write_inv = STOCK;
        buf[OFF_HOTBAR_SEL] = write_inv.selected;
        buf[OFF_HOTBAR..OFF_INV].fill(0);
        let _ = inventory::write_player_slots(&write_inv, &mut buf[OFF_INV..]);
        buf[OFF_INV + PLAYER_SLOTS_BYTES..OFF_EXTRA].fill(0);
    }
    buf[OFF_EXTRA] = p.sharpness;
    buf[OFF_EXTRA + 1] = p.protection;
    put_u16(buf, OFF_EXTRA + 2, 0);
    put_i32(buf, OFF_EXTRA + 4, p.food_items);
    put_i32(buf, OFF_EXTRA + 8, p.saturation);
    put_i32(buf, OFF_EXTRA + 12, p.exhaustion);
    // v25/v26 carry durability on the slot stacks; the legacy durability block
    // stays reserved as zeroes so the later header offsets do not move.
    let mut k = 0;
    while k < 4 {
        put_u16(buf, OFF_EXTRA + 16 + k * 2, 0);
        put_u16(buf, OFF_EXTRA + 24 + k * 2, 0);
        k += 1;
    }
    k = 0;
    while k < 3 {
        put_u16(buf, OFF_EXTRA + 32 + k * 2, 0);
        k += 1;
    }
    put_u16(buf, OFF_EXTRA + 38, 0);
    put_i32(buf, OFF_WORLD, crate::world::seed_extra());
    unsafe {
        put_i32(buf, OFF_WORLD + 4, crate::RESPAWN_BX);
        put_i32(buf, OFF_WORLD + 8, crate::RESPAWN_BZ);
    }
    put_i32(buf, OFF_WORLD + 12, day as i32);
    let mut wolves = [crate::mob::NO_PARKED; crate::mob::TAMED_CAP];
    let nw = crate::mob::tamed_list(&mut wolves);
    buf[OFF_WORLD + 16] = nw as u8;
    buf[OFF_WORLD + 17..OFF_WORLD + 20].fill(0);
    let mut w = 0;
    while w < crate::mob::TAMED_CAP {
        let o = OFF_WOLVES + w * WOLF_REC;
        let r = wolves[w];
        buf[o] = r.dim;
        buf[o + 1] = r.sit as u8;
        put_i16(buf, o + 2, r.hp);
        put_i32(buf, o + 4, r.x - crate::world::off(r.dim) * crate::BLOCK);
        put_i32(buf, o + 8, r.y);
        put_i32(buf, o + 12, r.z);
        w += 1;
    }
    let ws = crate::weather::saved();
    buf[OFF_WEATHER] = ws.raining as u8 | (ws.thundering as u8) << 1;
    buf[OFF_WEATHER + 1..OFF_WEATHER + 4].fill(0);
    put_i32(buf, OFF_WEATHER + 4, ws.rain_t as i32);
    put_i32(buf, OFF_WEATHER + 8, ws.thunder_t as i32);
    put_i32(buf, OFF_WEATHER + 12, ws.clear_t as i32);
    put_i32(
        buf,
        OFF_WEATHER + 16,
        unsafe { SAVE_SEQ }.wrapping_add(1) as i32,
    );
    // The v25/v26 equipment lives in the slot section; keep the old equip block
    // reserved/zeroed.
    buf[OFF_EQUIP..OFF_EQUIP + EQUIP_BYTES].fill(0);

    unsafe {
        buf[OFF_REGION] = REGIONS;
        buf[OFF_REGION + 1] = REGION;
        buf[OFF_REGION + 2..OFF_REGION + 2 + FILES].copy_from_slice(&*core::ptr::addr_of!(TABLE));
        buf[OFF_NAME..OFF_NAME + NAME_BYTES].copy_from_slice(&*core::ptr::addr_of!(CUR_NAME));
    }
    buf[OFF_FLAGS] = crate::mode::flags();

    let mut off = CUR.hdr;
    let mut chests = 0u8;
    let mut i = 0;
    while i < MAX_CHESTS {
        unsafe {
            if CHEST_USED[i] {
                put_i16(buf, off, (CHEST_X[i] - crate::world::off(CHEST_D[i])) as i16);
                put_i16(buf, off + 2, CHEST_Y[i] as i16);
                put_i16(buf, off + 4, CHEST_Z[i] as i16);
                buf[off + 6] = CHEST_D[i];
                buf[off + 7] = 0;
                let slots = CHEST_INV[i];
                let _ = inventory::write_chest_slots(&slots, &mut buf[off + CUR.pos..]);
                off += CUR.pos + CHEST_SLOTS_BYTES;
                chests += 1;
            }
        }
        i += 1;
    }
    let mut furnaces = 0u8;
    let mut i = 0;
    while i < MAX_FURNACES {
        unsafe {
            if FURN_USED[i] {
                put_i16(buf, off, (FURN_X[i] - crate::world::off(FURN_D[i])) as i16);
                put_i16(buf, off + 2, FURN_Y[i] as i16);
                put_i16(buf, off + 4, FURN_Z[i] as i16);
                buf[off + 6] = FURN_D[i];
                // Reserved pad byte now carries the fuel item (0 in older
                // saves reads back as coal); the record size/layout is unchanged.
                buf[off + 7] = FURN_FUEL_KIND[i];
                let o = off + CUR.pos;
                buf[o] = FURN_IN[i];
                buf[o + 1] = FURN_OUT[i];
                put_u16(buf, o + 2, FURN_IN_N[i]);
                put_u16(buf, o + 4, FURN_FUEL[i]);
                put_u16(buf, o + 6, FURN_OUT_N[i]);
                put_u16(buf, o + 8, FURN_PROG[i]);
                off += furn_rec(CUR);
                furnaces += 1;
            }
        }
        i += 1;
    }
    let n = crate::edit_count().min(u16::MAX as usize);
    buf[CUR.counts] = chests;
    buf[CUR.counts + 1] = furnaces;
    put_u16(buf, CUR.counts + 2, n as u16);
    // A world of regions keeps its edits in their own files.
    if unsafe { REGIONS } < 2 {
        let n = unsafe { EDITS.write(&mut buf[off..], tick) };
        if n == 0 {
            return 0;
        }
        off += n;
    } else {
        put_u16(buf, off, 0);
        off += 2;
    }
    off += crate::sign::save(&mut buf[off..]);
    off += crate::vehicle::save(&mut buf[off..]);
    off += crate::guests::save(&mut buf[off..]);

    off
}

/// Lay the current world out in BUF as one save payload; returns its length.
#[inline(never)]
#[optimize(size)] // card I/O dominates; keep the bytes
fn serialize(p: &Player, day: u32, tick: &mut dyn FnMut(usize)) -> usize {
    // The far view keeps its shapes at the end of BUF. Most worlds end before
    // them; for one that does not, it gives them up.
    #[cfg(not(feature = "duo"))]
    if let Some(end) = crate::world::lod::held_from() {
        let buf = unsafe { &mut *core::ptr::addr_of_mut!(BUF) };
        let n = serialize_into_with(&mut buf[..end], p, day, tick);
        if n != 0 {
            return n;
        }
    }
    let buf = card_buf();
    #[cfg(feature = "duo")]
    return crate::guests::as_owner(p, |p| serialize_into_with(buf, p, day, tick));
    #[cfg(not(feature = "duo"))]
    serialize_into_with(buf, p, day, tick)
}

/// The idle card job (`JOB`) lends its memory to the one UI layout an old demo
/// reads from the disc. The first 32 bytes (its idle phase/cursor fields) stay
/// untouched so `save::busy()` remains false; the job is reset with
/// `reset_demo_scratch` before any card write starts.
const JOB_SCRATCH_GUARD: usize = 32;
const _: () = assert!(
    core::mem::size_of::<CardJob<JOB_FRAMES>>()
        >= crate::layoutfile::FILE_LEN + JOB_SCRATCH_GUARD
);

#[inline(never)]
#[optimize(size)]
pub(crate) fn layout_scratch() -> &'static mut [u8] {
    unsafe {
        let p = core::ptr::addr_of_mut!(JOB) as *mut u8;
        let total = core::mem::size_of::<CardJob<JOB_FRAMES>>();
        core::slice::from_raw_parts_mut(p.add(JOB_SCRATCH_GUARD), total - JOB_SCRATCH_GUARD)
    }
}

/// Zero the whole card job in place. Assigning `JOB = CardJob::new()` made
/// LLVM build the ~45 KB value on the 32 KB PS1 stack first (crashing after
/// cancelling the record-demo prompt); write the all-zero idle job directly.
#[inline(never)]
#[optimize(size)]
fn clear_job() {
    unsafe {
        let p = core::ptr::addr_of_mut!(JOB) as *mut u8;
        core::ptr::write_bytes(p, 0, core::mem::size_of::<CardJob<JOB_FRAMES>>());
    }
}

#[inline(never)]
#[optimize(size)]
pub(crate) fn reset_demo_scratch() {
    clear_job();
}

#[inline(never)]
#[optimize(size)]
pub(crate) fn card_buf() -> &'static mut [u8] {
    crate::world::lod::evicted();
    kept_buf()
}

/// `card_buf` for the demo under way, which stays within its own part of it:
/// the rest is `idle`.
#[inline]
pub(crate) fn kept_buf() -> &'static mut [u8] {
    unsafe { &mut *core::ptr::addr_of_mut!(BUF) }
}

/// The bytes of BUF nothing needs from one frame to the next. Whoever wants
/// them later takes them back with `card_buf`.
#[optimize(size)]
pub(crate) fn idle() -> (usize, usize) {
    if busy() {
        return (0, 0);
    }
    crate::demo_run::idle(BUF_LEN)
}
#[inline]
pub(crate) fn buf_at() -> *mut u8 {
    core::ptr::addr_of_mut!(BUF) as *mut u8
}

// ---- Saving without stopping the frame ------------------------------------
//
// A card frame write is about 4 ms of transfer and then the time the card
// needs to commit it, and a save is tens of frames: written in one call,
// 0.3.0 held the screen still for 44 vblanks on a fresh world and a few
// seconds on a big one. So the save runs as a psx-mc CardJob: it reads the
// card's directory a frame per game frame, then `plan` runs the format, write
// and delete against the staged copy in RAM, then one planned frame goes to
// the card per game frame, with the commit waits counted in vblanks (not
// spun) between them. The memory-card saving screen (the loading cube and
// warning box) draws and animates its progress bar throughout.

/// The v2 encoder's hash-chain tables, for packing a demo take. They are wanted
/// for one call, which starts by resetting them, so the mesher lends its scratch
/// for it and nobody keeps 16 KB for them.
#[inline(never)]
#[optimize(size)]
pub(crate) fn pack_tables() -> &'static mut crate::fastlz::Tables {
    type Tables = crate::fastlz::Tables;
    let room = crate::world::lend_mesh_scratch();
    let skip = room.as_ptr().align_offset(core::mem::align_of::<Tables>());
    assert!(room.len() >= skip + core::mem::size_of::<Tables>());
    // SAFETY: big enough, aligned, any bytes are a table, and nothing meshes
    // while a take is packed.
    unsafe { &mut *(room.as_mut_ptr().add(skip) as *mut Tables) }
}

/// A format leaves no old entries to delete. On an already formatted
/// card the same allowance covers every old directory entry, even if
/// a previous interruption left both names present.
const _: () = assert!(FORMAT_FRAMES >= psx_mc::DATA_BLOCKS);
/// The biggest write the job ever stages: a full-size demo, or a world save.
const LARGEST_WRITE: usize = if cfg!(target_arch = "mips") && MAX_PAYLOAD > MAX_DEMO_LEN {
    MAX_PAYLOAD
} else {
    MAX_DEMO_LEN
};
const JOB_FRAMES: usize = FORMAT_FRAMES + queue_frames(LARGEST_WRITE) + 4;

static mut JOB: CardJob<JOB_FRAMES> = CardJob::new();
static mut PAYLOAD: usize = 0;
/// A save refused before any card I/O because the edit store is too large.
static mut REFUSE_SAVE: bool = false;
/// The staged payload is big enough that the card write will take minutes;
/// the saving screen says so instead of looking hung.
static mut SLOW_SAVE: bool = false;
/// Past this many payload bytes a save is about 900 card frames of commits,
/// i.e. around a minute and a half at eight vblanks a frame.
const SLOW_SAVE_BYTES: usize = 60_000;

/// While the payload is being packed there are no card frames yet, so the
/// store size is the only estimate of the warning: past this many records a
/// pack is expected to take a noticeable stretch of CPU and the warning shows
/// from the first frame instead of appearing after the pack. The card write
/// itself is judged later, in `plan`, on the **stored** bytes: a large world
/// that packs small writes in a block and must not claim it takes a minute.
const PREP_SLOW_EDITS: usize = 12_000;

/// Before the card job can start, the store is compacted and packed into BUF.
/// On a 20,000-record world that is tens of seconds of CPU in one call, so it
/// reports through the same bar: the packing owns the first quarter, the card
/// write the rest. `PREP_SPLIT` is 0 for jobs with no packing (demo writes,
/// card copies), so their bar still starts at zero.
static mut PREP: bool = false;
static mut PREP_SPLIT: i32 = 0;
static mut PREP_DONE: i32 = 0;

/// Does the save under way need the "large world" warning?
#[optimize(size)]
pub fn slow_save() -> bool {
    unsafe { SLOW_SAVE }
}
/// The job is writing the assembled demo file in BUF, not a world save.
static mut JOB_DEMO: bool = false;
/// Demo slot picked by the current write plan (0xFF = none yet).
static mut DEMO_SLOT: u8 = 0xFF;
/// Slot of the demo just written, for the caller's result UI.
static mut DEMO_SAVED_SLOT: u8 = 0xFF;
/// The plan is made and its frames are going to the card: a card that stops
/// answering now was pulled mid-save, not missing.
static mut WRITING: bool = false;
/// The save counter of the newest save this session wrote or loaded.
static mut SAVE_SEQ: u32 = 0;
/// The world slot this session's save lives in (0..98), once loaded, saved,
/// or picked from a free slot when a new world is first saved.
static mut CUR_SLOT: Option<u8> = None;
static mut TARGET: u8 = 0;
/// A blank-card prompt is waiting for the next press on this save row.
static mut FORMAT_OK: bool = false;

pub(super) fn cancel_format() {
    unsafe { FORMAT_OK = false };
}

/// What a finished save reports.
pub enum Outcome {
    Saved,
    /// The card has no directory: the next save, asked again, formats it.
    NeedFormat,
    CardChanged,
    NoCard,
    Full,
    /// The card does not hold this world's other regions.
    WrongCard,
    /// The RAM edit store is larger than the packed card layout can hold.
    TooManyEdits,
    Removed,
    Failed,
    /// One demo file was written (never touches world slots/save counter).
    DemoSaved,
}

/// Slot of the demo file written by the last demo job, if any.
pub(crate) fn demo_saved_slot() -> Option<u8> {
    unsafe {
        if DEMO_SAVED_SLOT == 0xFF {
            None
        } else {
            Some(DEMO_SAVED_SLOT)
        }
    }
}

/// Start writing the assembled demo in `BUF[..payload_len]` to the first free
/// demo slot behind a CardJob.
#[inline(never)]
#[optimize(size)]
pub(crate) fn begin_demo_write(payload_len: usize) -> bool {
    if busy() || crate::demo_run::playing() {
        return false;
    }
    unsafe {
        PREP = false;
        PREP_SPLIT = 0;
        PREP_DONE = 0;
        PAYLOAD = payload_len;
        SLOW_SAVE = payload_len >= SLOW_SAVE_BYTES;
        JOB_DEMO = true;
        DEMO_SLOT = 0xFF;
        DEMO_SAVED_SLOT = 0xFF;
        NEXT = TABLE;
        REGION_LEN = 0;
        WRONG_CARD = false;
        WRITING = false;
        FORMAT_OK = false;
        clear_job();
        JOB.begin();
    }
    true
}

/// Start a save: lay the payload out now (it is a snapshot; the world may
/// change while it is written) and begin reading the card's directory.
#[optimize(size)]
pub fn begin(p: &Player, day: u32) {
    begin_with(p, day, &mut |_, _| {});
}

/// `begin` that reports packing progress as (done, total) so the caller can
/// keep the saving screen animating: on a large world the compaction and pack
/// are tens of seconds of CPU before the card job starts.
#[optimize(size)]
pub fn begin_with(p: &Player, day: u32, tick: &mut dyn FnMut(usize, usize)) {
    if crate::demo_run::playing() {
        return;
    }
    start(p, day, true, tick);
}

/// Save the player, chests and furnaces alone: on arriving in a region, whose
/// file on the card is already what is in memory.
#[optimize(size)]
pub fn begin_arrival(p: &Player, day: u32) {
    if crate::demo_run::playing() {
        return;
    }
    start(p, day, false, &mut |_, _| {});
}

/// Vblanks between packing-screen frames: 15 Hz keeps the block turning and
/// the bar creeping without spending a meaningful share of the pack's time.
const PREP_DRAW_VBLANKS: u32 = 3;

/// Vblanks between loading-screen frames during a card read. A frame read is
/// about a display period already, so every drawing costs the read time it
/// takes; one repaint in six still turns the block and steps the bar.
const PACE_DRAW_VBLANKS: u32 = 6;

/// Advances the packing share of the saving bar from the work the store
/// reports, and calls the caller's frame tick at most every few vblanks so
/// the saving screen keeps turning while the store is compacted and packed.
/// `total` is the work estimate the bar is scaled to, not a frame budget.
struct PrepTick<'a> {
    units: usize,
    total: usize,
    last_draw: u32,
    tick: &'a mut dyn FnMut(usize, usize),
}

impl PrepTick<'_> {
    fn step(&mut self) {
        self.units = self.units.saturating_add(1);
        let split = unsafe { PREP_SPLIT } as usize;
        let done = (self.units * split / self.total.max(1)).min(split - 1);
        if done as i32 <= unsafe { PREP_DONE } {
            return;
        }
        let now = psx_rt::interrupts::vblank_count();
        if now.wrapping_sub(self.last_draw) < PREP_DRAW_VBLANKS {
            return;
        }
        self.last_draw = now;
        unsafe { PREP_DONE = done as i32 };
        (self.tick)(done, split);
    }
}

#[inline(never)]
#[optimize(size)]
fn start(p: &Player, day: u32, with_region: bool, tick: &mut dyn FnMut(usize, usize)) {
    // Packing owns the first quarter of the bar; the card job fills the rest.
    const PREP_UNITS: i32 = 64;
    unsafe {
        PREP = true;
        PREP_SPLIT = PREP_UNITS;
        PREP_DONE = 0;
        SLOW_SAVE = crate::edit_count() >= PREP_SLOW_EDITS;
    }
    let mut prep = PrepTick {
        units: 0,
        total: 40,
        last_draw: psx_rt::interrupts::vblank_count().wrapping_sub(PREP_DRAW_VBLANKS),
        tick,
    };
    unsafe {
        SAVED_AS_NEW = false;
        JOB_DEMO = false;
        DEMO_SLOT = 0xFF;
        DEMO_SAVED_SLOT = 0xFF;
        // Only pages changed since they were last packed take any work here. A
        // world whose edits do not fit is refused before anything is staged.
        let mut pack_tick = |_: usize| prep.step();
        PAYLOAD = serialize(p, day, &mut pack_tick);
        let fit = PAYLOAD != 0;
        REFUSE_SAVE = !fit;
        if !fit {
            PREP = false;
            PREP_SPLIT = 0;
            PREP_DONE = 0;
            PAYLOAD = 0;
            SLOW_SAVE = false;
            NEXT = TABLE;
            REGION_LEN = 0;
            WRONG_CARD = false;
            WRITING = false;
            JOB.begin();
            return;
        }
        PREP = false;
        NEXT = TABLE;
        REGION_LEN = 0;
        if REGIONS > 1 && with_region {
            let r = file_of(crate::world::dimension());
            let buf = &mut card_buf()[PAYLOAD..];
            buf[..4].copy_from_slice(&REGION_MAGIC);
            buf[4..8].copy_from_slice(&[r as u8, 0, 0, 0]);
            put_i32(buf, 8, crate::world::seed_extra());
            REGION_LEN = REGION_HDR + EDITS.write(&mut buf[REGION_HDR..], &mut |_| {});
            // Keep the file's current name/slot and replace it in place; only
            // a file never saved before takes the first slot.
            NEXT[r] = if TABLE[r] == 0 { 1 } else { TABLE[r] };
            BUF[OFF_REGION + 2 + r] = NEXT[r];
        }
        WRONG_CARD = false;
        WRITING = false;
        JOB.begin();
    }
}

/// Are these the bytes of a whole region file of this world?
#[inline(never)]
#[optimize(size)]
fn check_region(buf: &[u8], region: u8) -> bool {
    buf.len() >= REGION_HDR
        && buf[..4] == REGION_MAGIC
        && buf[4] == region
        && get_i32(buf, 8) == crate::world::seed_extra()
        && edits_len(&buf[REGION_HDR..]).is_some()
}

/// Replace the edits with a checked region file's.
#[inline(never)]
#[optimize(size)]
fn read_region(buf: &[u8]) {
    unsafe {
        if EDITS.read(&buf[REGION_HDR..]).is_none() {
            EDITS.read_old(&buf[REGION_HDR..], bstate::migrate);
        }
    }
    note_torches();
}

/// Swap into memory the edits of `dim` in region `region`; none if that file
/// was never saved. False, changing nothing, if the card will not give them.
#[inline(never)]
#[optimize(size)]
pub fn load_edits(dim: u8, region: u8) -> bool {
    let file = if dim == crate::world::DIM_OVERWORLD {
        region as usize
    } else {
        FILE_INFERNO + dim as usize - 1
    };
    let slot = unsafe { TABLE[file] };
    if slot == 0 {
        unsafe { EDITS.clear() };
        crate::torch_forget();
        return true;
    }
    let buf = &mut card_buf()[..];
    let Ok(len) = card().read(REGION_NAMES[file][slot as usize - 1], buf) else {
        return false;
    };
    let len = len.min(buf.len());
    if !check_region(&buf[..len], file as u8) {
        return false;
    }
    read_region(&buf[..len]);
    true
}

/// Did the save that just finished put the world on a card that did not have it?
#[optimize(size)]
pub fn saved_as_new() -> bool {
    unsafe { SAVED_AS_NEW }
}

#[optimize(size)]
pub fn busy() -> bool {
    unsafe { JOB.is_busy() }
}

/// Progress of the save in progress, 0..=256: the packing phase first, then
/// the card frame write.
#[optimize(size)]
pub fn progress() -> i32 {
    unsafe {
        if PREP {
            return PREP_DONE.clamp(0, PREP_SPLIT);
        }
        let split = PREP_SPLIT;
        split + JOB.progress_q8() as i32 * (256 - split) / 256
    }
}

#[inline(never)]
#[optimize(size)]
fn fail(o: Outcome) -> Option<Outcome> {
    unsafe {
        let demo = JOB_DEMO;
        let was_writing = WRITING;
        let slot = DEMO_SLOT;
        REFUSE_SAVE = false;
        PREP = false;
        PREP_SPLIT = 0;
        PREP_DONE = 0;
        JOB.abort();
        WRITING = false;
        JOB_DEMO = false;
        JOB_COPY = false;
        COPY_DONE = false;
        DEMO_SLOT = 0xFF;
        // A partial demo file is never left behind on a card that is still
        // answering; the demos menu also ignores/cleans invalid leftovers.
        if demo && was_writing && slot != 0xFF {
            let name = demo_name(slot);
            let _ = card().delete(demo_name_str(&name));
        }
        // Removal or any other error replaces the format prompt too.
        FORMAT_OK = matches!(o, Outcome::NeedFormat) && !demo;
    }
    Some(o)
}

/// One step of the save, once a game frame: at most one card frame read or
/// written. Some(outcome) when it has finished. On the PC host the whole
/// card job drains in this one call (fast host card storage, no per-frame
/// flash-settle wait); PS1 keeps the one-card-frame-per-game-frame pacing.
#[inline(never)]
#[optimize(size)] // card I/O dominates; keep the bytes
pub fn pump() -> Option<Outcome> {
    if unsafe { REFUSE_SAVE } {
        return fail(Outcome::TooManyEdits);
    }
    #[cfg(not(target_arch = "mips"))]
    if busy() && !unsafe { JOB_DEMO }
        && (folder::on() || psx_io::ui::worlds_folder() && unsafe { JOB_COPY })
    {
        return folder::write();
    }
    let job = unsafe { &mut *core::ptr::addr_of_mut!(JOB) };
    // The job reads the payload out of BUF as it writes it: nothing may touch
    // BUF until the job is done, and every caller holds the screen until then.
    let mut card = HardwareCard::new(Slot::One);
    let mut now = psx_rt::interrupts::vblank_count();
    #[cfg(not(target_arch = "mips"))]
    let fast = psx_io::ui::fast_card();
    #[cfg(target_arch = "mips")]
    let fast = false;
    let mut guard = 0u32;
    loop {
        match job.step(&mut card, now, unsafe { &*core::ptr::addr_of!(BUF) }) {
            Ok(Step::NeedsPlan) => match job.plan(plan) {
                Ok(()) => {
                    unsafe { WRITING = true };
                }
                Err(McError::NoSpace) => return fail(Outcome::Full),
                Err(_) if unsafe { WRONG_CARD } => return fail(Outcome::WrongCard),
                Err(McError::NotFormatted) => return fail(Outcome::NeedFormat),
                Err(McError::Exists) if unsafe { FORMAT_OK } => return fail(Outcome::CardChanged),
                Err(_) => return fail(Outcome::Failed),
            },
            Ok(Step::Done) => unsafe {
                // The next job (a demo write or a copy) starts its bar at zero;
                // only a world save sets a packing share.
                PREP_SPLIT = 0;
                PREP_DONE = 0;
                WRITING = false;
                FORMAT_OK = false;
                if JOB_COPY {
                    JOB_COPY = false;
                    COPY_DONE = true;
                    if RENAME.is_some() && RENAME_CUR {
                        CUR_NAME.copy_from_slice(&BUF[OFF_NAME..OFF_NAME + NAME_BYTES]);
                    }
                    return None;
                }
                if JOB_DEMO {
                    JOB_DEMO = false;
                    DEMO_SAVED_SLOT = DEMO_SLOT;
                    DEMO_SLOT = 0xFF;
                    return Some(Outcome::DemoSaved);
                }
                SAVE_SEQ = SAVE_SEQ.wrapping_add(1);
                CUR_SLOT = Some(TARGET);
                TABLE = NEXT;
                OWNED = true;
                return Some(Outcome::Saved);
            },
            Ok(_) => {
                #[cfg(feature = "save-pull")]
                {
                    static mut PULLED: bool = false;
                    if unsafe { WRITING && !PULLED && job.progress_q8() > 40 } {
                        unsafe { PULLED = true };
                        return fail(Outcome::Removed);
                    }
                }
            }
            Err(McError::NoCard) if unsafe { WRITING } => return fail(Outcome::Removed),
            Err(McError::NoCard) => return fail(Outcome::NoCard),
            Err(_) => return fail(Outcome::Failed),
        }
        if !fast {
            return None;
        }
        guard += 1;
        if guard > 100_000 {
            return fail(Outcome::Failed);
        }
        // Advance the synthetic card clock past the flash commit wait so the
        // job immediately proceeds to the next queued frame.
        now = now.wrapping_add(psx_mc::SETTLE_VBLANKS.max(1));
    }
}

#[optimize(size)]
fn listed_blocks(list: &[psx_mc::Entry; psx_mc::DATA_BLOCKS], n: usize, name: &str) -> usize {
    let mut i = 0;
    while i < n {
        if list[i].name() == name {
            return list[i].blocks as usize;
        }
        i += 1;
    }
    0
}

#[optimize(size)]
fn listed_name(list: &[psx_mc::Entry; psx_mc::DATA_BLOCKS], n: usize, slot: u8) -> bool {
    let name = world_name(slot);
    listed_blocks(list, n, world_name_str(&name)) != 0
}

#[optimize(size)]
fn listed_region(list: &[psx_mc::Entry; psx_mc::DATA_BLOCKS], n: usize, file: usize, s: usize) -> bool {
    listed_blocks(list, n, REGION_NAMES[file][s]) != 0
}

/// Is the world file whose first card block is `block` the world of the payload
/// `main`: the same seed and name? Read from the card itself, between the job's
/// directory read and its first write; three or four frames for a save of this
/// version, nine for an old packed one.
#[inline(never)]
#[optimize(size)]
fn holds_world(block: usize, main: &[u8]) -> psx_mc::Result<bool> {
    const HEAD: usize = OFF_NAME + NAME_BYTES;
    let mut head = [0u8; HEAD];
    let mut dev = HardwareCard::new(Slot::One);
    let known = crate::cardhead::read(&mut dev, block, &mut head, crate::fastlz_v2::v2_prefix)?;
    let name = |b: &[u8]| {
        let mut n = [b' '; NAME_BYTES];
        n.copy_from_slice(&b[OFF_NAME..HEAD]);
        clean_name(n)
    };
    Ok(known
        && main.len() >= HEAD
        && head[..4] == MAGIC
        && readable(get_u16(&head, 4))
        && get_i32(&head, OFF_WORLD) == get_i32(main, OFF_WORLD)
        && name(&head) == name(main))
}

/// Keep the previous save until the new one is complete. A same-name
/// replacement reuses the file's own block chain first, so only blocks beyond
/// what the file already owns are new. Report NoSpace without retrying or
/// freeing the player's only copy.
#[inline(never)]
#[optimize(size)]
fn plan(card: &mut Card<Staged<'_, 'static, JOB_FRAMES>>) -> psx_mc::Result<()> {
    if unsafe { JOB_DEMO } {
        return plan_demo(card);
    }
    let copy = unsafe { JOB_COPY };
    crate::settings_menu::prepare_card(card, if copy { false } else { unsafe { FORMAT_OK } })?;
    let mut list = [EMPTY_ENTRY; psx_mc::DATA_BLOCKS];
    let n = card.list(&mut list)?;
    let mut used = 0;
    for e in &list[..n] {
        used += e.blocks as usize;
    }
    let (regions, table, next, owned) = unsafe { (REGIONS, TABLE, NEXT, OWNED) };
    let region = file_of(crate::world::dimension());
    let main = unsafe { &BUF[..PAYLOAD] };
    let part: &[u8] = if copy { &[] } else { unsafe { &BUF[PAYLOAD..PAYLOAD + REGION_LEN] } };
    // Saving a world onto a card that lacks its other regions would lose them.
    if !copy && owned && regions > 1 {
        for r in 0..FILES {
            let rewritten = r == region && !part.is_empty();
            if !rewritten
                && table[r] != 0
                && !listed_region(&list, n, r, table[r] as usize - 1)
            {
                unsafe { WRONG_CARD = true };
                return Err(McError::NotFound);
            }
        }
    }
    let cur = if copy { None } else { unsafe { CUR_SLOT } };
    let own = match cur {
        // A world not from a card yet (a new one, a failed first save).
        Some(slot) if !owned => Some(slot),
        Some(slot) => {
            let there = match card.find(world_name_str(&world_name(slot)).as_bytes())? {
                None => None,
                Some(entry) => Some(holds_world(entry + 1, main)?),
            };
            unsafe { SAVED_AS_NEW = there != Some(true) };
            match crate::cardhead::place(there, regions > 1) {
                crate::cardhead::Place::Own => Some(slot),
                crate::cardhead::Place::Free => None,
                crate::cardhead::Place::WrongCard => {
                    unsafe { WRONG_CARD = true };
                    return Err(McError::NotFound);
                }
            }
        }
        None if copy => unsafe { RENAME },
        None => None,
    };
    let target = match own {
        Some(slot) => slot,
        None => {
            // The first free world slot; a save never erases another world
            // just because the card is crowded.
            let mut slot = 0u8;
            while (slot as usize) < MAX_WORLD_SLOTS && listed_name(&list, n, slot) {
                slot += 1;
            }
            if slot as usize == MAX_WORLD_SLOTS {
                return Err(McError::NoSpace);
            }
            slot
        }
    };
    let target_name = world_name(target);
    let target_name = world_name_str(&target_name);
    // Nearly all of it is compressed pages already: it is stored as it stands.
    let stored_len = main.len();
    // Exact block count: the first block of a file holds less than the rest.
    let blocks = crate::demo::blocks_for_len;
    // Check before staging anything: replacing a world reuses its old chain,
    // so only the blocks beyond what each file already owns are new.
    let mut need = blocks(stored_len).saturating_sub(listed_blocks(&list, n, target_name));
    if !part.is_empty() {
        let s = next[region] as usize - 1;
        need += blocks(part.len()).saturating_sub(listed_blocks(&list, n, REGION_NAMES[region][s]));
    }
    // A card without a settings file must still have room for it after this
    // save; otherwise a 14-block world would leave the profile homeless.
    let reserve = if listed_blocks(&list, n, crate::SETTINGS_FILE) == 0 {
        1
    } else {
        0
    };
    if psx_mc::DATA_BLOCKS < used + need + reserve {
        return Err(McError::NoSpace);
    }
    let icon = crate::card_icon::grass_block();
    let mut title_name = [b' '; NAME_BYTES];
    if main.len() >= OFF_NAME + NAME_BYTES {
        title_name.copy_from_slice(&main[OFF_NAME..OFF_NAME + NAME_BYTES]);
    }
    let mut title_buf = [0u8; NAME_BYTES + 3];
    let title = world_title(&title_name, target, &mut title_buf);
    if !part.is_empty() {
        let s = next[region] as usize - 1;
        card.device().source(unsafe { &*core::ptr::addr_of!(BUF) }, main.len());
        crate::card_icon::write_in_place_with_icon(
            card,
            REGION_NAMES[region][s],
            title,
            part,
            &icon,
        )?;
    }
    // The write is the stored size, not the payload: a world that packs into a
    // block no longer takes a minute to write, so drop the warning.
    unsafe { SLOW_SAVE = stored_len >= SLOW_SAVE_BYTES };
    card.device().source(unsafe { &*core::ptr::addr_of!(BUF) }, 0);
    crate::card_icon::write_in_place_with_icon(card, target_name, title, main, &icon)?;
    unsafe { TARGET = target };
    Ok(())
}

/// Demo write plan: first free demo slot, exact block preflight, one file,
/// and never a world file, slot table or save counter.
#[inline(never)]
#[optimize(size)]
fn plan_demo(card: &mut Card<Staged<'_, 'static, JOB_FRAMES>>) -> psx_mc::Result<()> {
    if !card.is_formatted()? {
        return Err(McError::NotFormatted);
    }
    let mut list = [EMPTY_ENTRY; psx_mc::DATA_BLOCKS];
    let n = card.list(&mut list)?;
    let mut used = 0usize;
    let mut i = 0;
    while i < n {
        used += list[i].blocks as usize;
        i += 1;
    }
    let mut target = None;
    let mut slot = 0u8;
    while (slot as usize) < MAX_DEMO_SLOTS {
        let name = demo_name(slot);
        if listed_blocks(&list, n, demo_name_str(&name)) == 0 {
            target = Some(slot);
            break;
        }
        slot += 1;
    }
    let Some(slot) = target else {
        return Err(McError::NoSpace);
    };
    let len = unsafe { PAYLOAD };
    if len > MAX_DEMO_LEN || crate::demo::blocks_for_len(len) > psx_mc::DATA_BLOCKS - used {
        return Err(McError::NoSpace);
    }
    let buf = &mut card_buf()[..len];
    if !crate::demo::patch_slot(buf, slot) {
        return Err(McError::Protocol);
    }
    let buf = unsafe { &BUF[..len] };
    card.device().source(unsafe { &*core::ptr::addr_of!(BUF) }, 0);
    let icon = crate::card_icon::grass_block();
    let name = demo_name(slot);
    crate::card_icon::write_in_place_with_icon(card, demo_name_str(&name), DEMO_TITLE, buf, &icon)?;
    unsafe { DEMO_SLOT = slot };
    Ok(())
}

/// The save counter of a payload in BUF, if it is a save this build reads
/// (0 for versions before 11, which had none).
#[inline(never)]
#[optimize(size)] // card I/O dominates; keep the bytes
fn readable_seq(len: usize) -> Option<u32> {
    let buf = unsafe { &BUF[..len] };
    if len < 6 || buf[..4] != MAGIC || !readable(get_u16(buf, 4)) {
        return None;
    }
    let l = layout(get_u16(buf, 4));
    if len < l.hdr {
        return None;
    }
    Some(get_i32(buf, OFF_WEATHER + 16) as u32)
}

/// Whether a VOXS payload slice is a save this build can read, without
/// changing the live world or the edit store.
#[inline(never)]
#[optimize(size)]
pub(crate) fn payload_valid(buf: &[u8]) -> bool {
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
/// a kept chunk, moving the sign section and updating the header edit count.
/// Returns the new payload length; None leaves the caller to use the full
/// snapshot. Only the current packed format (v21+) is pruned.
#[inline(never)]
#[optimize(size)]
pub(crate) fn prune_payload_in_place(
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
    let mut ci = 0;
    while ci < chests {
        at += chest_len(buf, at, l)?;
        ci += 1;
    }
    at += furnaces * furn_rec(l);
    let edit_off = at;
    let edit_len = edits_len(&buf[edit_off..])?;
    let sign_off = edit_off + edit_len;
    let sign_len = crate::sign::validate(&buf[sign_off..])?;
    if sign_off > len || sign_off + sign_len > len {
        return None;
    }
    let tail_off = sign_off + sign_len;
    let tail_len = (len - tail_off).min(1 + 6 * 16);
    let section = &mut buf[edit_off..edit_off + edit_len];
    // A recording's snapshot is always this build's own.
    let pr = crate::edits::pages::Store::prune(section, keep)?;
    let new_sign_off = edit_off + pr.len;
    if new_sign_off != sign_off && sign_len != 0 {
        buf.copy_within(sign_off..sign_off + sign_len, new_sign_off);
    }
    let new_tail = new_sign_off + sign_len;
    if tail_len > 0 && new_tail != tail_off {
        buf.copy_within(tail_off..tail_off + tail_len, new_tail);
    }
    put_u16(buf, l.counts + 2, pr.records as u16);
    Some(new_tail + tail_len)
}

/// Parse a VOXS payload slice into the session's player/item/container/edit
/// state (the same parser a card load uses). Does not touch CUR_SLOT or
/// SAVE_SEQ; demo playback starts from a snapshot slice this way.
#[inline(never)]
#[optimize(size)]
pub(crate) fn load_payload(p: &mut Player, buf: &[u8]) -> Option<(u8, WorldMeta)> {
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
    if !load_v25(p, buf, l) {
        return None;
    }
    crate::mob::set_dragon_slain(buf[7] & 1 != 0);
    let d = buf[6];
    let dim = if d <= crate::world::DIM_VOID {
        d
    } else {
        crate::world::DIM_OVERWORLD
    };
    let mut meta = WorldMeta::DEFAULT;
    {
        let mut wolves = [crate::mob::NO_PARKED; crate::mob::TAMED_CAP];
        let nw = (buf[OFF_WORLD + 16] as usize).min(crate::mob::TAMED_CAP);
        let mut w = 0;
        while w < nw {
            let o = OFF_WOLVES + w * WOLF_REC;
            wolves[w] = crate::mob::Parked {
                used: true,
                dim: buf[o].min(crate::world::DIM_VOID),
                hp: get_i16(buf, o + 2).max(1),
                x: get_i32(buf, o + 4) + crate::world::off(buf[o].min(crate::world::DIM_VOID)) * crate::BLOCK,
                y: get_i32(buf, o + 8),
                z: get_i32(buf, o + 12),
                sit: buf[o + 1] & 1 != 0,
            };
            w += 1;
        }
        crate::mob::set_tamed(&wolves[..nw]);
        meta.seed = get_i32(buf, OFF_WORLD);
        meta.respawn = Some((get_i32(buf, OFF_WORLD + 4), get_i32(buf, OFF_WORLD + 8)));
        meta.day = get_i32(buf, OFF_WORLD + 12) as u32;
    }
    {
        let f = buf[OFF_WEATHER];
        meta.weather = Some(crate::weather::Saved {
            raining: f & 1 != 0,
            thundering: f & 2 != 0,
            rain_t: get_i32(buf, OFF_WEATHER + 4) as u32,
            thunder_t: get_i32(buf, OFF_WEATHER + 8) as u32,
            clear_t: get_i32(buf, OFF_WEATHER + 12) as u32,
        });
    }
    if len > OFF_FLAGS {
        meta.flags = buf[OFF_FLAGS] & crate::mode::FLAG_MASK;
        // The pre-v25 creative snapshot flag (FLAG_CREATIVE_INV) materialised
        // the whole catalogue into the old per-kind count pool. The slot
        // inventory cannot hold every kind in 36 slots, and the frozen
        // LAYOUT<n>.DAT revision keeps the catalogue fixed anyway, so the flag
        // is cleared on load: worlds keep their migrated hotbar and storage
        // stacks and fall back to the virtual creative catalogue.
        meta.flags &= !crate::mode::FLAG_CREATIVE_INV;
    }
    if len >= OFF_NAME + NAME_BYTES {
        let mut n = [b' '; NAME_BYTES];
        n.copy_from_slice(&buf[OFF_NAME..OFF_NAME + NAME_BYTES]);
        unsafe { CUR_NAME = clean_name(n) };
    }
    unsafe {
        if len >= OFF_REGION + REGION_BYTES {
            let reg = buf[OFF_REGION];
            REGIONS = if reg as usize <= REGIONS_MAX { reg } else { 0 };
            REGION = if REGIONS == 0 {
                0
            } else {
                buf[OFF_REGION + 1].min(REGIONS - 1)
            };
            TABLE.copy_from_slice(&buf[OFF_REGION + 2..OFF_REGION + 2 + FILES]);
        } else {
            REGIONS = 0;
            REGION = 0;
            TABLE = [0; FILES];
        }
        // A demo playback starts from the title with no world slot; a recording
        // start keeps the loaded world's card ownership so a later SAVE WORLD
        // still validates the card it came from.
        OWNED = CUR_SLOT.is_some();
    }
    Some((dim, meta))
}

/// Load one saved world from the card: the dimension the player saved in, or
/// None, touching nothing, if there is no save it understands. Edits land in
/// the EDIT log; the caller enters that dimension, then calls [`apply_edits`]
/// to replay them into the world (raw sets, then one remesh).
///
/// Saves before version 5 load in the overworld. A version 1 save's edit log
/// does know each edit's dimension, but not where the player stood, so it
/// cannot say which dimension the player was in without guessing.
#[inline(never)]
#[optimize(size)] // card I/O dominates; keep the bytes
pub fn load(
    p: &mut Player,
    failure: &mut LoadError,
    slot: u8,
    tick: &mut dyn FnMut(usize, usize),
) -> Option<(u8, WorldMeta)> {
    #[cfg(not(target_arch = "mips"))]
    let (slot, in_folder, from_card) = match folder::card_slot(slot) {
        Some(slot) => (slot, false, true),
        None => (slot, psx_io::ui::worlds_folder(), false),
    };
    #[cfg(target_arch = "mips")]
    let in_folder = false;
    let name_bytes = world_name(slot);
    let name = world_name_str(&name_bytes);
    let buf = &mut card_buf()[..];
    let mut card = Card::new(PacedCard::new(tick));
    let len = if in_folder {
        failure.observe(read_world(slot, buf))?
    } else {
        size_bar(&mut card, name);
        failure.observe(card.read(name, buf))?.min(buf.len())
    };
    let Some(seq) = readable_seq(len) else {
        *failure = LoadError::Unreadable;
        return None;
    };
    // A world of regions also needs the file of the one the player is in. Read
    // it behind the main save, before anything changes.
    let (mut regions, mut at, mut table) = (0u8, 0u8, [0u8; FILES]);
    let mut file = 0;
    let mut part = 0;
    {
        let buf = &mut card_buf()[..];
        let split = len >= OFF_REGION + REGION_BYTES && buf[..4] == MAGIC && get_u16(buf, 4) >= 16;
        if split && buf[OFF_REGION] as usize <= REGIONS_MAX && buf[OFF_REGION] != 0 {
            regions = buf[OFF_REGION];
            at = buf[OFF_REGION + 1].min(regions - 1);
            table.copy_from_slice(&buf[OFF_REGION + 2..OFF_REGION + 2 + FILES]);
            let seed = get_i32(buf, OFF_WORLD);
            let dim = buf[6].min(crate::world::DIM_VOID);
            file = if dim == crate::world::DIM_OVERWORLD {
                at as usize
            } else {
                FILE_INFERNO + dim as usize - 1
            };
            let held = table[file];
            if regions > 1 && (held == 1 || held == 2) {
                let name = REGION_NAMES[file][held as usize - 1];
                size_bar(&mut card, name);
                part = failure.observe(card.read(name, &mut buf[len..]))?;
                part = part.min(buf.len() - len);
                let r = &buf[len..len + part];
                if part < REGION_HDR
                    || r[..4] != REGION_MAGIC
                    || r[4] != file as u8
                    || get_i32(r, 8) != seed
                    || edits_len(&r[REGION_HDR..]).is_none()
                {
                    *failure = LoadError::Unreadable;
                    return None;
                }
            }
        }
    }
    let buf = &mut card_buf()[..];
    let old_name = unsafe { CUR_NAME };
    unsafe { CUR_NAME = default_world_name(slot) };
    let out = load_payload(p, &buf[..len]);
    if out.is_none() {
        unsafe { CUR_NAME = old_name };
    }
    unsafe {
        SAVE_SEQ = seq;
        CUR_SLOT = Some(slot);
    }
    if out.is_some() {
        unsafe {
            REGIONS = regions;
            REGION = at;
            TABLE = table;
            OWNED = true;
            // From the card into the folder: the first save finds it a place.
            #[cfg(not(target_arch = "mips"))]
            if from_card && regions <= 1 {
                CUR_SLOT = None;
                OWNED = false;
            }
        }
        if part != 0 {
            read_region(&buf[len..len + part]);
        }
    }
    out
}

/// Version 25/26: decode real slot stacks, then temporarily flatten them into
/// the old runtime model while gameplay/UI are migrated. Once the runtime uses
/// SlotInventory directly this downgrade disappears.
#[inline(never)]
#[optimize(size)] // card I/O dominates; keep the bytes
fn load_v25(p: &mut Player, buf: &[u8], l: Layout) -> bool {
    if !check_contents(buf, l) {
        return false;
    }
    p.x = get_i32(buf, 8);
    p.y = get_i32(buf, 12);
    p.z = get_i32(buf, 16);
    p.yaw = get_u16(buf, 20);
    p.health = get_i32(buf, 24);
    p.food = get_i32(buf, 28).clamp(0, crate::MAX_FOOD);
    p.efficiency = buf[33];
    p.xp = get_i32(buf, 34);
    p.sharpness = buf[OFF_EXTRA];
    p.protection = buf[OFF_EXTRA + 1];
    p.food_items = get_i32(buf, OFF_EXTRA + 4);
    p.saturation = get_i32(buf, OFF_EXTRA + 8).clamp(0, p.food * 100);
    p.exhaustion = get_i32(buf, OFF_EXTRA + 12).max(0);
    let selected = buf[OFF_HOTBAR_SEL];
    let slot_bytes = buf.get(OFF_INV..OFF_INV + PLAYER_SLOTS_BYTES);
    let Some(inv) = slot_bytes.and_then(|b| inventory::read_player_slots(b, selected)) else {
        return false;
    };
    unsafe { STOCK = inv };
    p.selected = unsafe { STOCK.selected_stack().item };
    read_contents(buf, l)
}

/// Are the chests, furnaces and edits of this payload whole and in range?
#[inline(never)]
#[optimize(size)]
fn check_contents(buf: &[u8], l: Layout) -> bool {
    let chests = buf[l.counts] as usize;
    let furnaces = buf[l.counts + 1] as usize;
    let edits = get_u16(buf, l.counts + 2) as usize;
    if chests > MAX_CHESTS || furnaces > MAX_FURNACES {
        return false;
    }
    let mut at = l.hdr;
    for _ in 0..chests {
        let Some(len) = chest_len(buf, at, l) else {
            return false;
        };
        at += len;
    }
    at += furnaces * furn_rec(l);
    let Some(edit_len) = edits_len(buf.get(at..).unwrap_or(&[])) else {
        return false;
    };
    let at = at + edit_len;
    if crate::sign::validate(buf.get(at..).unwrap_or(&[])).is_none() {
        return false;
    }
    let _ = edits;
    true
}

/// Replace the chests, furnaces and edits with a checked payload's.
#[inline(never)]
#[optimize(size)]
fn read_contents(buf: &[u8], l: Layout) -> bool {
    let chests = buf[l.counts] as usize;
    let furnaces = buf[l.counts + 1] as usize;
    let edits = get_u16(buf, l.counts + 2) as usize;
    clear_containers();
    let mut off = l.hdr;
    let mut i = 0;
    while i < chests {
        unsafe {
            CHEST_USED[i] = true;
            CHEST_X[i] = get_i16(buf, off) as i32;
            CHEST_Y[i] = get_i16(buf, off + 2) as i32;
            CHEST_Z[i] = get_i16(buf, off + 4) as i32;
            CHEST_D[i] = buf[off + 6];
            CHEST_X[i] += crate::world::off(CHEST_D[i]);
            let slots = inventory::read_chest_slots(&buf[off + l.pos..])
                .unwrap_or([ItemStack::EMPTY; CHEST_SLOTS]);
            CHEST_INV[i] = slots;
        }
        // The whole list was measured before anything changed.
        off += chest_len(buf, off, l).unwrap_or(0);
        i += 1;
    }
    let mut i = 0;
    while i < furnaces {
        unsafe {
            FURN_USED[i] = true;
            FURN_X[i] = get_i16(buf, off) as i32;
            FURN_Y[i] = get_i16(buf, off + 2) as i32;
            FURN_Z[i] = get_i16(buf, off + 4) as i32;
            FURN_D[i] = buf[off + 6];
            FURN_X[i] += crate::world::off(FURN_D[i]);
            let o = off + l.pos;
            FURN_IN[i] = kind(buf[o]);
            FURN_OUT[i] = kind(buf[o + 1]);
            FURN_IN_N[i] = get_u16(buf, o + 2);
            FURN_FUEL[i] = get_u16(buf, o + 4);
            let fk = buf[off + 7];
            FURN_FUEL_KIND[i] = if fk == crate::WOOD || fk == crate::PLANK {
                fk
            } else {
                COAL_ORE
            };
            FURN_OUT_N[i] = get_u16(buf, o + 6);
            FURN_PROG[i] = get_u16(buf, o + 8);
        }
        off += furn_rec(l);
        i += 1;
    }
    unsafe {
        let fix = if get_u16(buf, 4) < 30 {
            bstate::migrate_pre30
        } else {
            bstate::migrate
        };
        let got = if get_u16(buf, 4) >= 31 {
            EDITS.read(&buf[off..])
        } else {
            EDITS.read_old(&buf[off..], fix)
        };
        if let Some(n) = got {
            let sign_len = crate::sign::load(&buf[off + n..]);
            let rest = &buf[off + n + sign_len..];
            crate::vehicle::load(rest);
            let riders = 1 + rest.first().map_or(0, |&c| c as usize) * crate::vehicle::REC_BYTES;
            crate::guests::load(rest.get(riders..).unwrap_or(&[]));
        } else {
            // Never go on with an empty list: the next save would write it over
            // the world.
            EDITS.clear();
            return false;
        }
    }
    note_torches();
    let _ = edits;
    true
}

/// Tell the mob spawner where the loaded edits put torches.
#[inline(never)]
#[optimize(size)]
fn note_torches() {
    crate::torch_forget();
    unsafe {
        EDITS.for_kinds(crate::TAG_TORCH, &mut |d, x, y, z, b| {
            if crate::kind_of(b) == crate::TORCH {
                crate::torch_note(x + crate::world::off(d), y, z, d);
            }
        });
    }
}

/// Forget every chest and furnace. Loading replaces the session's containers
/// rather than merging with them: the old code kept them, so a chest placed
/// before a load stayed registered at a spot the loaded world may not have.
#[inline(never)]
#[optimize(size)] // card I/O dominates; keep the bytes
fn clear_containers() {
    unsafe {
        CHEST_USED = [false; MAX_CHESTS];
        FURN_USED = [false; MAX_FURNACES];
    }
    crate::sign::clear();
}

/// Apply the loaded edits to the world (raw sets + one remesh per chunk).
#[inline(never)]
#[optimize(size)] // a load, not a gameplay frame: its bytes are worth more than its cycles
pub fn apply_edits() {
    if crate::duo::ON {
        return; // every chunk is made with its edits on
    }
    let dim = crate::world::dimension();
    let (bx, bz) = crate::world::centre();
    // Only the loaded ring has blocks to set; circuits further off are noted.
    let r = crate::far::grid() * 16;
    unsafe {
        EDITS.for_near(dim, bx - r, bx + r, bz - r, bz + r, crate::TAG_CIRCUIT, &mut |d, x, y, z, b| {
            if d == dim {
                crate::world::set_raw_pub(x, y, z, b);
                crate::redstone::note(x, y, z, b);
            }
        });
    }
    crate::world::remesh_loaded();
}
