//! Which world a card file holds, from its first few frames.
//!
//! A world's number is only its place on one card: another card can have a
//! different world under it. Before a save replaces a file it reads the seed and
//! the name out of it, so it never writes one world over another.

use psx_mc::{Block, Result, FRAMES_PER_BLOCK, FRAME_SIZE};

/// `psx_mc`'s container header.
const CONTAINER_LEN: usize = 16;
const COMPRESSED: u8 = 1;
const CODEC_V2: u8 = 2;
/// The title and icon frames ahead of a file's data.
const DATA_FRAME: usize = 2;
/// Frames that hold the longest start of a v2 stream wanted here: its 151-byte
/// header and 15 bits for each of 512 bytes.
const FRAMES: usize = 9;

/// Read the first `out.len()` (at most 512) payload bytes of the file whose first
/// block is `block` (1 to 15) into `out`. False if it is not a payload this can
/// read or is shorter than that. `v2` decodes the start of a v2 stream.
#[inline(never)]
pub fn read<B: Block>(
    dev: &mut B,
    block: usize,
    out: &mut [u8],
    v2: fn(&[u8], &mut [u8]) -> bool,
) -> Result<bool> {
    let mut raw = [0u8; FRAMES * FRAME_SIZE];
    let mut need = FRAMES;
    let mut n = 0;
    while n < need {
        let mut frame = [0; FRAME_SIZE];
        dev.read_frame((block * FRAMES_PER_BLOCK + DATA_FRAME + n) as u16, &mut frame)?;
        raw[n * FRAME_SIZE..(n + 1) * FRAME_SIZE].copy_from_slice(&frame);
        if n == 0 {
            if raw[..4] != *b"PMC1" {
                return Ok(false);
            }
            if raw[4] & COMPRESSED == 0 {
                need = (CONTAINER_LEN + out.len()).div_ceil(FRAME_SIZE).min(FRAMES);
            }
        }
        n += 1;
    }
    let word = |at: usize| u32::from_le_bytes([raw[at], raw[at + 1], raw[at + 2], raw[at + 3]]);
    let stored = (word(12) as usize).min(raw.len() - CONTAINER_LEN);
    let stored = &raw[CONTAINER_LEN..CONTAINER_LEN + stored];
    if (word(8) as usize) < out.len() {
        return Ok(false);
    }
    Ok(if raw[4] & COMPRESSED == 0 {
        let whole = stored.len() >= out.len();
        if whole {
            out.copy_from_slice(&stored[..out.len()]);
        }
        whole
    } else if raw[4] & CODEC_V2 != 0 {
        v2(stored, out)
    } else {
        // The v1 decoder stops when `out` is full.
        psx_mc::compress::decompress(stored, out) == Some(out.len())
    })
}

/// Where a save goes.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Place {
    /// The file with the world's number: its own, or none is there yet.
    Own,
    /// The first number the card has free.
    Free,
    /// Nowhere: a world of several files, whose others are on another card.
    WrongCard,
}

/// Where the world loaded as (or last saved under) some number goes. `there`: what
/// the card has under it, `None` for no file, else whether it is this world.
/// `split`: a world of regions, from a version that still made them.
pub fn place(there: Option<bool>, split: bool) -> Place {
    match (there, split) {
        (Some(true), _) | (None, false) => Place::Own,
        (Some(false), false) => Place::Free,
        (_, true) => Place::WrongCard,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::demo_pack::{fastlz, fastlz_v2};
    use psx_mc::{Card, Codec, RamCard};

    const NAME: &str = "BESLES-00000VOXIDE01";

    /// Something like a save: a sparse header, then bytes that do not pack.
    fn payload(len: usize, salt: u32) -> Vec<u8> {
        let mut x = 0x1234_5678 ^ salt;
        (0..len)
            .map(|i| {
                x = x.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
                let noisy = i > 700 || i % 5 == 0 || salt == 9;
                if noisy { (x >> 24) as u8 } else { 0 }
            })
            .collect()
    }

    #[test]
    fn the_start_of_a_file_reads_back_whichever_way_it_is_stored() {
        for (len, salt) in [(492, 1), (3_000, 2), (3_000, 9), (30_000, 3), (90_000, 9)] {
            let data = payload(len, salt);
            for codec in 0..3 {
                let mut card = Card::new(RamCard::new());
                card.format().unwrap();
                let mut tables = fastlz::Tables::new();
                let mut packed = vec![0; fastlz_v2::v2_bound(len) + len];
                match codec {
                    0 => card.write_in_place(NAME, "T", &data).unwrap(),
                    1 => {
                        let n = psx_mc::compress::compress(&data, &mut packed).unwrap();
                        card.write_packed_in_place(NAME, "T", &data, &packed[..n], Codec::V1).unwrap();
                    }
                    _ => {
                        let n = fastlz_v2::compress_v2_stream(&data, &mut packed, &mut tables).unwrap();
                        card.write_packed_in_place(NAME, "T", &data, &packed[..n], Codec::V2).unwrap();
                    }
                }
                let block = card.find(NAME.as_bytes()).unwrap().unwrap() + 1;
                let mut head = [0; 492];
                let got = read(card.device(), block, &mut head, fastlz_v2::v2_prefix).unwrap();
                assert!(got, "{len} {salt} {codec}");
                assert_eq!(head[..], data[..492], "{len} {salt} {codec}");
            }
        }
    }

    #[test]
    fn a_file_that_is_short_or_not_a_save_is_no_match() {
        let mut card = Card::new(RamCard::new());
        card.format().unwrap();
        card.write_in_place(NAME, "T", &[7; 300]).unwrap();
        let mut head = [0; 492];
        assert_eq!(read(card.device(), 1, &mut head, fastlz_v2::v2_prefix), Ok(false));
        assert_eq!(read(card.device(), 2, &mut head, fastlz_v2::v2_prefix), Ok(false));
    }

    #[test]
    fn a_save_never_lands_on_another_world() {
        for split in [false, true] {
            assert_eq!(place(Some(true), split), Place::Own);
            assert_ne!(place(Some(false), split), Place::Own);
        }
        assert_eq!(place(None, false), Place::Own);
        assert_eq!(place(Some(false), false), Place::Free);
        assert_eq!(place(None, true), Place::WrongCard);
    }
}
