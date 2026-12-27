//! Jukebox picker: choose one of the in-game soundtrack pieces or a track
//! from an inserted audio CD, with ONCE / LOOP / ALL modes. Playback itself
//! lives in music.rs so the drive's XA and CD-DA paths stay behind one owner.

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
    const ROWS: usize = 10;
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
        if recording
            && (matches!(disc, music::DiscState::Missing | music::DiscState::Audio(_, _))
                || music::disc_missing())
        {
            sfx::blip();
            break;
        }
        let pad = poll_pad().buttons;
        let (game_count, cd) = match disc {
            music::DiscState::Game => (TRACKS.len(), None),
            // Audio CDs are blocked while a demo is recording: only built-in
            // game music can be recorded in the demo side-table.
            music::DiscState::Audio(_, _) if recording => (0, None),
            music::DiscState::Audio(first, last) => (0, Some((first, last))),
            music::DiscState::Missing => (0, None),
        };
        let cd_count = match cd {
            Some((first, last)) if last >= first => (last - first + 1) as usize,
            _ => 0,
        };
        let total = game_count + cd_count;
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
                music::jukebox_play(music::SRC_GAME, sel as u8, mode);
            } else if let Some((first, last)) = cd {
                let track = first + (sel - game_count) as u8;
                if track <= last {
                    music::jukebox_play(music::SRC_CD, track, mode);
                }
            }
            sfx::confirm();
        }
        prev = pad;
        let top = list_window(total, ROWS, sel);

        // The menu dialog, the track list in the pause menu's rows.
        crate::wash_now();
        crate::panel_frame_now(
            font,
            MENU_PANEL_X,
            MENU_PANEL_Y,
            MENU_PANEL_W,
            MENU_PANEL_TALL_H,
            "JUKEBOX",
        );
        let mode = MODES[(unsafe { MODE } as usize).min(2)];
        let mx = MENU_PANEL_X + MENU_PANEL_W - 14 - mode.len() as i16 * 8;
        crate::text_now(font, mx, 12, mode, MC_INK);
        let hx = crate::hint_now(font, MENU_PANEL_X + 10, 26, "X", PS_CROSS, "PLAY");
        let hx = crate::hint_now(font, hx, 26, "[]", PS_SQUARE, "MODE");
        let hx = crate::hint_now(font, hx, 26, "/\\", PS_TRIANGLE, "STOP");
        let _ = crate::hint_now(font, hx, 26, "O", PS_CIRCLE, "BACK");

        let mut i = 0usize;
        while i < ROWS && top + i < total {
            let idx = top + i;
            let y = crate::MENU_ROWS_Y + i as i16 * crate::MENU_ROW_H as i16;
            let mut ln = 0usize;
            if idx < game_count {
                push_bytes(&mut buf, &mut ln, b"SOUNDTRACK  ");
                push_bytes(&mut buf, &mut ln, TRACKS[idx].name.as_bytes());
            } else if let Some((first, _last)) = cd {
                let track = first + (idx - game_count) as u8;
                push_bytes(&mut buf, &mut ln, b"AUDIO CD  TRACK ");
                push_i32(&mut buf, &mut ln, track as i32);
            }
            if ln > 0 {
                let row = unsafe {
                    core::str::from_utf8_unchecked(core::slice::from_raw_parts(
                        buf.as_ptr(),
                        ln,
                    ))
                };
                crate::row_button_now(y, idx == sel);
                let colour = if idx == sel { MC_LABEL_SEL } else { MC_LABEL };
                crate::text_now(font, MENU_TEXT_X, y + 3, row, colour);
            }
            i += 1;
        }
        // The state of the drive sits under the list, on the panel face.
        if music::disc_missing() {
            music::draw_disc_notice(font, 190);
        } else if music::jukebox_playing().is_some() {
            crate::text_centred_now(font, 190, "NOW PLAYING", MC_INK);
        } else if cd.is_none() {
            let msg = if matches!(disc, music::DiscState::Missing) {
                "INSERT DISC"
            } else {
                "AUDIO CD: INSERT DISC"
            };
            crate::text_centred_now(font, 190, msg, MC_INK);
        }
        draw_brightness_now();
        gpu::draw_sync();
        fb.swap();
    }
    music::jukebox_menu_close();
}
