//! A PC world cut down to what the console takes, on a copy (docs/PC-SAVES.md).
//!
//! Works on the bytes of a save, not on the world being played: chunks are
//! reset, chests and furnaces taken out, and the rest is kept as it was.
extern crate std;
use super::*;
use crate::edits::pages::Store;
use std::boxed::Box;
use std::collections::BTreeSet;
use std::vec::Vec;

/// A chunk with edits: dimension, true chunk, and about what it adds to a save.
#[derive(Clone, Copy)]
pub struct Chunk {
    pub at: (u8, i32, i32),
    pub bytes: usize,
    pub protected: bool,
    pub chests: usize,
    pub furnaces: usize,
}

/// A chest or furnace: its true cell, and its record in the save.
pub struct Holder {
    pub dim: u8,
    pub cell: (i32, i32, i32),
    pub items: Vec<(u8, u16)>,
    rec: Vec<u8>,
}

impl Holder {
    pub fn chunk(&self) -> (u8, i32, i32) {
        (self.dim, self.cell.0 >> 4, self.cell.2 >> 4)
    }
}

/// What is given up.
#[derive(Default)]
pub struct Drop {
    pub chunks: BTreeSet<(u8, i32, i32)>,
    pub chests: BTreeSet<usize>,
    pub furnaces: BTreeSet<usize>,
}

impl Drop {
    fn has(&self, set: &BTreeSet<usize>, i: usize, h: &Holder) -> bool {
        set.contains(&i) || self.chunks.contains(&h.chunk())
    }
}

pub struct Source {
    pub name: [u8; NAME_BYTES],
    pub chunks: Vec<Chunk>,
    pub chests: Vec<Holder>,
    pub furnaces: Vec<Holder>,
    pub spawn: (i32, i32),
    /// Packed bytes of the edits with what is given up left out.
    pub bytes: usize,
    fits: bool,
    counts: usize,
    head: Vec<u8>,
    edits: Vec<u8>,
    tail: Vec<u8>,
    store: Box<Store>,
}

fn new_store() -> Box<Store> {
    // In place: the store is far too big to be built on the stack first. All
    // zeroes is `Store::new()`, but for the tags' None.
    let mut s: Box<Store> = unsafe {
        let mut b = Box::<Store>::new_uninit();
        core::ptr::write_bytes(b.as_mut_ptr(), 0, 1);
        core::ptr::addr_of_mut!((*b.as_mut_ptr()).tag).write(EDITS.tag);
        b.assume_init()
    };
    s.big = true;
    s
}

fn holder(rec: &[u8], items: Vec<(u8, u16)>) -> Holder {
    Holder {
        dim: rec[6],
        cell: (get_i16(rec, 0) as i32, get_i16(rec, 2) as i32, get_i16(rec, 4) as i32),
        items,
        rec: rec.to_vec(),
    }
}

/// Read a world of the list for cutting down, or say why not.
pub fn open(slot: u8) -> Result<Source, &'static str> {
    const FAILED: &str = "COULD NOT READ THE WORLD";
    if busy() {
        return Err(FAILED);
    }
    let buf = unsafe { &mut BUF[..] };
    let len = read_world(slot, buf).ok().filter(|n| *n <= buf.len()).ok_or(FAILED)?;
    let buf = &buf[..len];
    if !payload_valid(buf) {
        return Err(FAILED);
    }
    if buf[OFF_REGION] > 1 {
        return Err("SPLIT WORLD");
    }
    let l = layout(get_u16(buf, 4));
    let mut at = l.hdr;
    let mut chests = Vec::new();
    for _ in 0..buf[l.counts] {
        let n = chest_len(buf, at, l).ok_or(FAILED)?;
        let slots = inventory::read_chest_slots(&buf[at + l.pos..]).ok_or(FAILED)?;
        let items = slots.iter().filter(|s| s.count > 0).map(|s| (s.item, s.count as u16));
        chests.push(holder(&buf[at..at + n], items.collect()));
        at += n;
    }
    let mut furnaces = Vec::new();
    for _ in 0..buf[l.counts + 1] {
        let rec = &buf[at..at + furn_rec(l)];
        let o = l.pos;
        let items = [(rec[o], get_u16(rec, o + 2)), (rec[o + 1], get_u16(rec, o + 6))];
        furnaces.push(holder(rec, items.into_iter().filter(|i| i.1 > 0).collect()));
        at += furn_rec(l);
    }
    // Edits as older versions packed them: a save by this one repacks them.
    let n = Store::check(&buf[at..]).ok_or("LOAD AND SAVE IT FIRST")?;
    let mut name = [b' '; NAME_BYTES];
    name.copy_from_slice(&buf[OFF_NAME..OFF_NAME + NAME_BYTES]);
    let mut s = Source {
        name: clean_name(name),
        chunks: Vec::new(),
        chests,
        furnaces,
        spawn: (get_i32(buf, OFF_WORLD + 4), get_i32(buf, OFF_WORLD + 8)),
        bytes: 0,
        fits: false,
        counts: l.counts,
        head: buf[..l.hdr].to_vec(),
        edits: buf[at..at + n].to_vec(),
        tail: buf[at + n..].to_vec(),
        store: new_store(),
    };
    s.head[OFF_FLAGS] &= !crate::mode::FLAG_PC;
    s.store.read(&s.edits).ok_or(FAILED)?;
    let mut chunks = Vec::new();
    s.store.chunk_sizes(&mut |at, bytes, protected| {
        chunks.push(Chunk { at, bytes, protected, chests: 0, furnaces: 0 });
    });
    for c in &mut chunks {
        c.chests = s.chests.iter().filter(|h| h.chunk() == c.at).count();
        c.furnaces = s.furnaces.iter().filter(|h| h.chunk() == c.at).count();
    }
    s.chunks = chunks;
    s.cut(&Drop::default());
    Ok(s)
}

