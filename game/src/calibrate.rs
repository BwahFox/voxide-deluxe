//! CALIBRATE STICKS (STICK SETTINGS): let go, roll both sticks round, try it.
//! Its own loop with immediate draws, as the PLAYERS screen, so it is the same
//! from the title and from the pause menu. The numbers are stickcal.rs'.

use crate::stickcal::{self, Cal, AXES};
use crate::*;

const INK: (u8, u8, u8) = MC_INK;
/// Half the side of a stick's box; its counts are halved to fit.
const BOX: i16 = 40;
const BOX_Y: i16 = 112;

fn say(font: &FontAtlas, y: i16, s: &str, c: (u8, u8, u8)) {
    text_now(font, (320 - s.len() as i16 * 8) / 2, y, s, c);
}

/// One stick's box: how far it has been, and where it is.
#[optimize(size)]
fn stick(font: &FontAtlas, x: i16, name: &str, at: (i16, i16), been: Option<[i16; 4]>) {
    rect_now(x - BOX - 1, BOX_Y - BOX - 1, BOX * 2 + 3, BOX * 2 + 3, 0x22, 0x22, 0x22);
    if let Some([l, t, r, b]) = been {
        rect_now(x + l / 3, BOX_Y + t / 3, (r - l) / 3 + 1, (b - t) / 3 + 1, 0x3A, 0x6A, 0x3A);
    }
    rect_now(x, BOX_Y - BOX, 1, BOX * 2 + 1, 0x50, 0x50, 0x50);
    rect_now(x - BOX, BOX_Y, BOX * 2 + 1, 1, 0x50, 0x50, 0x50);
    rect_now(x + at.0 / 3 - 2, BOX_Y + at.1 / 3 - 2, 5, 5, 0xFF, 0xE0, 0x40);
    text_now(font, x - name.len() as i16 * 4, BOX_Y + BOX + 6, name, INK);
}

/// The new calibration, `NONE` to go back to the automatic one, or None if the
/// player left without changing anything.
#[inline(never)]
#[optimize(size)]
pub fn run(fb: &mut screen::Screen, font: &FontAtlas) -> Option<Cal> {
    settle_gpu();
    let view = duo::whole();
    let mut prev = ButtonState::from_bits(0xFFFF);
    let (mut rest, mut min, mut max) = ([128u8; AXES], [128u8; AXES], [128u8; AXES]);
    let mut cal: Option<Cal> = None;
    let mut rolling = false;
    let mut notice = "";
    let mut answer: Option<Option<Cal>> = None;
    loop {
        sfx::tick();
        music::tick();
        let state = poll_pad();
        let pad = state.buttons;
        let hit = |b: u16| pad.pressed_since(prev, b);
        // The button that closes this must not be a press in the menu below.
        if let Some(a) = answer {
            if pad.bits() == 0 {
                duo::put_back(view);
                return a;
            }
        } else if hit(button::CIRCLE) || hit(button::START) {
            sfx::blip();
            answer = Some(None);
        } else if hit(button::SQUARE) {
            sfx::confirm();
            answer = Some(Some(stickcal::NONE));
        }
        let s = state.sticks;
        let raw = [s.left_x, s.left_y, s.right_x, s.right_y];
        let on = state.mode.has_sticks();
        if rolling && on {
            for a in 0..AXES {
                min[a] = min[a].min(raw[a]);
                max[a] = max[a].max(raw[a]);
            }
        }
        if answer.is_none() && on && hit(button::CROSS) {
            sfx::blip();
            notice = "";
            if let Some(c) = cal {
                sfx::confirm();
                answer = Some(Some(c));
            } else if rolling {
                cal = stickcal::measured(&rest, &min, &max);
                rolling = cal.is_none();
                if rolling {
                    notice = "PUSH BOTH ALL THE WAY ROUND";
                }
            } else if raw.iter().all(|&v| (v as i16 - 128).abs() <= 60) {
                (rest, min, max) = (raw, raw, raw);
                rolling = true;
            } else {
                notice = "LET GO OF THE STICKS FIRST";
            }
        }
        prev = pad;

        gpu::draw_rect_flat(0, 0, screen_w() as u16, 240, 14, 14, 22);
        panel_frame_now(font, 24, 6, 272, MENU_PANEL_TALL_H, "CALIBRATE STICKS");
        let (one, two, key) = if !on {
            ("THIS PAD'S STICKS ARE OFF", "PRESS ITS ANALOG BUTTON", "")
        } else if cal.is_some() {
            ("TRY IT: THE CORNERS OF THE", "BOX ARE OUT OF REACH", "KEEP")
        } else if rolling {
            ("ROLL BOTH STICKS ALL THE", "WAY ROUND, A FEW TIMES", "DONE")
        } else {
            ("LET GO OF BOTH STICKS", "", "NEXT")
        };
        say(font, 34, one, INK);
        say(font, 46, two, INK);
        for (i, x, name) in [(0, 96, "LEFT"), (2, 224, "RIGHT")] {
            let at = |a: usize| match &cal {
                Some(c) => stickcal::correct(c, a, raw[a]),
                None => raw[a] as i16 - 128,
            };
            let been = rolling.then(|| {
                let d = |v: u8| v as i16 - 128;
                [d(min[i]), d(min[i + 1]), d(max[i]), d(max[i + 1])]
            });
            let at = if on { (at(i), at(i + 1)) } else { (0, 0) };
            stick(font, x, name, at, been);
        }
        say(font, 178, notice, WARN_INK);
        let mut x = 40;
        if !key.is_empty() {
            x = hint_now(font, x, 198, "X", PS_CROSS, key);
        }
        let x = hint_now(font, x, 198, "[]", PS_SQUARE, "RESET");
        let _ = hint_now(font, x, 198, "O", PS_CIRCLE, "CANCEL");
        draw_brightness_now();
        gpu::draw_sync();
        fb.swap();
    }
}
