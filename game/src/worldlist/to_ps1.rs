//! MOVE TO PS1: what a PC world has over the console's limits, what to give up,
//! a map of it, and a new memory card with the result. The world is not changed.
extern crate std;
use super::*;
use crate::edits::pages::LIMIT;
use crate::save::to_ps1::{open, written, Drop, Holder, Source};
use std::format;
use std::string::String;
use std::vec::Vec;

const DIMS: [&str; 3] = ["OVERWORLD", "INFERNO", "VOID"];
const OK_INK: (u8, u8, u8) = (0x20, 0x70, 0x20);

/// What the player did this frame, from the pad, the keys or the mouse.
#[derive(Default)]
struct Did {
    yes: bool,
    back: bool,
    step: i32,
    page: i32,
    x: i32,
    y: i32,
    sort: bool,
    auto: bool,
    map: bool,
    /// Where the mouse is, if it moved or clicked.
    mouse: Option<(i16, i16)>,
}

struct Input {
    prev: ButtonState,
    held: [u16; 6],
}

impl Input {
    fn new() -> Self {
        Input { prev: poll_pad().buttons, held: [0; 6] }
    }

    fn poll(&mut self) -> Did {
        sfx::tick();
        music::tick();
        crate::ui_poll_mouse(true);
        let ui = crate::ui_mouse();
        let pad = poll_pad().buttons;
        let mut rep = [false; 6];
        for (i, b) in [button::UP, button::DOWN, button::LEFT, button::RIGHT, button::L1, button::R1]
            .into_iter()
            .enumerate()
        {
            rep[i] = crate::nav_repeat(pad.is_held(b), &mut self.held[i]);
        }
        let hit = |b| pad.pressed_since(self.prev, b);
        let wheel = (ui.wheel < 0) as i32 - (ui.wheel > 0) as i32;
        let dir = |a: bool, b: bool| b as i32 - a as i32;
        let d = Did {
            yes: hit(button::CROSS) || ui.left,
            back: hit(button::CIRCLE) || ui.right,
            step: dir(rep[0], rep[1]) + wheel,
            page: dir(rep[4], rep[5]),
            x: dir(rep[2], rep[3]),
            y: dir(rep[0], rep[1]),
            sort: hit(button::SQUARE),
            auto: hit(button::TRIANGLE),
            map: hit(button::SELECT),
            mouse: if ui.moved || ui.left { ui.logical().map(|(x, y)| (x as i16, y as i16)) } else { None },
        };
        self.prev = pad;
        d
    }
}

/// The list row under the mouse.
fn row_at(m: Option<(i16, i16)>, top: usize, rows: usize) -> Option<usize> {
    let (x, y) = m?;
    if x < crate::MENU_BTN_X || x >= crate::MENU_BTN_X + crate::MENU_BTN_W {
        return None;
    }
    (top..rows.min(top + LIST_PAGE)).find(|r| {
        let ry = list_row_y(r - top);
        y >= ry && y < ry + 13
    })
}

fn done(fb: &mut screen::Screen) {
    draw_brightness_now();
    gpu::draw_sync();
    fb.swap();
}

/// A share of what a card holds, "3.1%".
fn share(bytes: usize) -> String {
    let t = bytes * 1000 / LIMIT;
    if t >= 1000 { format!("{}%", t / 10) } else { format!("{}.{}%", t / 10, t % 10) }
}

fn busy_note(font: &FontAtlas, fb: &mut screen::Screen, line: &str) {
    crate::settle_gpu();
    backdrop();
    panel_frame(font, "MOVE TO PS1");
    text(font, 92, line, crate::MC_INK);
    done(fb);
}

