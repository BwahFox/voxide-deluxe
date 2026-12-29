//! A pad's own stick calibration: where each stick rests and how far it reaches
//! to each side. Plain arithmetic, no game state (tools/host-tests runs it);
//! calibrate.rs is the screen that measures.
//!
//! Five bytes of the settings record hold it. An axis' centre is a signed nibble
//! in steps of 8 counts from 128; a side's reach is three bits, 127 less 8 a
//! step. Reach is rounded down, so a full push is always a full push.

pub type Cal = [u8; 5];
/// Not calibrated: the centre is found at the start and the reach is 127.
pub const NONE: Cal = [0; 5];
/// Left x, left y, right x, right y.
pub const AXES: usize = 4;
/// Every side has to reach this far before a measurement counts.
pub const LEAST: i16 = 50;

fn centre(cal: &Cal, axis: usize) -> i16 {
    let n = (cal[(axis >> 1) & 1] >> ((axis & 1) * 4)) & 15;
    128 + ((n as i16 ^ 8) - 8) * 8
}

fn reaches(cal: &Cal) -> u32 {
    cal[2] as u32 | (cal[3] as u32) << 8 | (cal[4] as u32) << 16
}

fn reach(cal: &Cal, axis: usize, up: bool) -> i16 {
    127 - ((reaches(cal) >> (axis * 6 + up as usize * 3)) & 7) as i16 * 8
}

/// From the rest position and the furthest readings. None if a side was not
/// pushed far enough.
pub fn measured(rest: &[u8; AXES], min: &[u8; AXES], max: &[u8; AXES]) -> Option<Cal> {
    let mut cal = NONE;
    let mut bits = 0u32;
    for a in 0..AXES {
        let steps = ((rest[a] as i16 - 128 + 4) >> 3).clamp(-8, 7);
        cal[a >> 1] |= ((steps & 15) as u8) << ((a & 1) * 4);
        let c = 128 + steps * 8;
        for (up, r) in [(0, c - min[a] as i16), (1, max[a] as i16 - c)] {
            if r < LEAST {
                return None;
            }
            let less = ((127 - r + 7) >> 3).clamp(0, 7);
            bits |= (less as u32) << (a * 6 + up * 3);
        }
    }
    // A perfect pad has to differ from no calibration.
    if bits == 0 && cal == NONE {
        bits = 1;
    }
    (cal[2], cal[3], cal[4]) = (bits as u8, (bits >> 8) as u8, (bits >> 16) as u8);
    Some(cal)
}

/// A reading as counts from the centre, -127 to 127 whatever the pad reaches.
pub fn correct(cal: &Cal, axis: usize, raw: u8) -> i16 {
    let d = raw as i32 - centre(cal, axis) as i32;
    (d * 127 / reach(cal, axis, d > 0) as i32).clamp(-127, 127) as i16
}
