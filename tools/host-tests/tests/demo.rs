//! Demo format core: header/checksum, event-RLE input codec, audio table,
//! block budget, visited bitset and packed-edit pruning.

#![feature(optimize_attribute)]
#![allow(dead_code)]

#[path = "../../../game/src/demo.rs"]
mod demo;
#[path = "../../../game/src/edits.rs"]
mod edits;
#[path = "../../../game/src/fastlz.rs"]
mod fastlz;
#[path = "../../../game/src/fastlz_v2.rs"]
mod fastlz_v2;

use demo::*;
use edits::{Edits, CARD_MAX};

fn encode_frames(states: &[FrameState]) -> (Vec<u8>, Vec<u8>) {
    let mut events = vec![0u8; states.len() * 16 + 16];
    let mut enc = Encoder::new();
    let mut sim_enc = SimEncoder::new();
    let mut sim = Vec::new();
    let mut run_buf = [0u8; 6];
    for &st in states {
        assert!(enc.push(&mut events, st));
        if let Some((value, run)) = sim_enc.push(st.sim_n) {
            let n = encode_sim_run(value, run, &mut run_buf);
            sim.extend_from_slice(&run_buf[..n]);
        }
    }
    if let Some((value, run)) = sim_enc.finish() {
        let n = encode_sim_run(value, run, &mut run_buf);
        sim.extend_from_slice(&run_buf[..n]);
    }
    events.truncate(enc.len);
    (events, sim)
}

fn decode_all(events: &[u8], sim: &[u8], frames: u32, ticks: u32) -> Vec<FrameState> {
    assert!(validate_stream(events, sim, frames, ticks));
    let mut dec = Decoder::new(frames, ticks);
    let mut out = Vec::new();
    while let DecodeStep::Frame(st) = dec.next_frame(events, sim) {
        out.push(st);
    }
    assert_eq!(dec.next_frame(events, sim), DecodeStep::End);
    out
}

#[test]
fn sprint_latch_snaps_a_partial_push_to_full_speed() {
    // A latched sprint is full speed at any deflection: before this, the raw
    // magnitude was multiplied by 1.3x, so a push inside the 60..100 window
    // came out at or below plain walking speed.
    assert_eq!(stick_full(127, 0), (127, 0));
    assert_eq!(stick_full(80, 0), (127, 0));
    assert_eq!(stick_full(0, 60), (0, 127));
    assert_eq!(stick_full(-40, 0), (-127, 0));
    // Neutral stays neutral, so a latch cannot start the player moving.
    assert_eq!(stick_full(0, 0), (0, 0));
    // Snapping preserves the heading at the full diagonal (90 counts an axis,
    // 127 of radial magnitude -- the same vector a D-pad diagonal sends).
    let (x, y) = stick_full(60, 60);
    assert_eq!((x, y), (90, 90));
    assert_eq!(encode_stick(x, y).0, encode_stick(127, 127).0);
    // Already-full vectors pass through untouched (no drift on re-entry).
    assert_eq!(stick_full(90, 90), (90, 90));
}

#[test]
fn stick_codec_round_trips_and_scales_like_psx_pad() {
    assert_eq!(encode_stick(0, 0), (0, 0));
    assert_eq!(decode_stick(0, 0), (0, 0));
    // Every scaled vector within a small tolerance decodes close to itself.
    for &(x, y) in &[
        (127, 0),
        (0, 127),
        (-127, 0),
        (0, -127),
        (127, 127),
        (-127, 127),
        (127, -127),
        (-127, -127),
        (64, 32),
        (-31, 74),
        (12, -5),
        (1, 0),
    ] {
        let (d, s) = encode_stick(x, y);
        let (qx, qy) = decode_stick(d, s);
        assert_eq!(s, x.abs().max(y.abs()) as u8);
        assert!((qx as i32 - x as i32).abs() <= 2, "x {x} -> {qx} d{d} s{s}");
        assert!((qy as i32 - y as i32).abs() <= 2, "y {y} -> {qy} d{d} s{s}");
    }
    // Deadzone scaling matches the SDK's controller helper exactly.
    let mut seed = 12345u32;
    for dz in [0i16, 4, 12, 18, 32, 60] {
        let mut rng = || {
            seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
            (seed >> 16) as i16 % 129 - 64
        };
        for _ in 0..200 {
            let (x, y) = (rng(), rng());
            let ours = scale_stick(x, y, dz);
            let theirs = psx_pad::Deadzone::new(dz)
                .scaled(x, y)
                .map_or((0, 0), |p| p);
            assert_eq!(ours, theirs, "dz {dz} raw {x},{y}");
        }
    }
    // Movement sticks saturate at a shorter outer radius so a full throw
    // reaches D-pad speed even on a pad that cannot hit 127 counts.
    for &(outer, x, y) in &[(100i16, 100i16, 0i16), (100, 0, -100), (100, -100, 0), (80, 80, 0)] {
        let ours = scale_stick_outer(x, y, 60, outer);
        let theirs = psx_pad::Deadzone::new(60)
            .with_outer(outer)
            .scaled(x, y)
            .map_or((0, 0), |p| p);
        assert_eq!(ours, theirs, "outer {outer} raw {x},{y}");
        assert_eq!(ours.1.abs().max(ours.0.abs()), 127);
    }
}