/// The whole of it, from the world's row in the list. What to say after, if
/// anything went wrong.
pub fn run(font: &FontAtlas, fb: &mut screen::Screen, slot: u8) -> Option<&'static str> {
    busy_note(font, fb, "READING THE WORLD...");
    let mut src = match open(slot) {
        Ok(s) => s,
        Err(e) => return Some(e),
    };
    let mut d = Drop::default();
    let mut sel = if src.fits(&d) { 3 } else { 0 };
    let mut msg = String::new();
    let mut good = false;
    let mut input = Input::new();
    loop {
        let did = input.poll();
        let over = row_at(did.mouse, 0, 4);
        if let Some(r) = over {
            sel = r;
        }
        if did.back {
            sfx::blip();
            return None;
        }
        if did.step != 0 {
            sel = (sel as i32 + did.step).rem_euclid(4) as usize;
            sfx::blip();
        }
        if did.yes && (did.mouse.is_none() || over.is_some()) {
            msg.clear();
            good = false;
            match sel {
                0 => {
                    sfx::confirm();
                    chunks(font, fb, &mut src, &mut d);
                }
                1 | 2 => {
                    sfx::confirm();
                    holders(font, fb, &mut src, &mut d, sel == 2);
                }
                _ if !src.fits(&d) => {
                    msg = String::from("STILL TOO BIG FOR A PS1");
                    sfx::blip();
                }
                _ => match write(font, fb, &mut src, &d) {
                    Ok(name) => {
                        msg = name;
                        good = true;
                        sfx::confirm();
                    }
                    Err(e) => {
                        msg = String::from(e);
                        sfx::blip();
                    }
                },
            }
            input = Input::new();
            continue;
        }
        backdrop();
        panel_frame(font, "MOVE TO PS1");
        let x = hint(font, LIST_X + 18, 26, "X", crate::PS_CROSS, "SELECT");
        let _ = hint(font, x, 26, "O", crate::PS_CIRCLE, "BACK");
        let (c, f) = src.left(&d);
        let rows = [
            ("RESET CHUNKS...", format!("EDITS {}", share(src.bytes))),
            ("REMOVE CHESTS...", format!("{} OF {}", c, crate::PS1_CHESTS)),
            ("REMOVE FURNACES...", format!("{} OF {}", f, crate::PS1_FURNACES)),
            ("WRITE A MEMORY CARD", String::new()),
        ];
        for (i, (l, r)) in rows.iter().enumerate() {
            list_row(font, list_row_y(i), l, r, sel == i);
        }
        if src.fits(&d) {
            text(font, 112, "THIS FITS A PS1", OK_INK);
        } else {
            text(font, 112, "OVER WHAT A PS1 HOLDS", crate::WARN_INK);
        }
        text(font, 126, "YOUR WORLD HERE STAYS AS IT IS.", crate::MC_INK);
        text(font, 138, "A COPY GOES ON A NEW CARD.", crate::MC_INK);
        if good {
            text(font, LIST_DETAIL_Y, "WRITTEN AND CHECKED:", OK_INK);
            text(font, LIST_DETAIL_Y + 12, &msg, crate::MC_INK);
        } else {
            text(font, LIST_DETAIL_Y, &msg, crate::WARN_INK);
        }
        done(fb);
    }
}

/// Put the cut world on a new card image and read it back. The file's name.
fn write(font: &FontAtlas, fb: &mut screen::Screen, src: &mut Source, d: &Drop) -> Result<String, &'static str> {
    const FAILED: &str = "COULD NOT WRITE THE CARD";
    let Some(name) = psx_io::ui::new_card_begin(name_str(&src.name)) else {
        return Err(FAILED);
    };
    let out = match src.begin(d) {
        Err(e) => Err(e),
        Ok(want) => match copy_screen(font, fb, None) {
            Some(e) => Err(e),
            None if written(&want) => Ok(()),
            None => Err(FAILED),
        },
    };
    psx_io::ui::new_card_end(out.is_ok());
    out.map(|()| name)
}

fn count(src: &mut Source, d: &Drop) {
    src.cut(d);
}

