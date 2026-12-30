//! Headless demo audit: a per-second fingerprint of the whole simulation,
//! printed to the emulator's guest debug log while a demo plays.
//!
//! A demo already records the exact inputs and the exact sim-tick count of every
//! frame, so playback is a pure function of (build, demo bytes): the same build
//! replays a take tick for tick whatever the frame rate. This module makes that
//! property *observable*: once a second it hashes the state that decides what
//! happens next (player, inventory, mobs, entity pools, world queues, RNGs,
//! edits near the player) and writes one line. `tools/voxide-tools`'s
//! `demo-audit` binary runs the take, saves the lines as a tape, and diffs a
//! later build against it: the first line that differs names the second and the
//! state group that moved.
//!
//! Never part of a shipping build. The feature implies `emulator-telemetry`,
//! whose debug-log port only an emulator decodes (a console would fault on the
//! store), and the audit disc is packed with `--diag`. No tape, size or RAM cost
//! is paid by the game; the tape is a host-side text file.

use crate::inventory::ItemStack;
use crate::*;

/// Sim ticks between fingerprints: one second of game time.
pub(crate) const STEP: u32 = 60;

/// FNV-1a over one little-endian word, for the module-level fingerprints that
/// cannot reach the crate's private state from here.
#[inline]
pub(crate) fn mix(mut h: u32, v: u32) -> u32 {
    let mut i = 0;
    while i < 4 {
        h ^= (v >> (i * 8)) & 0xFF;
        h = h.wrapping_mul(0x0100_0193);
        i += 1;
    }
    h
}

const SEED: u32 = 0x811C_9DC5;

#[derive(Copy, Clone)]
struct H(u32);

impl H {
    #[inline]
    const fn new() -> H {
        H(SEED)
    }
    #[inline]
    fn w(mut self, v: u32) -> H {
        self.0 = mix(self.0, v);
        self
    }
    #[inline]
    fn i(self, v: i32) -> H {
        self.w(v as u32)
    }
    #[inline]
    fn b(self, v: bool) -> H {
        self.w(v as u32)
    }
    #[inline]
    fn item(self, s: &ItemStack) -> H {
        self.w(s.item as u32)
            .w(s.count as u32)
            .w(s.durability as u32)
    }
}

// ---- Audit driver ---------------------------------------------------------

static mut ACTIVE: bool = false;
static mut INDEX: usize = 0;
static mut COUNT: usize = 0;
static mut STARTED: bool = false;
static mut NEXT_ANCHOR: u32 = STEP;

/// True while an audit run owns the demo chain (so the title's random attract
/// picker and its pad cancel must stay out of the way).
#[inline]
pub(crate) fn active() -> bool {
    unsafe { ACTIVE }
}

/// Print the pool size and queue the first disc demo. Always takes over the
/// boot: with no takes on the disc it prints `AUDIT NONE` and halts, which the
/// runner reports as a failure rather than falling through to the title.
#[inline]
pub(crate) fn start() -> bool {
    let count = music::cd_demo_count();
    if count == 0 {
        line("AUDIT NONE");
        halt();
    }
    unsafe {
        ACTIVE = true;
        INDEX = 0;
        COUNT = count;
    }
    let mut buf = [0u8; LINE];
    let mut at = 0;
    put_bytes(&mut buf, &mut at, b"AUDIT POOL ");
    put_dec(&mut buf, &mut at, count as u32);
    emit(&buf, at);
    queue(0);
    true
}

fn queue(i: usize) {
    unsafe {
        STARTED = false;
        NEXT_ANCHOR = STEP;
        TITLE_DEMO = true;
        TITLE_DEMO_CD = true;
        TITLE_DEMO_INDEX = i;
        TITLE_ATTRACT = true;
    }
}

/// A demo's playback reached its end. Print the terminal fingerprint, then
/// chain the next take or halt so the emulator keeps the last frame still.
#[inline(never)]
#[optimize(size)]
pub(crate) fn advance(player: &Player, day: u32, dwell: u16) -> bool {
    end_line(player, day, dwell);
    let next = unsafe { INDEX + 1 };
    if next >= unsafe { COUNT } {
        line("AUDIT DONE");
        halt();
    }
    unsafe { INDEX = next };
    queue(next);
    true
}

