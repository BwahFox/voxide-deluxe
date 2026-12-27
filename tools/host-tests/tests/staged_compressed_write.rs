//! The path a compressed save actually takes: the card job plans a
//! `Card::write_compressed` into its staged frames, then sends them to the card
//! one at a time. That is what `save::plan` does on the console, so the host can
//! drive the whole thing with a `RamCard` and prove the payload survives.
//!
//! The point of the test is the staging size. The staging queue is far smaller
//! than the payload, so a verbatim write could never fit; only the compressed
//! form can. A payload that does *not* compress must be refused cleanly rather
//! than staged over the queue.

use psx_mc::{Card, CardJob, Codec, Entry, RamCard, Step, DATA_BLOCKS, MAX_NAME_LEN};

#[path = "../../../game/src/fastlz.rs"]
mod fastlz;
#[path = "../../../game/src/fastlz_v2.rs"]
mod fastlz_v2;

const NAME: &str = "BESLES-00000VOXIDE01";
const TITLE: &str = "VOXIDE DELUXE";

/// The staging queue in frames: 48 KiB of frames plus their directory, well
/// under the 64 KiB payload the tests write, so a verbatim write cannot fit.
const QUEUE: usize = 384;

/// Records shaped like an edit store: a kind byte, coordinates that step
/// slowly, and a box size that repeats — the redundancy the codec lives on.
fn record_like(n: usize) -> Vec<u8> {
    let mut out = Vec::with_capacity(n + 5);
    let mut k: u32 = 0;
    while out.len() < n {
        let x = (k % 96) as u8;
        let z = ((k / 96) % 64) as u8;
        out.push(0x10);
        out.push(x);
        out.push(z);
        out.push(0x03);
        out.push(((k / 3) % 4) as u8);
        k = k.wrapping_add(1);
    }
    out
}

/// Bytes the codec cannot shrink: a fresh xorshift word per four bytes.
fn noise(n: usize) -> Vec<u8> {
    let mut out = Vec::with_capacity(n);
    let mut x: u32 = 0x1234_5678;
    while out.len() < n {
        x ^= x << 13;
        x ^= x >> 17;
        x ^= x << 5;
        out.extend_from_slice(&x.to_le_bytes());
    }
    out.truncate(n);
    out
}

/// Blocks a verbatim file of `len` payload bytes occupies: the SDK keeps this
/// private, and the first block holds two fewer frames for title and icon.
fn verbatim_blocks(len: usize) -> usize {
    const FIRST_BLOCK_CAP: usize = (64 - 2) * 128;
    const BLOCK_CAP: usize = 64 * 128;
    let total = 16 + len;
    if total <= FIRST_BLOCK_CAP {
        1
    } else {
        1 + (total - FIRST_BLOCK_CAP).div_ceil(BLOCK_CAP)
    }
}

fn blocks_of(card: &mut Card<RamCard>, name: &str) -> usize {
    let mut list = [Entry {
        name: [0; MAX_NAME_LEN + 1],
        name_len: 0,
        blocks: 0,
    }; DATA_BLOCKS];
    let n = card.list(&mut list).expect("list");
    list[..n]
        .iter()
        .find(|e| &e.name[..e.name_len as usize] == name.as_bytes())
        .map(|e| e.blocks as usize)
        .unwrap_or(0)
}

/// Plan and run one job against an already-formatted card image. Returns the
/// card image and, when the plan succeeded, the card.
fn run_job(payload: &[u8], image: Vec<u8>) -> (Option<Card<RamCard>>, Vec<u8>) {
    let mut dev = RamCard::from_image(&image).expect("a 128 KiB card");
    let mut job = CardJob::<QUEUE>::new();
    // The save path's scratch holds a whole payload; anything smaller makes
    // `write_compressed` fall back to a verbatim write.
    let mut scratch = vec![0u8; payload.len()];
    job.begin();
    let mut now = 0u32;
    let mut outcome = Ok(());
    for _ in 0..200_000 {
        match job.step(&mut dev, now) {
            Ok(Step::NeedsPlan) => {
                // The plan sees a staged card; whatever it writes is queued,
                // and a plan that does not fit fails right here with NoSpace.
                match job.plan(|card| card.write_compressed(NAME, TITLE, payload, &mut scratch)) {
                    Ok(()) => {}
                    Err(e) => {
                        outcome = Err(e);
                        break;
                    }
                }
            }
            Ok(Step::Done) => break,
            Ok(_) => {}
            Err(e) => {
                outcome = Err(e);
                break;
            }
        }
        now = now.wrapping_add(8);
    }
    match outcome {
        Ok(()) => (Some(Card::new(dev)), Vec::new()),
        Err(_) => (None, dev.image().to_vec()),
    }
}

/// The stream the game's world save writes: the v2 encoder, two-pass, no token
/// scratch.
fn v2(src: &[u8]) -> Vec<u8> {
    let mut tables = fastlz::Tables::new();
    let mut dst = vec![0u8; fastlz_v2::v2_bound(src.len())];
    let n = fastlz_v2::compress_v2_stream(src, &mut dst, &mut tables).expect("v2 compress");
    dst.truncate(n);
    dst
}

