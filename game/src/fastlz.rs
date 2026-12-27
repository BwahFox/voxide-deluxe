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

// ---- Format experiments -------------------------------------------------
//
// Two questions, measured rather than argued (`docs/MEGA-EDITS.md`):
//
//   1. the token caps a match at 18 bytes (`len - 3` in four bits), so a long
//      run of identical cells becomes a stack of 18-byte tokens;
//   2. the token stream is stored as raw bytes, so a byte that occurs on half
//      the positions costs the same eight bits as one that occurs once.
//
// `compress_long` answers the first with an escape; `huff_encode` answers the
// second with a canonical Huffman over the finished stream. Both are lab-only
// until a format is chosen, and both are decoded by their own function here so
// a round trip is proven, not assumed.

/// Longest match `compress_long` can spell: the escape byte is `len - 18`.
pub const MAX_LONG: usize = 18 + 255;

/// Decode the SDK's LZSS format. The reference for round trips; `psx_mc` has
/// the same decoder, and the tests compare them.
pub fn decompress(src: &[u8], dst: &mut [u8]) -> Option<usize> {
    let mut ip = 0usize;
    let mut op = 0usize;
    while ip < src.len() {
        let flag = src[ip];
        ip += 1;
        let mut bit = 0;
        while bit < 8 && ip < src.len() {
            if flag & (1 << bit) != 0 {
                if op >= dst.len() {
                    return None;
                }
                dst[op] = src[ip];
                op += 1;
                ip += 1;
            } else {
                if ip + 1 >= src.len() {
                    return None;
                }
                let token = ((src[ip] as usize) << 8) | src[ip + 1] as usize;
                let dist = (token >> 4) + 1;
                let len = (token & 15) + 3;
                if dist > op || op + len > dst.len() {
                    return None;
                }
                for _ in 0..len {
                    dst[op] = dst[op - dist];
                    op += 1;
                }
                ip += 2;
            }
            bit += 1;
        }
    }
    Some(op)
}

/// `longest_match` with a caller-chosen cap, so the long format can see a run
/// whole instead of in 18-byte pieces.
#[inline(always)]
fn longest_match_cap(t: &Tables, src: &[u8], i: usize, cap: usize) -> (usize, usize) {
    longest_match_cfg(t, src, i, cap, SEARCH_LIMIT)
}

/// `longest_match_cap` with the chain depth as a parameter, so the lab can ask
/// whether searching deeper pays for itself.
#[inline(always)]
fn longest_match_cfg(t: &Tables, src: &[u8], i: usize, cap: usize, limit: usize) -> (usize, usize) {
    let max_len = cap.min(src.len() - i);
    if max_len < MIN_MATCH || i + 2 >= src.len() {
        return (0, 0);
    }
    let mut best_len = 0;
    let mut best_dist = 0;
    let mut cand = t.head[hash3(src, i)] as usize;
    let mut taken = 0;
    while taken < limit {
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

/// The SDK format with long matches: a length field of 15 is an escape whose
/// next byte is `length - 18`, so a 200-byte run costs three bytes instead of
/// twelve two-byte tokens.
pub fn compress_long(src: &[u8], dst: &mut [u8], t: &mut Tables) -> Option<usize> {
    compress_long_cfg(src, dst, t, SEARCH_LIMIT, false)
}

/// One token of the long-match stream: a literal byte, or a match of `len`
/// at `dist` back. The v1 writer stores these raw; v2 entropy-codes them.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum Ev {
    Literal(u8),
    Match { len: usize, dist: usize },
}

/// Walk `src` with the chain finder and hand every token to `f`. Returns false
/// if `f` asked to stop.
///
/// This is the single tokenizer: the v1 writer, the entropy coder and its
/// two-pass variant all walk the same stream, so a size comparison between
/// them is a comparison of the coding, not of the matches. It resets `t` on
/// entry, so calling it twice on the same input yields the same tokens.
pub fn tokenize_long_cfg<F: FnMut(Ev) -> bool>(
    src: &[u8],
    t: &mut Tables,
    limit: usize,
    lazy: bool,
    mut f: F,
) -> bool {
    t.reset();
    let mut i = 0usize;
    while i < src.len() {
        let (mut dist, mut len) = longest_match_cfg(t, src, i, MAX_LONG, limit);
        if lazy && len >= MIN_MATCH && i + 1 < src.len() {
            // One-step lazy: a literal now is worth it if the byte after it
            // starts a strictly longer match.
            let (_, next) = longest_match_cfg(t, src, i + 1, MAX_LONG, limit);
            if next > len {
                dist = 0;
                len = 0;
            }
        }
        let ok = if len >= MIN_MATCH {
            for k in 0..len {
                insert(t, src, i + k);
            }
            i += len;
            f(Ev::Match { len, dist })
        } else {
            insert(t, src, i);
            i += 1;
            f(Ev::Literal(src[i - 1]))
        };
        if !ok {
            return false;
        }
    }
    true
}

/// `compress_long` with the two encoder knobs the lab measures: how far down
/// the hash chain to look, and whether to refuse a match that the next position
/// improves on (lazy matching).
pub fn compress_long_cfg(
    src: &[u8],
    dst: &mut [u8],
    t: &mut Tables,
    limit: usize,
    lazy: bool,
) -> Option<usize> {
    let mut sink = LongSink {
        dst,
        pos: 0,
        flag_pos: 0,
        flag: 0,
        bit: 0,
    };
    if !tokenize_long_cfg(src, t, limit, lazy, |ev| sink.put(ev)) {
        return None;
    }
    sink.finish()
}

/// The v1 writer: a flag byte per group of up to eight tokens, then the tokens.
struct LongSink<'a> {
    dst: &'a mut [u8],
    pos: usize,
    flag_pos: usize,
    flag: u8,
    bit: u32,
}

