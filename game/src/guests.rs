//! The players of a world, by profile name: what a world save keeps for each
//! of them after its vehicles.
//!
//! The save's own player fields stay what they always were, the state of one
//! player: here called the owner, who is whoever plays the world alone. The
//! section names the owner's profile (nobody's until the world is first opened
//! by two) and holds a record for every profile that has played it, the
//! owner's too. The one-player build only carries the section through a load
//! and a save.
//!
//!   0 "GST1"   4 records   5..8 zero   8 owner's name (8)   16 records
//!   record: 0 name (8), 8 x y z (i32), 20 yaw (u16), 22 pitch (i16),
//!   24 dimension, 25 hotbar slot, 26 health, 27 food, 28 efficiency,
//!   29 sharpness, 30 protection, 31 zero, 32 experience (i32),
//!   36 saturation (u16), 38 exhaustion (u16), 40 respawn x z (i32), 48 slots

#[cfg(feature = "duo")]
use crate::*;

const NAME: usize = 8;
const HEAD: usize = 16;
const REC: usize = 48 + crate::inventory::PLAYER_SLOTS_BYTES;
/// Profiles a world remembers on the console.
const CAP_PS1: usize = 8;
/// The most there is room for: a server sees more than a console does.
const CAP: usize = if cfg!(target_arch = "mips") { CAP_PS1 } else { 64 };
/// The section's largest size.
pub const MAX: usize = HEAD + CAP * REC;
const MAGIC: [u8; 4] = *b"GST1";
static mut DATA: [u8; MAX] = [0; MAX];

fn data() -> &'static mut [u8; MAX] {
    unsafe { &mut *core::ptr::addr_of_mut!(DATA) }
}

fn length(src: &[u8]) -> usize {
    if src.len() < HEAD || src[..4] != MAGIC || src[4] as usize > CAP {
        return 0;
    }
    let n = HEAD + src[4] as usize * REC;
    if n <= src.len() { n } else { 0 }
}

/// Leave no more than a console takes in a section: the owner's and the first.
#[cfg(not(target_arch = "mips"))]
pub fn trim(s: &mut [u8]) -> usize {
    let n = length(s);
    if n <= HEAD + CAP_PS1 * REC {
        return n;
    }
    let owner = (0..s[4] as usize).find(|i| s[HEAD + i * REC..][..NAME] == s[8..8 + NAME]);
    if let Some(i) = owner.filter(|&i| i >= CAP_PS1) {
        s.copy_within(HEAD + i * REC..HEAD + (i + 1) * REC, HEAD + (CAP_PS1 - 1) * REC);
    }
    s[4] = CAP_PS1 as u8;
    HEAD + CAP_PS1 * REC
}

#[cfg(all(test, not(target_arch = "mips")))]
mod tests {
    use super::*;

    #[test]
    fn a_servers_players_are_cut_to_a_consoles_and_the_owner_stays() {
        extern crate std;
        for (count, owner) in [(3usize, 1usize), (8, 7), (12, 2), (12, 11)] {
            let mut s = std::vec![0u8; HEAD + count * REC];
            s[..4].copy_from_slice(&MAGIC);
            s[4] = count as u8;
            for i in 0..count {
                s[HEAD + i * REC..][..NAME].fill(b'A' + i as u8);
            }
            s[8..16].fill(b'A' + owner as u8);
            let n = trim(&mut s);
            let left = count.min(CAP_PS1);
            assert_eq!((n, s[4] as usize), (HEAD + left * REC, left));
            assert!((0..left).any(|i| s[HEAD + i * REC] == b'A' + owner as u8));
        }
    }
}

/// Records this world may have.
#[cfg(feature = "duo")]
#[inline(always)]
fn cap() -> usize {
    #[cfg(not(target_arch = "mips"))]
    if big_world() {
        return CAP;
    }
    CAP_PS1
}

/// A new world: nobody has played it.
pub fn clear() {
    data()[..HEAD].fill(0);
}