/// A take that will not load (bad file, wrong layout revision, disc removed):
/// say which one and stop, instead of dropping to the title and looking like a
/// hang to the runner.
#[inline(never)]
#[optimize(size)]
pub(crate) fn load_failed() -> ! {
    let mut buf = [0u8; LINE];
    let mut at = 0;
    put_bytes(&mut buf, &mut at, b"AUDIT LOAD FAILED ");
    put_bytes(&mut buf, &mut at, demo_name().as_bytes());
    emit(&buf, at);
    halt();
}

/// The playback was abandoned before its last frame (the game's own guards:
/// a recorded music command that cannot start, a read fault). A tape cannot be
/// blessed from a take that did not finish, so name it and stop instead of
/// sitting on the title until the runner's idle timeout.
#[inline(never)]
#[optimize(size)]
pub(crate) fn stopped() -> ! {
    let mut buf = [0u8; LINE];
    let mut at = 0;
    put_bytes(&mut buf, &mut at, b"AUDIT STOPPED ");
    put_bytes(&mut buf, &mut at, demo_name().as_bytes());
    emit(&buf, at);
    halt();
}

fn halt() -> ! {
    loop {
        interrupts::wait_vblank();
    }
}

/// Called once per frame after the world's own timers have run. The state read
/// here is the end of the frame, which is the last point the frame mutates it.
#[inline]
pub(crate) fn frame(player: &Player, day: u32, dwell: u16) {
    if !unsafe { ACTIVE } {
        return;
    }
    if !unsafe { STARTED } {
        unsafe { STARTED = true };
        begin_line();
    }
    let tick = unsafe { SIM_TICK };
    if tick >= unsafe { NEXT_ANCHOR } {
        let at = unsafe { NEXT_ANCHOR };
        unsafe { NEXT_ANCHOR = at + STEP };
        // The bench times frames; hashing the world takes 5 to 14M cycles.
        if !cfg!(feature = "perf-bench") {
            record_line(player, day, dwell, at);
        }
    }
}

// ---- Fingerprints ---------------------------------------------------------

fn player_hash(p: &Player) -> u32 {
    let mut h = H::new()
        .i(p.x)
        .i(p.y)
        .i(p.z)
        .i(p.vy)
        .i(p.vy_frac)
        .i(p.x_frac)
        .i(p.z_frac)
        .i(p.yaw_frac)
        .i(p.pitch_frac)
        .w(p.yaw as u32)
        .w(p.pitch as i32 as u32)
        .b(p.on_ground)
        .b(p.fly)
        .i(p.health)
        .i(p.fall_peak)
        .i(p.air)
        .i(p.burn)
        .i(p.hurt_cd)
        .i(p.last_hurt)
        .i(p.hazard_t)
        .i(p.regen_tick)
        .i(p.heal_frac)
        .i(p.food)
        .i(p.food_items)
        .i(p.exhaustion)
        .i(p.saturation)
        .w(p.selected as u32)
        .i(p.xp)
        .w(p.efficiency as u32)
        .w(p.sharpness as u32)
        .w(p.protection as u32)
        .b(p.sprinting)
        .b(p.sneaking)
        .w(p.eff_speed as u32)
        .w(p.eff_strength as u32)
        .w(p.eff_regen as u32)
        .w(p.eff_fire as u32)
        .w(p.bob)
        .w(p.bob_amp as u32)
        .w(p.hurt_tilt as u32)
        .w(p.sprint_tap as u32)
        .w(p.fly_tap as u32)
        .w(p.attack_t as u32)
        .b(p.sprint_latch)
        .b(p.was_fwd);
    let inv = unsafe { &*core::ptr::addr_of!(STOCK) };
    h = h.w(inv.selected as u32);
    let mut i = 0;
    while i < inv.slots.len() {
        h = h.item(&inv.slots[i]);
        i += 1;
    }
    i = 0;
    while i < inv.armor.len() {
        h = h.item(&inv.armor[i]);
        i += 1;
    }
    h = h.item(&inv.offhand);
    // The held stack is the one the player acts with; a mismatch there matters
    // even if every other slot agrees.
    h.w(inv.selected_stack().item as u32).0
}

