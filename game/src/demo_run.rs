//! PS1 demo glue: recording/playback state over the shared `save::BUF` and
//! `demo` streams, snapshot restore/prune, block-budget prompt,
//! recording stop screen, and card/CD demo loading. The pure format/codec
//! lives in `demo.rs`.

use crate::demo::{
    self, AudioEvent, Decoder, DecodeStep, Encoder, FrameState, Header, HEADER_LEN, AUDIO_CAP,
    AUDIO_REC, MAX_BLOCKS,
};
use crate::*;

/// Demos are one player's. No menu of splitscreen leads to one, and with this
/// the program does not carry the 30 KB for them.
pub(crate) const CAN: bool = !crate::duo::ON;

const IDLE: u8 = 0;
const RECORDING: u8 = 1;
const PLAYING: u8 = 2;

static mut STATE: u8 = IDLE;
static mut INPUT_CAP: usize = 0;
static mut INPUT_LEN: usize = 0;
static mut AUDIO_LEN: usize = 0;
static mut FRAME_COUNT: u32 = 0;
static mut SIM_TICKS: u32 = 0;
static mut CHOSEN_BLOCKS: u8 = 1;
static mut SNAPSHOT_LEN: usize = 0;
static mut VISITED: [u8; demo::VISITED_BYTES] = [0; demo::VISITED_BYTES];
static mut ENC: Encoder = Encoder::new();
static mut SIM: demo::SimEncoder = demo::SimEncoder::new();
static mut SIM_LEN: usize = 0;
static mut PROFILE_X: u8 = 100;
static mut PROFILE_Y: u8 = 100;
static mut PROFILE_FLAGS: u8 = 0;
static mut FULL: bool = false;
static mut LAST_DIM: u8 = 0xFF;
static mut LAST_CX: i32 = i32::MAX;
static mut LAST_CZ: i32 = i32::MAX;

static mut DEC: Decoder = Decoder::new(0, 0);
static mut PLAY_INPUT_LEN: usize = 0;
static mut PLAY_SIM_OFF: usize = 0;
static mut PLAY_SIM_LEN: usize = 0;
static mut PLAY_AUDIO_OFF: usize = 0;
static mut PLAY_AUDIO_LEN: usize = 0;
static mut PLAY_AUDIO_POS: usize = 0;
/// The loaded take's totals, for the demo audit's BEGIN line (audit builds
/// only: shipping playback never asks).
#[cfg(any(feature = "demo-audit", feature = "prints"))]
static mut PLAY_FRAMES: u32 = 0;
#[cfg(any(feature = "demo-audit", feature = "prints"))]
static mut PLAY_TICKS: u32 = 0;
static mut PLAY_CD: bool = false;
static mut PLAY_MODAL: bool = false;
static mut CHEAT_FLAGS: u16 = 0;
pub(crate) fn recording() -> bool {
    CAN && unsafe { STATE == RECORDING }
}

pub(crate) fn playing() -> bool {
    CAN && unsafe { STATE == PLAYING }
}

/// True while a recording or demo playback drives semantic stick input.
pub(crate) fn input_semantic() -> bool {
    // An agent's play is made into a demo afterwards (agent_view.rs), so it runs
    // under a demo's rules from the start.
    #[cfg(not(target_arch = "mips"))]
    if psx_io::agent::active() {
        return true;
    }
    unsafe { STATE != IDLE }
}

pub(crate) fn look_speed_x() -> i32 {
    unsafe { PROFILE_X as i32 }
}

pub(crate) fn look_speed_y() -> i32 {
    unsafe { PROFILE_Y as i32 }
}

pub(crate) fn invert_y() -> bool {
    unsafe { PROFILE_FLAGS & demo::PROFILE_INVERT_Y != 0 }
}

pub(crate) fn sprint_toggle() -> bool {
    unsafe { PROFILE_FLAGS & demo::PROFILE_SPRINT_TOGGLE != 0 }
}

pub(crate) fn sneak_toggle() -> bool {
    unsafe { PROFILE_FLAGS & demo::PROFILE_SNEAK_TOGGLE != 0 }
}

/// True while a demo's stick bytes are exact signed deadzone-scaled axes
/// (`PROFILE_RAW_AXES`, converted legacy demos) instead of semantic pairs.
pub(crate) fn raw_axes() -> bool {
    unsafe { PROFILE_FLAGS & demo::PROFILE_RAW_AXES != 0 }
}

pub(crate) fn input_used() -> usize {
    unsafe { INPUT_LEN }
}

pub(crate) fn input_cap() -> usize {
    unsafe { INPUT_CAP }
}

pub(crate) fn input_near_full() -> bool {
    unsafe {
        STATE == RECORDING
            && (INPUT_CAP - INPUT_LEN < 16 || ENC.len + 16 > u16::MAX as usize)
    }
}

/// Buttons of the last recorded event state (the encoder's baseline), so a
/// modal that is not part of the recorded stream cannot leak its pad into the
/// next gameplay frame's edge detector.
pub(crate) fn prev_buttons() -> ButtonState {
    if playing() {
        ButtonState::from_bits(unsafe { DEC.prev.buttons })
    } else {
        ButtonState::from_bits(unsafe { ENC.prev.buttons })
    }
}

/// True while a demo has modal-UI frames in its input stream.
pub(crate) fn modal_frames() -> bool {
    unsafe { PLAY_MODAL }
}

/// Stick movement (raw counts from the captured resting centre) needed to
/// count as a deliberate real-pad cancel during demo playback. The resting
/// centre is captured per pad so a worn or off-centre DualShock does not look
/// like input just because it is plugged in; the 60-count threshold matches the
/// largest gameplay deadzone setting, so a pad that only behaves at that
/// deadzone cannot cancel a demo from rest drift either.
const REAL_STICK_DZ: i32 = 60;
static mut REAL_STICK_CENTER: [u8; 4] = [128; 4];
static mut REAL_STICK_CENTER_VALID: bool = false;

/// Calibrate the resting stick centre from the pad at demo playback start.
#[inline(never)]
#[optimize(size)]
pub(crate) fn reset_real_input(state: &PadState) {
    unsafe {
        if state.mode.has_sticks() {
            let s = state.sticks;
            REAL_STICK_CENTER = [s.left_x, s.left_y, s.right_x, s.right_y];
            REAL_STICK_CENTER_VALID = true;
        } else {
            REAL_STICK_CENTER = [128; 4];
            REAL_STICK_CENTER_VALID = false;
        }
    }
}

