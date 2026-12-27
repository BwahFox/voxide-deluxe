//! The v2 format: long matches, lazy search, and split entropy coding.
//!
//! v1 (the SDK format) is one flag byte per eight symbols, one two-byte token
//! per match, and raw bytes for everything else. Measured on the shipped worlds
//! (`docs/MEGA-EDITS.md`), that leaves most of the card block unused:
//!
//! * a match is capped at 18 bytes, so a 273-byte run costs fifteen tokens;
//! * literals and token bytes share one raw 8-bit space, though a literal is
//!   worth 6.05 bits on the Sprawl and a distance 9.39;
//! * a match is taken greedily even when the next position would do better.
//!
//! v2 fixes all three and keeps the same 4 KB window:
//!
//! * lengths 3..=18 are direct symbols, and symbol 272 escapes to 8 extra bits
//!   for 19..=274;
//! * literal bytes and length symbols share one canonical Huffman tree (273
//!   symbols), which also removes the flag byte entirely;
//! * distances are coded as one of twelve geometric buckets plus raw low bits
//!   -- a header of six bytes buys within 3% of the distance entropy;
//! * the encoder looks two symbols ahead (one-step lazy matching).
//!
//! Everything here is proven by round trip on the real payloads in
//! `tools/voxide-tools/examples/codec_lab.rs` before its size is quoted.

use super::fastlz::{compress_long_cfg, Tables, SEARCH_LIMIT};

/// Literal bytes: symbols 0..=255.
pub const V2_LIT: usize = 256;
/// Length symbols: 256..=271 are lengths 3..=18, then seven graded classes
/// covering 19..=274. Classes matter because a long match is common on a built
/// world (1,461 of them on the Sprawl) and a flat 8-bit escape cost 1.4 KB.
pub const V2_LEN_SYMS: usize = 23;
pub const V2_SYMS: usize = V2_LIT + V2_LEN_SYMS;
/// Distance buckets.
pub const V2_DIST: usize = 12;
/// Longest match the length escape can spell.
pub const V2_MAX_LEN: usize = 274;

/// 4-byte original length, a flags byte, 140 B of literal/length code lengths
/// and 6 B of distance code lengths.
pub const V2_HEADER: usize = 4 + 1 + (V2_SYMS + 1) / 2 + (V2_DIST + 1) / 2;

/// `dst` bytes `compress_v2` needs for `src`: a code is at most 15 bits and a
/// symbol covers at least one byte, so two bytes a byte is ample.
pub const fn v2_bound(src_len: usize) -> usize {
    V2_HEADER + src_len * 2 + 64
}

/// First length of each graded class, for symbols 256+16 onwards.
const LEN_CLASS_BASE: [u16; 7] = [19, 23, 27, 35, 51, 83, 147];
/// Extra bits for each graded class.
const LEN_CLASS_BITS: [u32; 7] = [2, 2, 3, 4, 5, 6, 7];

const DIST_BASE: [u16; V2_DIST] = [1, 2, 3, 5, 9, 17, 33, 65, 129, 257, 513, 1025];
const DIST_BITS: [u32; V2_DIST] = [0, 0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 12];

/// Deepest code length the format allows; the header packs lengths as nibbles.
const V2_MAX_BITS: usize = 15;

/// Symbol for a match length: 256 + (len - 3) for 3..=18, otherwise a graded
/// class symbol.
#[inline]
fn v2_len_sym(len: usize) -> usize {
    if len <= 18 {
        return 256 + (len - 3);
    }
    let mut k = LEN_CLASS_BASE.len() - 1;
    while LEN_CLASS_BASE[k] as usize > len {
        k -= 1;
    }
    256 + 16 + k
}

/// Extra-bit count for a length symbol.
#[inline]
fn v2_len_bits(sym: usize) -> u32 {
    if sym < 256 + 16 {
        0
    } else {
        LEN_CLASS_BITS[sym - 256 - 16]
    }
}