#[test]
fn neutral_encoder_is_empty_and_decodes_as_held_neutral() {
    let frames = vec![FrameState::NEUTRAL; 30];
    let (events, sim) = encode_frames(&frames);
    assert!(events.is_empty());
    assert_eq!(sim, vec![1, 29]); // one run of 30 frames of 1 tick
    let decoded = decode_all(&events, &sim, 30, 30);
    assert_eq!(decoded, frames);
}

#[test]
fn encode_decode_held_changed_and_tail_frames() {
    let states = [
        FrameState::NEUTRAL,
        FrameState::from_semantic(0, (0, 0), (0, 0), 2),
        FrameState::from_semantic(0x0100, (12, 20), (3, 4), 2),
        FrameState::from_semantic(0x0100, (12, 20), (3, 4), 2),
        FrameState::from_semantic(0x8100, (200, 127), (255, 127), 3),
        FrameState::from_semantic(0, (0, 0), (0, 0), 1),
    ];
    let (events, sim) = encode_frames(&states);
    assert!(events.len() < states.len() * 8);
    let ticks: u32 = states.iter().map(|s| s.sim_n as u32).sum();
    let decoded = decode_all(&events, &sim, states.len() as u32, ticks);
    assert_eq!(decoded, states);
}

#[test]
fn raw_axis_profile_round_trips_exact_signed_vectors() {
    // PROFILE_RAW_AXES carries signed deadzone-scaled axes in the same four
    // stick bytes as the semantic codec; exact values survive the event codec.
    let states = [
        FrameState::NEUTRAL,
        FrameState::from_scaled_axes(0, -127, 127, 0, -3, 1),
        FrameState::from_scaled_axes(0, -127, 127, 0, -3, 1),
        FrameState::from_scaled_axes(0x0100, 1, -81, 99, 127, 2),
        FrameState::from_scaled_axes(0, 0, 0, 0, 0, 1),
    ];
    let (events, sim) = encode_frames(&states);
    let ticks: u32 = states.iter().map(|s| s.sim_n as u32).sum();
    // Semantic validation rejects negative speed bytes; raw mode accepts them.
    assert!(!validate_stream(&events, &sim, states.len() as u32, ticks));
    assert!(validate_stream_mode(&events, &sim, states.len() as u32, ticks, true));
    let mut dec = Decoder::new_mode(states.len() as u32, ticks, true);
    let mut out = Vec::new();
    while let DecodeStep::Frame(st) = dec.next_frame(&events, &sim) {
        out.push(st);
    }
    assert_eq!(dec.next_frame(&events, &sim), DecodeStep::End);
    assert_eq!(out, states);
    assert_eq!(out[1].raw_axis_vectors(), ((-127, 127), (0, -3)));
    assert_eq!(out[3].raw_axis_vectors(), ((1, -81), (99, 127)));
}

#[test]
fn encoder_rejects_without_partial_write_when_full() {
    let mut out = [0u8; 4];
    let mut enc = Encoder::new();
    let changed = FrameState::from_semantic(0xFFFF, (1, 50), (2, 60), 3);
    assert_eq!(enc.bytes_needed(changed), 7);
    assert!(!enc.push(&mut out, changed));
    assert_eq!(enc.len, 0);
    assert_eq!(enc.skip, 0);
    assert_eq!(enc.prev, FrameState::NEUTRAL);
    // A small event fits, then the next one is refused atomically.
    let small = FrameState::with_buttons(1, 1);
    assert!(enc.push(&mut out, small));
    assert_eq!(enc.len, 3);
    assert!(!enc.push(&mut out, changed));
    assert_eq!(enc.len, 3);
}

