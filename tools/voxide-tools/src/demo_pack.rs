//! v3 demo body packaging for the host tools.
//!
//! A v3 demo file stores its body (event stream, sim-tick RLE, jukebox table
//! and world snapshot) as one `fastlz_v2` stream when that is smaller than
//! storing it plainly. The header keeps describing the *logical* body, so the
//! card block count and every consumer change only in one place: the stored
//! length and the codec byte at offset 43.
//!
//! This is the host twin of `demo_run::pack_demo_body` /
//! `demo_run::unpack_demo_body`; both walk the same `game/src` codec, so a demo
//! built here is byte-identical to one the console would record. Every encoded
//! stream is decoded back and compared before it is trusted.

use crate::demo::{self, CODEC_NONE, CODEC_V2, HEADER_LEN};

#[allow(missing_docs, dead_code)]
#[path = "../../../game/src/fastlz.rs"]
pub mod fastlz;
#[allow(missing_docs, dead_code)]
#[path = "../../../game/src/fastlz_v2.rs"]
pub mod fastlz_v2;

/// Parse `file`, decompressing a v3 body into a fresh `Vec`.
///
/// Returns the header, the logical body and the codec the file used, or `None`
/// if the container, the codec or the streams do not check out.
pub fn read(file: &[u8]) -> Option<(demo::Header, Vec<u8>, u8)> {
    let h = demo::parse_stored(file)?;
    let codec = demo::body_codec(file);
    let body = match codec {
        CODEC_NONE => {
            let body = file.get(HEADER_LEN..)?.to_vec();
            body
        }
        CODEC_V2 => {
            let want = demo::body_len(&h)?;
            let mut out = vec![0u8; want];
            let got = psx_mc::v2::decompress(file.get(HEADER_LEN..)?, &mut out)?;
            if got != want {
                return None;
            }
            out
        }
        _ => return None,
    };
    if !demo::validate_body(&h, &body) {
        return None;
    }
    Some((h, body, codec))
}

/// Compress a sealed v2-style file (verbatim body) into a v3 file, in place.
///
/// Returns the stored length. When the body does not shrink, or the stream does
/// not decode back byte-identical, the file is left exactly as it was and the
/// original length is returned, so no demo is ever lost to the codec.
pub fn pack(file: &mut Vec<u8>) -> usize {
    let original = file.len();
    let Some(body_len) = original.checked_sub(HEADER_LEN) else {
        return original;
    };
    if body_len == 0 || demo::parse_file(file).is_none() {
        return original;
    }
    let mut t = fastlz::Tables::new();
    let mut packed = vec![0u8; fastlz_v2::v2_bound(body_len)];
    let Some(n) = fastlz_v2::compress_v2_stream(&file[HEADER_LEN..], &mut packed, &mut t) else {
        return original;
    };
    if n >= body_len {
        return original;
    }
    // Prove it before trusting it.
    let mut back = vec![0u8; body_len];
    let got = psx_mc::v2::decompress(&packed[..n], &mut back);
    if got != Some(body_len) || back != file[HEADER_LEN..] {
        return original;
    }
    packed.truncate(n);
    let mut out = Vec::with_capacity(HEADER_LEN + n);
    out.extend_from_slice(&file[..HEADER_LEN]);
    // A v2 file is re-stamped to v3: the codec byte only means something in a
    // v3 header.
    out[4..6].copy_from_slice(&demo::VERSION.to_le_bytes());
    out[43] = CODEC_V2;
    out.extend_from_slice(&packed);
    let stored = out.len();
    if !demo::seal(&mut out, stored) {
        return original;
    }
    *file = out;
    stored
}

/// Expand a v3 file back to a verbatim one (used by the tools' diagnostics).
///
/// Returns the logical length, or the stored length when the file was already
/// verbatim.
pub fn unpack(file: &mut Vec<u8>) -> usize {
    let (_, body, codec) = match read(file) {
        Some(v) => v,
        None => return file.len(),
    };
    if codec == CODEC_NONE {
        return file.len();
    }
    let mut out = Vec::with_capacity(HEADER_LEN + body.len());
    out.extend_from_slice(&file[..HEADER_LEN]);
    out[4..6].copy_from_slice(&demo::VERSION.to_le_bytes());
    out[43] = CODEC_NONE;
    out.extend_from_slice(&body);
    let logical = out.len();
    if demo::seal(&mut out, logical) {
        *file = out;
    }
    file.len()
}