/// Any real player input: a newly pressed button or a deliberate stick move
/// away from the pad's captured resting centre.
#[inline(never)]
#[optimize(size)]
pub(crate) fn real_input(state: &PadState, prev: ButtonState) -> bool {
    use psx_pad::PadMode;
    match state.mode {
        PadMode::Disconnected => {
            unsafe { REAL_STICK_CENTER_VALID = false };
            return false;
        }
        PadMode::Unknown => return false,
        PadMode::Digital | PadMode::Analog | PadMode::Config | PadMode::Negcon => {}
    }
    if state.buttons.bits() & !prev.bits() != 0 {
        return true;
    }
    if !state.mode.has_sticks() {
        return false;
    }
    let s = state.sticks;
    unsafe {
        if !REAL_STICK_CENTER_VALID {
            REAL_STICK_CENTER = [s.left_x, s.left_y, s.right_x, s.right_y];
            REAL_STICK_CENTER_VALID = true;
            return false;
        }
        let c = REAL_STICK_CENTER;
        let moved = |v: u8, centre: u8| (v as i32 - centre as i32).abs() > REAL_STICK_DZ;
        moved(s.left_x, c[0])
            || moved(s.left_y, c[1])
            || moved(s.right_x, c[2])
            || moved(s.right_y, c[3])
    }
}

/// Pad buttons for one frame of a modal UI (sign read/editor).
/// Recording appends a `sim_n = 0` frame to the input stream; playback
/// consumes the next recorded frame and aborts on any real pad input.
/// `None` means playback must exit the demo.
#[inline(never)]
#[optimize(size)]
pub(crate) fn modal_pad(state: &PadState, real_prev: &mut ButtonState) -> Option<ButtonState> {
    if playing() {
        if real_input(state, *real_prev) {
            return None;
        }
        *real_prev = state.buttons;
        return next_playback_frame().map(|st| ButtonState::from_bits(st.buttons));
    }
    if recording() {
        let st = FrameState::with_buttons(state.buttons.bits(), 0);
        let _ = record_frame(st);
    }
    Some(state.buttons)
}

pub(crate) fn frames() -> u32 {
    unsafe { FRAME_COUNT }
}

/// Recorded frames and sim ticks of the take now playing (0 otherwise).
#[cfg(any(feature = "demo-audit", feature = "prints"))]
pub(crate) fn play_frames() -> u32 {
    unsafe { PLAY_FRAMES }
}

#[cfg(any(feature = "demo-audit", feature = "prints"))]
pub(crate) fn play_ticks() -> u32 {
    unsafe { PLAY_TICKS }
}

pub(crate) fn sim_ticks() -> u32 {
    unsafe { SIM_TICKS }
}

/// Put a normal virtual-creative session back after a demo recording that
/// materialised the catalogue for its snapshot. No-op for survival or for a
/// save that was already a materialised creative inventory before recording.
#[inline(never)]
#[optimize(size)]
pub(crate) fn reset_session() {
    crate::layout::reset();
    unsafe {
        STATE = IDLE;
        INPUT_CAP = 0;
        INPUT_LEN = 0;
        AUDIO_LEN = 0;
        FRAME_COUNT = 0;
        SIM_TICKS = 0;
        CHOSEN_BLOCKS = 1;
        SNAPSHOT_LEN = 0;
        VISITED = [0; demo::VISITED_BYTES];
        ENC = Encoder::new();
        SIM = demo::SimEncoder::new();
        SIM_LEN = 0;
        PROFILE_X = 100;
        PROFILE_Y = 100;
        PROFILE_FLAGS = 0;
        FULL = false;
        LAST_DIM = 0xFF;
        LAST_CX = i32::MAX;
        LAST_CZ = i32::MAX;
        DEC = Decoder::new(0, 0);
        PLAY_INPUT_LEN = 0;
        PLAY_SIM_OFF = 0;
        PLAY_SIM_LEN = 0;
        PLAY_AUDIO_OFF = 0;
        PLAY_AUDIO_LEN = 0;
        PLAY_AUDIO_POS = 0;
        PLAY_CD = false;
        PLAY_MODAL = false;
        CHEAT_FLAGS = 0;
        REAL_STICK_CENTER = [128; 4];
        REAL_STICK_CENTER_VALID = false;
    }
    if !save::busy() {
        save::reset_demo_scratch();
    }
}

/// Capture the session cheat state that is not in the VOXS snapshot.
pub(crate) fn capture_cheats(player: &Player) -> u16 {
    let mut f = 0u16;
    if cheat::god() {
        f |= demo::FLAG_CHEAT_GOD;
    }
    if cheat::hud_hidden() {
        f |= demo::FLAG_CHEAT_HUD;
    }
    if player.fly {
        f |= demo::FLAG_CHEAT_FLY;
    }
    f
}

/// Restore the session cheat toggles from a demo header flag word.
fn apply_cheats(player: &mut Player, flags: u16) {
    cheat::restore_flags(
        flags & demo::FLAG_CHEAT_GOD != 0,
        flags & demo::FLAG_CHEAT_HUD != 0,
    );
    player.fly = flags & demo::FLAG_CHEAT_FLY != 0;
    player.fly_tap = 0;
    if player.fly {
        player.vy = 0;
    }
}

/// Lay the world out as the snapshot a recording starts from, at the very end
/// of BUF; returns its length, 0 if it does not fit. While recording, BUF holds
/// (in this order) room for the header, the events growing up, the sim-tick
/// runs growing down to meet them, the sound commands, and this.
/// `demo::input_cap` counts all of it against the take's size, which is never
/// more than BUF.
#[inline(never)]
#[optimize(size)]
pub(crate) fn take_snapshot(player: &Player, day: u32) -> usize {
    let buf = save::card_buf();
    let len = save::serialize_into(buf, player, day);
    let at = buf.len() - len;
    buf.copy_within(..len, at);
    len
}

/// The `len` bytes `take_snapshot` left.
pub(crate) fn snapshot(len: usize) -> &'static mut [u8] {
    let buf = save::card_buf();
    let at = buf.len() - len;
    &mut buf[at..]
}

/// Start recording from the snapshot `take_snapshot` left. Reserves the BUF
/// layout and marks the starting loaded ring.
#[inline(never)]
#[optimize(size)]
pub(crate) fn begin_recording(
    player: &mut Player,
    snapshot_len: usize,
    blocks: u8,
    cheats: u16,
) -> bool {
    if save::busy() || playing() || blocks == 0 || blocks as usize > MAX_BLOCKS {
        return false;
    }
    let Some(cap) = demo::input_cap(blocks as usize, snapshot_len) else {
        return false;
    };
    let total = HEADER_LEN + cap + AUDIO_CAP + snapshot_len;
    if total > demo::payload_capacity(blocks as usize)
        || total > save::card_buf().len()
    {
        return false;
    }
    unsafe {
        STATE = RECORDING;
        INPUT_CAP = cap;
        ENC = Encoder::new();
        SIM = demo::SimEncoder::new();
        SIM_LEN = 0;
        PROFILE_X = crate::SET_LOOK_PCT.clamp(25, 200) as u8;
        PROFILE_Y = crate::SET_LOOK_PCT_Y.clamp(25, 200) as u8;
        PROFILE_FLAGS = 0;
        if crate::SET_INVERT_Y {
            PROFILE_FLAGS |= demo::PROFILE_INVERT_Y;
        }
        if crate::SET_SPRINT_TOGGLE {
            PROFILE_FLAGS |= demo::PROFILE_SPRINT_TOGGLE;
        }
        if crate::SET_SNEAK_TOGGLE {
            PROFILE_FLAGS |= demo::PROFILE_SNEAK_TOGGLE;
        }
        if crate::SET_BOBBING {
            PROFILE_FLAGS |= demo::PROFILE_BOBBING;
        }
        INPUT_LEN = 0;
        AUDIO_LEN = 0;
        FRAME_COUNT = 0;
        SIM_TICKS = 0;
        CHOSEN_BLOCKS = blocks;
        SNAPSHOT_LEN = snapshot_len;
        FULL = false;
        VISITED = [0; demo::VISITED_BYTES];
        LAST_DIM = 0xFF;
        LAST_CX = i32::MAX;
        LAST_CZ = i32::MAX;
        DEC = Decoder::new(0, 0);
        PLAY_CD = false;
        CHEAT_FLAGS = cheats & demo::FLAG_CHEAT_MASK;
    }
    apply_cheats(player, unsafe { CHEAT_FLAGS });
    note_position(player.x, player.z, world::dimension());
    true
}

