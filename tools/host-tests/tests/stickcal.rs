//! The stick calibration's arithmetic (game/src/stickcal.rs).
#[path = "../../../game/src/stickcal.rs"]
mod stickcal;
use stickcal::*;

#[test]
fn every_worn_pad_ends_up_even() {
    for rest in 72..=184u8 {
        for lo in (0..=rest - 56).step_by(5) {
            for hi in (rest as u16 + 56..=255).step_by(5) {
                let (r, a, b) = ([rest; 4], [lo; 4], [hi as u8; 4]);
                let Some(cal) = measured(&r, &a, &b) else { continue };
                assert_ne!(cal, NONE);
                for axis in 0..AXES {
                    assert!(correct(&cal, axis, rest).abs() <= 9, "rest {rest} {lo} {hi}");
                    let (l, h) = (correct(&cal, axis, lo), correct(&cal, axis, hi as u8));
                    // 71 is the shortest reach the record holds.
                    let short = (rest - lo).min(hi as u8 - rest) < 76;
                    assert!(short || (l == -127 && h == 127), "{rest} {lo} {hi}: {l} {h}");
                }
            }
        }
    }
}

#[test]
fn axes_and_sides_do_not_mix() {
    let cal = measured(&[128, 100, 150, 128], &[0, 10, 40, 30], &[255, 200, 255, 220]).unwrap();
    for (axis, lo, hi, rest) in [(0, 0, 255, 128), (1, 10, 200, 100), (2, 40, 255, 150), (3, 30, 220, 128)] {
        assert_eq!(correct(&cal, axis, lo), -127);
        assert_eq!(correct(&cal, axis, hi), 127);
        assert!(correct(&cal, axis, rest).abs() <= 6);
    }
}

#[test]
fn a_stick_that_was_not_pushed_is_refused() {
    assert_eq!(measured(&[128; 4], &[0; 4], &[255, 255, 160, 255]), None);
    assert_eq!(measured(&[128; 4], &[128; 4], &[128; 4]), None);
}

#[test]
fn a_perfect_pad_is_left_nearly_alone() {
    let cal = measured(&[128; 4], &[0; 4], &[255; 4]).unwrap();
    for raw in 0..=255u8 {
        assert!((correct(&cal, 2, raw) - (raw as i16 - 128)).abs() <= 1);
    }
}
