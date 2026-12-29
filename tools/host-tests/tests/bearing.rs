//! Bearings on the experience bar and lodestone tags (game/src/bearing.rs).
#[path = "../../../game/src/bearing.rs"]
mod bearing;
use bearing::*;

#[test]
fn ahead_beside_behind_at_any_distance() {
    // Yaw 0 looks along +z, +x is to the right.
    for far in [64, 5_000, 131_072, 131_073, 4_000_000] {
        assert_eq!(along(0, far, 0, 4096), 0);
        assert!((along(far, far, 0, 4096) - 128).abs() <= 1);
        assert!((along(-far, far, 0, 4096) + 128).abs() <= 1);
        assert_eq!(along(far, -far, 0, 4096), 256);
        assert_eq!(along(-far, -far, 0, 4096), -256);
        // Turned a quarter, +x is ahead.
        assert_eq!(along(far, 0, 4096, 0), 0);
    }
    assert_eq!(along(0, 0, 0, 4096), 256);
}

#[test]
fn tags_are_never_none_and_rarely_shared() {
    let mut seen = vec![0u32; 65536];
    let mut n = 0u32;
    for d in 0..3u8 {
        for x in -40..40 {
            for z in -40..40 {
                for y in [4, 5, 60] {
                    seen[tag(d, x * 7, y, z * 5) as usize] += 1;
                    n += 1;
                }
            }
        }
    }
    assert_eq!(seen[0], 0);
    let even = n / 65536;
    assert!(seen.iter().all(|&c| c < even * 4 + 8), "{n} places bunch up");
}