/// The chunks to reset, as a list or a map.
fn chunks(font: &FontAtlas, fb: &mut screen::Screen, src: &mut Source, d: &mut Drop) {
    // Farthest first, so that TICK TO FIT leaves what is around the spawn.
    let mut far_first = true;
    let mut order: Vec<usize> = (0..src.chunks.len()).collect();
    let sort = |order: &mut Vec<usize>, src: &Source, far: bool| {
        let (sx, sz) = (src.spawn.0 >> 4, src.spawn.1 >> 4);
        order.sort_by_key(|&i| {
            let c = &src.chunks[i];
            let k = if far {
                (c.at.1 - sx).pow(2) + (c.at.2 - sz).pow(2)
            } else {
                c.bytes as i32
            };
            (core::cmp::Reverse(k), c.at)
        });
    };
    sort(&mut order, src, far_first);
    let mut sel = 0usize;
    let mut map = false;
    // The map's cursor: dimension and chunk.
    let mut at = order.first().map_or((0, 0, 0), |&i| src.chunks[i].at);
    let mut input = Input::new();
    loop {
        let did = input.poll();
        let n = order.len();
        if did.back {
            sfx::blip();
            return;
        }
        if did.map && n > 0 {
            map = !map;
            sfx::blip();
            if map {
                at = src.chunks[order[sel]].at;
            } else if let Some(r) = order.iter().position(|&i| src.chunks[i].at == at) {
                sel = r;
            }
        }
        if did.sort && n > 0 {
            far_first = !far_first;
            sort(&mut order, src, far_first);
            sel = 0;
            sfx::blip();
        }
        if did.auto && !src.edits_fit() {
            // From the top of the list until the rest fits, with some room left to
            // play in. Protected ones stay.
            for _ in 0..100 {
                let mut need = src.bytes as i32 - LIMIT as i32 / 100 * 95;
                // Too many pages, not bytes: a few more chunks each time round.
                need = need.max(LIMIT as i32 / 100);
                for &i in &order {
                    let c = &src.chunks[i];
                    if need > 0 && !c.protected && d.chunks.insert(c.at) {
                        need -= c.bytes as i32;
                    }
                }
                count(src, d);
                if src.edits_fit() {
                    break;
                }
            }
            sfx::confirm();
        }
        let top = list_top(sel);
        let mut pick = None;
        if map {
            if did.page != 0 {
                at.0 = (at.0 as i32 + did.page).rem_euclid(3) as u8;
                if let Some(c) = src.chunks.iter().find(|c| c.at.0 == at.0) {
                    at = c.at;
                }
                sfx::blip();
            }
            at.1 += did.x;
            at.2 += did.y;
            let mut on = did.mouse.is_none();
            if let Some((mx, my)) = did.mouse {
                if did.yes && (MAP_X..MAP_X + MAP_W * CELL).contains(&mx) && (MAP_Y..MAP_Y + MAP_H * CELL).contains(&my) {
                    at.1 += ((mx - MAP_X) / CELL - MAP_W / 2) as i32;
                    at.2 += ((my - MAP_Y) / CELL - MAP_H / 2) as i32;
                    on = true;
                }
            }
            if did.yes && on {
                pick = src.chunks.iter().position(|c| c.at == at);
            }
        } else if n > 0 {
            let over = row_at(did.mouse, top, n);
            if did.step != 0 || did.page != 0 {
                let s = sel as i32 + did.step + did.page * LIST_PAGE as i32;
                sel = if did.page != 0 { s.clamp(0, n as i32 - 1) } else { s.rem_euclid(n as i32) } as usize;
                sfx::blip();
            } else if let Some(r) = over {
                sel = r;
            }
            if did.yes && (did.mouse.is_none() || over.is_some()) {
                pick = Some(order[sel]);
            }
        }
        if let Some(i) = pick {
            let c = src.chunks[i].at;
            if !d.chunks.remove(&c) {
                d.chunks.insert(c);
            }
            count(src, d);
            sfx::blip();
        }

        backdrop();
        panel_frame(font, "RESET CHUNKS");
        let x = hint(font, LIST_X + 18, 26, "X", crate::PS_CROSS, "TICK");
        let x = hint(font, x, 26, "SEL", crate::PS_KEY, if map { "LIST" } else { "MAP" });
        let _ = hint(font, x, 26, "O", crate::PS_CIRCLE, "BACK");
        let here = if map {
            draw_map(font, src, d, at);
            src.chunks.iter().position(|c| c.at == at)
        } else {
            let top = list_top(sel);
            for r in top..n.min(top + LIST_PAGE) {
                let c = &src.chunks[order[r]];
                let mark = if d.chunks.contains(&c.at) { '*' } else { ' ' };
                let l = format!("{mark} {} {}", c.at.1 * 16, c.at.2 * 16);
                list_row(font, list_row_y(r - top), &l, &share(c.bytes), r == sel);
            }
            scroll_marks(font, top, n, LIST_PAGE);
            order.get(sel).copied()
        };
        if let Some(c) = here.map(|i| &src.chunks[i]) {
            let mut l = String::from(DIMS[c.at.0.min(2) as usize]);
            for (n, one, many) in [(c.chests, "CHEST", "CHESTS"), (c.furnaces, "FURNACE", "FURNACES")] {
                if n > 0 {
                    l += &format!("  {n} {}", if n == 1 { one } else { many });
                }
            }
            if c.protected {
                l = format!("PROTECTED  {}", l);
            }
            l.truncate(33);
            text(font, LIST_DETAIL_Y, &l, if c.protected { crate::WARN_INK } else { crate::MC_INK });
        } else if n == 0 {
            text(font, 100, "NO EDITS IN THIS WORLD", crate::MC_INK);
        }
        total(font, src, d.chunks.len());
        let x = hint(font, LIST_X + 10, LIST_FOOT_Y, "[]", crate::PS_SQUARE, if far_first { "FARTHEST" } else { "LARGEST" });
        let _ = hint(font, x, LIST_FOOT_Y, "/\\", crate::PS_TRIANGLE, "TICK TO FIT");
        done(fb);
    }
}