/// Distance bucket for `d` in 1..=4096.
#[inline]
fn v2_slot(d: usize) -> usize {
    let mut k = V2_DIST - 1;
    while DIST_BASE[k] as usize > d {
        k -= 1;
    }
    k
}

/// One symbol of the token stream v2 entropy-codes.
enum Ev {
    Literal(u8),
    Match { len: usize, dist: usize },
}

/// Walk the v1 long-match stream and hand every symbol to `f`. Returns false if
/// the stream is malformed (only possible for a bug or a corrupt buffer).
fn v2_scan<F: FnMut(Ev) -> bool>(tmp: &[u8], mut f: F) -> bool {
    let mut ip = 0usize;
    while ip < tmp.len() {
        let flag = tmp[ip];
        ip += 1;
        let mut bit = 0;
        while bit < 8 && ip < tmp.len() {
            if flag & (1 << bit) != 0 {
                if !f(Ev::Literal(tmp[ip])) {
                    return false;
                }
                ip += 1;
            } else {
                if ip + 1 >= tmp.len() {
                    return false;
                }
                let token = ((tmp[ip] as usize) << 8) | tmp[ip + 1] as usize;
                ip += 2;
                let field = token & 15;
                let len = if field == 15 {
                    if ip >= tmp.len() {
                        return false;
                    }
                    let n = 18 + tmp[ip] as usize;
                    ip += 1;
                    n
                } else {
                    field + 3
                };
                if !f(Ev::Match {
                    len,
                    dist: (token >> 4) + 1,
                }) {
                    return false;
                }
            }
            bit += 1;
        }
    }
    true
}

/// Canonical Huffman code lengths for `freq[0..n]`, limited to 15 bits.
///
/// Two steps, both from zlib's `gen_bitlen`: build the unrestricted tree, then
/// repair an over-long tail by moving codes up a level (which shortens the
/// Kraft sum without changing how many codes there are), and finally hand the
/// resulting multiset of lengths out with the shortest code on the most
/// frequent symbol.
fn v2_lengths(freq: &[u32], n: usize, lens: &mut [u8]) -> bool {
    for l in lens[..n].iter_mut() {
        *l = 0;
    }
    let mut sym = [0u16; V2_SYMS];
    let mut m = 0usize;
    for (s, &f) in freq[..n].iter().enumerate() {
        if f != 0 {
            if m == V2_SYMS {
                return false;
            }
            sym[m] = s as u16;
            m += 1;
        }
    }
    if m == 0 {
        return true;
    }
    if m == 1 {
        lens[sym[0] as usize] = 1;
        return true;
    }

    // Merge the two lightest nodes until one remains. n is 273 at most, so the
    // quadratic scan is a few hundred thousand comparisons, run once a save.
    let mut weight = [0u32; 2 * V2_SYMS];
    let mut parent = [-1i16; 2 * V2_SYMS];
    let mut alive = [false; 2 * V2_SYMS];
    for k in 0..m {
        let s = sym[k] as usize;
        weight[s] = freq[s];
        alive[s] = true;
    }
    let mut created = V2_SYMS;
    let mut remaining = m;
    while remaining > 1 {
        let mut pick = [0usize; 2];
        for slot in pick.iter_mut() {
            let mut best = usize::MAX;
            for node in 0..created {
                if !alive[node] {
                    continue;
                }
                match best {
                    usize::MAX => best = node,
                    b if weight[node] < weight[b]
                        || (weight[node] == weight[b] && node < b) =>
                    {
                        best = node
                    }
                    _ => {}
                }
            }
            if best == usize::MAX {
                return false;
            }
            *slot = best;
            alive[best] = false;
        }
        weight[created] = weight[pick[0]] + weight[pick[1]];
        parent[pick[0]] = created as i16;
        parent[pick[1]] = created as i16;
        alive[created] = true;
        created += 1;
        remaining -= 1;
    }

    // Unrestricted depths.
    let mut depth = [0u8; V2_SYMS];
    let mut count = [0u16; 64];
    for k in 0..m {
        let s = sym[k] as usize;
        let mut d = 0usize;
        let mut cur = s;
        while parent[cur] >= 0 {
            cur = parent[cur] as usize;
            d += 1;
            if d >= 63 {
                return false;
            }
        }
        if d == 0 {
            return false;
        }
        depth[s] = d as u8;
        count[d] += 1;
    }

    // Clamp the tail, then repair the Kraft sum.
    let mut overflow = 0i32;
    for bits in V2_MAX_BITS + 1..64 {
        overflow += count[bits] as i32;
        count[bits] = 0;
    }
    count[V2_MAX_BITS] += overflow as u16;
    while overflow > 0 {
        let mut bits = V2_MAX_BITS - 1;
        while bits > 0 && count[bits] == 0 {
            bits -= 1;
        }
        if bits == 0 {
            return false;
        }
        count[bits] -= 1;
        count[bits + 1] += 2;
        count[V2_MAX_BITS] -= 1;
        overflow -= 2;
    }

    // Shortest code to the most frequent symbol.
    for i in 1..m {
        let v = sym[i];
        let mut j = i;
        while j > 0 {
            let u = sym[j - 1];
            let fu = freq[u as usize];
            let fv = freq[v as usize];
            if fv < fu || (fv == fu && v > u) {
                break;
            }
            sym[j] = u;
            j -= 1;
        }
        sym[j] = v;
    }
    let mut at = 0usize;
    for bits in 1..=V2_MAX_BITS {
        for _ in 0..count[bits] {
            if at >= m {
                return false;
            }
            lens[sym[at] as usize] = bits as u8;
            at += 1;
        }
    }
    at == m
}