/// The part of BUF (`len` bytes) that a demo under way leaves alone.
#[optimize(size)]
pub(crate) fn idle(len: usize) -> (usize, usize) {
    unsafe {
        if recording() {
            (HEADER_LEN + INPUT_CAP + AUDIO_CAP, len - SNAPSHOT_LEN)
        } else if playing() {
            (PLAY_AUDIO_OFF + PLAY_AUDIO_LEN, len)
        } else {
            (0, len)
        }
    }
}

#[inline(never)]
#[optimize(size)]
pub(crate) fn record_frame(state: FrameState) -> bool {
    if !recording() || unsafe { FULL } {
        return false;
    }
    let buf = save::kept_buf();
    let base = HEADER_LEN;
    let cap = unsafe { INPUT_CAP };
    let event_len = unsafe { ENC.len };
    let sim_len = unsafe { SIM_LEN };
    let enc_need = unsafe { ENC.bytes_needed(state) };
    let mut next_sim = unsafe { SIM };
    let mut run_buf = [0u8; 6];
    let sim_add = match next_sim.push(state.sim_n) {
        Some((value, run)) => demo::encode_sim_run(value, run, &mut run_buf),
        None => 0,
    };
    let Some(total) = event_len
        .checked_add(enc_need)
        .and_then(|v| v.checked_add(sim_len))
        .and_then(|v| v.checked_add(sim_add))
    else {
        unsafe { FULL = true };
        return false;
    };
    if total > cap {
        unsafe { FULL = true };
        return false;
    }
    // Event bytes grow up from HEADER_LEN; the sim-tick RLE grows down from
    // the end of the same room, last byte first, and is turned round when the
    // take is assembled.
    let (out, sims) = buf[base..base + cap].split_at_mut(cap - sim_len - sim_add);
    if !unsafe { ENC.push(out, state) } {
        unsafe { FULL = true };
        return false;
    }
    put_sim_run(sims, &run_buf[..sim_add]);
    unsafe {
        SIM = next_sim;
        SIM_LEN = sim_len + sim_add;
        INPUT_LEN = ENC.len + SIM_LEN;
        FRAME_COUNT = FRAME_COUNT.wrapping_add(1);
        SIM_TICKS = SIM_TICKS.wrapping_add(state.sim_n as u32);
    }
    true
}

/// Put `run` in front of the sim-tick runs, back to front.
fn put_sim_run(sims: &mut [u8], run: &[u8]) {
    for (k, &b) in run.iter().enumerate() {
        sims[run.len() - 1 - k] = b;
    }
}

#[inline(never)]
#[optimize(size)]
pub(crate) fn note_position(x: i32, z: i32, dim: u8) {
    if !recording() {
        return;
    }
    let cx = crate::world_to_block_x(x) >> 4;
    let cz = crate::world_to_block_z(z) >> 4;
    unsafe {
        if dim == LAST_DIM && cx == LAST_CX && cz == LAST_CZ {
            return;
        }
        LAST_DIM = dim;
        LAST_CX = cx;
        LAST_CZ = cz;
        demo::mark_ring(&mut VISITED, dim, cx, cz);
    }
}

/// Record one jukebox command in the 256-byte side table. Returns false when
/// the table is full; the take stays valid and further commands are ignored.
#[inline(never)]
#[optimize(size)]
pub(crate) fn record_audio(frame: u32, cmd: u8, a: u8, b: u8) -> bool {
    if !recording() {
        return false;
    }
    let off = HEADER_LEN + unsafe { INPUT_CAP } + unsafe { AUDIO_LEN };
    let buf = save::kept_buf();
    if off + AUDIO_REC > HEADER_LEN + unsafe { INPUT_CAP } + AUDIO_CAP
        || off + AUDIO_REC > buf.len()
    {
        return false;
    }
    let e = AudioEvent { frame, cmd, a, b };
    if !demo::encode_audio(&e, &mut buf[off..off + AUDIO_REC]) {
        return false;
    }
    unsafe { AUDIO_LEN += AUDIO_REC };
    true
}

#[inline(never)]
#[optimize(size)]
pub(crate) fn cancel_recording() {
    reset_session();
}

/// Move a v3 compressed body's stored bytes to the end of `BUF`, decompress the
/// logical body to `HEADER_LEN`, and return the logical file length.
///
/// BUF is 112 KiB and the largest demo is 32 KiB, so the two forms never meet:
/// `HEADER_LEN + body_len` must end below where the stored bytes now start. The
/// decoder reads its source and writes its destination as disjoint slices, so
/// one buffer is enough and no new static is needed.
#[inline(never)]
#[optimize(size)]
fn unpack_demo_body(stored_len: usize, h: &Header) -> Option<usize> {
    let body = demo::body_len(h)?;
    let total = HEADER_LEN.checked_add(body)?;
    let src_len = stored_len.checked_sub(HEADER_LEN)?;
    if src_len == 0 {
        return None;
    }
    let buf = save::card_buf();
    let tail = buf.len().checked_sub(src_len)?;
    if total > tail {
        // Would overlap the source: refuse rather than decode over itself.
        return None;
    }
    buf.copy_within(HEADER_LEN..stored_len, tail);
    let (head, rest) = buf.split_at_mut(tail);
    let got = psx_mc::v2::decompress(&rest[..src_len], &mut head[HEADER_LEN..total])?;
    if got != body {
        return None;
    }
    Some(total)
}

/// Parse the demo stored in `BUF[..len]`, decompressing a v3 body in place, and
/// validate its streams. Returns the header and the logical file length, so the
/// demo list and playback share one definition of "this file is good".
pub(crate) fn read_demo_header(len: usize) -> Option<(Header, usize)> {
    // Each borrow of BUF ends before the next one starts: decompression takes
    // it again, and two overlapping `&mut` views of the same static would be a
    // lie the compiler cannot check.
    let codec;
    let h = {
        let buf = save::card_buf();
        if len > buf.len() {
            return None;
        }
        codec = demo::body_codec(&buf[..len]);
        demo::parse_stored(&buf[..len])?
    };
    let logical = match codec {
        demo::CODEC_NONE => len,
        demo::CODEC_V2 => unpack_demo_body(len, &h)?,
        _ => return None,
    };
    let buf = save::card_buf();
    if !demo::validate_body(&h, &buf[HEADER_LEN..logical]) {
        return None;
    }
    Some((h, logical))
}

