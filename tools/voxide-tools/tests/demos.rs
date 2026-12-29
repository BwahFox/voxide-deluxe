//! The committed CD demos must stay readable: they are shipped files, so a
//! codec change may shrink them but must never change what they replay.
//!
//! Every `assets/demos/DEMO*.VXD` is parsed, re-packed with the v3 body codec,
//! decoded back and compared field by field and byte for byte. Also checks that
//! packing is idempotent (packing a packed file is a no-op).

use voxide_tools::demo::{self, CODEC_NONE, CODEC_V2};
use voxide_tools::demo_pack;

fn asset_demos() -> Vec<std::path::PathBuf> {
    let dir = voxide_tools::repo_root().join("assets/demos");
    let mut out: Vec<_> = std::fs::read_dir(&dir)
        .unwrap_or_else(|e| panic!("{}: {e}", dir.display()))
        .filter_map(|e| e.ok().map(|e| e.path()))
        .filter(|p| {
            p.extension().and_then(|e| e.to_str()) == Some("VXD")
                && p.file_name()
                    .and_then(|n| n.to_str())
                    .is_some_and(|n| n.starts_with("DEMO"))
        })
        .collect();
    out.sort();
    assert!(!out.is_empty(), "no committed demos in {}", dir.display());
    out
}

#[test]
fn every_committed_demo_round_trips_through_the_v3_codec() {
    for path in asset_demos() {
        let name = path.file_name().unwrap().to_string_lossy().to_string();
        let original = std::fs::read(&path).unwrap();
        let (h0, body0, codec0) = demo_pack::read(&original)
            .unwrap_or_else(|| panic!("{name}: committed demo does not parse"));
        assert_eq!(
            codec0,
            demo::body_codec(&original),
            "{name}: the codec byte and the parsed codec agree"
        );

        let mut packed = original.clone();
        let stored = demo_pack::pack(&mut packed);
        assert_eq!(stored, packed.len(), "{name}: pack reports the stored length");
        let (h1, body1, codec1) =
            demo_pack::read(&packed).unwrap_or_else(|| panic!("{name}: packed demo does not parse"));
        assert_eq!(codec1, CODEC_V2, "{name}: the codec byte names the codec used");
        assert_eq!(body0, body1, "{name}: the logical body must not change");
        for (what, a, b) in [
            ("frame_count", h0.frame_count, h1.frame_count),
            ("sim_ticks", h0.sim_ticks, h1.sim_ticks),
            ("slot", h0.slot as u32, h1.slot as u32),
            ("layout", h0.layout as u32, h1.layout as u32),
            ("flags", h0.flags as u32, h1.flags as u32),
            (
                "profile_flags",
                h0.profile_flags as u32,
                h1.profile_flags as u32,
            ),
            (
                "look_speed_x",
                h0.look_speed_x as u32,
                h1.look_speed_x as u32,
            ),
            (
                "look_speed_y",
                h0.look_speed_y as u32,
                h1.look_speed_y as u32,
            ),
        ] {
            assert_eq!(a, b, "{name}: {what} changed");
        }
        assert_eq!(h0.world_name, h1.world_name, "{name}: name changed");

        // Packing is idempotent: a second pass must leave the file alone.
        let mut again = packed.clone();
        let stored2 = demo_pack::pack(&mut again);
        assert_eq!(stored2, packed.len(), "{name}: repacking a v3 file");
        assert_eq!(again, packed, "{name}: repacking a v3 file changed bytes");

        // And expanding it gives the verbatim body back.
        let mut back = packed.clone();
        let logical = demo_pack::unpack(&mut back);
        let (_, body2, codec2) =
            demo_pack::read(&back).unwrap_or_else(|| panic!("{name}: unpacked demo does not parse"));
        assert_eq!(codec2, CODEC_NONE);
        assert_eq!(body2, body0, "{name}: unpacked body");
        assert_eq!(logical, demo::HEADER_LEN + body0.len(), "{name}: logical length");
    }
}

#[test]
fn the_demo_bodies_actually_shrink() {
    // A codec that does not pay for itself on real recordings is not worth the
    // card-block accounting; the shipped demos are the evidence that it does.
    // They are stored compressed, so measure against the verbatim expansion.
    let mut verbatim = 0usize;
    let mut stored = 0usize;
    let mut blocks_before = 0usize;
    let mut blocks_after = 0usize;
    for path in asset_demos() {
        let file = std::fs::read(&path).unwrap();
        let mut plain = file.clone();
        let logical = demo_pack::unpack(&mut plain);
        verbatim += logical;
        stored += file.len();
        blocks_before += demo::blocks_for_len(logical);
        blocks_after += demo::blocks_for_len(file.len());
    }
    assert!(
        stored * 100 < verbatim * 75,
        "v3 packed the shipped demos from {verbatim} to {stored} bytes"
    );
    assert!(
        blocks_after < blocks_before,
        "v3 saved {blocks_before} -> {blocks_after} card blocks"
    );
    assert_eq!(
        (verbatim, stored, blocks_before, blocks_after),
        (161_388, 103_193, 24, 17),
        "the committed demo sizes changed: re-measure docs/MEGA-EDITS.md"
    );
}

/// The console proves a take by comparing as it decodes; that has to accept
/// what the card's reader decodes to the take, and nothing else.
#[test]
fn the_comparing_decoder_agrees_with_the_cards_reader() {
    use demo_pack::{fastlz, fastlz_v2};
    let (mut same, mut refused) = (0, 0);
    for path in asset_demos() {
        let (_, body, _) = demo_pack::read(&std::fs::read(&path).unwrap()).unwrap();
        let mut packed = vec![0u8; fastlz_v2::v2_bound(body.len())];
        let mut t = fastlz::Tables::new();
        let n = fastlz_v2::compress_v2_stream(&body, &mut packed, &mut t).unwrap();
        packed.truncate(n);
        let mut back = vec![0u8; body.len()];
        let mut check = |packed: &[u8]| {
            let got = psx_mc::v2::decompress(packed, &mut back);
            let want = got == Some(body.len()) && back == body;
            assert_eq!(fastlz_v2::v2_decodes_to(packed, &body), want);
            want
        };
        assert!(check(&packed), "{}", path.display());
        assert!(!check(&packed[..n - 2]));
        // One bit flipped, all through the header and the stream.
        for k in 0..400usize {
            let at = if k < 200 { k % 151 } else { k * 7919 % n };
            packed[at] ^= 1 << (k % 8);
            if check(&packed) { same += 1 } else { refused += 1 }
            packed[at] ^= 1 << (k % 8);
        }
        // The same stream against a take one byte different.
        let mut other = body.clone();
        for at in [0, body.len() / 2, body.len() - 1] {
            other[at] ^= 1;
            assert!(!fastlz_v2::v2_decodes_to(&packed, &other));
            other[at] ^= 1;
        }
        assert!(!fastlz_v2::v2_decodes_to(&packed, &body[..body.len() - 1]));
    }
    println!("flips: {same} harmless, {refused} refused");
    assert!(refused > 1000);
}