#[test]
fn sim_rle_runs_and_modal_frames_round_trip() {
    let states = [
        FrameState::with_buttons(0, 1),
        FrameState::with_buttons(0x0080, 0),
        FrameState::with_buttons(0x4000, 0),
        FrameState::with_buttons(0x4000, 1),
        FrameState::with_buttons(0x4000, 1),
        FrameState::with_buttons(0, 3),
    ];
    let (events, sim) = encode_frames(&states);
    let ticks: u32 = states.iter().map(|s| s.sim_n as u32).sum();
    assert_eq!(ticks, 6);
    assert_eq!(decode_all(&events, &sim, states.len() as u32, ticks), states);
    // Long runs use a multi-byte LEB128.
    let long = vec![FrameState::with_buttons(0, 2); 300];
    let (events, sim) = encode_frames(&long);
    assert!(events.is_empty());
    assert_eq!(decode_all(&events, &sim, 300, 600), long);
}

#[test]
fn malformed_streams_are_rejected() {
    let states = [
        FrameState::from_semantic(1, (20, 64), (0, 0), 1),
        FrameState::from_semantic(1, (20, 64), (0, 0), 1),
    ];
    let (events, sim) = encode_frames(&states);
    assert!(validate_stream(&events, &sim, 2, 2));
    // Truncated event / sim streams.
    assert!(!validate_stream(&events[..events.len() - 1], &sim, 2, 2));
    assert!(!validate_stream(&events, &sim[..sim.len() - 1], 2, 2));
    // Wrong tick total.
    assert!(!validate_stream(&events, &sim, 2, 3));
    // Zero mask event is invalid.
    assert!(!validate_stream(&[0x00], &sim, 2, 2));
    // Unknown speed > 127 and dir without speed.
    assert!(!validate_stream(&[0x04, 128], &sim, 1, 1));
    assert!(!validate_stream(&[0x02, 5], &sim, 1, 1));
    // Escape skip below 7 is non-canonical; skip beyond frame count fails.
    assert!(!validate_stream(&[0xE1, 3, 1, 0], &sim, 2, 2));
    assert!(!validate_stream(&[0xE1, 9, 1, 0], &sim, 2, 2));
    // Overlong / non-canonical varints in the sim stream.
    let bad_varint = [1, 0x80, 0x80, 0x80, 0x80, 0x80, 0x00];
    assert!(!validate_stream(&events, &bad_varint, 2, 2));
    let non_canon = [1, 0x80, 0x00];
    assert!(!validate_stream(&events, &non_canon, 2, 2));
    // Sim run overruns frame_count or leaves bytes after the last frame.
    assert!(!validate_stream(&[], &[1, 31], 30, 30));
    assert!(!validate_stream(&[], &[1, 30, 1, 0], 30, 30));
    // Extra event bytes after the last frame.
    let mut extra = events.clone();
    extra.extend_from_slice(&[0x01, 0x00, 0x00]);
    assert!(!validate_stream(&extra, &sim, 2, 2));
}

#[test]
fn header_checksum_and_slot_patch_round_trip() {
    let body = b"hello demo body";
    let mut file = vec![0u8; HEADER_LEN + body.len()];
    let h = Header {
        flags: 0,
        frame_count: 0,
        sim_ticks: 0,
        input_len: 0,
        sim_len: 0,
        audio_len: 0,
        snapshot_len: body.len() as u32,
        checksum: 0,
        world_name: *b"WORLD 01",
        slot: 0,
        look_speed_x: 120,
        look_speed_y: 80,
        profile_flags: PROFILE_INVERT_Y | PROFILE_BOBBING,
        layout: 7,
    };
    let mut hdr = [0u8; HEADER_LEN];
    write_header(&mut hdr, &h);
    file[..HEADER_LEN].copy_from_slice(&hdr);
    file[HEADER_LEN..].copy_from_slice(body);
    let len = file.len();
    assert!(seal(&mut file, len));
    let parsed = parse_file(&file).unwrap();
    assert_eq!(parsed.world_name, *b"WORLD 01");
    assert_eq!(parsed.slot, 0);
    assert_eq!(parsed.look_speed_x, 120);
    assert_eq!(parsed.look_speed_y, 80);
    assert_eq!(parsed.profile_flags, PROFILE_INVERT_Y | PROFILE_BOBBING);
    assert_eq!(parsed.layout, 7);
    assert!(patch_slot(&mut file, 41));
    let parsed = parse_file(&file).unwrap();
    assert_eq!(parsed.slot, 41);
    assert_eq!(parsed.look_speed_x, 120);
    assert_eq!(parsed.profile_flags, PROFILE_INVERT_Y | PROFILE_BOBBING);
    // Flip a body byte: checksum must fail.
    let n = file.len();
    file[n - 1] ^= 1;
    assert!(parse_file(&file).is_none());
}

