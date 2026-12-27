//! What a demo file actually carries: its body codec and the VOXS version of
//! its starting snapshot.
//!
//! The snapshot inside a demo is only ever read, never converted, so which
//! versions the game must still understand is a question about the *disc's*
//! demo files, not about card worlds. This prints the answer per file.
//!
//! Usage: `demo-inspect <demo.vxd>...`

use voxide_tools::demo::{self, CODEC_NONE, HEADER_LEN};

fn main() {
    let mut failed = false;
    for path in std::env::args().skip(1) {
        let buf = match std::fs::read(&path) {
            Ok(b) => b,
            Err(e) => {
                println!("{path}: {e}");
                failed = true;
                continue;
            }
        };
        let Some(h) = demo::parse_header(&buf) else {
            println!("{path}: not a demo header");
            failed = true;
            continue;
        };
        let Some(body_len) = demo::body_len(&h) else {
            println!("{path}: bad body length");
            failed = true;
            continue;
        };
        let codec = demo::body_codec(&buf);
        let stored = &buf[HEADER_LEN..];
        let mut body = vec![0u8; body_len];
        let got = if codec == CODEC_NONE {
            let n = stored.len().min(body_len);
            body[..n].copy_from_slice(&stored[..n]);
            body_len
        } else {
            match psx_mc::v2::decompress(stored, &mut body) {
                Some(n) => n,
                None => {
                    println!("{path}: codec {codec}, decompress failed");
                    failed = true;
                    continue;
                }
            }
        };
        match body[..got].windows(4).position(|w| w == b"VOXS") {
            Some(at) => println!(
                "{path}: codec {codec}, body {got} B, snapshot VOXS v{} at {at}",
                u16::from_le_bytes([body[at + 4], body[at + 5]])
            ),
            None => println!("{path}: codec {codec}, body {got} B, no VOXS snapshot"),
        }
    }
    if failed {
        std::process::exit(1);
    }
}