/// Prune the snapshot to visited chunks, assemble one contiguous demo
/// file in BUF and seal its header/checksum. Recording ends on success.
#[inline(never)]
#[optimize(size)]
pub(crate) fn assemble_recording() -> Option<usize> {
    if !recording() {
        return None;
    }
    let full_snap = unsafe { SNAPSHOT_LEN };
    let cap = unsafe { INPUT_CAP };
    let event_len = unsafe { ENC.len };
    let mut sim_len = unsafe { SIM_LEN };
    let mut sim = unsafe { SIM };
    if let Some((value, run)) = sim.finish() {
        let mut run_buf = [0u8; 6];
        let n = demo::encode_sim_run(value, run, &mut run_buf);
        if event_len + sim_len + n > cap {
            return None;
        }
        let at = HEADER_LEN + cap - sim_len - n;
        put_sim_run(&mut save::card_buf()[at..], &run_buf[..n]);
        sim_len += n;
    }
    let input_len = event_len + sim_len;
    if input_len > cap {
        return None;
    }
    let audio_len = unsafe { AUDIO_LEN };
    let audio_off = HEADER_LEN + cap;
    let blocks = unsafe { CHOSEN_BLOCKS } as usize;
    if HEADER_LEN + input_len + audio_len + full_snap > demo::payload_capacity(blocks) {
        return None;
    }
    let pruned_len = {
        let bits = unsafe { &*core::ptr::addr_of!(VISITED) };
        save::prune_payload_in_place(snapshot(full_snap), |dim, cx, cz| {
            demo::is_visited(bits, dim, cx, cz)
        })
        .unwrap_or(full_snap)
    };
    let total = HEADER_LEN + input_len + audio_len + pruned_len;
    if total > demo::payload_capacity(blocks) || total > save::card_buf().len() {
        return None;
    }
    let buf = save::card_buf();
    // Close the gaps in order, each part moving down over room already done
    // with.
    let sim_at = HEADER_LEN + cap - sim_len;
    buf[sim_at..sim_at + sim_len].reverse();
    buf.copy_within(sim_at..sim_at + sim_len, HEADER_LEN + event_len);
    if audio_len != 0 {
        buf.copy_within(audio_off..audio_off + audio_len, HEADER_LEN + input_len);
    }
    let snap_at = HEADER_LEN + input_len + audio_len;
    let held = buf.len() - full_snap;
    buf.copy_within(held..held + pruned_len, snap_at);
    let mut h = Header::EMPTY;
    h.flags = (if audio_len != 0 { demo::FLAG_AUDIO } else { 0 })
        | demo::FLAG_MODAL_FRAMES
        | unsafe { CHEAT_FLAGS };
    h.frame_count = unsafe { FRAME_COUNT };
    h.sim_ticks = unsafe { SIM_TICKS };
    h.input_len = event_len as u16;
    h.sim_len = sim_len as u16;
    h.audio_len = audio_len as u16;
    h.snapshot_len = pruned_len as u32;
    h.world_name = save::current_name();
    h.slot = 0;
    h.look_speed_x = unsafe { PROFILE_X };
    h.look_speed_y = unsafe { PROFILE_Y };
    h.profile_flags = unsafe { PROFILE_FLAGS };
    h.layout = crate::layout::current_id();
    let mut hdr = [0u8; HEADER_LEN];
    demo::write_header(&mut hdr, &h);
    buf[..HEADER_LEN].copy_from_slice(&hdr);
    if !demo::seal(buf, total) {
        return None;
    }
    // Then try the compressed body. It is written into BUF's own tail (the
    // file starts at 44 bytes and the largest demo is 32 KiB of a 112 KiB
    // buffer) and proved by decoding it against the original, so a demo that
    // saves card blocks can never be one that cannot replay.
    let stored = pack_demo_body(total).unwrap_or(total);
    unsafe {
        STATE = IDLE;
        INPUT_CAP = 0;
        INPUT_LEN = 0;
        AUDIO_LEN = 0;
        FRAME_COUNT = 0;
        SIM_TICKS = 0;
        SIM = demo::SimEncoder::new();
        SIM_LEN = 0;
    }
    save::reset_demo_scratch();
    Some(stored)
}

/// Compress the sealed file in `BUF[..total]` as a v3 body. Returns the stored
/// length when that is strictly smaller and decodes back byte-identical;
/// otherwise the caller keeps the verbatim file.
#[inline(never)]
#[optimize(size)]
fn pack_demo_body(total: usize) -> Option<usize> {
    let body = total.checked_sub(HEADER_LEN)?;
    if body == 0 {
        return None;
    }
    let buf = save::card_buf();
    let cap = buf.len().checked_sub(total)?;
    // The mesher's scratch, lent for this one call.
    let tables = save::pack_tables();
    let (src_part, dst_part) = buf.split_at_mut(total);
    let n = fastlz_v2::compress_v2_stream(
        &src_part[HEADER_LEN..total],
        &mut dst_part[..cap],
        tables,
    )?;
    if n >= body {
        return None;
    }
    // Prove the stream before trusting it.
    let buf = save::card_buf();
    if !fastlz_v2::v2_decodes_to(&buf[total..total + n], &buf[HEADER_LEN..total]) {
        return None;
    }
    buf.copy_within(total..total + n, HEADER_LEN);
    let mut hdr = [0u8; HEADER_LEN];
    hdr.copy_from_slice(&buf[..HEADER_LEN]);
    demo::set_body_codec(&mut hdr, demo::CODEC_V2);
    buf[..HEADER_LEN].copy_from_slice(&hdr);
    let stored = HEADER_LEN + n;
    if !demo::seal(buf, stored) {
        return None;
    }
    Some(stored)
}

// ---- Playback --------------------------------------------------------------

/// Begin replaying the validated demo file currently in BUF.
#[inline(never)]
#[optimize(size)]
fn start_playback(h: Header, source_cd: bool) {
    let input_len = h.input_len as usize;
    let sim_len = h.sim_len as usize;
    unsafe {
        DEC = Decoder::new_mode(
            h.frame_count,
            h.sim_ticks,
            h.profile_flags & demo::PROFILE_RAW_AXES != 0,
        );
        PLAY_INPUT_LEN = input_len;
        PLAY_SIM_OFF = HEADER_LEN + input_len;
        PLAY_SIM_LEN = sim_len;
        PLAY_AUDIO_OFF = HEADER_LEN + input_len + sim_len;
        PLAY_AUDIO_LEN = h.audio_len as usize;
        PLAY_AUDIO_POS = 0;
        PLAY_CD = source_cd;
        PLAY_MODAL = h.flags & demo::FLAG_MODAL_FRAMES != 0;
        #[cfg(feature = "demo-audit")]
        {
            PLAY_FRAMES = h.frame_count;
            PLAY_TICKS = h.sim_ticks;
        }
        PROFILE_X = h.look_speed_x;
        PROFILE_Y = h.look_speed_y;
        PROFILE_FLAGS = h.profile_flags;
        STATE = PLAYING;
    }
}