#[test]
fn a_rename_keeps_the_file_valid_and_only_touches_the_name() {
    let body = b"hello demo body";
    let mut file = vec![0u8; HEADER_LEN + body.len()];
    let h = Header {
        flags: 0,
        frame_count: 0,
        sim_ticks: 0,
        input_len: 0,
        sim_len: 0,
        audio_len: 0,
        snapshot_len: body.len() as u32,
        checksum: 0,
        world_name: *b"WORLD 01",
        slot: 7,
        look_speed_x: 100,
        look_speed_y: 100,
        profile_flags: 0,
        layout: 0,
    };
    let mut hdr = [0u8; HEADER_LEN];
    write_header(&mut hdr, &h);
    file[..HEADER_LEN].copy_from_slice(&hdr);
    file[HEADER_LEN..].copy_from_slice(body);
    let len = file.len();
    assert!(seal(&mut file, len));
    let before = file.clone();

    let name = name_field(b"castle keep");
    assert_eq!(name, *b"castle k");
    let n = file.len();
    assert!(patch_name(&mut file, &name));
    assert_eq!(file.len(), n, "a rename never changes the length");

    let parsed = parse_file(&file).expect("still sealed and valid");
    assert_eq!(parsed.world_name, *b"castle k");
    // Everything else is byte-identical apart from the name and the checksum.
    for (i, (&a, &b)) in before.iter().zip(file.iter()).enumerate() {
        if (28..36).contains(&i) || (24..28).contains(&i) {
            continue;
        }
        assert_eq!(a, b, "byte {i} changed");
    }
    // Short names pad with spaces, and a non-ASCII byte is dropped.
    assert_eq!(name_field(b"AB"), *b"AB      ");
    assert_eq!(name_field(b"A\xFFB"), *b"AB      ");
    assert_eq!(name_field(b""), *b"        ");
    // A file that is not a demo is refused rather than half-written.
    let mut junk = vec![0u8; 64];
    assert!(!patch_name(&mut junk, &name));
}

#[test]
fn header_cheat_flags_round_trip_and_unknown_bits_are_rejected() {
    let body = b"body";
    let mut file = vec![0u8; HEADER_LEN + body.len()];
    let h = Header {
        flags: FLAG_CHEAT_GOD | FLAG_CHEAT_HUD | FLAG_CHEAT_FLY,
        frame_count: 0,
        sim_ticks: 0,
        input_len: 0,
        sim_len: 0,
        audio_len: 0,
        snapshot_len: body.len() as u32,
        checksum: 0,
        world_name: *b"CHEATS  ",
        slot: 0,
        look_speed_x: 100,
        look_speed_y: 100,
        profile_flags: 0,
        layout: 0,
    };
    let mut hdr = [0u8; HEADER_LEN];
    write_header(&mut hdr, &h);
    file[..HEADER_LEN].copy_from_slice(&hdr);
    file[HEADER_LEN..].copy_from_slice(body);
    let len = file.len();
    assert!(seal(&mut file, len));
    let parsed = parse_file(&file).unwrap();
    assert_eq!(parsed.flags, FLAG_CHEAT_GOD | FLAG_CHEAT_HUD | FLAG_CHEAT_FLY);
    // Unknown flag bits stay rejected.
    let mut bad = file.clone();
    bad[6] |= 0x80;
    assert!(parse_file(&bad).is_none());
    // Unknown profile bits and out-of-range look speeds are rejected.
    let mut bad = file.clone();
    bad[39] |= 0x80;
    assert!(parse_file(&bad).is_none());
    let mut bad = file.clone();
    bad[37] = 0;
    assert!(parse_file(&bad).is_none());
    let mut bad = file;
    bad[42] = 1;
    assert!(parse_file(&bad).is_none());
}

#[test]
fn audio_records_validate_and_reject_bad_modes_frames() {
    let mut table = [0u8; AUDIO_CAP];
    let e0 = AudioEvent { frame: 10, cmd: AUDIO_PLAY, a: 2, b: 1 };
    let e1 = AudioEvent { frame: 20, cmd: AUDIO_STOP, a: 0, b: 0 };
    assert!(encode_audio(&e0, &mut table[..AUDIO_REC]));
    assert!(encode_audio(&e1, &mut table[AUDIO_REC..AUDIO_REC * 2]));
    assert_eq!(decode_audio(&table[..AUDIO_REC]), Some(e0));
    assert!(validate_audio(&table[..AUDIO_REC * 2], 21));
    assert!(!validate_audio(&table[..AUDIO_REC * 2], 10));
    let mut bad = table;
    bad[6] = 3;
    assert!(!validate_audio(&bad[..AUDIO_REC], 21));
    bad[4] = 9;
    assert!(!validate_audio(&bad[..AUDIO_REC], 21));
}

