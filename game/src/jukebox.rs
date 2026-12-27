//! Jukebox picker: choose one of the in-game soundtrack pieces with ONCE /
//! LOOP / ALL modes. Playback itself lives in music.rs.

use crate::musicdata::TRACKS;
use crate::*;

static mut MODE: u8 = music::MODE_ONCE;

const MODES: [&str; 3] = ["MODE: ONCE", "MODE: LOOP", "MODE: ALL"];


#[inline(never)]
#[optimize(size)]
pub fn open(font: &FontAtlas, fb: &mut screen::Screen, frame: u32) {
    settle_gpu();
    music::jukebox_menu_open();
    let recording = crate::demo_run::recording();
    let mut disc = music::disc_state();
    let mut sel = 0usize;
    let mut prev = poll_pad().buttons;
    let mut ui_frame = 0u32;
    let (mut ru, mut rd) = (0u16, 0u16);
    const ROWS: usize = 11;
    let mut buf = [0u8; 24];

    loop {
        sfx::tick();
        music::tick();
        ui_frame = ui_frame.wrapping_add(1);
        if ui_frame == 1 || ui_frame % 45 == 0 {
            disc = music::disc_state();
        }
        // A recording cannot resume without the game disc; close the picker so
        // the main loop opens the recording pause with its warning.
        if recording && (matches!(disc, music::DiscState::Missing) || music::disc_missing()) {
            sfx::blip();
            break;
        }
        let pad = poll_pad().buttons;
        let game_count = match disc {
            music::DiscState::Game => TRACKS.len(),
            music::DiscState::Missing => 0,
        };
        let total = game_count;
        if total == 0 {
            sel = 0;
        } else if sel >= total {
            sel = total - 1;
        }
        let up = nav_repeat(pad.is_held(button::UP), &mut ru);
        let down = nav_repeat(pad.is_held(button::DOWN), &mut rd);
        if pad.pressed_since(prev, button::CIRCLE) {
            sfx::blip();
            break;
        } else if pad.pressed_since(prev, button::SQUARE) {
            let mode = unsafe { MODE };
            let next = if mode >= music::MODE_ALL { 0 } else { mode + 1 };
            unsafe { MODE = next };
            music::jukebox_set_mode(next);
            sfx::blip();
        } else if pad.pressed_since(prev, button::TRIANGLE) {
            music::jukebox_stop();
            if recording {
                crate::demo_run::record_audio(frame, crate::demo::AUDIO_STOP, 0, 0);
            }
            sfx::blip();
        } else if total > 0 && up {
            sel = if sel == 0 { total - 1 } else { sel - 1 };
            sfx::blip();
        } else if total > 0 && down {
            sel = (sel + 1) % total;
            sfx::blip();
        } else if pad.pressed_since(prev, button::CROSS) {
            let mode = unsafe { MODE };
            if sel < game_count {
                if recording {
                    crate::demo_run::record_audio(
                        frame,
                        crate::demo::AUDIO_PLAY,
                        sel as u8,
                        mode,
                    );
                }
                music::jukebox_play(sel as u8, mode);
            }
            sfx::confirm();
        }
        prev = pad;
        let top = list_window(total, ROWS, sel);

        let white = (0xF0, 0xF0, 0xF0);
        let grey = (0x90, 0x90, 0x98);
        let amber = (0xFF, 0xD0, 0x60);
        gpu::draw_rect_flat(0, 0, crate::screen_w() as u16, 240, 0x18, 0x14, 0x10);
        text_now(font, 20, 12, "JUKEBOX", white);
        text_now(font, 20, 26, MODES[(unsafe { MODE } as usize).min(2)], amber);

        let mut i = 0usize;
        while i < ROWS && top + i < total {
            let idx = top + i;
            let y = 44 + i as i16 * 12;
            if idx == sel {
                rect_now(16, y - 2, 288, 11, 0x40, 0x70, 0xE0);
            }
            let colour = if idx == sel { white } else { grey };
            let mut ln = 0usize;
            if idx < game_count {
                push_bytes(&mut buf, &mut ln, b"SOUNDTRACK  ");
                push_bytes(&mut buf, &mut ln, TRACKS[idx].name.as_bytes());
            }
            if ln > 0 {
                let row = unsafe {
                    core::str::from_utf8_unchecked(core::slice::from_raw_parts(
                        buf.as_ptr(),
                        ln,
                    ))
                };
                text_now(font, 28, y, row, colour);
            }
            i += 1;
        }
        if music::disc_missing() {
            music::draw_disc_notice(font, 188);
        } else if music::jukebox_playing().is_some() {
            text_now(font, 20, 188, "NOW PLAYING", amber);
        } else if matches!(disc, music::DiscState::Missing) {
            text_now(font, 20, 188, "INSERT GAME DISC", grey);
        }
        text_now(font, 4, 204, "X: PLAY  []: MODE  T: STOP  O: BACK", white);
        draw_brightness_now();
        gpu::draw_sync();
        fb.swap();
    }
    music::jukebox_menu_close();
}