fn world_hash(player: &Player, day: u32, dwell: u16) -> u32 {
    let dim = world::dimension();
    let mut h = H::new()
        .w(dim as u32)
        .w(day)
        .w(unsafe { SIM_TICK })
        .w(unsafe { WORLD_RAND })
        .w(dwell as u32)
        .w(world::audit_hash())
        .w(world::fluid_pending() as u32)
        .w(world::blasts_pending() as u32)
        .b(world::blast_busy())
        .w(tnt::audit_hash())
        .w(weather::audit_hash())
        .w(redstone::audit_hash())
        .w(sleep::active() as u32)
        .w(sleep::darkness() as u32);
    // Fixture stores: contents and timers, all of which change what the world
    // does next even when the player stands still. A free slot hashes as free and
    // nothing else: claiming one overwrites every field, so what the previous
    // take left in it cannot reach the simulation, and hashing it made a tape
    // depend on which take ran before. The one exception is the furnace XP
    // remainder, which a newly claimed slot does keep.
    unsafe {
        let mut i = 0;
        while i < PS1_FURNACES {
            h = h.b(FURN_USED[i]).i(FURN_XP_FRAC[i]);
            if !FURN_USED[i] {
                i += 1;
                continue;
            }
            h = h
                .i(FURN_X[i])
                .i(FURN_Y[i])
                .i(FURN_Z[i])
                .w(FURN_D[i] as u32)
                .w(FURN_IN[i] as u32)
                .w(FURN_IN_N[i] as u32)
                .w(FURN_FUEL[i] as u32)
                .w(FURN_FUEL_KIND[i] as u32)
                .w(FURN_OUT[i] as u32)
                .w(FURN_OUT_N[i] as u32)
                .w(FURN_PROG[i] as u32);
            i += 1;
        }
        i = 0;
        while i < PS1_CHESTS {
            h = h.b(CHEST_USED[i]);
            if !CHEST_USED[i] {
                i += 1;
                continue;
            }
            h = h
                .i(CHEST_X[i])
                .i(CHEST_Y[i])
                .i(CHEST_Z[i])
                .w(CHEST_D[i] as u32);
            let mut k = 0;
            while k < inventory::CHEST_SLOTS {
                h = h.item(&CHEST_INV[i][k]);
                k += 1;
            }
            i += 1;
        }
        i = 0;
        while i < MAX_CROPS {
            if CROP_T[i] != 0 {
                h = h
                    .i(CROP_X[i])
                    .i(CROP_Y[i])
                    .i(CROP_Z[i])
                    .w(CROP_D[i] as u32);
            }
            h = h.w(CROP_T[i] as u32);
            i += 1;
        }
        i = 0;
        while i < MAX_SAPS {
            if SAP_T[i] != 0 {
                h = h
                    .i(SAP_X[i])
                    .i(SAP_Y[i])
                    .i(SAP_Z[i])
                    .w(SAP_D[i] as u32);
            }
            h = h.w(SAP_T[i] as u32);
            i += 1;
        }
    }
    // The edit cells around the player: the block state a divergent edit would
    // change first. `for_chunk` yields cells, not records, so coalescing the
    // store cannot move the fingerprint on its own.
    let cx = world_to_block_x(player.x) >> 4;
    let cz = world_to_block_z(player.z) >> 4;
    let mut edit_h = H::new();
    let mut x = cx - 1;
    while x <= cx + 1 {
        let mut z = cz - 1;
        while z <= cz + 1 {
            unsafe {
                (*core::ptr::addr_of_mut!(EDITS)).for_chunk(dim, x, z, |lx, ly, lz, b| {
                    edit_h = edit_h
                        .i(x * 16 + lx as i32)
                        .i(ly as i32)
                        .i(z * 16 + lz as i32)
                        .w(b as u32);
                });
            }
            z += 1;
        }
        x += 1;
    }
    // A few block cells at the feet and around it: terrain or a broken edit that
    // has not yet moved the player still shows up here.
    let bx = world_to_block_x(player.x);
    let by = world_to_block_y(player.y);
    let bz = world_to_block_z(player.z);
    let mut probe = H::new();
    let mut i = 0;
    while i < 9 {
        let (dx, dy, dz) = match i {
            0 => (0, 0, 0),
            1 => (0, 1, 0),
            2 => (0, -1, 0),
            3 => (1, 0, 0),
            4 => (-1, 0, 0),
            5 => (0, 0, 1),
            6 => (0, 0, -1),
            7 => (0, 2, 0),
            _ => (0, -2, 0),
        };
        probe = probe.w(get_block_i32(bx + dx, by + dy, bz + dz) as u32);
        i += 1;
    }
    h.w(edit_h.0).w(probe.0).0
}