#[test]
fn block_budget_matches_card_geometry_and_the_card_ceiling() {
    assert_eq!(blocks_for_len(0), 1);
    assert_eq!(blocks_for_len(payload_capacity(1)), 1);
    assert_eq!(blocks_for_len(payload_capacity(1) + 1), 2);
    for b in 1..=MAX_BLOCKS {
        assert_eq!(blocks_for_len(payload_capacity(b)), b);
        assert_eq!(blocks_for_len(payload_capacity(b) + 1), b + 1);
    }
    assert_eq!(payload_capacity(1), 62 * 128 - 16);
    assert_eq!(payload_capacity(4), 62 * 128 + 3 * 64 * 128 - 16);
    // The ceiling is the card: fifteen data blocks but the settings file's.
    assert_eq!(MAX_BLOCKS, 14);
    assert_eq!(payload_capacity(MAX_BLOCKS), 62 * 128 + 13 * 64 * 128 - 16);
    assert_eq!(min_blocks(700), Some(1));
    assert_eq!(min_blocks(23_031), Some(3));
    assert_eq!(min_blocks(31_000), Some(4));
    assert_eq!(min_blocks(32_200), Some(5));
    // Header + audio cap + the minimal input budget still fit the last block,
    // and one byte more does not.
    let fits = payload_capacity(MAX_BLOCKS) - HEADER_LEN - 256 - MIN_INPUT;
    assert_eq!(min_blocks(fits), Some(MAX_BLOCKS));
    assert_eq!(min_blocks(fits + 1), None);
    assert_eq!(input_cap(4, 700), Some(payload_capacity(4) - HEADER_LEN - 256 - 700));
    assert_eq!(
        input_cap(MAX_BLOCKS, 700),
        Some(payload_capacity(MAX_BLOCKS) - HEADER_LEN - 256 - 700)
    );
}

#[test]
fn visited_bitset_marks_ring_and_collisions_are_conservative() {
    let mut bits = [0u8; VISITED_BYTES];
    assert!(!is_visited(&bits, 0, 0, 0));
    mark_ring(&mut bits, 0, 10, -3);
    for dz in -2..=2 {
        for dx in -2..=2 {
            assert!(is_visited(&bits, 0, 10 + dx, -3 + dz));
        }
    }
    assert!(!is_visited(&bits, 0, 13, -3));
    assert!(!is_visited(&bits, 1, 10, -3));
}

fn packed_of(e: &Edits) -> Vec<u8> {
    let mut buf = vec![0u8; CARD_MAX];
    let n = e.write_packed(&mut buf);
    buf.truncate(n);
    buf
}

#[test]
fn prune_keeps_shapes_touching_visited_chunks_and_drops_others() {
    let mut e = Box::new(Edits::new());
    // Local single-chunk edits.
    assert!(e.record(0, 3, 10, 4, 5));
    assert!(e.record(0, 70, 10, 70, 6)); // chunk (4,4)
    // Cross-chunk box: home chunk (0,0), extends into (1,0).
    assert!(e.record_box(0, 14, 10, 2, 18, 11, 3, 7));
    // Diagonal line crossing from chunk (0,0) into (2,2).
    for i in 0..20 {
        assert!(e.record(0, 12 + i, 20, 12 + i, 8));
    }
    // Thickness-2 diagonal wall spanning chunks (home chunk (0,0)).
    for i in 0..8 {
        for k in 0..2 {
            assert!(e.record(0, 10 + i, 30, 10 + i + k, 9));
        }
    }
    e.compact_blocks();
    let packed = packed_of(&e);
    let records_before = e.len();
    assert!(Edits::validate_packed(&packed).is_some());

    // Visit only chunk (1,0) and (1,1): the single-cell chunk (0,0) and
    // distant (4,4) must go, while shapes that reach the visited chunks stay.
    let mut bits = [0u8; VISITED_BYTES];
    mark_visited(&mut bits, 0, 1, 0);
    mark_visited(&mut bits, 0, 1, 1);
    let mut pruned = packed.clone();
    let pr = Edits::prune_packed_in_place(&mut pruned, |dim, cx, cz| {
        dim == 0 && is_visited(&bits, dim, cx, cz)
    })
    .unwrap();
    pruned.truncate(pr.len);
    assert!(pr.records < records_before, "{} vs {records_before}", pr.records);
    assert!(Edits::validate_packed(&pruned).is_some());
    let mut back = Box::new(Edits::new());
    assert_eq!(back.read_packed_direct(&pruned, |b| b), Some(pruned.len()));
    assert_eq!(back.get(0, 3, 10, 4), None);
    assert_eq!(back.get(0, 70, 10, 70), None);
    assert_eq!(back.get(0, 18, 11, 3), Some(7)); // cross-chunk box kept whole
    assert_eq!(back.get(0, 31, 20, 31), Some(8)); // diagonal tail kept
    assert_eq!(back.get(0, 17, 30, 18), Some(9)); // ribbon/wall tail kept
}