/// Canonical codes for `lens[0..n]`.
fn v2_codes(lens: &[u8], n: usize, codes: &mut [u32]) -> bool {
    let mut count = [0u32; V2_MAX_BITS + 1];
    for &l in lens[..n].iter() {
        if l != 0 {
            if l as usize > V2_MAX_BITS {
                return false;
            }
            count[l as usize] += 1;
        }
    }
    let mut next = [0u32; V2_MAX_BITS + 1];
    let mut code = 0u32;
    for bits in 1..=V2_MAX_BITS {
        code = (code + count[bits - 1]) << 1;
        next[bits] = code;
    }
    for s in 0..n {
        let l = lens[s] as usize;
        if l == 0 {
            codes[s] = 0;
            continue;
        }
        codes[s] = next[l];
        next[l] += 1;
    }
    true
}

/// Most-significant-bit-first bit writer, packed low bit first within a byte
/// (the same bit order the single-tree `huff_encode` uses).
struct BitW<'a> {
    d: &'a mut [u8],
    pos: usize,
    acc: u32,
    n: u32,
}

impl<'a> BitW<'a> {
    fn put(&mut self, v: u32, n: u32) -> bool {
        let mut k = n;
        while k > 0 {
            k -= 1;
            self.acc |= ((v >> k) & 1) << self.n;
            self.n += 1;
            if self.n == 8 {
                if self.pos == self.d.len() {
                    return false;
                }
                self.d[self.pos] = self.acc as u8;
                self.pos += 1;
                self.acc = 0;
                self.n = 0;
            }
        }
        true
    }

    fn flush(&mut self) -> bool {
        if self.n != 0 {
            if self.pos == self.d.len() {
                return false;
            }
            self.d[self.pos] = self.acc as u8;
            self.pos += 1;
            self.acc = 0;
            self.n = 0;
        }
        true
    }
}

/// Symmetric reader.
struct BitR<'a> {
    d: &'a [u8],
    pos: usize,
    bit: u32,
}

impl<'a> BitR<'a> {
    fn bit(&mut self) -> Option<u32> {
        if self.pos >= self.d.len() {
            return None;
        }
        let b = (self.d[self.pos] >> self.bit) & 1;
        self.bit += 1;
        if self.bit == 8 {
            self.bit = 0;
            self.pos += 1;
        }
        Some(b as u32)
    }

    fn bits(&mut self, n: u32) -> Option<u32> {
        let mut v = 0u32;
        for _ in 0..n {
            v = (v << 1) | self.bit()?;
        }
        Some(v)
    }
}

