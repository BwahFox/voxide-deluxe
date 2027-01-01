//! The game's font: the SDK's 8x8 letters, and the same alphabet for a cell seven
//! pixels wide, which is what the UI SAFE AREA step 88% leaves a letter.
//!
//! Squeezing the 8x8 letters into seven pixels drops a row and a column out of
//! the middle of each one (an M lost its peak and read as an N). These keep all
//! eight rows and are drawn pixel for pixel. Forty-two letters fill seven columns
//! and would touch their neighbours, so those are drawn again six wide; the
//! others are the SDK's own.
//!
//! Both alphabets are one atlas of 256 glyphs, the second `NARROW_V` texels under
//! the first, so there is one upload and one texture page. The steps below 88% have
//! smaller alphabets (`SMALL`, `TINY`), in cells of the same atlas nothing used.

use psx_font::{fonts::basic::BASIC_BITMAP, BitOrder, BitmapFont};

/// Glyphs of the SDK's font, and of each half of the atlas.
const HALF: usize = 128;
/// A letter's cell at 88%: also the advance.
pub const NARROW_W: u16 = 7;
/// How far down the texture page the narrow letters start: 32 glyphs a row,
/// four rows of eight texels.
pub const NARROW_V: u8 = 32;

/// The letters drawn again. Rows from the top, the leftmost pixel in the high
/// one of six bits.
#[rustfmt::skip]
const NARROW: [(u8, [u8; 8]); 42] = [
    (b'#', [0b010100, 0b010100, 0b111110, 0b010100, 0b111110, 0b010100, 0b010100, 0b000000]),
    (b'%', [0b000000, 0b110001, 0b110010, 0b000100, 0b001000, 0b010011, 0b100011, 0b000000]),
    (b'&', [0b011100, 0b110110, 0b011100, 0b111101, 0b110111, 0b110110, 0b011101, 0b000000]),
    (b'*', [0b000000, 0b110011, 0b011110, 0b111111, 0b011110, 0b110011, 0b000000, 0b000000]),
    (b'/', [0b000011, 0b000011, 0b000110, 0b001100, 0b011000, 0b110000, 0b110000, 0b000000]),
    (b'0', [0b011110, 0b110011, 0b110111, 0b111111, 0b111011, 0b110011, 0b011110, 0b000000]),
    (b'4', [0b000110, 0b001110, 0b011110, 0b110110, 0b111111, 0b000110, 0b000110, 0b000000]),
    (b'@', [0b011110, 0b110011, 0b110111, 0b110111, 0b110111, 0b110000, 0b011110, 0b000000]),
    (b'B', [0b111110, 0b110011, 0b110011, 0b111110, 0b110011, 0b110011, 0b111110, 0b000000]),
    (b'C', [0b011110, 0b110011, 0b110000, 0b110000, 0b110000, 0b110011, 0b011110, 0b000000]),
    (b'D', [0b111100, 0b110110, 0b110011, 0b110011, 0b110011, 0b110110, 0b111100, 0b000000]),
    (b'E', [0b111111, 0b110000, 0b110000, 0b111110, 0b110000, 0b110000, 0b111111, 0b000000]),
    (b'F', [0b111111, 0b110000, 0b110000, 0b111110, 0b110000, 0b110000, 0b110000, 0b000000]),
    (b'G', [0b011110, 0b110011, 0b110000, 0b110111, 0b110011, 0b110011, 0b011111, 0b000000]),
    (b'J', [0b001111, 0b000110, 0b000110, 0b000110, 0b110110, 0b110110, 0b011100, 0b000000]),
    (b'K', [0b110011, 0b110011, 0b110110, 0b111100, 0b110110, 0b110011, 0b110011, 0b000000]),
    (b'L', [0b110000, 0b110000, 0b110000, 0b110000, 0b110000, 0b110000, 0b111111, 0b000000]),
    (b'M', [0b100001, 0b110011, 0b111111, 0b111111, 0b110011, 0b110011, 0b110011, 0b000000]),
    (b'N', [0b110011, 0b111011, 0b111011, 0b111111, 0b110111, 0b110111, 0b110011, 0b000000]),
    (b'O', [0b011110, 0b110011, 0b110011, 0b110011, 0b110011, 0b110011, 0b011110, 0b000000]),
    (b'P', [0b111110, 0b110011, 0b110011, 0b111110, 0b110000, 0b110000, 0b110000, 0b000000]),
    (b'R', [0b111110, 0b110011, 0b110011, 0b111110, 0b110110, 0b110011, 0b110011, 0b000000]),
    (b'W', [0b110011, 0b110011, 0b110011, 0b111111, 0b111111, 0b110011, 0b100001, 0b000000]),
    (b'X', [0b110011, 0b110011, 0b011110, 0b001100, 0b011110, 0b110011, 0b110011, 0b000000]),
    (b'Z', [0b111111, 0b000011, 0b000110, 0b001100, 0b011000, 0b110000, 0b111111, 0b000000]),
    (b'\\', [0b110000, 0b110000, 0b011000, 0b001100, 0b000110, 0b000011, 0b000011, 0b000000]),
    (b'^', [0b001100, 0b011110, 0b110011, 0b000000, 0b000000, 0b000000, 0b000000, 0b000000]),
    (b'_', [0b000000, 0b000000, 0b000000, 0b000000, 0b000000, 0b000000, 0b000000, 0b111111]),
    (b'a', [0b000000, 0b000000, 0b011110, 0b000011, 0b011111, 0b110011, 0b011111, 0b000000]),
    (b'b', [0b110000, 0b110000, 0b111110, 0b110011, 0b110011, 0b110011, 0b111110, 0b000000]),
    (b'd', [0b000011, 0b000011, 0b011111, 0b110011, 0b110011, 0b110011, 0b011111, 0b000000]),
    (b'g', [0b000000, 0b000000, 0b011111, 0b110011, 0b110011, 0b011111, 0b000011, 0b111110]),
    (b'h', [0b110000, 0b110000, 0b111110, 0b110011, 0b110011, 0b110011, 0b110011, 0b000000]),
    (b'k', [0b110000, 0b110000, 0b110011, 0b110110, 0b111100, 0b110110, 0b110011, 0b000000]),
    (b'm', [0b000000, 0b000000, 0b111110, 0b101101, 0b101101, 0b101101, 0b101101, 0b000000]),
    (b'p', [0b000000, 0b000000, 0b111110, 0b110011, 0b110011, 0b111110, 0b110000, 0b110000]),
    (b'q', [0b000000, 0b000000, 0b011111, 0b110011, 0b110011, 0b011111, 0b000011, 0b000011]),
    (b'r', [0b000000, 0b000000, 0b110110, 0b111011, 0b110000, 0b110000, 0b110000, 0b000000]),
    (b'u', [0b000000, 0b000000, 0b110011, 0b110011, 0b110011, 0b110011, 0b011111, 0b000000]),
    (b'w', [0b000000, 0b000000, 0b101101, 0b101101, 0b101101, 0b111111, 0b010010, 0b000000]),
    (b'x', [0b000000, 0b000000, 0b110011, 0b011110, 0b001100, 0b011110, 0b110011, 0b000000]),
    (b'~', [0b011101, 0b101110, 0b000000, 0b000000, 0b000000, 0b000000, 0b000000, 0b000000]),
];