impl Source {
    /// Chests and furnaces left once `d` is given up.
    pub fn left(&self, d: &Drop) -> (usize, usize) {
        let n = |v: &[Holder], set| v.iter().enumerate().filter(|(i, h)| !d.has(set, *i, h)).count();
        (n(&self.chests, &d.chests), n(&self.furnaces, &d.furnaces))
    }

    /// Do it to the copy of the edits, from the start: the real size, not a sum
    /// of guesses.
    pub fn cut(&mut self, d: &Drop) -> bool {
        self.store.clear();
        self.store.big = true;
        if self.store.read(&self.edits).is_none() {
            return false;
        }
        let mut ok = true;
        for &(dim, cx, cz) in &d.chunks {
            self.store.clear_chunk(dim, cx, cz);
        }
        for (set, all) in [(&d.chests, &self.chests), (&d.furnaces, &self.furnaces)] {
            for h in set.iter().map(|i| &all[*i]) {
                if !d.chunks.contains(&h.chunk()) {
                    ok &= self.store.record(h.dim, h.cell.0, h.cell.1, h.cell.2, AIR);
                }
            }
        }
        ok &= self.store.flush(&mut |_| {});
        self.bytes = self.store.bytes();
        self.fits = ok && self.store.fits_ps1();
        ok
    }

    pub fn fits(&self, d: &Drop) -> bool {
        let (c, f) = self.left(d);
        self.fits && c <= crate::PS1_CHESTS && f <= crate::PS1_FURNACES
    }

    /// The edits alone.
    pub fn edits_fit(&self) -> bool {
        self.fits
    }

    /// The save as the console gets it; None if it is still too big. After `cut`.
    fn payload(&mut self, d: &Drop) -> Option<Vec<u8>> {
        if !self.fits(d) {
            return None;
        }
        let mut out = self.head.clone();
        let (c, f) = self.left(d);
        out[self.counts] = c as u8;
        out[self.counts + 1] = f as u8;
        for (set, all) in [(&d.chests, &self.chests), (&d.furnaces, &self.furnaces)] {
            for (i, h) in all.iter().enumerate() {
                if !d.has(set, i, h) {
                    out.extend(&h.rec);
                }
            }
        }
        let n = self.store.len().min(u16::MAX as usize) as u16;
        put_u16(&mut out, self.counts + 2, n);
        let mut edits = std::vec![0; crate::edits::pages::ROOM + 32_768];
        self.store.big = false;
        let n = self.store.write(&mut edits, &mut |_| {});
        self.store.big = true;
        if n == 0 {
            return None;
        }
        out.extend(&edits[..n]);
        // Signs: only those still standing keep their text.
        let mut stand = 0u32;
        self.store.for_each(|_, _, _, _, b| {
            if crate::bstate::is_sign(b) {
                stand |= 1 << (crate::bstate::sign_slot(b) & 15);
            }
        });
        let end = crate::sign::validate(&self.tail)?;
        let count = out.len();
        out.push(0);
        let mut at = 1;
        while at < end {
            let next = at + 2 + self.tail[at + 1] as usize;
            if stand & 1 << (self.tail[at] & 15) != 0 {
                out.extend(&self.tail[at..next]);
                out[count] += 1;
            }
            at = next;
        }
        let mut rest = self.tail[end..].to_vec();
        let riders = 1 + rest.first().map_or(0, |&c| c as usize) * crate::vehicle::REC_BYTES;
        if riders < rest.len() {
            let n = crate::guests::trim(&mut rest[riders..]);
            rest.truncate(riders + n);
        }
        out.extend(&rest);
        payload_valid(&out).then_some(out)
    }

    /// Lay the cut world out for the card, which has to be in already. Then
    /// `copy_poll` until it is written, then `written` with what this returns.
    pub fn begin(&mut self, d: &Drop) -> Result<Vec<u8>, &'static str> {
        if busy() {
            return Err("COULD NOT WRITE THE CARD");
        }
        let out = self.payload(d).ok_or("STILL TOO BIG")?;
        if card().format().is_err() {
            return Err("COULD NOT WRITE THE CARD");
        }
        unsafe { BUF[..out.len()].copy_from_slice(&out) };
        begin_copy(out.len(), None);
        Ok(out)
    }
}

/// Does the card in the slot give `want` back?
pub fn written(want: &[u8]) -> bool {
    let buf = unsafe { &mut BUF[..] };
    buf.fill(0);
    read_world(0, buf).is_ok_and(|n| buf.get(..n) == Some(want))
}
