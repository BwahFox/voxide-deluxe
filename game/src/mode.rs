//! Per-world options stored in the save and chosen on the create screen:
//! game mode (survival or creative), difficulty (normal or peaceful), world
//! type (normal terrain, flat or Sky Islands) and the locked time of day.

/// Save flag bits (version 18's one-byte flags field, later bits added).
pub const FLAG_CREATIVE: u8 = 1;
pub const FLAG_FLAT: u8 = 2;
pub const FLAG_PEACEFUL: u8 = 4;
pub const FLAG_SKY: u8 = 8;
pub const FLAG_TIME_LOCK: u8 = 16;
/// The creative catalogue has been materialised into the actual inventory
/// (VOXS snapshot); later versions must not re-stock it from a changed
/// creative layout.
pub const FLAG_CREATIVE_INV: u8 = 32;
/// 1.3 terrain: the retuned "V2" surface generator. Absent means the 1.2
/// generator, which is what every world saved before 1.3 was built with --
/// so an old card loads as V1 without any conversion. New worlds set
/// this bit by default.
pub const FLAG_ALPHA: u8 = 64;
/// The PC's: this world has the PC's limits, not the console's. The console and
/// older versions ignore the bit, and a save of theirs is without it: PS1 mode.
pub const FLAG_PC: u8 = 128;
/// All flags this build understands (older loaders masked with 7). Every bit
/// of the byte is now named and bit 7 stays 0: a new option needs a VOXS bump,
/// because `save::readable` refuses a newer version outright rather than
/// masking bits it does not know. (The PC took bit 7 for `FLAG_PC`, which only it reads.)
pub const FLAG_MASK: u8 =
    FLAG_CREATIVE | FLAG_FLAT | FLAG_PEACEFUL | FLAG_SKY | FLAG_TIME_LOCK | FLAG_CREATIVE_INV | FLAG_ALPHA
        | if cfg!(target_arch = "mips") { 0 } else { FLAG_PC };

#[cfg(not(target_arch = "mips"))]
static mut PC: bool = false;
#[cfg(not(target_arch = "mips"))]
pub fn pc_limits() -> bool {
    unsafe { PC }
}
#[cfg(not(target_arch = "mips"))]
pub fn set_pc_limits(on: bool) {
    unsafe { PC = on };
}

static mut CREATIVE: bool = false;
static mut FLAT: bool = false;
static mut PEACEFUL: bool = false;
static mut SKY: bool = false;
static mut TIME_LOCK: bool = false;
static mut ALPHA: bool = false;
static mut CREATIVE_INV: bool = false;

/// Creative mode: flight, no damage or hunger, instant mining, unlimited
/// blocks and the whole item catalogue in the inventory.
#[inline]
pub fn creative() -> bool {
    unsafe { CREATIVE }
}

/// Whether this save's creative inventory has already been stocked into the
/// real INV array (and must not be re-stocked from a newer catalogue).
#[inline]
pub fn creative_inv() -> bool {
    unsafe { CREATIVE_INV }
}

/// True when creative play is using the live catalogue (normal gameplay):
/// the creative screen lists every catalogue entry even with no saved count,
/// and nothing is materialised into `INV` until the player takes an item.
/// Demo snapshots set `FLAG_CREATIVE_INV` and use their real saved inventory.
#[inline]
pub fn virtual_creative() -> bool {
    creative() && !creative_inv()
}

pub fn set_creative_inv(on: bool) {
    unsafe { CREATIVE_INV = on };
}

/// The flat world generator (an overworld of grass over dirt over bedrock).
#[inline]
pub fn flat() -> bool {
    unsafe { FLAT }
}

/// Peaceful difficulty: no hostile mobs spawn or hurt the player.
#[inline]
pub fn peaceful() -> bool {
    unsafe { PEACEFUL }
}

/// Sky Islands overworld generator (floating islands instead of terrain).
#[inline]
pub fn sky() -> bool {
    unsafe { SKY }
}

/// 1.3 surface generator ("V2 terrain") rather than the 1.2 one.
#[inline]
pub fn alpha() -> bool {
    unsafe { ALPHA }
}

/// Time-of-day lock: the world clock does not advance on its own.
#[inline]
pub fn time_locked() -> bool {
    unsafe { TIME_LOCK }
}

pub fn set_creative(on: bool) {
    unsafe { CREATIVE = on };
}

pub fn set_peaceful(on: bool) {
    unsafe { PEACEFUL = on };
}

pub fn set_alpha(on: bool) {
    unsafe { ALPHA = on };
}

pub fn set_flat(on: bool) {
    unsafe {
        FLAT = on;
        if on {
            SKY = false;
        }
    };
}

pub fn set_sky(on: bool) {
    unsafe {
        SKY = on;
        if on {
            FLAT = false;
        }
    };
}

pub fn set_time_locked(on: bool) {
    unsafe { TIME_LOCK = on };
}

pub fn flags() -> u8 {
    #[cfg(not(target_arch = "mips"))]
    let pc = pc_limits() as u8 * FLAG_PC;
    #[cfg(target_arch = "mips")]
    let pc = 0;
    pc | (creative() as u8) * FLAG_CREATIVE
        | (flat() as u8) * FLAG_FLAT
        | (peaceful() as u8) * FLAG_PEACEFUL
        | (sky() as u8) * FLAG_SKY
        | (time_locked() as u8) * FLAG_TIME_LOCK
        | (creative_inv() as u8) * FLAG_CREATIVE_INV
        | (alpha() as u8) * FLAG_ALPHA
}

pub fn apply_flags(flags: u8) {
    unsafe {
        CREATIVE = flags & FLAG_CREATIVE != 0;
        PEACEFUL = flags & FLAG_PEACEFUL != 0;
        FLAT = flags & FLAG_FLAT != 0;
        SKY = flags & FLAG_SKY != 0;
        if FLAT {
            SKY = false;
        }
        TIME_LOCK = flags & FLAG_TIME_LOCK != 0;
        CREATIVE_INV = flags & FLAG_CREATIVE_INV != 0;
        ALPHA = flags & FLAG_ALPHA != 0;
        #[cfg(not(target_arch = "mips"))]
        {
            PC = flags & FLAG_PC != 0;
        }
    }
}

/// Back to a plain survival world at the title screen.
pub fn reset() {
    apply_flags(0);
}