/// Decode the next recorded gameplay frame, or None at the end / on a bad
/// stream (the caller returns to the title).
#[inline(never)]
#[optimize(size)]
pub(crate) fn next_playback_frame() -> Option<FrameState> {
    if !playing() {
        return None;
    }
    let buf = save::kept_buf();
    let input_len = unsafe { PLAY_INPUT_LEN };
    let sim_off = unsafe { PLAY_SIM_OFF };
    let sim_len = unsafe { PLAY_SIM_LEN };
    if sim_off.checked_add(sim_len).map_or(true, |e| e > buf.len())
        || HEADER_LEN + input_len > buf.len()
    {
        return None;
    }
    let events = &buf[HEADER_LEN..HEADER_LEN + input_len];
    let sim = &buf[sim_off..sim_off + sim_len];
    let dec = unsafe { &mut *core::ptr::addr_of_mut!(DEC) };
    match dec.next_frame(events, sim) {
        DecodeStep::Frame(st) => Some(st),
        DecodeStep::End | DecodeStep::Error => None,
    }
}

/// Apply any recorded jukebox commands at `frame` (called once per playback
/// frame).
#[inline(never)]
#[optimize(size)]
pub(crate) fn apply_audio_at(frame: u32) {
    if !playing() {
        return;
    }
    let buf = save::kept_buf();
    let off = unsafe { PLAY_AUDIO_OFF };
    let len = unsafe { PLAY_AUDIO_LEN };
    let mut pos = unsafe { PLAY_AUDIO_POS };
    if off + len > buf.len() || len % AUDIO_REC != 0 {
        return;
    }
    while pos + AUDIO_REC <= len {
        let Some(e) = demo::decode_audio(&buf[off + pos..off + pos + AUDIO_REC]) else {
            break;
        };
        if e.frame > frame {
            break;
        }
        match e.cmd {
            demo::AUDIO_STOP => music::jukebox_stop(),
            demo::AUDIO_PLAY => music::jukebox_play(music::SRC_GAME, e.a, e.b),
            _ => {}
        }
        pos += AUDIO_REC;
    }
    unsafe { PLAY_AUDIO_POS = pos };
}

// ---- Shared snapshot restore ----------------------------------------------

fn reset_transient() {
    mob::reset_session();
    tnt::reset_session();
    world::reset_session();
    weather::reset();
    clear_world_entities();
    torch_forget();
    unsafe { redstone::reset() };
    sleep::cancel();
    bow::reset();
    cheat::reset();
    equip::reset();
    grid::reset();
    inv::inventory_open_grid();
    inv::inventory_open(crate::AIR);
    inv::container_open(0);
    crate::reset_runtime_state();
}

/// Restore a VOXS payload slice into the live world exactly as a card load
/// does, starting from a cold transient simulation state. Used by the clean
/// recording start and both demo playback paths.
#[inline(never)]
#[optimize(size)]
pub(crate) fn restore_snapshot(
    player: &mut Player,
    day: &mut u32,
    fb: &mut screen::Screen,
    font: &FontAtlas,
    payload: &[u8],
    kind: loading::Kind,
) -> Result<(u8, save::WorldMeta), save::LoadError> {
    #[cfg(not(target_arch = "mips"))]
    let _console = far::Take::begin();
    restore_world(player, day, fb, font, payload, kind)
}

/// `restore_snapshot`, at the view distance in force.
#[inline(always)]
pub(crate) fn restore_world(
    player: &mut Player,
    day: &mut u32,
    fb: &mut screen::Screen,
    font: &FontAtlas,
    payload: &[u8],
    kind: loading::Kind,
) -> Result<(u8, save::WorldMeta), save::LoadError> {
    settle_gpu();
    music::jukebox_stop();
    loading::set_kind(kind);
    present_loading(fb, font, 0, 1);
    if !save::payload_valid(payload) {
        return Err(save::LoadError::Unreadable);
    }
    reset_transient();
    let Some((dim, meta)) = save::load_payload(player, payload) else {
        return Err(save::LoadError::Unreadable);
    };
    crate::restore_world_state(player, day, fb, font, dim, &meta);
    Ok((dim, meta))
}

// ---- Card preflight and recording size prompt ------------------------------

#[inline(never)]
#[optimize(size)]
fn block_prompt(
    min_blocks: usize,
    max_blocks: usize,
    free: usize,
    snapshot_len: usize,
    font: &FontAtlas,
    fb: &mut screen::Screen,
) -> Option<u8> {
    settle_gpu();
    let mut chosen = min_blocks;
    let mut prev = poll_pad().buttons;
    let mut buf = [0u8; 48];
    loop {
        sfx::tick();
        music::tick();
        let pad = poll_pad().buttons;
        if pad.pressed_since(prev, button::CIRCLE) {
            sfx::blip();
            return None;
        }
        if pad.pressed_since(prev, button::LEFT) && chosen > min_blocks {
            chosen -= 1;
            sfx::blip();
        }
        if pad.pressed_since(prev, button::RIGHT) && chosen < max_blocks {
            chosen += 1;
            sfx::blip();
        }
        if pad.pressed_since(prev, button::CROSS) {
            sfx::confirm();
            return Some(chosen as u8);
        }
        prev = pad;
        // The menu dialog, laid out as a short form: the chosen budget in
        // large print, the card's numbers under it, the hints on top.
        crate::wash_now();
        crate::panel_frame_now(
            font,
            MENU_PANEL_X,
            MENU_PANEL_Y,
            MENU_PANEL_W,
            120,
            "RECORD DEMO",
        );
        let x = crate::hint_now(font, MENU_PANEL_X + 14, 26, "<>", PS_KEY, "SIZE");
        let x = crate::hint_now(font, x, 26, "X", PS_CROSS, "START");
        let _ = crate::hint_now(font, x, 26, "O", PS_CIRCLE, "BACK");
        let mut ln = 0usize;
        crate::push_bytes(&mut buf, &mut ln, b"SIZE ");
        crate::push_i32(&mut buf, &mut ln, chosen as i32);
        crate::push_bytes(&mut buf, &mut ln, b" OF ");
        crate::push_i32(&mut buf, &mut ln, max_blocks as i32);
        crate::push_bytes(&mut buf, &mut ln, b" BLOCKS");
        let line = unsafe { core::str::from_utf8_unchecked(&buf[..ln]) };
        crate::text_centred_now(font, 50, line, MC_INK);
        let mut ln = 0usize;
        crate::push_bytes(&mut buf, &mut ln, b"CARD FREE ");
        crate::push_i32(&mut buf, &mut ln, free as i32);
        crate::push_bytes(&mut buf, &mut ln, b" BLOCKS");
        let line = unsafe { core::str::from_utf8_unchecked(&buf[..ln]) };
        crate::text_centred_now(font, 70, line, MC_INK);
        let mut ln = 0usize;
        crate::push_bytes(&mut buf, &mut ln, b"SNAPSHOT ");
        crate::push_i32(&mut buf, &mut ln, snapshot_len as i32);
        crate::push_bytes(&mut buf, &mut ln, b" B   INPUT ");
        crate::push_i32(&mut buf, &mut ln, demo::input_cap(chosen, snapshot_len).unwrap_or(0) as i32);
        crate::push_bytes(&mut buf, &mut ln, b" B");
        let line = unsafe { core::str::from_utf8_unchecked(&buf[..ln]) };
        crate::text_centred_now(font, 86, line, MC_INK);
        draw_brightness_now();
        gpu::draw_sync();
        fb.swap();
    }
}

