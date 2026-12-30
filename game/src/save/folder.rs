//! The PC's worlds as files, one folder a world (docs/PC-SAVES.md).
//!
//! The bytes are the ones a memory card would hold. The card's own worlds are
//! listed behind the folder's, as slots from `CARD`: loading one plays it from
//! memory, and its first save makes a folder of it. The card's copy stays.

use super::*;
use psx_io::ui;

/// The first slot number that means a world on the card.
pub const CARD: u8 = 128;

/// Do worlds live in a folder? Not when a card was asked for by name, and the
/// old worlds of several regions stay on the card they came from.
pub fn on() -> bool {
    ui::worlds_folder() && unsafe { REGIONS } <= 1
}

/// A slot of the list that is on the card, by the card's own number.
pub fn card_slot(slot: u8) -> Option<u8> {
    (ui::worlds_folder() && (CARD..CARD + MAX_WORLD_SLOTS as u8).contains(&slot))
        .then(|| slot - CARD)
}

pub fn any() -> bool {
    ui::worlds_folder() && (0..MAX_WORLD_SLOTS as u8).any(ui::world_exists)
}

/// Read a world of the folder into BUF.
pub fn read(slot: u8) -> Option<usize> {
    let buf = unsafe { &mut BUF[..] };
    ui::world_read(slot, buf).filter(|len| *len <= buf.len())
}

/// Put the folder's worlds in the list.
pub fn list(out: &mut Worlds) {
    for slot in 0..MAX_WORLD_SLOTS as u8 {
        if out.count < WORLD_CAP && ui::world_exists(slot) {
            let len = read(slot).unwrap_or(0);
            let blocks = crate::demo::blocks_for_len(len).min(255) as u8;
            let mut e = describe(slot, blocks, len);
            // Worlds in PS1 mode cannot be over; the others are measured.
            if len > OFF_FLAGS && unsafe { BUF[OFF_FLAGS] } & crate::mode::FLAG_PC != 0 {
                e.over = to_ps1::open(slot).is_ok_and(|w| !w.fits(&to_ps1::Drop::default()));
            }
            out.entries[out.count] = e;
            out.count += 1;
        }
    }
}

/// Does the folder's `slot` hold the world of `main`: the same seed and name?
fn holds(slot: u8, main: &[u8]) -> bool {
    const HEAD: usize = OFF_NAME + NAME_BYTES;
    let mut head = [0u8; HEAD];
    ui::world_read(slot, &mut head).is_some_and(|len| len >= HEAD)
        && main.len() >= HEAD
        && head[..4] == MAGIC
        && get_i32(&head, OFF_WORLD) == get_i32(main, OFF_WORLD)
        && head[OFF_NAME..] == main[OFF_NAME..HEAD]
}

/// Write the laid out save, copy or rename. All of it in one call.
pub fn write() -> Option<Outcome> {
    unsafe {
        let main = &BUF[..PAYLOAD];
        let own = if JOB_COPY {
            RENAME
        } else {
            // Another world may be there by now: it is not written over.
            CUR_SLOT.filter(|s| !ui::world_exists(*s) || holds(*s, main))
        };
        let Some(slot) = own.or_else(|| (0..MAX_WORLD_SLOTS as u8).find(|s| !ui::world_exists(*s)))
        else {
            return fail(Outcome::Full);
        };
        let mut name = [b' '; NAME_BYTES];
        name.copy_from_slice(&main[OFF_NAME..OFF_NAME + NAME_BYTES]);
        let name = clean_name(name);
        if !ui::world_write(slot, &name, main) {
            return fail(Outcome::Failed);
        }
        JOB.abort();
        PREP_SPLIT = 0;
        PREP_DONE = 0;
        FORMAT_OK = false;
        if JOB_COPY {
            JOB_COPY = false;
            COPY_DONE = true;
            if RENAME.is_some() && RENAME_CUR {
                CUR_NAME = name;
            }
            return None;
        }
        SAVED_AS_NEW = false;
        SAVE_SEQ = SAVE_SEQ.wrapping_add(1);
        CUR_SLOT = Some(slot);
        TARGET = slot;
        TABLE = NEXT;
        OWNED = true;
        Some(Outcome::Saved)
    }
}