impl LongSink<'_> {
    fn put(&mut self, ev: Ev) -> bool {
        if self.bit == 0 {
            if self.pos == self.dst.len() {
                return false;
            }
            self.flag_pos = self.pos;
            self.flag = 0;
            self.pos += 1;
        }
        match ev {
            Ev::Literal(b) => {
                if self.pos == self.dst.len() {
                    return false;
                }
                self.dst[self.pos] = b;
                self.pos += 1;
                self.flag |= 1 << self.bit;
            }
            Ev::Match { len, dist } => {
                let token = (((dist - 1) as u16) << 4)
                    | if len >= 18 { 15 } else { (len - MIN_MATCH) as u16 };
                if self.pos + 2 > self.dst.len() {
                    return false;
                }
                self.dst[self.pos] = (token >> 8) as u8;
                self.dst[self.pos + 1] = token as u8;
                self.pos += 2;
                if len >= 18 {
                    if self.pos == self.dst.len() {
                        return false;
                    }
                    self.dst[self.pos] = (len - 18) as u8;
                    self.pos += 1;
                }
            }
        }
        self.bit += 1;
        if self.bit == 8 {
            self.dst[self.flag_pos] = self.flag;
            self.bit = 0;
        }
        true
    }

    fn finish(self) -> Option<usize> {
        if self.bit != 0 {
            self.dst[self.flag_pos] = self.flag;
        }
        Some(self.pos)
    }
}

/// Decoder for `compress_long`.
pub fn decompress_long(src: &[u8], dst: &mut [u8]) -> Option<usize> {
    let mut ip = 0usize;
    let mut op = 0usize;
    while ip < src.len() {
        let flag = src[ip];
        ip += 1;
        let mut bit = 0;
        while bit < 8 && ip < src.len() {
            if flag & (1 << bit) != 0 {
                if op >= dst.len() {
                    return None;
                }
                dst[op] = src[ip];
                op += 1;
                ip += 1;
            } else {
                if ip + 1 >= src.len() {
                    return None;
                }
                let token = ((src[ip] as usize) << 8) | src[ip + 1] as usize;
                ip += 2;
                let field = token & 15;
                let len = if field == 15 {
                    if ip >= src.len() {
                        return None;
                    }
                    let extra = src[ip] as usize;
                    ip += 1;
                    18 + extra
                } else {
                    field + 3
                };
                let dist = (token >> 4) + 1;
                if dist > op || op + len > dst.len() {
                    return None;
                }
                for _ in 0..len {
                    dst[op] = dst[op - dist];
                    op += 1;
                }
            }
            bit += 1;
        }
    }
    Some(op)
}