fn entity_hash() -> u32 {
    let mut h = H::new()
        .w(mob::audit_hash())
        .w(mob::player_arrows() as u32);
    unsafe {
        h = h.w(XP_PENDING as u32);
        let mut i = 0;
        while i < MAX_DROPS {
            h = h
                .w(DROP_ITEM[i] as u32)
                .w(DROP_N[i] as u32)
                .w(DROP_DUR[i] as u32)
                .w(DROP_FLY[i] as u32)
                .i(DROP_X[i])
                .i(DROP_Y[i])
                .i(DROP_Z[i])
                .i(DROP_VX[i])
                .i(DROP_VY[i])
                .i(DROP_VZ[i])
                .w(DROP_AGE[i] as u32)
                .w(DROP_DELAY[i] as u32)
                .b(DROP_REST[i]);
            i += 1;
        }
        i = 0;
        while i < MAX_PARTICLES {
            h = h
                .w(PART_LIFE[i] as u32)
                .i(PART_X[i])
                .i(PART_Y[i])
                .i(PART_Z[i])
                .i(PART_VX[i])
                .i(PART_VY[i])
                .i(PART_VZ[i]);
            i += 1;
        }
    }
    h.0
}

// ---- Debug-log lines ------------------------------------------------------

fn put_bytes(buf: &mut [u8], at: &mut usize, bytes: &[u8]) {
    let mut i = 0;
    while i < bytes.len() && *at < buf.len() {
        buf[*at] = bytes[i];
        *at += 1;
        i += 1;
    }
}

fn put_dec(buf: &mut [u8], at: &mut usize, mut v: u32) {
    let mut digits = [0u8; 10];
    let mut n = 0;
    loop {
        digits[n] = b'0' + (v % 10) as u8;
        v /= 10;
        n += 1;
        if v == 0 {
            break;
        }
    }
    while n > 0 && *at < buf.len() {
        n -= 1;
        buf[*at] = digits[n];
        *at += 1;
    }
}

fn put_hex(buf: &mut [u8], at: &mut usize, v: u32) {
    let mut shift = 28i32;
    while shift >= 0 && *at < buf.len() {
        let d = ((v >> shift) & 0xF) as u8;
        buf[*at] = if d < 10 { b'0' + d } else { b'a' + d - 10 };
        *at += 1;
        shift -= 4;
    }
}

fn emit(buf: &[u8], len: usize) {
    // SAFETY: every writer only stores ASCII digits, letters and spaces.
    let text = unsafe { core::str::from_utf8_unchecked(&buf[..len]) };
    #[cfg(target_arch = "mips")]
    telemetry::debug_log(text);
    // The PC port has no debug port: the lines go where its console goes, so
    // its run can be held against the PS1's own tapes.
    #[cfg(not(target_arch = "mips"))]
    psx_rt::tty::println(text);
}

const LINE: usize = 128;

fn line(text: &str) {
    let mut buf = [0u8; LINE];
    let mut at = 0;
    put_bytes(&mut buf, &mut at, text.as_bytes());
    emit(&buf, at);
}

fn demo_name() -> &'static str {
    music::cd_demo_name(unsafe { INDEX })
}

fn begin_line() {
    let mut buf = [0u8; LINE];
    let mut at = 0;
    put_bytes(&mut buf, &mut at, b"AUDIT BEGIN ");
    put_bytes(&mut buf, &mut at, demo_name().as_bytes());
    put_bytes(&mut buf, &mut at, b" frames=");
    put_dec(&mut buf, &mut at, demo_run::play_frames());
    put_bytes(&mut buf, &mut at, b" ticks=");
    put_dec(&mut buf, &mut at, demo_run::play_ticks());
    emit(&buf, at);
}

fn record_line(player: &Player, day: u32, dwell: u16, tick: u32) {
    let p = player_hash(player);
    let w = world_hash(player, day, dwell);
    let m = entity_hash();
    let mut buf = [0u8; LINE];
    let mut at = 0;
    put_bytes(&mut buf, &mut at, b"AUDIT ");
    put_bytes(&mut buf, &mut at, demo_name().as_bytes());
    put_bytes(&mut buf, &mut at, b" ");
    put_dec(&mut buf, &mut at, tick);
    put_bytes(&mut buf, &mut at, b" ");
    put_hex(&mut buf, &mut at, p);
    put_bytes(&mut buf, &mut at, b" ");
    put_hex(&mut buf, &mut at, w);
    put_bytes(&mut buf, &mut at, b" ");
    put_hex(&mut buf, &mut at, m);
    if AUDIT_BLOCKS {
        let (blocks, edits, cells) = truth(player);
        for v in [blocks, edits, cells] {
            put_bytes(&mut buf, &mut at, b" ");
            put_hex(&mut buf, &mut at, v);
        }
    }
    emit(&buf, at);
}