/// Pause > RECORD DEMO flow: preflight disc/card/world, serialize the full
/// snapshot, let the player choose the block budget, clean-reload
/// from the snapshot and start capture. Returns true when recording began.
#[inline(never)]
#[optimize(size)]
pub(crate) fn start_recording_flow(
    player: &mut Player,
    day: &mut u32,
    fb: &mut screen::Screen,
    font: &FontAtlas,
) -> bool {
    if !CAN || save::busy() || recording() || playing() {
        return false;
    }
    crate::layout::reset();
    if save::world_regions() >= 2 {
        unsafe { OPT_MSG = "DEMO NEEDS AN ENDLESS WORLD" };
        sfx::blip();
        return false;
    }
    #[cfg(not(target_arch = "mips"))]
    if !crate::fits_ps1() {
        unsafe { OPT_MSG = "WORLD TOO LARGE FOR DEMO" };
        sfx::blip();
        return false;
    }
    if !music::disc_is_game() {
        unsafe { OPT_MSG = "INSERT GAME DISC TO RECORD DEMO" };
        sfx::blip();
        return false;
    }
    let card = save::demos();
    if !card.card {
        unsafe { OPT_MSG = "INSERT A FORMATTED MEMORY CARD" };
        sfx::blip();
        return false;
    }
    let free = card.free;
    // A card without a settings file keeps a block for one, so a take never
    // fills the last block and leaves the profile homeless.
    let room = if card.settings {
        free
    } else {
        free.saturating_sub(1)
    };
    let snapshot_len = take_snapshot(player, *day);
    if snapshot_len == 0 {
        unsafe { OPT_MSG = "WORLD TOO LARGE FOR DEMO" };
        sfx::blip();
        return false;
    }
    let Some(min_blocks) = demo::min_blocks(snapshot_len) else {
        unsafe { OPT_MSG = "WORLD TOO LARGE FOR DEMO" };
        sfx::blip();
        return false;
    };
    let max_blocks = MAX_BLOCKS.min(room);
    if max_blocks < min_blocks {
        unsafe { OPT_MSG = "MEMORY CARD FULL" };
        sfx::blip();
        return false;
    }
    let Some(chosen) = block_prompt(min_blocks, max_blocks, free, snapshot_len, font, fb) else {
        save::reset_demo_scratch();
        return false;
    };
    let cheats = capture_cheats(player);
    let payload = snapshot(snapshot_len);
    if restore_snapshot(
        player,
        day,
        fb,
        font,
        payload,
        loading::Kind::DemoPrep,
    )
    .is_err()
    {
        save::reset_demo_scratch();
        unsafe { OPT_MSG = "DEMO PREPARATION FAILED" };
        return false;
    }
    if !begin_recording(player, snapshot_len, chosen, cheats) {
        save::reset_demo_scratch();
        unsafe { OPT_MSG = "DEMO PREPARATION FAILED" };
        return false;
    }
    true
}

// ---- Recording stop/save screen -------------------------------------------

fn result_toast(msg: &'static str) {
    unsafe {
        EQUIP_MSG = msg;
        EQUIP_T = 180;
        OPT_MSG = msg;
    }
}

#[inline(never)]
#[optimize(size)]
fn save_recording_behind_screen(fb: &mut screen::Screen, font: &FontAtlas) -> save::Outcome {
    let Some(len) = assemble_recording() else {
        // Never leave the take half-live in BUF after the stop screen
        // closes; the failed take is discarded and the caller may continue.
        cancel_recording();
        return save::Outcome::Failed;
    };
    if !save::begin_demo_write(len) {
        cancel_recording();
        return save::Outcome::Failed;
    }
    settle_gpu();
    loading::set_kind(loading::Kind::DemoSave);
    loading::set_slow_save(save::slow_save());
    loop {
        loading::draw(
            font,
            unsafe { &BLOCK_TEX },
            save::progress() as usize,
            256,
            world::load_stage(),
            interrupts::vblank_count(),
        );
        draw_brightness_now();
        gpu::draw_sync();
        fb.swap();
        if let Some(o) = save::pump() {
            return o;
        }
    }
}

/// One modal for recording actions. Returns the chosen row: 0 resume/save,
/// 1 save/discard, 2 discard/cancel depending on `kind` (0 stop, 1 full, 2
/// card action).
#[inline(never)]
#[optimize(size)]
fn rec_choice(kind: u8, fb: &mut screen::Screen, font: &FontAtlas) -> usize {
    settle_gpu();
    const NORMAL: [&str; 3] = ["RESUME RECORDING", "STOP AND SAVE", "DISCARD"];
    const FULL: [&str; 3] = ["STOP AND SAVE", "DISCARD", ""];
    const CARD: [&str; 3] = ["SAVE DEMO FIRST", "DISCARD DEMO", "CANCEL"];
    let labels = match kind { 0 => &NORMAL, 1 => &FULL, _ => &CARD };
    let rows = if kind == 1 { 2 } else { 3 };
    let mut sel = 0usize;
    let mut prev = poll_pad().buttons;
    let mut msg = "";
    let mut text = [0u8; 64];
    loop {
        sfx::tick();
        music::tick();
        let pad = poll_pad().buttons;
        let disc_ok = kind == 2 || music::disc_is_game();
        if pad.pressed_since(prev, button::UP) {
            sel = if sel == 0 { rows - 1 } else { sel - 1 };
            sfx::blip();
        }
        if pad.pressed_since(prev, button::DOWN) {
            sel = (sel + 1) % rows;
            sfx::blip();
        }
        if pad.pressed_since(prev, button::CIRCLE) {
            if kind == 2 {
                sfx::blip();
                return 2;
            }
            if kind == 1 {
                sfx::blip();
                return 1;
            }
            if disc_ok {
                sfx::blip();
                return 0;
            }
            msg = "INSERT GAME DISC TO RESUME";
            sfx::blip();
        }
        if pad.pressed_since(prev, button::CROSS) {
            if kind == 0 && sel == 0 {
                if disc_ok {
                    sfx::blip();
                    return 0;
                }
                msg = "INSERT GAME DISC TO RESUME";
                sfx::blip();
            } else {
                sfx::confirm();
                return sel;
            }
        }
        prev = pad;
        crate::wash_now();
        crate::panel_frame_now(
            font,
            MENU_PANEL_X,
            MENU_PANEL_Y,
            MENU_PANEL_W,
            160,
            match kind { 0 => "STOP RECORDING?", 1 => "DEMO BUFFER FULL", _ => "RECORDING ACTIVE" },
        );
        if kind == 2 {
            crate::text_centred_now(font, 48, "THE CARD ACTION NEEDS THE DEMO SPACE.", MC_INK);
        } else {
            let mut ln = 0usize;
            crate::push_bytes(&mut text, &mut ln, b"FRAMES ");
            crate::push_i32(&mut text, &mut ln, frames() as i32);
            crate::push_bytes(&mut text, &mut ln, b"  TIME ");
            crate::push_i32(&mut text, &mut ln, (sim_ticks() / 60) as i32);
            crate::push_bytes(&mut text, &mut ln, b"S");
            let line = unsafe { core::str::from_utf8_unchecked(&text[..ln]) };
            crate::text_centred_now(font, 48, line, MC_INK);
            let mut ln = 0usize;
            crate::push_bytes(&mut text, &mut ln, b"INPUT ");
            crate::push_i32(&mut text, &mut ln, input_used() as i32);
            crate::push_bytes(&mut text, &mut ln, b" / ");
            crate::push_i32(&mut text, &mut ln, input_cap() as i32);
            crate::push_bytes(&mut text, &mut ln, b" BYTES");
            let line = unsafe { core::str::from_utf8_unchecked(&text[..ln]) };
            crate::text_centred_now(font, 62, line, MC_INK);
            if !disc_ok && msg.is_empty() {
                msg = "GAME DISC REMOVED";
            }
        }
        if !msg.is_empty() {
            crate::text_centred_now(font, 80, msg, WARN_INK);
        }
        let mut i = 0;
        while i < rows {
            let y = 86 + i as i16 * 16;
            crate::row_button_now(y, i == sel);
            let color = if i == sel { crate::MC_LABEL_SEL } else { crate::MC_LABEL };
            crate::text_now(font, crate::MENU_TEXT_X, y + 3, labels[i], color);
            i += 1;
        }
        let x = crate::hint_now(font, MENU_PANEL_X + 14, 140, "X", PS_CROSS, "CHOOSE");
        let _ = crate::hint_now(font, x, 140, "O", PS_CIRCLE, "BACK");
        draw_brightness_now();
        gpu::draw_sync();
        fb.swap();
    }
}