#[test]
fn prune_drops_protected_header_only_chunks_not_visited() {
    // Two protected-only chunk headers (no edit records): valid v24 packed
    // bytes, as a world can leave when all edits in a protected chunk go.
    let mut p = vec![0u8; 2 + edits::CHUNK_REC * 2];
    p[..2].copy_from_slice(&2u16.to_le_bytes());
    let mut at = 2;
    for (cx, cz) in [(0i16, 0i16), (9, -4)] {
        p[at] = 0;
        p[at + 1..at + 3].copy_from_slice(&cx.to_le_bytes());
        p[at + 3..at + 5].copy_from_slice(&cz.to_le_bytes());
        p[at + 5..at + 7].copy_from_slice(&0x8000u16.to_le_bytes());
        at += edits::CHUNK_REC;
    }
    assert!(Edits::validate_packed(&p).is_some());
    let pr = Edits::prune_packed_in_place(&mut p, |_, cx, cz| cx == 9 && cz == -4).unwrap();
    assert_eq!(pr.records, 0);
    p.truncate(pr.len);
    assert!(Edits::validate_packed(&p).is_some());
    let mut back = Box::new(Edits::new());
    assert_eq!(back.read_packed_direct(&p, |b| b), Some(p.len()));
    assert_eq!(back.len(), 0);
    assert!(back.is_protected(0, 9, -4));
    assert!(!back.is_protected(0, 0, 0));
}

#[test]
fn prune_keeps_a_cross_chunk_v24_ribbon_whole() {
    // One v24 world ribbon record, home chunk (0,0), direction (1,1,0),
    // length 6, thickness 2: x 15..20, y 10..15, z 15..16, so it spans
    // chunks (0,0), (1,0) and (1,1).
    let mut p = vec![0u8; 2 + edits::CHUNK_REC + edits::WORLD_BOX_REC];
    p[..2].copy_from_slice(&1u16.to_le_bytes());
    p[2] = 0;
    p[3..5].copy_from_slice(&0i16.to_le_bytes());
    p[5..7].copy_from_slice(&0i16.to_le_bytes());
    p[7..9].copy_from_slice(&1u16.to_le_bytes());
    let lo: u16 = 15 | (15 << 4) | (10 << 8);
    p[9..11].copy_from_slice(&(lo | 0xC000).to_le_bytes());
    p[11] = 3;
    let v: u32 = (1 << 20) | ((2 - 1) << 7) | (2 << 16) | (6 - 2);
    p[12] = v as u8;
    p[13] = (v >> 8) as u8;
    p[14] = (v >> 16) as u8;
    assert_eq!(Edits::validate_packed(&p), Some(p.len()));
    // Keeping only the far chunk keeps the whole ribbon.
    let mut q = p.clone();
    let pr = Edits::prune_packed_in_place(&mut q, |_, cx, cz| cx == 1 && cz == 1).unwrap();
    assert_eq!(pr.records, 1);
    assert_eq!(pr.len, p.len());
    q.truncate(pr.len);
    let mut back = Box::new(Edits::new());
    assert_eq!(back.read_packed_direct(&q, |b| b), Some(q.len()));
    assert_eq!(back.get(0, 20, 15, 16), Some(3));
    assert_eq!(back.get(0, 15, 10, 15), Some(3));
    // Keeping no touched chunk drops it.
    let mut r = p;
    let pr = Edits::prune_packed_in_place(&mut r, |_, cx, cz| cx == 2 && cz == 2).unwrap();
    assert_eq!(pr.records, 0);
    r.truncate(pr.len);
    assert_eq!(Edits::validate_packed(&r), Some(r.len()));
}