/// Huffman header, worst case: original length, a flags byte, then 256 code
/// lengths. Nearly every length fits four bits, in which case the two arrays
/// pack to 128 bytes (`HUFF_HEADER_NIBBLE`) -- which on a 22 KB world is the
/// difference between three card blocks and two.
pub const HUFF_HEADER: usize = 4 + 1 + 256;
const HUFF_HEADER_NIBBLE: usize = 4 + 1 + 128;
/// Deepest code `huff_encode` will build; past this it declines and the caller
/// stores the payload verbatim.
pub const HUFF_MAX_BITS: usize = 32;

/// `dst` bytes `huff_encode` needs for `src`, worst case four bits a byte.
pub const fn bound_huff(src_len: usize) -> usize {
    src_len * 4 + HUFF_HEADER + 8
}

/// Canonical Huffman code lengths for `src` (0 = symbol absent), or `None` when
/// the tree would be deeper than `HUFF_MAX_BITS`.
pub fn huff_lengths(src: &[u8]) -> Option<[u8; 256]> {
    let mut freq = [0u32; 256];
    for &b in src {
        freq[b as usize] += 1;
    }
    let mut syms = [0u16; 256];
    let mut n = 0usize;
    for (s, &f) in freq.iter().enumerate() {
        if f != 0 {
            syms[n] = s as u16;
            n += 1;
        }
    }
    let mut lens = [0u8; 256];
    if n == 0 {
        return Some(lens);
    }
    if n == 1 {
        lens[syms[0] as usize] = 1;
        return Some(lens);
    }
    // Ascending by (frequency, symbol): deterministic and cheap for 256 items.
    for i in 1..n {
        let v = syms[i];
        let mut j = i;
        while j > 0 {
            let u = syms[j - 1];
            let fv = freq[v as usize];
            let fu = freq[u as usize];
            if fv > fu || (fv == fu && v > u) {
                break;
            }
            syms[j] = u;
            j -= 1;
        }
        syms[j] = v;
    }
    // Two-queue Huffman: leaves are sorted, internal nodes are created in
    // non-decreasing order, so the two fronts are the whole priority queue.
    let mut node_freq = [0u32; 512];
    let mut parent = [-1i16; 512];
    for k in 0..n {
        let s = syms[k] as usize;
        node_freq[s] = freq[s];
    }
    let mut leaf = 0usize;
    let mut internal = 256usize;
    let mut created = 256usize;
    let mut remaining = n;
    while remaining > 1 {
        let mut pick = [0usize; 2];
        for slot in pick.iter_mut() {
            let l = if leaf < n { Some(syms[leaf] as usize) } else { None };
            let q = if internal < created { Some(internal) } else { None };
            *slot = match (l, q) {
                (Some(a), Some(b)) => {
                    if node_freq[a] <= node_freq[b] {
                        leaf += 1;
                        a
                    } else {
                        internal += 1;
                        b
                    }
                }
                (Some(a), None) => {
                    leaf += 1;
                    a
                }
                (None, Some(b)) => {
                    internal += 1;
                    b
                }
                (None, None) => return None,
            };
        }
        node_freq[created] = node_freq[pick[0]] + node_freq[pick[1]];
        parent[pick[0]] = created as i16;
        parent[pick[1]] = created as i16;
        created += 1;
        remaining -= 1;
    }
    for k in 0..n {
        let s = syms[k] as usize;
        let mut d = 0usize;
        let mut cur = s;
        while parent[cur] >= 0 {
            cur = parent[cur] as usize;
            d += 1;
            if d > HUFF_MAX_BITS {
                return None;
            }
        }
        if d == 0 {
            return None;
        }
        lens[s] = d as u8;
    }
    Some(lens)
}

/// Canonical codes for `lens`, plus the deepest length present.
fn huff_codes(lens: &[u8; 256]) -> Option<([u32; 256], usize)> {
    let mut count = [0u32; HUFF_MAX_BITS + 1];
    for &l in lens.iter() {
        if l as usize > HUFF_MAX_BITS {
            return None;
        }
        if l != 0 {
            count[l as usize] += 1;
        }
    }
    let mut next = [0u32; HUFF_MAX_BITS + 1];
    let mut code = 0u32;
    for bits in 1..=HUFF_MAX_BITS {
        code = (code + count[bits - 1]) << 1;
        next[bits] = code;
    }
    let mut codes = [0u32; 256];
    let mut max = 0usize;
    for s in 0..256 {
        let l = lens[s] as usize;
        if l == 0 {
            continue;
        }
        codes[s] = next[l];
        next[l] += 1;
        if l > max {
            max = l;
        }
    }
    Some((codes, max))
}