fn total(font: &FontAtlas, src: &Source, ticked: usize) {
    let l = format!("{} TICKED  EDITS {}", ticked, share(src.bytes));
    let ink = if src.edits_fit() { OK_INK } else { crate::WARN_INK };
    text(font, LIST_DETAIL_Y + 11, &l, ink);
}

const CELL: i16 = 4;
const MAP_W: i16 = 61;
const MAP_H: i16 = 29;
const MAP_X: i16 = LIST_X + (LIST_W - MAP_W * CELL) / 2;
const MAP_Y: i16 = 44;

/// The edited chunks around `at` from above, north up: green to red by the room
/// they take, dark once ticked, blue if protected.
fn draw_map(font: &FontAtlas, src: &Source, d: &Drop, at: (u8, i32, i32)) {
    let cell = |x: i16, y: i16, c: (u8, u8, u8)| {
        gpu::draw_rect_flat(MAP_X + x * CELL, MAP_Y + y * CELL, CELL as u16, CELL as u16, c.0, c.1, c.2);
    };
    gpu::draw_rect_flat(MAP_X, MAP_Y, (MAP_W * CELL) as u16, (MAP_H * CELL) as u16, 0x20, 0x24, 0x28);
    let place = |cx: i32, cz: i32| {
        let (x, y) = (cx - at.1 + MAP_W as i32 / 2, cz - at.2 + MAP_H as i32 / 2);
        ((0..MAP_W as i32).contains(&x) && (0..MAP_H as i32).contains(&y)).then_some((x as i16, y as i16))
    };
    let most = src.chunks.iter().map(|c| c.bytes).max().unwrap_or(1).max(1);
    for c in src.chunks.iter().filter(|c| c.at.0 == at.0) {
        let Some((x, y)) = place(c.at.1, c.at.2) else { continue };
        let heat = (c.bytes * 255 / most) as u8;
        let ink = if d.chunks.contains(&c.at) {
            (0x50, 0x50, 0x50)
        } else if c.protected {
            (0x40, 0x70, 0xF0)
        } else {
            (0x40u8.saturating_add(heat), 0xE0 - (heat as u16 * 3 / 4) as u8, 0x30)
        };
        cell(x, y, ink);
    }
    if at.0 == 0 {
        if let Some((x, y)) = place(src.spawn.0 >> 4, src.spawn.1 >> 4) {
            gpu::draw_rect_flat(MAP_X + x * CELL + 1, MAP_Y + y * CELL + 1, 2, 2, 0xFF, 0xFF, 0xFF);
        }
    }
    let (x, y) = (MAP_X + MAP_W / 2 * CELL, MAP_Y + MAP_H / 2 * CELL);
    let s = CELL as u16 + 2;
    for (x, y, w, h) in [(x - 1, y - 1, s, 1), (x - 1, y + CELL, s, 1), (x - 1, y - 1, 1, s), (x + CELL, y - 1, 1, s)] {
        gpu::draw_rect_flat(x, y, w, h, 0xFF, 0xF0, 0x40);
    }
    let x = hint(font, LIST_X + 14, MAP_Y + MAP_H * CELL + 4, "L1", crate::PS_KEY, DIMS[at.0.min(2) as usize]);
    crate::text_now(font, x + 4, MAP_Y + MAP_H * CELL + 4, &format!("{} {}", at.1 * 16, at.2 * 16), crate::MC_INK);
}

