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
//! the first, so there is one upload and one texture page.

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
    out
};
static BITMAP: [u8; 2 * HALF * 8] = GLYPHS;

// No narrow letter may reach the last column of its cell.
const _: () = {
    let mut i = HALF * 8;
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
