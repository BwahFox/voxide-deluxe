//! Directions for the marks on the experience bar (compass.rs, avatar.rs) and
//! the number that ties a compass to its lodestone. No game state: the host
//! tests run it.

/// Where something `dx`, `dz` world units away lies for eyes turned by `sin`,
/// `cos` (4.12): -256 is hard left, 0 ahead, 256 hard right. All that is behind
/// is at the end one would turn to.
pub fn along(mut dx: i32, mut dz: i32, sin: i32, cos: i32) -> i32 {
    // Far apart the turn below would not fit 32 bits.
    if dx.abs() > 1 << 17 || dz.abs() > 1 << 17 {
        (dx, dz) = (dx >> 8, dz >> 8);
    }
    let x = (dx * cos - dz * sin) >> 12;
    let z = (dx * sin + dz * cos) >> 12;
    if z > 0 {
        (x << 8) / (x.abs() + z)
    } else if x < 0 {
        -256
    } else {
        256
    }
}

/// What a compass keeps of its lodestone's place: never 0, which is a compass
/// that has none.
pub fn tag(dim: u8, x: i32, y: i32, z: i32) -> u16 {
    let mut h = (x as u32).wrapping_mul(0x9E37_79B1);
    h = (h ^ h >> 15).wrapping_add(z as u32).wrapping_mul(0x85EB_CA6B);
    h = (h ^ h >> 13).wrapping_add(y as u32 | (dim as u32) << 8).wrapping_mul(0xC2B2_AE35);
    ((h >> 16) as u16).max(1)
}
