//! A texture pack from a memory card in place of the built-in block and item
//! pictures. It is read once, into the card buffer, and sent to video memory;
//! nothing of it stays on the card's side, so the card can be changed then.
//! `tools/voxide-tools` (make-texture-card) writes the file.
//!
//! The file, little-endian: "VXTP", the format (1), the number of tiles it knows
//! (`tex::TILE_COUNT`), two spare bytes, a bit for each tile it has (lowest
//! first, padded to a word), then those tiles in order, `TILE_BYTES` each: 16
//! colours of 15 bits (all zero: see-through) and 256 texels of four bits, the
//! left one low.

use crate::{save, tex};

const FILE: &str = "BESLES-00000VOXTEX1";
const HEADER: usize = 8 + (tex::TILE_COUNT + 31) / 32 * 4;
const TILE_BYTES: usize = 32 + 128;

static mut ON: bool = false;
/// What each tile of the pack looks like from afar, 15 bits; the top one tells it is there.
static mut AVERAGE: [u16; if crate::world::lod::ON { tex::TILE_COUNT } else { 1 }] =
    [0; if crate::world::lod::ON { tex::TILE_COUNT } else { 1 }];

pub fn on() -> bool {
    unsafe { ON }
}

/// The disc's other program had a pack on: starting this one blanked the video
/// memory, so it has to be read again. True if it could not be.
#[optimize(size)]
pub fn reload_missed() -> bool {
    #[cfg(target_arch = "mips")]
    let was_on = {
        use psx_core::{abi::block::OFF_ARGS, link::block_word};
        block_word(OFF_ARGS + 4) != 0
    };
    #[cfg(not(target_arch = "mips"))]
    let was_on = psx_io::ui::card_textures();
    if !crate::from_title() || !was_on {
        return false;
    }
    crate::settle_gpu();
    load();
    !on()
}

/// The average colour of `tile`, if the pack has it.
#[optimize(size)]
pub fn average(tile: u8) -> Option<[u8; 3]> {
    let c = unsafe { *AVERAGE.get(tile as usize)? };
    let part = |n: u32| ((c >> n & 31) << 3 | 4) as u8;
    (c >> 15 != 0).then(|| [part(0), part(5), part(10)])
}

#[optimize(size)]
fn mean(tile: &[u8]) -> u16 {
    let (mut sum, mut n) = ([0u32; 3], 0);
    for pair in &tile[32..] {
        for i in [pair & 15, pair >> 4] {
            let c = colour(tile, i as usize) as u32;
            if c != 0 {
                for (k, s) in sum.iter_mut().enumerate() {
                    *s += c >> (5 * k) & 31;
                }
                n += 1;
            }
        }
    }
    let n = n.max(1);
    1 << 15 | (sum[0] / n | sum[1] / n << 5 | sum[2] / n << 10) as u16
}

#[optimize(size)]
fn colour(tile: &[u8], i: usize) -> u16 {
    u16::from_le_bytes([tile[2 * i], tile[2 * i + 1]]) & 0x7FFF
}

/// Where the tiles of a pack are, if it is one this game can use.
#[optimize(size)]
fn check(file: &[u8]) -> bool {
    if file.len() < HEADER || file[..4] != *b"VXTP" || file[4] != 1 || file[5] as usize != tex::TILE_COUNT {
        return false;
    }
    let n = (0..tex::TILE_COUNT).filter(|t| has(file, *t)).count();
    n != 0 && file.len() == HEADER + n * TILE_BYTES
}

#[optimize(size)]
fn has(file: &[u8], tile: usize) -> bool {
    file[8 + tile / 8] >> (tile % 8) & 1 != 0
}

/// Put the built-in pictures aside, or back. The GPU has to be idle.
#[optimize(size)]
fn keep(back: bool) {
    let at = |(x, y): (u16, u16)| (y as u32) << 16 | x as u32;
    for (tiles, kept, size) in tex::KEPT {
        let (from, to) = if back { (kept, tiles) } else { (tiles, kept) };
        psx_io::gpu::write_commands(&[0x8000_0000, at(from), at(to), at(size)]);
    }
    crate::gpu::draw_sync();
}

/// Read the pack from the card in slot 1 and put it on. The GPU has to be idle.
#[inline(never)]
#[optimize(size)]
pub fn load() -> &'static str {
    let buf = save::card_buf();
    let n = match save::card().read(FILE, buf) {
        Ok(n) => n,
        Err(psx_mc::Error::NotFound) => return "NO TEXTURE PACK ON THIS CARD",
        Err(_) => return "COULD NOT READ THE CARD",
    };
    let file = &buf[..n];
    if !check(file) {
        return "PACK IS FOR ANOTHER VERSION";
    }
    // Tiles the pack lacks keep the built-in picture.
    keep(on());
    let mut at = HEADER;
    for t in 0..tex::TILE_COUNT {
        let mut seen = 0;
        if has(file, t) {
            let tile = &file[at..at + TILE_BYTES];
            tex::replace(t, &tile[..32], &tile[32..]);
            seen = mean(tile);
            at += TILE_BYTES;
        }
        unsafe {
            if let Some(a) = AVERAGE.get_mut(t) {
                *a = seen;
            }
        }
    }
    unsafe { ON = true };
    crate::world::lod::repaint();
    "LOADED. THE CARD CAN COME OUT"
}

/// Back to the built-in pictures. The GPU has to be idle.
#[inline(never)]
#[optimize(size)]
pub fn drop_pack() -> &'static str {
    save::card_buf(); // the far view's shapes have the old colours
    keep(true);
    unsafe {
        ON = false;
        AVERAGE.fill(0);
    }
    crate::world::lod::repaint();
    "BUILT-IN TEXTURES"
}