/// Pack `lens[0..n]` two to a byte.
fn pack_nibbles(lens: &[u8], n: usize, out: &mut [u8]) -> bool {
    let bytes = (n + 1) / 2;
    if out.len() < bytes {
        return false;
    }
    for k in 0..bytes {
        let lo = lens.get(2 * k).copied().unwrap_or(0);
        let hi = lens.get(2 * k + 1).copied().unwrap_or(0);
        if lo > 15 || hi > 15 {
            return false;
        }
        out[k] = lo | (hi << 4);
    }
    true
}

fn unpack_nibbles(src: &[u8], n: usize, out: &mut [u8]) {
    for k in 0..n {
        let byte = src[k / 2];
        out[k] = if k % 2 == 0 { byte & 15 } else { byte >> 4 };
    }
}

/// Encode `src` in the v2 format. Uses `t` for the match finder and `scratch`
/// for the intermediate v1 token stream (`bound(src.len())` bytes).
pub fn compress_v2(
    src: &[u8],
    dst: &mut [u8],
    t: &mut Tables,
    scratch: &mut [u8],
) -> Option<usize> {
    compress_v2_cfg(src, dst, t, scratch, SEARCH_LIMIT)
}

/// `compress_v2` with the hash-chain depth as a parameter: a deeper search finds
/// longer matches and shrinks the token stream, at encoder time the save path
/// has to budget for.
pub fn compress_v2_cfg(
    src: &[u8],
    dst: &mut [u8],
    t: &mut Tables,
    scratch: &mut [u8],
    limit: usize,
) -> Option<usize> {
    if dst.len() < V2_HEADER {
        return None;
    }
    // Tokenise with long matches and one-step lazy search.
    let n = compress_long_cfg(src, &mut scratch[..], t, limit, true)?;
    let tokens = &scratch[..n];

    // Pass one: frequencies.
    let mut freq = [0u32; V2_SYMS];
    let mut dfreq = [0u32; V2_DIST];
    if !v2_scan(tokens, |ev| {
        match ev {
            Ev::Literal(b) => freq[b as usize] += 1,
            Ev::Match { len, dist } => {
                freq[v2_len_sym(len)] += 1;
                dfreq[v2_slot(dist)] += 1;
            }
        }
        true
    }) {
        return None;
    }

    let mut lens = [0u8; V2_SYMS];
    let mut codes = [0u32; V2_SYMS];
    let mut dlens = [0u8; V2_DIST];
    let mut dcodes = [0u32; V2_DIST];
    if !v2_lengths(&freq, V2_SYMS, &mut lens)
        || !v2_codes(&lens, V2_SYMS, &mut codes)
        || !v2_lengths(&dfreq, V2_DIST, &mut dlens)
        || !v2_codes(&dlens, V2_DIST, &mut dcodes)
    {
        return None;
    }

    // Header.
    let lit_at = 4 + 1;
    let dist_at = lit_at + (V2_SYMS + 1) / 2;
    if dst.len() < dist_at + (V2_DIST + 1) / 2 {
        return None;
    }
    dst[..4].copy_from_slice(&(src.len() as u32).to_le_bytes());
    dst[4] = 2;
    if !pack_nibbles(&lens, V2_SYMS, &mut dst[lit_at..])
        || !pack_nibbles(&dlens, V2_DIST, &mut dst[dist_at..])
    {
        return None;
    }

    // Pass two: emit.
    let mut w = BitW {
        d: dst,
        pos: dist_at + (V2_DIST + 1) / 2,
        acc: 0,
        n: 0,
    };
    let mut ok = true;
    v2_scan(tokens, |ev| {
        match ev {
            Ev::Literal(b) => {
                ok = w.put(codes[b as usize], lens[b as usize] as u32);
            }
            Ev::Match { len, dist } => {
                let sym = v2_len_sym(len);
                ok = w.put(codes[sym], lens[sym] as u32);
                let extra = v2_len_bits(sym);
                if ok && extra != 0 {
                    ok = w.put((len - LEN_CLASS_BASE[sym - 256 - 16] as usize) as u32, extra);
                }
                if ok {
                    let k = v2_slot(dist);
                    ok = w.put(dcodes[k], dlens[k] as u32)
                        && w.put((dist - DIST_BASE[k] as usize) as u32, DIST_BITS[k]);
                }
            }
        }
        ok
    });
    if !ok || !w.flush() {
        return None;
    }
    Some(w.pos)
}

