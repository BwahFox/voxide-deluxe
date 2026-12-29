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
//! `tools/voxide-tools/examples/codec_lab.rs` before its size is quoted. This
//! module is the encoder; the decoder ships in the card crate
//! (`psx_mc::v2`), so the reader a save loads through is the same one the
//! demos decode with.

use super::fastlz::{compress_long_cfg, tokenize_long_cfg, Ev, Tables, SEARCH_LIMIT};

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

/// Encode `src` in the v2 format, walking the tokenizer twice instead of
/// buffering its output. The two passes see the same tokens (the finder is
/// deterministic and resets itself on entry), so this produces a byte-identical
/// stream to [`compress_v2`] with no token scratch -- which is what the console
/// needs, where 32 KiB of scratch is a sixth of the free RAM.
pub fn compress_v2_stream(src: &[u8], dst: &mut [u8], t: &mut Tables) -> Option<usize> {
    compress_v2_stream_cfg(src, dst, t, SEARCH_LIMIT, true)
}

/// [`compress_v2_stream`] with the search depth and lazy matching as knobs.
pub fn compress_v2_stream_cfg(
    src: &[u8],
    dst: &mut [u8],
    t: &mut Tables,
    limit: usize,
    lazy: bool,
) -> Option<usize> {
    // Pass one: frequencies, straight off the tokenizer.
    let mut freq = [0u32; V2_SYMS];
    let mut dfreq = [0u32; V2_DIST];
    if !tokenize_long_cfg(src, t, limit, lazy, |ev| {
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
    let (lens, codes, dlens, dcodes, data_at) = v2_build(src, dst, &freq, &dfreq)?;

    // Pass two: the same walk, emitting bits.
    let mut w = BitW {
        d: dst,
        pos: data_at,
        acc: 0,
        n: 0,
    };
    let mut ok = true;
    if !tokenize_long_cfg(src, t, limit, lazy, |ev| {
        ok = match ev {
            Ev::Literal(b) => w.put(codes[b as usize], lens[b as usize] as u32),
            Ev::Match { len, dist } => v2_put_match(&mut w, &lens, &codes, &dlens, &dcodes, len, dist),
        };
        ok
    }) {
        return None;
    }
    if !ok || !w.flush() {
        return None;
    }
    Some(w.pos)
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

    let (lens, codes, dlens, dcodes, data_at) = v2_build(src, dst, &freq, &dfreq)?;

    // Pass two: emit.
    let mut w = BitW {
        d: dst,
        pos: data_at,
        acc: 0,
        n: 0,
    };
    let mut ok = true;
    v2_scan(tokens, |ev| {
        ok = match ev {
            Ev::Literal(b) => w.put(codes[b as usize], lens[b as usize] as u32),
            Ev::Match { len, dist } => v2_put_match(&mut w, &lens, &codes, &dlens, &dcodes, len, dist),
        };
        ok
    });
    if !ok || !w.flush() {
        return None;
    }
    Some(w.pos)
}

/// Build both canonical trees from the frequency tables and write the stream
/// header. Returns the code lengths and codes plus the offset the bitstream
/// starts at.
#[allow(clippy::type_complexity)]
fn v2_build(
    src: &[u8],
    dst: &mut [u8],
    freq: &[u32; V2_SYMS],
    dfreq: &[u32; V2_DIST],
) -> Option<([u8; V2_SYMS], [u32; V2_SYMS], [u8; V2_DIST], [u32; V2_DIST], usize)> {
    let mut lens = [0u8; V2_SYMS];
    let mut codes = [0u32; V2_SYMS];
    let mut dlens = [0u8; V2_DIST];
    let mut dcodes = [0u32; V2_DIST];
    if !v2_lengths(freq, V2_SYMS, &mut lens)
        || !v2_codes(&lens, V2_SYMS, &mut codes)
        || !v2_lengths(dfreq, V2_DIST, &mut dlens)
        || !v2_codes(&dlens, V2_DIST, &mut dcodes)
    {
        return None;
    }
    let lit_at = 4 + 1;
    let dist_at = lit_at + (V2_SYMS + 1) / 2;
    let data_at = dist_at + (V2_DIST + 1) / 2;
    if dst.len() < data_at {
        return None;
    }
    dst[..4].copy_from_slice(&(src.len() as u32).to_le_bytes());
    dst[4] = 2;
    if !pack_nibbles(&lens, V2_SYMS, &mut dst[lit_at..])
        || !pack_nibbles(&dlens, V2_DIST, &mut dst[dist_at..])
    {
        return None;
    }
    Some((lens, codes, dlens, dcodes, data_at))
}

/// Emit one match: its length symbol (plus the class' extra bits), then the
/// distance bucket and its low bits.
#[inline]
fn v2_put_match(
    w: &mut BitW<'_>,
    lens: &[u8; V2_SYMS],
    codes: &[u32; V2_SYMS],
    dlens: &[u8; V2_DIST],
    dcodes: &[u32; V2_DIST],
    len: usize,
    dist: usize,
) -> bool {
    let sym = v2_len_sym(len);
    let mut ok = w.put(codes[sym], lens[sym] as u32);
    let extra = v2_len_bits(sym);
    if ok && extra != 0 {
        ok = w.put((len - LEN_CLASS_BASE[sym - 256 - 16] as usize) as u32, extra);
    }
    if ok {
        let k = v2_slot(dist);
        ok = w.put(dcodes[k], dlens[k] as u32)
            && w.put((dist - DIST_BASE[k] as usize) as u32, DIST_BITS[k]);
    }
    ok
}

/// Does the v2 stream `packed` decode to exactly `want`? The decoder of
/// `psx_mc::v2`, comparing with the bytes already known instead of writing
/// them out, so the proof needs no room for a second copy. Everything before
/// the byte being checked has matched, so `want` is also its match window.
#[inline(never)]
pub fn v2_decodes_to(packed: &[u8], want: &[u8]) -> bool {
    v2_len(packed) == Some(want.len())
        && v2_walk(packed, want.len(), |at, d, byte| {
            want[at] == if d == 0 { byte } else { want[at - d] }
        })
        .is_some()
}

/// Decode the first `out.len()` bytes of the v2 stream `packed`, which may be cut
/// off anywhere after them. False if it is damaged or shorter.
#[inline(never)]
pub fn v2_prefix(packed: &[u8], out: &mut [u8]) -> bool {
    let len = out.len();
    v2_len(packed).is_some_and(|n| n >= len)
        && v2_walk(packed, len, |at, d, byte| {
            out[at] = if d == 0 { byte } else { out[at - d] };
            true
        })
        .is_some()
}

/// The decoded length a v2 stream declares.
fn v2_len(packed: &[u8]) -> Option<usize> {
    let h = packed.get(..V2_HEADER)?;
    (h[4] == 2).then(|| u32::from_le_bytes([h[0], h[1], h[2], h[3]]) as usize)
}

/// Decode `len` bytes of a v2 stream, handing each to `put` as its place and either
/// the byte (distance 0) or how far back it is copied from. `None` if the stream
/// is damaged or ends early, or `put` says no.
fn v2_walk(
    packed: &[u8],
    len: usize,
    mut put: impl FnMut(usize, usize, u8) -> bool,
) -> Option<()> {
    let hdr = packed.get(..V2_HEADER)?;
    let whole = v2_len(packed)?;
    let dist_at = 5 + (V2_SYMS + 1) / 2;
    let lit = Canon::<V2_SYMS>::new(&hdr[5..dist_at])?;
    let dist = Canon::<V2_DIST>::new(&hdr[dist_at..])?;
    let mut r = BitReader { src: packed, bit: V2_HEADER * 8 };
    let mut at = 0usize;
    while at < len {
        let sym = lit.symbol(&mut r)?;
        if sym < V2_LIT {
            if !put(at, 0, sym as u8) {
                return None;
            }
            at += 1;
            continue;
        }
        let run = if sym < 272 {
            sym - V2_LIT + 3
        } else {
            let k = sym - 272;
            *LEN_CLASS_BASE.get(k)? as usize + r.bits(LEN_CLASS_BITS[k])? as usize
        };
        let k = dist.symbol(&mut r)?;
        let d = *DIST_BASE.get(k)? as usize + r.bits(DIST_BITS[k])? as usize;
        if d > at || run > whole - at {
            return None;
        }
        let end = (at + run).min(len);
        while at < end {
            if !put(at, d, 0) {
                return None;
            }
            at += 1;
        }
    }
    Some(())
}

struct BitReader<'a> {
    src: &'a [u8],
    bit: usize,
}

impl BitReader<'_> {
    fn bits(&mut self, n: u32) -> Option<u32> {
        let mut v = 0;
        for _ in 0..n {
            let b = *self.src.get(self.bit / 8)? >> (self.bit % 8) & 1;
            self.bit += 1;
            v = v << 1 | b as u32;
        }
        Some(v)
    }
}