/// The v3 container: a demo whose body is one v2 stream. The header keeps
/// describing the *logical* body, so every field means the same thing it did
/// in v2; only `body_codec` and the stored length change.
#[test]
fn a_compressed_body_round_trips_through_the_container() {
    // A real body: an event stream, a sim stream and a snapshot.
    let frames = 600u32;
    let ticks = frames;
    let states: Vec<FrameState> = (0..frames)
        .map(|f| FrameState::with_buttons(if f % 3 == 0 { 0x4000 } else { 0 }, 1))
        .collect();
    let (input, sim) = encode_frames(&states);
    let snapshot = vec![0x5Au8; 4096];
    let mut body = Vec::new();
    body.extend_from_slice(&input);
    body.extend_from_slice(&sim);
    body.extend_from_slice(&snapshot);

    let h = Header {
        flags: FLAG_MODAL_FRAMES,
        frame_count: frames,
        sim_ticks: ticks,
        input_len: input.len() as u16,
        sim_len: sim.len() as u16,
        audio_len: 0,
        snapshot_len: snapshot.len() as u32,
        checksum: 0,
        world_name: *b"WORLD 01",
        slot: 3,
        look_speed_x: 100,
        look_speed_y: 100,
        profile_flags: 0,
        layout: 0,
    };
    let mut file = vec![0u8; HEADER_LEN + body.len()];
    let mut hdr = [0u8; HEADER_LEN];
    write_header(&mut hdr, &h);
    file[..HEADER_LEN].copy_from_slice(&hdr);
    file[HEADER_LEN..].copy_from_slice(&body);
    let len = file.len();
    assert!(seal(&mut file, len));
    assert!(parse_file(&file).is_some(), "the verbatim form is valid");

    // Compress it the way the recording path does.
    let mut t = fastlz::Tables::new();
    let mut packed = vec![0u8; fastlz_v2::v2_bound(body.len())];
    let n = fastlz_v2::compress_v2_stream(&body, &mut packed, &mut t).expect("encode");
    assert!(n < body.len(), "a repeating body must compress ({n} of {})", body.len());

    let mut file2 = vec![0u8; HEADER_LEN + n];
    file2[..HEADER_LEN].copy_from_slice(&file[..HEADER_LEN]);
    file2[HEADER_LEN..].copy_from_slice(&packed[..n]);
    // Same sequence the recording path uses: patch the header copy, then seal.
    let mut hdr2 = [0u8; HEADER_LEN];
    hdr2.copy_from_slice(&file2[..HEADER_LEN]);
    set_body_codec(&mut hdr2, CODEC_V2);
    file2[..HEADER_LEN].copy_from_slice(&hdr2);
    assert_eq!(file2[43], CODEC_V2);
    let stored = file2.len();
    assert!(seal(&mut file2, stored));

    // The container reads it, and knows it is compressed.
    assert_eq!(body_codec(&file2), CODEC_V2);
    let parsed = parse_stored(&file2).expect("stored header + checksum");
    assert_eq!(parsed.slot, 3);
    assert_eq!(parsed.frame_count, frames);
    assert_eq!(body_len(&parsed), Some(body.len()));
    // ... while the strict verbatim reader refuses it: the streams are not at
    // the offsets the header names until the body is decompressed.
    assert!(parse_file(&file2).is_none(), "parse_file is verbatim-only");

    // Decompress and validate exactly as playback does.
    let mut back = vec![0u8; body.len()];
    assert_eq!(
        psx_mc::v2::decompress(&file2[HEADER_LEN..], &mut back),
        Some(body.len())
    );
    assert_eq!(back, body);
    assert!(validate_body(&parsed, &back));

    // Any damage to the stored body fails the checksum before the codec sees it.
    let mut bad = file2.clone();
    let mid = HEADER_LEN + n / 2;
    bad[mid] ^= 0xFF;
    assert!(parse_stored(&bad).is_none());

    // Renaming works on the stored form: the header field moves and the
    // checksum is recomputed over the compressed bytes, with no decoding and no
    // change of length.
    let stored_len = file2.len();
    let name = name_field(b"DEEP MINE");
    assert!(patch_name(&mut file2, &name));
    assert_eq!(file2.len(), stored_len, "a rename never changes the length");
    let renamed = parse_stored(&file2).expect("still sealed");
    assert_eq!(renamed.world_name, *b"DEEP MIN");
    assert_eq!(body_codec(&file2), CODEC_V2, "a rename keeps the codec");
    let mut back = vec![0u8; body.len()];
    assert_eq!(
        psx_mc::v2::decompress(&file2[HEADER_LEN..], &mut back),
        Some(body.len())
    );
    assert_eq!(back, body, "the renamed body still decodes");
    assert!(validate_body(&renamed, &back));
}