/// A canonical Huffman decoder built from code lengths.
struct Huff {
    count: [u32; V2_MAX_BITS + 1],
    /// Symbols ordered by (length, symbol): the canonical ordering.
    order: [u16; V2_SYMS],
    total: usize,
}

impl Huff {
    fn build(lens: &[u8], n: usize) -> Option<Huff> {
        let mut h = Huff {
            count: [0; V2_MAX_BITS + 1],
            order: [0; V2_SYMS],
            total: 0,
        };
        for &l in lens[..n].iter() {
            if l != 0 {
                if l as usize > V2_MAX_BITS {
                    return None;
                }
                h.count[l as usize] += 1;
            }
        }
        for bits in 1..=V2_MAX_BITS {
            for s in 0..n {
                if lens[s] as usize == bits {
                    if h.total == V2_SYMS {
                        return None;
                    }
                    h.order[h.total] = s as u16;
                    h.total += 1;
                }
            }
        }
        Some(h)
    }

    fn symbol(&self, r: &mut BitR<'_>) -> Option<u16> {
        let mut code = 0u32;
        let mut first = 0u32;
        let mut index = 0usize;
        for depth in 1..=V2_MAX_BITS {
            code = (code << 1) | r.bit()?;
            let c = self.count[depth];
            if code.wrapping_sub(first) < c {
                let pick = index + (code - first) as usize;
                if pick >= self.total {
                    return None;
                }
                return Some(self.order[pick]);
            }
            index += c as usize;
            first = (first + c) << 1;
        }
        None
    }
}

/// Decode a v2 stream into `dst`; returns the number of bytes written.
pub fn decompress_v2(src: &[u8], dst: &mut [u8]) -> Option<usize> {
    if src.len() < V2_HEADER {
        return None;
    }
    let want = u32::from_le_bytes([src[0], src[1], src[2], src[3]]) as usize;
    if src[4] != 2 || want > dst.len() {
        return None;
    }
    let lit_at = 5;
    let dist_at = lit_at + (V2_SYMS + 1) / 2;
    if src.len() < dist_at + (V2_DIST + 1) / 2 {
        return None;
    }
    let mut lens = [0u8; V2_SYMS];
    let mut dlens = [0u8; V2_DIST];
    unpack_nibbles(&src[lit_at..], V2_SYMS, &mut lens);
    unpack_nibbles(&src[dist_at..], V2_DIST, &mut dlens);
    let lit = Huff::build(&lens, V2_SYMS)?;
    let dist = Huff::build(&dlens, V2_DIST)?;

    let mut r = BitR {
        d: src,
        pos: dist_at + (V2_DIST + 1) / 2,
        bit: 0,
    };
    let mut op = 0usize;
    while op < want {
        let sym = lit.symbol(&mut r)? as usize;
        if sym < V2_LIT {
            dst[op] = sym as u8;
            op += 1;
            continue;
        }
        let len = if sym < 256 + 16 {
            sym - 256 + 3
        } else {
            let k = sym - 256 - 16;
            if k >= LEN_CLASS_BASE.len() {
                return None;
            }
            LEN_CLASS_BASE[k] as usize + r.bits(LEN_CLASS_BITS[k])? as usize
        };
        let k = dist.symbol(&mut r)? as usize;
        if k >= V2_DIST {
            return None;
        }
        let d = DIST_BASE[k] as usize + r.bits(DIST_BITS[k])? as usize;
        if d == 0 || d > op || op + len > want {
            return None;
        }
        for _ in 0..len {
            dst[op] = dst[op - d];
            op += 1;
        }
    }
    Some(op)
}
