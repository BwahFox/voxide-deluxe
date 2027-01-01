//! Host mouse UI bridge for the game's PC-only menu cursor support.

pub fn poll_mouse(active: bool) -> (Option<(i16, i16)>, bool, bool, bool, i32) {
    voxide_host::ui_poll(active)
}

/// Enter/leave PC keyboard text capture for the sign editor.
pub fn set_text_mode(on: bool) {
    voxide_host::set_text_mode(on);
}

/// Pop one captured text byte (ASCII, or 8 backspace / 10 enter / 27 escape).
pub fn take_text() -> u32 {
    voxide_host::poll_text()
}

pub fn set_mouse_look_direct(on: bool) {
    voxide_host::set_mouse_look_direct(on);
}

pub fn take_mouse_look() -> (i32, i32) {
    voxide_host::take_mouse_look()
}

pub fn set_render_pacing(on: bool) {
    voxide_host::set_render_pacing(on);
}

/// The clock moves only when an agent steps it.
pub fn agent_stepped() -> bool {
    voxide_host::agent_stepped()
}

/// Worlds are files in a folder (`worlds.rs`), not on the memory card.
pub fn worlds_folder() -> bool {
    voxide_host::worlds_dir().is_some()
}

pub fn world_exists(slot: u8) -> bool {
    voxide_host::worlds_dir().is_some_and(|d| voxide_host::worlds::exists(&d, slot))
}

/// As much of the save as `out` holds, and the whole length.
pub fn world_read(slot: u8, out: &mut [u8]) -> Option<usize> {
    let data = voxide_host::worlds::read(&voxide_host::worlds_dir()?, slot)?;
    let n = data.len().min(out.len());
    out[..n].copy_from_slice(&data[..n]);
    Some(data.len())
}

pub fn world_write(slot: u8, name: &[u8], data: &[u8]) -> bool {
    let name: String = name.iter().map(|b| *b as char).collect();
    voxide_host::worlds_dir().is_some_and(|d| voxide_host::worlds::write(&d, slot, &name, data))
}

pub fn world_delete(slot: u8) -> bool {
    voxide_host::worlds_dir().is_some_and(|d| voxide_host::worlds::delete(&d, slot))
}

/// Put a new card image, named after a world, in the slot; worlds are on the
/// card until `new_card_end`. Its file's name, or None if it cannot be made.
pub fn new_card_begin(name: &str) -> Option<String> {
    voxide_host::new_card_begin(name)
}

/// Put the player's own card back; the new one stays only if it is good.
pub fn new_card_end(keep: bool) {
    voxide_host::new_card_end(keep)
}

/// Players in the game, for one of more than two.
pub fn seats() -> usize {
    voxide_host::seats()
}

/// Whose pad port 2 shows, by seat.
pub fn port2_is(seat: usize) {
    voxide_host::port2_is(seat)
}

/// The PC's own menu is on screen.
pub fn menu_open() -> bool {
    voxide_host::menu_open()
}

/// The view distance chosen, in blocks, for one player.
pub fn render_distance() -> i32 {
    voxide_host::render_distance()
}

pub fn frame_rate_unlocked() -> bool {
    voxide_host::frame_rate_unlocked()
}

pub fn frame_alpha() -> i32 {
    voxide_host::frame_alpha()
}

pub fn screen_width() -> i16 {
    voxide_host::game_width() as i16
}

/// Publish a software-projected world vertex (camera-space x/y/z and its
/// integer screen key) to the PGXP cache. The enhanced rasterizer uses the
/// float screen position computed here instead of the PS1's integer
/// projection, plus the depth for perspective-correct texture mapping.
#[allow(clippy::too_many_arguments)]
pub fn pgxp_record_world(
    ix: i16,
    iy: i16,
    cam_x: i32,
    cam_y: i32,
    cam_z: i32,
    cx: i16,
    cy: i16,
    proj_h: i32,
) {
    if cam_z <= 0 {
        return;
    }
    let z = f64::from(cam_z);
    let x = f64::from(cx) + f64::from(proj_h) * f64::from(cam_x) / z;
    let y = f64::from(cy) - f64::from(proj_h) * f64::from(cam_y) / z;
    voxide_pgxp::record(ix, iy, x, y, z);
}

/// PC-only memory-card acceleration hook: lets the shared save job drain its
/// frame transactions immediately instead of one card frame per vblank.
pub fn fast_card() -> bool {
    voxide_host::fast_card()
}

/// Record one software-projected near-cell triangle group: post-seal integer
/// screen keys for matching, and the true unsealed camera projection for the
/// floating-point vertex position + depth. The PC renderer therefore uses
/// smooth subpixel geometry instead of snapping by the PS1 seal.
#[allow(clippy::too_many_arguments)]
pub fn pgxp_record_tri(
    keys: [(i16, i16); 3],
    cam: [(i32, i32, i32); 3],
    cx: i16,
    cy: i16,
    proj_h: i32,
) {
    let mut out = [voxide_pgxp::Projected {
        ix: 0,
        iy: 0,
        x: 0.0,
        y: 0.0,
        depth: 0.0,
    }; 3];
    for i in 0..3 {
        let (kx, ky) = keys[i];
        let (x, y, z) = cam[i];
        if z <= 0 {
            return;
        }
        let zf = f64::from(z);
        let fx = f64::from(cx) + f64::from(proj_h) * f64::from(x) / zf;
        let fy = f64::from(cy) + f64::from(proj_h) * f64::from(y) / zf;
        out[i] = voxide_pgxp::Projected {
            ix: kx,
            iy: ky,
            x: fx,
            y: fy,
            depth: zf,
        };
    }
    voxide_pgxp::record_tri(out);
}

/// Started by the other game program rather than by the player.
pub fn from_title() -> bool {
    voxide_host::from_title()
}

/// The other program had the card's texture pack on.
pub fn card_textures() -> bool {
    voxide_host::card_textures()
}

/// Start the other game program (one player / splitscreen). Returns only if
/// there is none. `textures`: the card's texture pack is on.
pub fn change_program(textures: bool) {
    voxide_host::change_program(textures);
}

/// The one seat drawn here, -1 for none; None: all of them.
pub fn view() -> Option<i32> {
    voxide_host::view()
}

/// A player's pass of a frame begins, or the frame itself does.
pub fn begin_pass(first: bool) {
    voxide_host::begin_pass(first);
}

/// A world is about to be played.
pub fn begin_world() {
    voxide_host::begin_world();
}

/// End the program.
pub fn quit() -> ! {
    voxide_host::quit()
}

/// The other program is to open its SERVERS screen.
pub fn ask_for_servers() {
    voxide_host::ask_for_servers(true);
}

/// Is that what this one was started for? Once.
pub fn servers_asked() -> bool {
    voxide_host::ask_for_servers(false)
}

/// The packet at `packet` draws the quad projected last (RTPT, then RTPS), so
/// that the renderer gives it that one's exact corners.
pub fn quad_packet<T>(packet: *const T) {
    voxide_pgxp::quad_packet(packet as usize);
}