/// Canonical Huffman over a byte stream: 4-byte length, 256 code lengths, then
/// bits (most significant code bit first, packed into bytes from the low bit).
pub fn huff_encode(src: &[u8], dst: &mut [u8]) -> Option<usize> {
    if dst.len() < HUFF_HEADER {
        return None;
    }
    let len = src.len();
    if len > u32::MAX as usize {
        return None;
    }
    let lens = huff_lengths(src)?;
    let (codes, max) = huff_codes(&lens)?;
    dst[..4].copy_from_slice(&(len as u32).to_le_bytes());
    let mut pos;
    if max <= 15 {
        dst[4] = 1;
        for k in 0..128 {
            dst[5 + k] = lens[2 * k] | (lens[2 * k + 1] << 4);
        }
        pos = HUFF_HEADER_NIBBLE;
    } else {
        dst[4] = 0;
        dst[5..HUFF_HEADER].copy_from_slice(&lens);
        pos = HUFF_HEADER;
    }
    let mut acc = 0u32;
    let mut nbits = 0u32;
    for &b in src {
        let l = lens[b as usize] as u32;
        if l == 0 {
            return None;
        }
        let c = codes[b as usize];
        let mut k = l;
        while k > 0 {
            k -= 1;
            acc |= ((c >> k) & 1) << nbits;
            nbits += 1;
            if nbits == 8 {
                if pos == dst.len() {
                    return None;
                }
                dst[pos] = acc as u8;
                pos += 1;
                acc = 0;
                nbits = 0;
            }
        }
    }
    if nbits != 0 {
        if pos == dst.len() {
            return None;
        }
        dst[pos] = acc as u8;
        pos += 1;
    }
    Some(pos)
}

/// Decoder for `huff_encode`.
pub fn huff_decode(src: &[u8], dst: &mut [u8]) -> Option<usize> {
    if src.len() < HUFF_HEADER_NIBBLE {
        return None;
    }
    let len = u32::from_le_bytes([src[0], src[1], src[2], src[3]]) as usize;
    let nibble = src[4] & 1 != 0;
    let mut lens = [0u8; 256];
    let start;
    if nibble {
        if src.len() < HUFF_HEADER_NIBBLE {
            return None;
        }
        for k in 0..128 {
            lens[2 * k] = src[5 + k] & 15;
            lens[2 * k + 1] = src[5 + k] >> 4;
        }
        start = HUFF_HEADER_NIBBLE;
    } else {
        if src.len() < HUFF_HEADER {
            return None;
        }
        lens.copy_from_slice(&src[5..HUFF_HEADER]);
        start = HUFF_HEADER;
    }
    let mut count = [0u32; HUFF_MAX_BITS + 1];
    for &l in lens.iter() {
        if l as usize > HUFF_MAX_BITS {
            return None;
        }
        if l != 0 {
            count[l as usize] += 1;
        }
    }
    let mut order = [0u16; 256];
    let mut total = 0usize;
    for bits in 1..=HUFF_MAX_BITS {
        for s in 0..256 {
            if lens[s] as usize == bits {
                order[total] = s as u16;
                total += 1;
            }
        }
    }
    if len == 0 {
        return Some(0);
    }
    if total == 0 {
        return None;
    }
    let mut ip = start;
    let mut bit = 0u32;
    let mut op = 0usize;
    while op < len {
        let mut code = 0u32;
        let mut first = 0u32;
        let mut index = 0usize;
        let mut found = None;
        for depth in 1..=HUFF_MAX_BITS {
            if ip >= src.len() {
                return None;
            }
            let b = (src[ip] >> (bit & 7)) & 1;
            bit += 1;
            if bit & 7 == 0 {
                ip += 1;
            }
            code = (code << 1) | b as u32;
            let c = count[depth];
            if code.wrapping_sub(first) < c {
                let pick = index + (code - first) as usize;
                if pick >= total {
                    return None;
                }
                found = Some(order[pick]);
                break;
            }
            index += c as usize;
            first = (first + c) << 1;
        }
        let s = found?;
        if op >= dst.len() {
            return None;
        }
        dst[op] = s as u8;
        op += 1;
    }
    Some(op)
}