/// Chests or furnaces to take out, those with the least in them first.
fn holders(font: &FontAtlas, fb: &mut screen::Screen, src: &mut Source, d: &mut Drop, furnaces: bool) {
    let all = |s: &Source| -> usize { if furnaces { s.furnaces.len() } else { s.chests.len() } };
    fn of(s: &Source, furnaces: bool, i: usize) -> &Holder {
        if furnaces { &s.furnaces[i] } else { &s.chests[i] }
    }
    let most = if furnaces { crate::PS1_FURNACES } else { crate::PS1_CHESTS };
    let sum = |h: &Holder| h.items.iter().map(|i| i.1 as usize).sum::<usize>();
    let mut order: Vec<usize> = (0..all(src)).collect();
    order.sort_by_key(|&i| (sum(of(src, furnaces, i)), i));
    let left = |s: &Source, d: &Drop| if furnaces { s.left(d).1 } else { s.left(d).0 };
    let mut sel = 0usize;
    let mut input = Input::new();
    loop {
        let did = input.poll();
        let n = order.len();
        if did.back || n == 0 && did.yes {
            sfx::blip();
            return;
        }
        let mut changed = false;
        if did.auto {
            for &i in &order {
                if left(src, d) <= most {
                    break;
                }
                let gone = d.chunks.contains(&of(src, furnaces, i).chunk());
                let set = if furnaces { &mut d.furnaces } else { &mut d.chests };
                changed |= !gone && set.insert(i);
            }
            sfx::confirm();
        }
        let top = list_top(sel);
        if n > 0 {
            let over = row_at(did.mouse, top, n);
            if did.step != 0 || did.page != 0 {
                let s = sel as i32 + did.step + did.page * LIST_PAGE as i32;
                sel = if did.page != 0 { s.clamp(0, n as i32 - 1) } else { s.rem_euclid(n as i32) } as usize;
                sfx::blip();
            } else if let Some(r) = over {
                sel = r;
            }
            if did.yes && (did.mouse.is_none() || over.is_some()) {
                let set = if furnaces { &mut d.furnaces } else { &mut d.chests };
                if !set.remove(&order[sel]) {
                    set.insert(order[sel]);
                }
                changed = true;
                sfx::blip();
            }
        }
        if changed {
            count(src, d);
        }
        backdrop();
        panel_frame(font, if furnaces { "REMOVE FURNACES" } else { "REMOVE CHESTS" });
        let x = hint(font, LIST_X + 18, 26, "X", crate::PS_CROSS, "TICK");
        let _ = hint(font, x, 26, "O", crate::PS_CIRCLE, "BACK");
        let top = list_top(sel);
        for r in top..n.min(top + LIST_PAGE) {
            let h = of(src, furnaces, order[r]);
            let set = if furnaces { &d.furnaces } else { &d.chests };
            let mark = if d.chunks.contains(&h.chunk()) {
                '-'
            } else if set.contains(&order[r]) {
                '*'
            } else {
                ' '
            };
            let l = format!("{mark} {} {} {}", h.cell.0, h.cell.1, h.cell.2);
            let items = sum(h);
            let v = match items {
                0 => String::from("EMPTY"),
                1 => String::from("1 ITEM"),
                _ => format!("{items} ITEMS"),
            };
            list_row(font, list_row_y(r - top), &l, &v, r == sel);
        }
        scroll_marks(font, top, n, LIST_PAGE);
        if n == 0 {
            text(font, 100, "NONE IN THIS WORLD", crate::MC_INK);
        } else {
            let h = of(src, furnaces, order[sel]);
            let mut l = if d.chunks.contains(&h.chunk()) {
                String::from("GOES WITH ITS CHUNK")
            } else {
                let mut l = String::from(DIMS[h.dim.min(2) as usize]);
                let mut kinds: Vec<(u8, u16)> = Vec::new();
                for i in &h.items {
                    match kinds.iter_mut().find(|k| k.0 == i.0) {
                        Some(k) => k.1 += i.1,
                        None => kinds.push(*i),
                    }
                }
                kinds.sort_by_key(|k| core::cmp::Reverse(k.1));
                for k in kinds.iter().take(2) {
                    l += &format!("  {} {}", k.1, crate::block_name(k.0));
                }
                l
            };
            l.truncate(33);
            text(font, LIST_DETAIL_Y, &l, crate::MC_INK);
        }
        let k = left(src, d);
        let l = format!("{} LEFT, A PS1 HOLDS {}", k, most);
        text(font, LIST_DETAIL_Y + 11, &l, if k <= most { OK_INK } else { crate::WARN_INK });
        let _ = hint(font, LIST_X + 18, LIST_FOOT_Y, "/\\", crate::PS_TRIANGLE, "TICK TO FIT");
        done(fb);
    }
}
