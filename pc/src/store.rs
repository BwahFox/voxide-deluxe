//! A world's edits for the PC tools: the game's own paged store
//! (`game/src/pages.rs`) behind shared references. The store unpacks pages as
//! they are looked at, so even a read changes it; the cell keeps that in here.

use crate::edits::pages::Store;
use crate::edits::Edits;
use std::cell::RefCell;
use std::collections::BTreeSet;

pub struct EditStore(RefCell<Box<Store>>);

impl Default for EditStore {
    fn default() -> Self {
        Self::new()
    }
}

impl EditStore {
    pub fn new() -> Self {
        Self(RefCell::new(Box::new(Store::new())))
    }

    /// Records in the world.
    pub fn len(&self) -> usize {
        self.0.borrow().len()
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// Records that can certainly still be added.
    pub fn room(&self) -> usize {
        self.0.borrow_mut().room()
    }

    /// How much of a card's room for edits is used, in percent.
    pub fn percent(&self) -> usize {
        self.0.borrow().bytes() * 100 / crate::edits::pages::LIMIT
    }

    /// Chunks with an edited cell in them.
    pub fn chunks(&self) -> usize {
        let mut chunks = BTreeSet::new();
        self.for_each(|dim, x, _, z, _| {
            chunks.insert((dim, x >> 4, z >> 4));
        });
        chunks.len()
    }

    pub fn get(&self, dim: u8, x: i32, y: i32, z: i32) -> Option<u8> {
        self.0.borrow_mut().get(dim, x, y, z)
    }

    pub fn record(&self, dim: u8, x: i32, y: i32, z: i32, b: u8) -> bool {
        self.0.borrow_mut().record(dim, x, y, z, b)
    }

    pub fn is_protected(&self, dim: u8, cx: i32, cz: i32) -> bool {
        self.0.borrow().is_protected(dim, cx, cz)
    }

    pub fn set_protected(&self, dim: u8, cx: i32, cz: i32, on: bool) -> bool {
        self.0.borrow_mut().set_protected(dim, cx, cz, on)
    }

    pub fn clear_chunk(&self, dim: u8, cx: i32, cz: i32) -> usize {
        self.0.borrow_mut().clear_chunk(dim, cx, cz)
    }

    /// `f` must not use the store.
    pub fn for_chunk<F: FnMut(usize, usize, usize, u8)>(&self, dim: u8, cx: i32, cz: i32, f: F) {
        self.0.borrow_mut().for_chunk(dim, cx, cz, f);
    }

    /// `f` must not use the store.
    pub fn for_each<F: FnMut(u8, i32, i32, i32, u8)>(&self, f: F) {
        self.0.borrow_mut().for_each(f);
    }

    /// The section of a save; None if a card cannot hold it.
    pub fn section(&self) -> Option<Vec<u8>> {
        let mut out = vec![0; crate::edits::pages::LIMIT];
        let n = self.0.borrow_mut().write(&mut out, &mut |_| {});
        out.truncate(n);
        (n > 0).then_some(out)
    }

    /// Replace the edits with a save's: format 31, or an older one whose blocks
    /// go through `fix`. The section's length.
    pub fn read(&self, src: &[u8], fix: fn(u8) -> u8) -> Option<usize> {
        let mut store = self.0.borrow_mut();
        if Store::check(src).is_some() {
            store.read(src)
        } else {
            store.read_old(src, fix)
        }
    }
}

/// A world built in the flat table (the example worlds).
impl From<Edits> for EditStore {
    fn from(e: Edits) -> Self {
        let mut buf = vec![0; crate::edits::CARD_MAX];
        let n = e.write_packed(&mut buf);
        let out = Self::new();
        assert!(n > 0 && out.read(&buf[..n], |b| b).is_some(), "the edits do not fit a card");
        out
    }
}