fn outcome_toast(o: save::Outcome) {
    result_toast(match o {
        save::Outcome::DemoSaved => "DEMO SAVED",
        save::Outcome::Full => "MEMORY CARD FULL",
        save::Outcome::NoCard | save::Outcome::Removed => "CARD REMOVED - DEMO NOT SAVED",
        _ => "DEMO SAVE FAILED",
    });
}

/// The STOP RECORDING / DEMO BUFFER FULL screen. Returns true to resume
/// recording (only when `full` is false and the game disc is present), false
/// once the take was saved or discarded.
#[inline(never)]
#[optimize(size)]
pub(crate) fn stop_screen(full: bool, fb: &mut screen::Screen, font: &FontAtlas) -> bool {
    let i = rec_choice(if full { 1 } else { 0 }, fb, font);
    if !full && i == 0 {
        return true;
    }
    let save = if full { i == 0 } else { i == 1 };
    if save {
        outcome_toast(save_recording_behind_screen(fb, font));
    } else {
        cancel_recording();
        result_toast("DEMO DISCARDED");
    }
    false
}

/// Before SAVE WORLD / SAVE AND QUIT / LOAD WORLD while recording: ask the
/// player to save the demo first, discard it, or cancel the action. Returns
/// true when recording has ended and the card/world action may proceed.
#[inline(never)]
#[optimize(size)]
pub(crate) fn end_recording_for_card_action(fb: &mut screen::Screen, font: &FontAtlas) -> bool {
    if !recording() {
        return true;
    }
    match rec_choice(2, fb, font) {
        0 => {
            outcome_toast(save_recording_behind_screen(fb, font));
            true
        }
        1 => {
            cancel_recording();
            result_toast("DEMO DISCARDED");
            true
        }
        _ => false,
    }
}

// ---- Title attract pool ----------------------------------------------------

#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub(crate) enum AttractDemo {
    Card(u8),
    Cd(usize),
}

/// Last attract demo loaded (persists across quit-to-title so the next title
/// song cannot pick the very same demo). Card slots use ids 0x100.. and CD
/// indices 0.. so the two pools cannot collide; 0xFFFF_FFFF means none yet.
static mut LAST_ATTRACT: u32 = 0xFFFF_FFFF;
/// Persistent xorshift state for the attract picker. The old seed was
/// `frame * odd ^ vblank_count`, but frame and the 60 Hz vblank counter are
/// both clock-derived, so on real hardware the modulo landed in a short cycle
/// (playing the CD demos in order and then alternating between two forever).
/// Keep a real PRNG state instead; seed it once from the caller's entropy and
/// advance it once per pick so picks do not depend on frame pacing.
static mut ATTRACT_RNG: u32 = 0;

fn attract_id(d: AttractDemo) -> u32 {
    match d {
        AttractDemo::Cd(i) => i as u32,
        AttractDemo::Card(slot) => 0x100 + slot as u32,
    }
}

#[inline(never)]
#[optimize(size)]
fn note_attract(d: AttractDemo) {
    unsafe { LAST_ATTRACT = attract_id(d) };
}

/// Pick one demo at random when the title song ends: the pool is every valid
/// recorded demo on the memory card (checked now, not at boot) plus the CD
/// `DEMO<n>.VXD` files when the game disc is in the drive. The demo played
/// last is excluded when another choice exists. Returns None when there is no
/// playable demo.
#[inline(never)]
#[optimize(size)]
fn attract_rand(seed: u32) -> u32 {
    unsafe {
        let mut s = ATTRACT_RNG;
        if s == 0 {
            s = seed ^ 0x9E37_79B9;
            if s == 0 {
                s = 0x1234_5678;
            }
        }
        s ^= s << 13;
        s ^= s >> 17;
        s ^= s << 5;
        if s == 0 {
            s = 0x1234_5678;
        }
        ATTRACT_RNG = s;
        s
    }
}

#[inline(never)]
#[optimize(size)]
pub(crate) fn pick_title_attract(seed: u32) -> Option<AttractDemo> {
    let disc = music::disc_is_game();
    let cd_count = if disc {
        music::cd_demo_count()
    } else {
        0
    };
    // Demo playback needs the game disc (layout tables live there); only
    // include the card demos when it is in the drive.
    let card = save::demos();
    let mut card_count = 0usize;
    let mut i = 0;
    if disc {
        while i < card.count {
            if card.entries[i].valid {
                card_count += 1;
            }
            i += 1;
        }
    }
    let total = cd_count + card_count;
    if total == 0 {
        return None;
    }
    let last = unsafe { LAST_ATTRACT };
    // Find the last demo's index in the current pool, if still present.
    let mut skip = usize::MAX;
    if total > 1 {
        let mut idx = 0usize;
        let mut c = 0usize;
        while c < cd_count {
            if c as u32 == last {
                skip = idx;
            }
            idx += 1;
            c += 1;
        }
        i = 0;
        while i < card.count {
            if card.entries[i].valid {
                if 0x100 + card.entries[i].slot as u32 == last {
                    skip = idx;
                }
                idx += 1;
            }
            i += 1;
        }
    }
    let pool = if skip != usize::MAX { total - 1 } else { total };
    let mut pick = (attract_rand(seed) as usize) % pool;
    if skip != usize::MAX && pick >= skip {
        pick += 1;
    }
    if pick < cd_count {
        return Some(AttractDemo::Cd(pick));
    }
    pick -= cd_count;
    i = 0;
    while i < card.count {
        if card.entries[i].valid {
            if pick == 0 {
                return Some(AttractDemo::Card(card.entries[i].slot));
            }
            pick -= 1;
        }
        i += 1;
    }
    None
}

