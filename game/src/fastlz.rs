//! An LZSS encoder for the memory-card payload, with a hash-chain match finder.
//!
//! The SDK's `psx_mc::compress` searches the whole 4 KB window at every
//! position. That is fine on a host but costs 72 s of console time for 32 KiB of
//! incompressible data (`docs/MEGA-EDITS.md`), because every position scans the
//! window and finds nothing. This produces the *same bitstream* through a
//! chained hash table instead, so `psx_mc::compress::decompress_from` reads it
//! unchanged: the format does not move, only the search does.
//!
//! It is not wired into the save path yet. `Card::write_compressed` compresses
//! internally and `write_inner` is private, so the game cannot hand the card
//! bytes it compressed itself; that entry point is an SDK change. This exists to
//! measure the finder on the console and to keep the algorithm in a place both
//! builds can test.
//!
//! # The tables
//!
//! `head[hash]` is the newest position with that hash and `prev[slot]` the one
//! before it, both as `u16` in 4,096-entry rings: 16 KB for the whole encoder,
//! the only RAM it needs beyond its output. Positions are stored modulo 65,536,
//! and every candidate is verified against the source before a token is emitted,
//! so a stale slot can cost ratio but can never spell a match the decoder reads
//! differently — the token's distance always points at bytes that were compared.

/// Longest match the token format can spell (`len - 3` in 4 bits).
pub const MAX_MATCH: usize = 18;
/// Shortest match worth a token; shorter runs are literals.
pub const MIN_MATCH: usize = 3;
/// Back-reference window, the decoder's limit; the format cannot express more.
pub const WINDOW: usize = 4096;
/// Hash buckets, a power of two so the hash is a mask.
const HASH_SIZE: usize = 4096;
/// Candidates followed per position. Measured equivalent to the full scan on
/// real stores and 220x faster on the worst case (`bench_sizefmt --chain`).
pub const SEARCH_LIMIT: usize = 16;

/// The match finder's tables. Kept by the caller so one save does not rebuild
/// them per buffer, and so the 16 KB is accounted for statically.
pub struct Tables {
    head: [u16; HASH_SIZE],
    prev: [u16; WINDOW],
}

impl Tables {
    pub const fn new() -> Self {
        Tables {
            head: [0; HASH_SIZE],
            prev: [0; WINDOW],
        }
    }

    /// Start a new payload: every chain is a leftover from the last one.
    pub fn reset(&mut self) {
        self.head = [0; HASH_SIZE];
        self.prev = [0; WINDOW];
    }
}

impl Default for Tables {
    fn default() -> Self {
        Tables::new()
    }
}

/// A rolling hash of three bytes: cheap, and short chains on edit records.
#[inline(always)]
fn hash3(src: &[u8], i: usize) -> usize {
    let a = src[i] as usize;
    let b = src[i + 1] as usize;
    let c = src[i + 2] as usize;
    ((a << 5) ^ b ^ (c << 10)) & (HASH_SIZE - 1)
}

/// Add position `i` to the chains (nothing when fewer than three bytes remain).
#[inline(always)]
fn insert(t: &mut Tables, src: &[u8], i: usize) {
    if i + 2 >= src.len() {
        return;
    }
    let h = hash3(src, i);
    let slot = i & (WINDOW - 1);
    t.prev[slot] = t.head[h];
    t.head[h] = i as u16;
}

/// The best match for `i`: `(distance, length)`, or `(0, 0)` when none is worth
/// a token. Every candidate is compared against the source before it counts.
#[inline(always)]
fn longest_match(t: &Tables, src: &[u8], i: usize) -> (usize, usize) {
    let max_len = MAX_MATCH.min(src.len() - i);
    if max_len < MIN_MATCH || i + 2 >= src.len() {
        return (0, 0);
    }
    let mut best_len = 0;
    let mut best_dist = 0;
    let mut cand = t.head[hash3(src, i)] as usize;
    let mut taken = 0;
    while taken < SEARCH_LIMIT {
        // Positions are stored modulo 65,536: a live candidate is at most a
        // window back, so the wrapped difference is exact for it, and an older
        // one lands outside 1..=WINDOW and ends the walk.
        let dist = (i as u16).wrapping_sub(cand as u16) as usize;
        if dist == 0 || dist > WINDOW {
            break;
        }
        let mut l = 0;
        while l < max_len && src[i - dist + l] == src[i + l] {
            l += 1;
        }
        if l > best_len {
            best_len = l;
            best_dist = dist;
            if l == max_len {
                break;
            }
        }
        let next = t.prev[(i - dist) & (WINDOW - 1)] as usize;
        if next == cand {
            break;
        }
        cand = next;
        taken += 1;
    }
    if best_len >= MIN_MATCH {
        (best_dist, best_len)
    } else {
        (0, 0)
    }
}

/// Compress `src` into `dst` in the SDK's LZSS format. Returns the stored
/// length, or `None` when `dst` cannot hold the result.
///
/// Identical framing to `psx_mc::compress::compress`: a flag byte per group of
/// up to eight tokens, bit set = literal, bits clear = a two-byte
/// `(distance - 1, length - 3)` back reference.
pub fn compress(src: &[u8], dst: &mut [u8], t: &mut Tables) -> Option<usize> {
    t.reset();
    let mut pos = 0usize;
    let mut i = 0usize;
    while i < src.len() {
        let flag_pos = pos;
        if pos == dst.len() {
            return None;
        }
        pos += 1;
        let mut flag = 0u8;
        let mut bit = 0;
        while bit < 8 && i < src.len() {
            let (dist, len) = longest_match(t, src, i);
            if len >= MIN_MATCH {
                let token = (((dist - 1) as u16) << 4) | (len - MIN_MATCH) as u16;
                if pos + 2 > dst.len() {
                    return None;
                }
                dst[pos] = (token >> 8) as u8;
                dst[pos + 1] = token as u8;
                pos += 2;
                // Every position the match covers joins the chains, exactly as
                // the linear scan's byte-by-byte walk would.
                for k in 0..len {
                    insert(t, src, i + k);
                }
                i += len;
            } else {
                if pos == dst.len() {
                    return None;
                }
                dst[pos] = src[i];
                pos += 1;
                insert(t, src, i);
                i += 1;
                flag |= 1 << bit;
            }
            bit += 1;
        }
        dst[flag_pos] = flag;
    }
    Some(pos)
}

/// How many bytes `compress` needs in `dst` for `src`, worst case: one flag byte
/// per eight literals, plus the payload itself.
pub const fn bound(src_len: usize) -> usize {
    src_len + src_len.div_ceil(8) + 8
}
