//! What a demo file actually carries: its body codec and the VOXS version of
//! its starting snapshot.
//!
//! The snapshot inside a demo is only ever read, never converted, so which
//! versions the game must still understand is a question about the *disc's*
//! demo files, not about card worlds. This prints the answer per file.
//!
//! And how long the frames were when it was recorded, in ticks of 1/60 s: a
//! recorded frame is played as one, so a hitch in the recording is one in the demo.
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
        // The sim-tick stream: runs of (ticks, frames - 1 as LEB128).
        let sim = &body[h.input_len as usize..][..h.sim_len as usize];
        let (mut i, mut frames, mut held) = (0, [0u32; 6], 0u32);
        while i < sim.len() {
            let (ticks, mut n, mut shift) = (sim[i] as u32, 0u32, 0);
            i += 1;
            while i < sim.len() {
                n |= (sim[i] as u32 & 0x7f) << shift;
                shift += 7;
                i += 1;
                if sim[i - 1] & 0x80 == 0 {
                    break;
                }
            }
            frames[ticks.min(5) as usize] += n + 1;
            if ticks >= 5 {
                held += ticks * (n + 1);
            }
        }
        println!(
            "  {:.0} s; frames of 0..4 ticks {:?}, of 5 and more {} ({:.1} s)",
            h.sim_ticks as f32 / 60.0,
            &frames[..5],
            frames[5],
            held as f32 / 60.0
        );
    }
    if failed {
        std::process::exit(1);
    }
}