// ---- Card / CD demo loading ------------------------------------------------

#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub(crate) enum LoadFailure {
    NoCard,
    BadDemo,
    DiscRemoved,
}

#[inline(never)]
#[optimize(size)]
fn finish_demo_load(
    len: usize,
    kind: loading::Kind,
    source_cd: bool,
    expected_slot: Option<u8>,
    player: &mut Player,
    day: &mut u32,
    fb: &mut screen::Screen,
    font: &FontAtlas,
) -> Result<(), LoadFailure> {
    let Some((h, len)) = read_demo_header(len) else {
        return Err(LoadFailure::BadDemo);
    };
    if let Some(slot) = expected_slot {
        if h.slot != slot {
            return Err(LoadFailure::BadDemo);
        }
    }
    let buf = save::card_buf();
    let snap_at = HEADER_LEN + h.input_len as usize + h.sim_len as usize + h.audio_len as usize;
    let snap_end = snap_at + h.snapshot_len as usize;
    if snap_end != len || !save::payload_valid(&buf[snap_at..snap_end]) {
        return Err(LoadFailure::BadDemo);
    }
    if !music::disc_is_game() {
        return Err(LoadFailure::DiscRemoved);
    }
    match crate::layout::load_from_disc(h.layout) {
        crate::layout::LoadLayout::Ok => {}
        crate::layout::LoadLayout::DiscMissing => return Err(LoadFailure::DiscRemoved),
        crate::layout::LoadLayout::Bad => {
            crate::layout::reset();
            return Err(LoadFailure::BadDemo);
        }
    }
    let restored = restore_snapshot(player, day, fb, font, &buf[snap_at..snap_end], kind);
    if restored.is_err() {
        crate::layout::reset();
        return Err(LoadFailure::BadDemo);
    }
    apply_cheats(player, h.flags);
    start_playback(h, source_cd);
    music::enter_world();
    world::lod::prefill();
    Ok(())
}

#[inline(never)]
#[optimize(size)]
pub(crate) fn load_card_demo(
    slot: u8,
    player: &mut Player,
    day: &mut u32,
    fb: &mut screen::Screen,
    font: &FontAtlas,
) -> Result<(), LoadFailure> {
    if !music::disc_is_game() {
        return Err(LoadFailure::DiscRemoved);
    }
    settle_gpu();
    music::park_for_disc_read();
    loading::set_kind(loading::Kind::Load);
    present_loading(fb, font, 0, 1);
    let name = save::demo_name(slot);
    let buf = save::card_buf();
    let len = match save::card().read(save::demo_name_str(&name), buf) {
        Ok(n) => n.min(buf.len()),
        Err(psx_mc::Error::NoCard) => return Err(LoadFailure::NoCard),
        Err(_) => return Err(LoadFailure::BadDemo),
    };
    let r = finish_demo_load(len, loading::Kind::Load, false, Some(slot), player, day, fb, font);
    if r.is_ok() {
        note_attract(AttractDemo::Card(slot));
    }
    r
}

/// Read a file of `size` bytes at `lba` into the front of `buf`.
#[inline(never)]
#[optimize(size)]
fn read_file(lba: u32, buf: &mut [u8], size: usize) -> bool {
    // SAFETY: a logic guard; the callers have parked the music.
    let mut reader = psx_pack::cd::SectorReader::with_cd(unsafe { psx_io::periph::Cd::steal() });
    if !reader.prepare() || !reader.start_read(lba) {
        let _ = reader.stop_proved();
        return false;
    }
    let mut sector = [0u32; psx_pack::cd::SECTOR_WORDS];
    let mut at = 0usize;
    while at < size {
        if !reader.read_sector(&mut sector) {
            let _ = reader.stop_proved();
            return false;
        }
        let take = (size - at).min(2048);
        buf[at..at + take].copy_from_slice(&psx_io::iso::as_bytes(&sector)[..take]);
        at += take;
    }
    let _ = reader.stop_proved();
    true
}

/// Load the tutorial world from the game disc.
#[inline(never)]
#[optimize(size)]
pub(crate) fn load_tutorial(
    player: &mut Player,
    day: &mut u32,
    fb: &mut screen::Screen,
    font: &FontAtlas,
) -> Result<(), save::LoadError> {
    settle_gpu();
    music::park_for_disc_read();
    loading::set_kind(loading::Kind::Generate);
    present_loading(fb, font, 0, 1);
    let file = music::find_file(save::TUTORIAL_FILE);
    let buf = save::card_buf();
    let size = file.map_or(0, |(_, size)| size as usize);
    let read = size != 0 && size <= buf.len() && file.is_some_and(|(lba, _)| read_file(lba, buf, size));
    music::enter_world();
    if !read {
        return Err(save::LoadError::NoDisc);
    }
    restore_snapshot(player, day, fb, font, &buf[..size], loading::Kind::Generate).map(|_| ())
}

#[inline(never)]
#[optimize(size)]
pub(crate) fn load_cd_demo(
    index: usize,
    player: &mut Player,
    day: &mut u32,
    fb: &mut screen::Screen,
    font: &FontAtlas,
) -> Result<(), LoadFailure> {
    let Some((lba, size)) = music::cd_demo_extent(index) else {
        return Err(LoadFailure::BadDemo);
    };
    let size = size as usize;
    let buf = save::card_buf();
    if size == 0 || size > buf.len() {
        return Err(LoadFailure::BadDemo);
    }
    settle_gpu();
    music::park_for_disc_read();
    loading::set_kind(loading::Kind::DemoCD);
    present_loading(fb, font, 0, 1);
    if !read_file(lba, buf, size) {
        return Err(LoadFailure::DiscRemoved);
    }
    let r = finish_demo_load(size, loading::Kind::DemoCD, true, None, player, day, fb, font);
    if r.is_ok() {
        note_attract(AttractDemo::Cd(index));
    }
    r
}

/// Draw the small in-world REC / DEMO label through the normal UI display
/// list (safe: it never alters simulation state).
pub(crate) fn draw_overlay(font: &FontAtlas) {
    if recording() {
        crate::ui_text(font, 286, 6, "REC", (0xFF, 0x60, 0x50));
    } else if playing() {
        crate::ui_text(font, 278, 6, "DEMO", (0xFF, 0xE0, 0x80));
    }
}