/// Letters of the UI's smaller steps, ' ' to '_' (small letters are drawn as
/// capitals). A hex digit is a row, from the top, its high bit the leftmost
/// pixel. They lie two to a cell in the unused control characters of each half.
///
/// Four pixels by seven, for 75% and 63%.
#[rustfmt::skip]
const SMALL: [u32; 64] = [
    0x00000000, 0x44444040, 0xAA000000, 0x0AFAFA00, 0x27A65E40, 0x91264890, 0x4AA4BA50, 0x44000000,
    0x24444420, 0x42222240, 0x096F6900, 0x004E4000, 0x00000448, 0x000F0000, 0x00000440, 0x11264880,
    0x69BFD960, 0x26222270, 0x691248F0, 0x69161960, 0x1359F110, 0xF8E11960, 0x688E9960, 0xF1122440,
    0x69969960, 0x69971160, 0x04404400, 0x04404480, 0x12484210, 0x00F0F000, 0x84212480, 0x69124040,
    0x69BBB860, 0x699F9990, 0xE99E99E0, 0x69888960, 0xE99999E0, 0xF88E88F0, 0xF88E8880, 0x698B9970,
    0x999F9990, 0xE44444E0, 0x11111960, 0x9ACCA990, 0x888888F0, 0x9FF99990, 0x9DDBB990, 0x69999960,
    0xE99E8880, 0x69999A50, 0xE99ECA90, 0x69861960, 0xE4444440, 0x99999960, 0x99999660, 0x9999FF90,
    0x99666990, 0xAAA44440, 0xF12488F0, 0x64444460, 0x88462110, 0x62222260, 0x4A000000, 0x0000000F,
];
/// Three by five, for 50%.
#[rustfmt::skip]
const TINY: [u32; 64] = [
    0x00000000, 0x44404000, 0xAA000000, 0xAEAEA000, 0x6C46C000, 0xA248A000, 0xCCEA6000, 0x44000000,
    0x24442000, 0x84448000, 0xA4A00000, 0x04E40000, 0x00048000, 0x00E00000, 0x00004000, 0x22488000,
    0xEAAAE000, 0x4C44E000, 0xE2E8E000, 0xE262E000, 0xAAE22000, 0xE8E2E000, 0xE8EAE000, 0xE2244000,
    0xEAEAE000, 0xEAE2E000, 0x04040000, 0x04048000, 0x24842000, 0x0E0E0000, 0x84248000, 0xE2604000,
    0x4AE86000, 0x4AEAA000, 0xCACAC000, 0x68886000, 0xCAAAC000, 0xE8C8E000, 0xE8C88000, 0x68AA6000,
    0xAAEAA000, 0xE444E000, 0x222A4000, 0xAACAA000, 0x8888E000, 0xAEEAA000, 0xCAAAA000, 0x4AAA4000,
    0xCAC88000, 0x4AAE6000, 0xCACAA000, 0x6842C000, 0xE4444000, 0xAAAA6000, 0xAAA44000, 0xAAEEA000,
    0xAA4AA000, 0xAA444000, 0xE248E000, 0xC888C000, 0x88422000, 0xC444C000, 0x4A000000, 0x0000E000,
];