/// One number for everything the audit looks at, added to `sum` (online.rs).
#[cfg(feature = "prints")]
pub(crate) fn sum(sum: u32, player: &Player, day: u32, dwell: u16) -> u32 {
    H(sum).w(player_hash(player)).w(world_hash(player, day, dwell)).w(entity_hash()).0
}

/// One line a second for the seat whose pass ends here (`net-audit`).
#[cfg(feature = "net-audit")]
pub(crate) fn seat_line(player: &Player, day: u32, dwell: u16) {
    let tick = unsafe { SIM_TICK };
    if tick % STEP != 0 {
        return;
    }
    let mut buf = [0u8; LINE];
    let mut at = 0;
    put_bytes(&mut buf, &mut at, b"NET ");
    put_dec(&mut buf, &mut at, duo::seat() as u32);
    put_bytes(&mut buf, &mut at, b" ");
    put_dec(&mut buf, &mut at, tick);
    for v in [player_hash(player), world_hash(player, day, dwell), entity_hash()] {
        put_bytes(&mut buf, &mut at, b" ");
        put_hex(&mut buf, &mut at, v);
    }
    emit(&buf, at);
}

/// VOXIDE_AUDIT_BLOCKS=1 adds three columns that no change of the edit store's
/// layout can move: the blocks standing in the 3x3 chunks around the player,
/// the edited cells there in any order, and how many of those there are. For
/// telling a changed block from a changed order; the committed tapes are
/// without them.
const AUDIT_BLOCKS: bool = option_env!("VOXIDE_AUDIT_BLOCKS").is_some();

fn cell_hash(x: i32, y: i32, z: i32, b: u8) -> u32 {
    H::new().i(x).i(y).i(z).w(b as u32).0
}

#[inline(never)]
fn truth(player: &Player) -> (u32, u32, u32) {
    let dim = world::dimension();
    let cx = world_to_block_x(player.x) >> 4;
    let cz = world_to_block_z(player.z) >> 4;
    let (mut blocks, mut edits, mut cells) = (0u32, 0u32, 0u32);
    for x in (cx - 1) * 16..(cx + 2) * 16 {
        for z in (cz - 1) * 16..(cz + 2) * 16 {
            for y in 0..world::CH {
                let b = get_block_i32(x, y, z);
                if b != 0 {
                    blocks = blocks.wrapping_add(cell_hash(x, y, z, b));
                }
            }
        }
    }
    for x in cx - 1..=cx + 1 {
        for z in cz - 1..=cz + 1 {
            unsafe {
                (*core::ptr::addr_of_mut!(EDITS)).for_chunk(dim, x, z, |lx, ly, lz, b| {
                    let (x, z) = (x * 16 + lx as i32, z * 16 + lz as i32);
                    edits = edits.wrapping_add(cell_hash(x, ly as i32, z, b));
                    cells += 1;
                });
            }
        }
    }
    (blocks, edits, cells)
}

fn end_line(player: &Player, day: u32, dwell: u16) {
    let p = player_hash(player);
    let w = world_hash(player, day, dwell);
    let m = entity_hash();
    let mut buf = [0u8; LINE];
    let mut at = 0;
    put_bytes(&mut buf, &mut at, b"AUDIT END ");
    put_bytes(&mut buf, &mut at, demo_name().as_bytes());
    put_bytes(&mut buf, &mut at, b" ");
    put_dec(&mut buf, &mut at, unsafe { SIM_TICK });
    put_bytes(&mut buf, &mut at, b" ");
    put_hex(&mut buf, &mut at, p);
    put_bytes(&mut buf, &mut at, b" ");
    put_hex(&mut buf, &mut at, w);
    put_bytes(&mut buf, &mut at, b" ");
    put_hex(&mut buf, &mut at, m);
    emit(&buf, at);
}