/// Canonical Huffman decoding: codes of each length, symbols in code order.
struct Canon<const N: usize> {
    count: [u16; V2_MAX_BITS + 1],
    order: [u16; N],
    total: usize,
}

impl<const N: usize> Canon<N> {
    fn new(nibbles: &[u8]) -> Option<Self> {
        let mut c = Canon { count: [0; V2_MAX_BITS + 1], order: [0; N], total: 0 };
        for bits in 1..=V2_MAX_BITS {
            for s in 0..N {
                let byte = *nibbles.get(s / 2)?;
                let l = if s % 2 == 0 { byte & 15 } else { byte >> 4 };
                if l as usize == bits {
                    *c.order.get_mut(c.total)? = s as u16;
                    c.total += 1;
                    c.count[bits] += 1;
                }
            }
        }
        Some(c)
    }

    fn symbol(&self, r: &mut BitReader) -> Option<usize> {
        let (mut code, mut first, mut index) = (0u32, 0u32, 0usize);
        for bits in 1..=V2_MAX_BITS {
            code = code << 1 | r.bits(1)?;
            let n = self.count[bits] as u32;
            if code.wrapping_sub(first) < n {
                let pick = index + (code - first) as usize;
                return (pick < self.total).then(|| self.order[pick] as usize);
            }
            index += n as usize;
            first = (first + n) << 1;
        }
        None
    }
}