/// Texel rows where `TINY` and `SMALL` start; a letter is `SMALL_CELL` wide in both.
pub const TINY_V: u8 = 0;
pub const SMALL_V: u8 = NARROW_V;
pub const SMALL_CELL: u16 = 4;

const GLYPHS: [u8; 2 * HALF * 8] = {
    let mut out = [0; 2 * HALF * 8];
    let mut i = 0;
    while i < HALF * 8 {
        out[i] = BASIC_BITMAP[i];
        out[HALF * 8 + i] = BASIC_BITMAP[i];
        i += 1;
    }
    let mut k = 0;
    while k < NARROW.len() {
        let (c, rows) = NARROW[k];
        let mut r = 0;
        while r < 8 {
            // The SDK's bitmaps have the leftmost pixel in bit 0.
            out[(HALF + c as usize) * 8 + r] = rows[r].reverse_bits() >> 2;
            r += 1;
        }
        k += 1;
    }
    let mut k = 0;
    while k < 64 {
        let mut r = 0;
        while r < 8 {
            let (shift, at) = (4 * (k & 1), (k >> 1) * 8 + r);
            out[at] |= row_of(TINY[k], r) << shift;
            out[HALF * 8 + at] |= row_of(SMALL[k], r) << shift;
            r += 1;
        }
        k += 1;
    }
    out
};

const fn row_of(letter: u32, r: usize) -> u8 {
    ((letter >> (28 - 4 * r) & 15) as u8).reverse_bits() >> 4
}

// Read once, on its way to VRAM.
#[cfg_attr(target_arch = "mips", link_section = ".rodata.boot_only.voxide_font")]
static BITMAP: [u8; 2 * HALF * 8] = GLYPHS;

// No narrow letter may reach the last column of its cell.
const _: () = {
    let mut i = (HALF + 32) * 8;
    while i < GLYPHS.len() {
        assert!(GLYPHS[i] >> (NARROW_W - 1) == 0);
        i += 1;
    }
};

pub static FONT: BitmapFont = BitmapFont {
    glyph_w: 8,
    glyph_h: 8,
    first_char: 0,
    glyph_count: 2 * HALF as u16,
    bitmap: &BITMAP,
    glyph_advances: None,
    advance_x: 8,
    line_height: 8,
    bit_order: BitOrder::Lsb,
};