/// A v2 file (one byte shorter header semantics: byte 43 unused, always zero)
/// is still a demo this build plays. It is exactly a v3 file whose body codec
/// is `CODEC_NONE`, and it must keep validating without being rewritten.
#[test]
fn a_v2_file_is_still_readable_as_v3_verbatim() {
    // The smallest well-formed file: no frames, no audio, a one-byte snapshot.
    let h = Header {
        flags: 0,
        frame_count: 0,
        sim_ticks: 0,
        input_len: 0,
        sim_len: 0,
        audio_len: 0,
        snapshot_len: 1,
        checksum: 0,
        world_name: *b"WORLD 01",
        slot: 2,
        look_speed_x: 100,
        look_speed_y: 100,
        profile_flags: 0,
        layout: 0,
    };
    let mut hdr = [0u8; HEADER_LEN];
    write_header(&mut hdr, &h);
    let mut file = vec![0u8; HEADER_LEN + 1];
    file[..HEADER_LEN].copy_from_slice(&hdr);
    file[HEADER_LEN] = 0x11;
    let len = file.len();
    assert!(parse_file(&file).is_none(), "unsealed");
    assert!(seal(&mut file, len));
    assert_eq!(body_codec(&file), CODEC_NONE);
    // Re-stamp the header to v2 and reseal.
    file[4..6].copy_from_slice(&2u16.to_le_bytes());
    let len = file.len();
    assert!(seal(&mut file, len), "a v2 header still seals");
    assert_eq!(body_codec(&file), CODEC_NONE);
    let h = parse_file(&file).expect("a v2 file is readable");
    let stored = parse_stored(&file).expect("stored container");
    assert_eq!(h.frame_count, stored.frame_count);
    // An unknown codec byte or version is not a file this build can play.
    let mut bad = file.clone();
    bad[43] = CODEC_V2 + 1;
    assert!(parse_header(&bad).is_none(), "unknown codec");
    let mut bad = file.clone();
    bad[4..6].copy_from_slice(&1u16.to_le_bytes());
    assert!(parse_header(&bad).is_none(), "v1 is not a v2 header");
    // A v2 header has no codec byte, so it cannot claim a compressed body.
    let mut bad = file.clone();
    bad[43] = CODEC_V2;
    assert!(parse_header(&bad).is_none(), "v2 claims a codec");
    let mut bad = file;
    bad[4..6].copy_from_slice(&(VERSION + 1).to_le_bytes());
    assert!(parse_header(&bad).is_none(), "a newer version is refused");
}

/// The display name is exactly eight bytes, space-padded. A rename must keep
/// the spaces a name can contain (only the padding is trimmed for editing), and
/// it must never accept a byte the card manager would reject.
#[test]
fn the_name_field_pads_truncates_and_keeps_inner_spaces() {
    assert_eq!(name_field(b"CASTLE T"), *b"CASTLE T");
    assert_eq!(name_field(b"AB"), *b"AB      ");
    assert_eq!(name_field(b""), *b"        ");
    assert_eq!(name_field(b"TOO LONG NAME"), *b"TOO LONG");
    // Non-printable bytes cannot reach the field through the keyboard, but a
    // corrupt header must not smuggle them into a reseal: they are dropped.
    assert_eq!(name_field(&[0x00, 0x7F, b'O', b'K']), *b"OK      ");

    // A name with a space survives a patch/reseal round trip.
    let mut file = vec![0u8; HEADER_LEN + 1];
    let h = Header {
        world_name: *b"CASTLE T",
        slot: 1,
        look_speed_x: 100,
        look_speed_y: 100,
        snapshot_len: 1,
        ..Header::EMPTY
    };
    let mut hdr = [0u8; HEADER_LEN];
    write_header(&mut hdr, &h);
    file[..HEADER_LEN].copy_from_slice(&hdr);
    let len = file.len();
    assert!(seal(&mut file, len));
    assert!(patch_name(&mut file, &name_field(b"OLD MINE")));
    let h = parse_file(&file).expect("renamed file");
    assert_eq!(h.world_name, *b"OLD MINE");
}

/// The header stores the event stream's length in 16 bits, and the largest
/// take has room for more: the encoder must say full there, not wrap.
#[test]
fn a_long_take_fills_up_at_the_length_the_header_can_store() {
    let room = input_cap(MAX_BLOCKS, 700).unwrap();
    assert!(room > u16::MAX as usize);
    let mut buf = vec![0u8; room];
    let mut enc = Encoder::new();
    let mut frames = 0u32;
    loop {
        let state = FrameState { buttons: (frames & 1) as u16, sticks: [frames as u8; 4], sim_n: 1 };
        if !enc.push(&mut buf, state) {
            break;
        }
        frames += 1;
    }
    assert!(enc.len <= u16::MAX as usize, "{} bytes", enc.len);
    assert!(enc.len > u16::MAX as usize - 16, "gave up early, at {}", enc.len);
    // Full means full: nothing was written for the refused frame.
    let len = enc.len;
    assert!(!enc.push(&mut buf, FrameState { buttons: 0xFFFF, sticks: [9; 4], sim_n: 1 }));
    assert_eq!(enc.len, len);
}