/// Take the section at the start of `src`, if there is one.
#[inline(never)]
pub fn load(src: &[u8]) {
    clear();
    let n = length(src);
    data()[..n].copy_from_slice(&src[..n]);
}

/// Write the section; returns its length, 0 when no two have played here.
#[inline(never)]
pub fn save(out: &mut [u8]) -> usize {
    let n = length(&data()[..]);
    if n > out.len() {
        return 0;
    }
    out[..n].copy_from_slice(&data()[..n]);
    n
}

/// Which record each seat plays.
#[cfg(feature = "duo")]
static mut AT: [usize; duo::MAX] = {
    let mut at = [0; duo::MAX];
    let mut s = 0;
    while s < duo::MAX {
        at[s] = s;
        s += 1;
    }
    at
};

#[cfg(feature = "duo")]
mod seats {
    use super::*;

    fn rec(i: usize) -> &'static mut [u8] {
        &mut data()[HEAD + i * REC..HEAD + (i + 1) * REC]
    }

    fn find(name: &[u8; NAME]) -> Option<usize> {
        (0..data()[4] as usize).find(|&i| rec(i)[..NAME] == *name)
    }

    /// A record for `name`: a new one, or a full world's first that nobody
    /// needs now.
    fn add(name: &[u8; NAME], seat: usize) -> usize {
        let n = data()[4] as usize;
        let i = if n < cap() {
            data()[4] = n as u8 + 1;
            n
        } else {
            let owner = owner();
            let kept = |i| (0..duo::seats()).any(|s| s != seat && unsafe { AT[s] } == i);
            (0..n).find(|&i| !kept(i) && i != owner).unwrap_or(0)
        };
        rec(i).fill(0);
        rec(i)[..NAME].copy_from_slice(name);
        i
    }

    fn owner() -> usize {
        let mut name = [0u8; NAME];
        name.copy_from_slice(&data()[8..8 + NAME]);
        find(&name).unwrap_or(0)
    }

    fn put(r: &mut [u8], at: usize, v: i32) {
        r[at..at + 4].copy_from_slice(&v.to_le_bytes());
    }

    fn get(r: &[u8], at: usize) -> i32 {
        i32::from_le_bytes([r[at], r[at + 1], r[at + 2], r[at + 3]])
    }

    /// Write the pass's player into record `i`.
    #[inline(never)]
    fn pack(i: usize, p: &Player) {
        let r = rec(i);
        let (dim, _) = world::true_x(world_to_block_x(p.x));
        put(r, 8, p.x - world::off(dim) * BLOCK);
        put(r, 12, p.y);
        put(r, 16, p.z);
        r[20..22].copy_from_slice(&p.yaw.to_le_bytes());
        r[22..24].copy_from_slice(&p.pitch.to_le_bytes());
        r[24] = dim;
        r[26] = p.health.clamp(0, 255) as u8;
        r[27] = p.food.clamp(0, 255) as u8;
        r[28] = p.efficiency;
        r[29] = p.sharpness;
        r[30] = p.protection;
        put(r, 32, p.xp);
        r[36..38].copy_from_slice(&(p.saturation.clamp(0, 65535) as u16).to_le_bytes());
        r[38..40].copy_from_slice(&(p.exhaustion.clamp(0, 65535) as u16).to_le_bytes());
        unsafe {
            put(r, 40, RESPAWN_BX);
            put(r, 44, RESPAWN_BZ);
            r[25] = STOCK.selected;
            inventory::write_player_slots(&STOCK, &mut r[48..]);
        }
    }

    /// Give the pass record `i`'s player. `near` is where someone stands who
    /// is in the world now: a dead player starts beside them, and so does one
    /// left in another dimension of an old world, whose dimensions are files of
    /// their own.
    #[inline(never)]
    fn unpack(i: usize, p: &mut Player, near: (i32, i32, i32)) {
        let r = rec(i);
        let there = r[24] == world::dim_of(world_to_block_x(near.0));
        let here = r[26] != 0 && r[24] <= world::DIM_VOID && (there || save::world_regions() < 2);
        (p.x, p.y, p.z) = if here { (get(r, 8) + world::off(r[24]) * BLOCK, get(r, 12), get(r, 16)) } else { near };
        p.fall_peak = p.y;
        p.yaw = u16::from_le_bytes([r[20], r[21]]) & 0x0FFF;
        p.pitch = i16::from_le_bytes([r[22], r[23]]);
        p.health = if r[26] == 0 { MAX_HEALTH } else { (r[26] as i32).min(MAX_HEALTH) };
        p.food = if r[26] == 0 { MAX_FOOD } else { (r[27] as i32).min(MAX_FOOD) };
        (p.efficiency, p.sharpness, p.protection) = (r[28].min(3), r[29].min(3), r[30].min(3));
        p.xp = get(r, 32).max(0);
        p.saturation = i32::from(u16::from_le_bytes([r[36], r[37]])).min(p.food * 100);
        p.exhaustion = i32::from(u16::from_le_bytes([r[38], r[39]]));
        unsafe {
            RESPAWN_BX = get(r, 40);
            RESPAWN_BZ = get(r, 44);
            if let Some(s) = inventory::read_player_slots(&r[48..], r[25]) {
                STOCK = s;
            }
        }
        p.selected = held_item();
    }

    /// The world is open and `p` its owner, as the save has it: name the
    /// owner, and make sure there is a record for them.
    pub fn open(names: &[[u8; NAME]; duo::MAX], p: &Player) {
        if data()[..4] != MAGIC {
            data()[..HEAD].fill(0);
            data()[..4].copy_from_slice(&MAGIC);
            data()[8..8 + NAME].copy_from_slice(&names[0]);
            add(&names[0], 0);
        }
        pack(owner(), p);
    }

    /// Give the pass the player of `seat`: `p` holds the owner on entry.
    pub fn enter(seat: usize, name: &[u8; NAME], p: &mut Player) {
        let near = (p.x, p.y, p.z);
        let i = find(name).unwrap_or_else(|| {
            let i = add(name, seat);
            starter_kit();
            // At the world's spawn, as after a death without a bed. An old
            // world's Overworld is not at hand while its owner is elsewhere:
            // then `unpack` starts them beside the owner.
            let (wx, wz) = unsafe { (WORLD_BX, WORLD_BZ) };
            unsafe { (RESPAWN_BX, RESPAWN_BZ) = (wx, wz) };
            let home = world::dim_of(world_to_block_x(near.0)) == world::DIM_OVERWORLD;
            let new = if home || save::world_regions() < 2 {
                world::stand(seat, wx, wz);
                spawn_player()
            } else {
                Player { health: MAX_HEALTH, food: MAX_FOOD, saturation: SPAWN_SATURATION, exhaustion: 0, xp: 0,
                    efficiency: 0, sharpness: 0, protection: 0, ..*p }
            };
            pack(i, &new);
            i
        });
        unsafe { AT[seat] = i };
        unpack(i, p, near);
    }

    /// Keep the pass's player: a save may start in the other's pass.
    pub fn note(p: &Player) {
        pack(unsafe { AT[duo::seat()] }, p);
    }

    /// Run `f` with the owner in the pass's place: the save's own fields are
    /// the owner's.
    pub fn as_owner<R>(p: &Player, f: impl FnOnce(&Player) -> R) -> R {
        note(p);
        let mut q = *p;
        let r = unsafe {
            let (stock, bed) = (STOCK, (RESPAWN_BX, RESPAWN_BZ));
            unpack(owner(), &mut q, (p.x, p.y, p.z));
            let r = f(&q);
            STOCK = stock;
            (RESPAWN_BX, RESPAWN_BZ) = bed;
            r
        };
        r
    }
}
#[cfg(feature = "duo")]
pub use seats::*;