/// Drive the same staged job with a payload the caller already packed.
fn run_packed_job(
    payload: &[u8],
    stored: &[u8],
    codec: Codec,
    image: Vec<u8>,
) -> (Option<Card<RamCard>>, Vec<u8>) {
    let mut dev = RamCard::from_image(&image).expect("a 128 KiB card");
    let mut job = CardJob::<QUEUE>::new();
    job.begin();
    let mut now = 0u32;
    let mut outcome = Ok(());
    for _ in 0..200_000 {
        match job.step(&mut dev, now) {
            Ok(Step::NeedsPlan) => {
                match job.plan(|card| card.write_packed_in_place(NAME, TITLE, payload, stored, codec))
                {
                    Ok(()) => {}
                    Err(e) => {
                        outcome = Err(e);
                        break;
                    }
                }
            }
            Ok(Step::Done) => break,
            Ok(_) => {}
            Err(e) => {
                outcome = Err(e);
                break;
            }
        }
        now = now.wrapping_add(8);
    }
    match outcome {
        Ok(()) => (Some(Card::new(dev)), Vec::new()),
        Err(_) => (None, dev.image().to_vec()),
    }
}

fn formatted() -> Vec<u8> {
    let mut card = Card::new(RamCard::new());
    card.format().expect("format");
    card.into_inner().image().to_vec()
}

#[test]
fn a_compressed_world_fits_through_a_small_staging_queue() {
    // 64 KiB of edit-shaped records: more than the queue can stage verbatim.
    let payload = record_like(64 * 1024);
    let mut probe = vec![0u8; payload.len()];
    let clen = psx_mc::compress::compress(&payload, &mut probe).expect("compress");
    assert!(
        psx_mc::queue_frames(clen) <= QUEUE,
        "{clen} B stored needs {} frames, more than the {QUEUE}-frame queue",
        psx_mc::queue_frames(clen)
    );
    assert!(
        psx_mc::queue_frames(payload.len()) > QUEUE,
        "the payload must not fit verbatim, or this proves nothing"
    );

    let (card, _) = run_job(&payload, formatted());
    let mut card = card.expect("the compressed write fits the stage");

    let mut back = vec![0u8; payload.len()];
    let n = card.read(NAME, &mut back).expect("read back");
    assert_eq!(n, payload.len(), "payload length");
    assert_eq!(back, payload, "payload bytes");

    let blocks = blocks_of(&mut card, NAME);
    assert!(blocks > 0, "the file is on the card");
    assert!(
        blocks < verbatim_blocks(payload.len()),
        "{blocks} blocks: a 64 KiB payload was not stored compressed"
    );
}

#[test]
fn an_incompressible_world_is_refused_without_touching_the_card() {
    // The codec cannot shrink noise, so the staged card would need to hold all
    // of it. It must refuse, and the old file must still be there.
    let old = record_like(2_048);
    let mut card = Card::new(RamCard::from_image(&formatted()).expect("a 128 KiB card"));
    card.write(NAME, TITLE, &old).expect("the old world");
    let before = card.into_inner().image().to_vec();

    let payload = noise(64 * 1024);
    let (card, after) = run_job(&payload, before.clone());
    assert!(card.is_none(), "an unstageable payload must be refused");
    assert_eq!(after, before, "the card image changed on a refused write");
}

#[test]
fn a_v2_packed_world_round_trips_through_the_staging_queue() {
    // Same 64 KiB payload, packed by the game's encoder rather than the SDK's.
    let payload = record_like(64 * 1024);
    let stored = v2(&payload);
    assert!(
        psx_mc::queue_frames(stored.len()) <= QUEUE,
        "{} B stored needs {} frames, more than the {QUEUE}-frame queue",
        stored.len(),
        psx_mc::queue_frames(stored.len())
    );
    assert!(
        psx_mc::queue_frames(payload.len()) > QUEUE,
        "the payload must not fit verbatim, or this proves nothing"
    );

    let (card, _) = run_packed_job(&payload, &stored, Codec::V2, formatted());
    let mut card = card.expect("the packed write fits the stage");

    let mut back = vec![0u8; payload.len()];
    let n = card.read(NAME, &mut back).expect("read back");
    assert_eq!(n, payload.len(), "payload length");
    assert_eq!(back, payload, "payload bytes");

    let blocks = blocks_of(&mut card, NAME);
    assert!(blocks > 0, "the file is on the card");
    assert!(
        blocks < verbatim_blocks(payload.len()),
        "{blocks} blocks: a 64 KiB payload was not stored packed"
    );
}

#[test]
fn an_empty_packed_stream_is_stored_verbatim() {
    // A payload that does not compress is written as-is, never through a
    // stream that could mis-decode it.
    let payload = record_like(2_048);
    let (card, _) = run_packed_job(&payload, &[], Codec::V2, formatted());
    let mut card = card.expect("a small verbatim payload fits");
    let mut back = vec![0u8; payload.len()];
    let n = card.read(NAME, &mut back).expect("read back");
    assert_eq!(&back[..n], &payload[..]);
}
