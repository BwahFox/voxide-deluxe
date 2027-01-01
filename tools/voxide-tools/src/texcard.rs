//! Put a classic Minecraft texture pack on a memory card for `CARD TEXTURES` in
//! the game's options (`game/src/texpack.rs` has the format).
//!
//! The pictures stay the player's own: this reads a pack they have and writes a
//! card image. Neither belongs in the repository or on the disc.

use crate::{inflate, png};
use psx_mc::{Card, RamCard, SaveIcon};
use std::path::Path;

/// The pack's file on the card, as the game looks for it.
pub const CARD_FILE: &str = "BESLES-00000VOXTEX1";
/// `tex::TILE_COUNT`.
pub const TILES: usize = 143;

/// Where a picture comes from.
#[derive(Clone, Copy)]
enum Source {
    /// A cell of `terrain.png`, counted along the rows of sixteen.
    Terrain(usize),
    /// The same of `gui/items.png`.
    Item(usize),
    /// A mob's face, and a piece of its body: file, then where the two are on a
    /// 64 wide skin. The game draws every body with one speckled tile in the first
    /// four colours of the face, so those have to be the body's.
    Skin(&'static str, Rect, Rect),
}
use Source::{Item, Skin, Terrain};

/// x, y, width and height.
type Rect = (usize, usize, usize, usize);

/// What is done to a picture on the way.
#[derive(Clone, Copy, PartialEq)]
enum Do {
    Nothing,
    /// The pack has it grey, for the game to paint in the colour of the climate.
    Grass,
    Leaves,
    /// This game paints it in the colour of its material.
    Grey,
    /// Classic water is worked out by the game; its picture is a place holder.
    Water,
    /// Only the lines of a crack.
    Crack,
    /// Colours in the order the dyed kinds expect: a ramp, then the darkest.
    Wool,
}

/// (tile of `game/src/tex.rs`, picture, change). What classic Minecraft has no
/// picture for keeps the built-in one.
const MAP: &[(usize, Source, Do)] = &[
    (0, Terrain(0), Do::Grass),
    (1, Terrain(3), Do::Nothing),
    (2, Terrain(2), Do::Nothing),
    (3, Terrain(1), Do::Nothing),
    (4, Terrain(21), Do::Nothing),
    (5, Terrain(20), Do::Nothing),
    (6, Terrain(53), Do::Leaves),
    (7, Terrain(18), Do::Nothing),
    (8, Terrain(222), Do::Water),
    (9, Terrain(34), Do::Nothing),
    (10, Terrain(33), Do::Nothing),
    (11, Terrain(32), Do::Nothing),
    (12, Terrain(50), Do::Nothing),
    (13, Terrain(238), Do::Nothing),
    (14, Terrain(66), Do::Nothing),
    (15, Terrain(68), Do::Nothing),
    (16, Terrain(16), Do::Nothing),
    (17, Terrain(4), Do::Nothing),
    (18, Terrain(64), Do::Wool),
    (19, Terrain(8), Do::Nothing),
    (20, Terrain(7), Do::Nothing),
    (23, Skin("pig", (8, 8, 8, 8), (36, 16, 10, 16)), Do::Nothing),
    (24, Skin("cow", (6, 6, 8, 8), (28, 14, 12, 18)), Do::Nothing),
    (27, Skin("zombie", (8, 8, 8, 8), (20, 20, 8, 12)), Do::Nothing),
    (28, Skin("skeleton", (8, 8, 8, 8), (20, 20, 8, 12)), Do::Nothing),
    (29, Skin("creeper", (8, 8, 8, 8), (20, 20, 8, 12)), Do::Nothing),
    (30, Skin("spider", (40, 12, 8, 8), (12, 24, 10, 8)), Do::Nothing),
    (33, Terrain(70), Do::Nothing),
    (34, Terrain(72), Do::Nothing),
    (35, Terrain(91), Do::Nothing),
    (36, Terrain(95), Do::Nothing),
    (37, Terrain(15), Do::Nothing),
    (38, Terrain(12), Do::Nothing),
    (39, Terrain(13), Do::Nothing),
    (42, Terrain(37), Do::Nothing),
    (43, Terrain(103), Do::Nothing),
    (44, Terrain(104), Do::Nothing),
    (45, Terrain(105), Do::Nothing),
    (49, Skin("ghast", (16, 16, 16, 16), (16, 16, 16, 16)), Do::Nothing),
    (54, Terrain(241), Do::Crack),
    (55, Terrain(244), Do::Crack),
    (56, Terrain(247), Do::Crack),
    (57, Terrain(249), Do::Crack),
    (58, Terrain(27), Do::Nothing),
    (59, Terrain(43), Do::Nothing),
    (60, Terrain(59), Do::Nothing),
    (61, Item(98), Do::Grey),
    (62, Item(114), Do::Grey),
    (63, Item(82), Do::Grey),
    (64, Item(66), Do::Grey),
    (65, Item(7), Do::Nothing),
    (66, Item(23), Do::Nothing),
    (67, Item(53), Do::Nothing),
    (68, Item(8), Do::Nothing),
    (70, Item(40), Do::Nothing),
    (71, Item(37), Do::Nothing),
    (72, Item(87), Do::Nothing),
    (73, Item(88), Do::Nothing),
    (74, Item(41), Do::Nothing),
    (75, Item(9), Do::Nothing),
    (76, Item(18), Do::Grey),
    (77, Item(21), Do::Nothing),
    (80, Item(74), Do::Nothing),
    (81, Item(75), Do::Nothing),
    (82, Item(76), Do::Nothing),
    (83, Terrain(80), Do::Nothing),
    (84, Item(5), Do::Nothing),
    (92, Item(56), Do::Nothing),
    (93, Item(27), Do::Nothing),
    (94, Item(25), Do::Nothing),
    (95, Item(69), Do::Nothing),
    (102, Terrain(44), Do::Nothing),
    (107, Terrain(49), Do::Nothing),
    (110, Item(2), Do::Grey),
    (111, Item(34), Do::Grey),
    (112, Item(50), Do::Grey),
    (113, Terrain(97), Do::Nothing),
    (114, Terrain(81), Do::Nothing),
    (120, Terrain(80), Do::Nothing),
    (121, Terrain(99), Do::Nothing),
    (122, Terrain(115), Do::Nothing),
    (123, Terrain(83), Do::Nothing),
    (124, Terrain(96), Do::Nothing),
    (125, Terrain(99), Do::Nothing),
    (126, Terrain(74), Do::Nothing),
    (128, Item(136), Do::Nothing),
    (129, Item(135), Do::Nothing),
    (130, Terrain(128), Do::Nothing),
    (131, Terrain(44), Do::Nothing),
    (141, Item(54), Do::Nothing),
    (142, Item(89), Do::Nothing),
];

/// A tile as the card file has it: 16 colours and 256 texels.
type Tile = ([u16; 16], [u8; 256]);
type Rgba = [u8; 4];

fn luma(c: Rgba) -> u32 {
    (u32::from(c[0]) * 77 + u32::from(c[1]) * 150 + u32::from(c[2]) * 29) >> 8
}

/// Cut a 16x16 picture out of `image`, from the square at (x, y), with the whole
/// image `across` units wide. Bigger packs lose texels, small skins double them.
fn cut_out(image: &png::Image, across: usize, (x, y, w, h): Rect) -> Option<Vec<Rgba>> {
    let unit = |v2: usize| v2 * image.width / (across * 32);
    let mut out = Vec::with_capacity(256);
    for j in 0..16 {
        for i in 0..16 {
            let (px, py) = (unit(32 * x + (2 * i + 1) * w), unit(32 * y + (2 * j + 1) * h));
            if px >= image.width || py >= image.height {
                return None;
            }
            out.push(image.rgba[py * image.width + px]);
        }
    }
    Some(out)
}

fn change(pixels: &mut [Rgba], how: Do, tint: [u8; 3]) {
    let (lo, hi) = pixels.iter().map(|c| luma(*c)).fold((255, 0), |(a, b), l| (a.min(l), b.max(l)));
    for c in pixels.iter_mut() {
        let l = luma(*c);
        match how {
            Do::Nothing | Do::Wool => {}
            Do::Grass | Do::Leaves => {
                for (v, t) in c.iter_mut().zip(tint) {
                    *v = (u32::from(*v) * u32::from(t) / 255) as u8;
                }
            }
            Do::Grey => *c = [l as u8, l as u8, l as u8, c[3]],
            Do::Water => {
                let t = (l - lo) * 255 / (hi - lo).max(1);
                *c = [(32 + t / 8) as u8, (50 + t / 4) as u8, 255, 255];
            }
            Do::Crack => {
                if l >= 100 {
                    c[3] = 0;
                }
            }
        }
    }
}

fn fives(c: Rgba) -> [i32; 3] {
    [c[0], c[1], c[2]].map(|v| (i32::from(v) * 31 + 127) / 255)
}

/// The four shades the game speckles a mob's body with: its usual colour, two
/// darker ones and a lighter one. They stay near each other, as spots of a skin
/// (a cow's) would only be noise in that speckle.
fn hide(body: &[Rgba]) -> [[i32; 3]; 4] {
    let mut by_light: Vec<Rgba> = body.iter().copied().filter(|c| c[3] >= 128).collect();
    if by_light.is_empty() {
        return [[16; 3]; 4];
    }
    by_light.sort_by_key(|c| luma(*c));
    let n = by_light.len();
    let middle = &by_light[n * 3 / 10..(n * 7 / 10).max(n * 3 / 10 + 1)];
    let base = [0, 1, 2].map(|k| middle.iter().map(|c| u32::from(c[k])).sum::<u32>() / middle.len() as u32);
    let light = luma([base[0] as u8, base[1] as u8, base[2] as u8, 255]).max(1);
    let shade = |at: usize, least: u32, most: u32| {
        let part = (luma(by_light[n * at / 100]) * 100 / light).clamp(least, most);
        let [r, g, b] = base.map(|v| (v * part / 100).min(255) as u8);
        fives([r, g, b, 255])
    };
    [shade(50, 100, 100), shade(30, 88, 94), shade(10, 78, 86), shade(85, 106, 114)]
}

/// The nearest 16 colours (15 and a see-through one) to a picture's own. `first`
/// are colours it has to begin with.
fn reduce(pixels: &[Rgba], first: &[[i32; 3]], wool: bool) -> Tile {
    let holes = first.is_empty() && pixels.iter().any(|c| c[3] < 128);
    let limit = if holes { 15 } else { 16 };
    let mut seen: Vec<([i32; 3], i32)> = Vec::new();
    for c in pixels.iter().filter(|c| c[3] >= 128) {
        let c = fives(*c);
        match seen.iter_mut().find(|s| s.0 == c) {
            Some(s) => s.1 += 1,
            None => seen.push((c, 1)),
        }
    }
    let far = |a: [i32; 3], b: [i32; 3]| 3 * (a[0] - b[0]).pow(2) + 6 * (a[1] - b[1]).pow(2) + (a[2] - b[2]).pow(2);
    // Start from the commonest, then always the one worst served; then settle.
    seen.sort_by_key(|s| (-s.1, s.0));
    let mut chosen = first.to_vec();
    while chosen.len() < limit.min(first.len() + seen.len()) {
        let worst = seen
            .iter()
            .max_by_key(|s| chosen.iter().map(|c| far(*c, s.0)).min().unwrap_or(i32::MAX / 4096) * s.1.min(8))
            .map(|s| s.0);
        chosen.extend(worst);
    }
    let nearest = |chosen: &[[i32; 3]], c: [i32; 3]| (0..chosen.len()).min_by_key(|i| far(chosen[*i], c)).unwrap_or(0);
    for _ in 0..12 {
        let mut sums = vec![([0; 3], 0); chosen.len()];
        for (c, n) in &seen {
            let s = &mut sums[nearest(&chosen, *c)];
            (0..3).for_each(|k| s.0[k] += c[k] * n);
            s.1 += n;
        }
        for (c, (sum, n)) in chosen.iter_mut().zip(sums).skip(first.len()) {
            if n > 0 {
                *c = sum.map(|v| (v + n / 2) / n);
            }
        }
    }
    if wool {
        chosen.sort_by_key(|c| c[0] * 77 + c[1] * 150 + c[2] * 29);
        while chosen.len() < limit {
            chosen.push(chosen[chosen.len() - 1]);
        }
        chosen.rotate_left(1); // the darkest last
    }
    let start = usize::from(holes);
    let mut palette = [0u16; 16];
    for (i, c) in chosen.iter().enumerate() {
        let v = (c[0] | c[1] << 5 | c[2] << 10) as u16;
        // All zero is see-through on a PlayStation, so black is nearly black.
        palette[start + i] = if v == 0 { 1 | 1 << 5 | 1 << 10 } else { v };
    }
    let mut texels = [0u8; 256];
    for (t, c) in texels.iter_mut().zip(pixels) {
        if c[3] >= 128 {
            *t = (start + nearest(&chosen, fives(*c))) as u8;
        }
    }
    (palette, texels)
}

/// The card file of a pack. `picture` gives an image of it by name; what it does
/// not have is left out. Also tells how many tiles there are in it.
pub fn build(picture: impl Fn(&str) -> Option<png::Image>) -> Result<(Vec<u8>, usize), String> {
    let terrain = picture("terrain.png").ok_or("no terrain.png in there: is it a classic texture pack?")?;
    let items = picture("gui/items.png");
    // The colour of the plains.
    let climate = |name: &str, else_: [u8; 3]| {
        let c = picture(name).and_then(|i| i.rgba.get(173 * i.width + 51).copied());
        c.map_or(else_, |c| [c[0], c[1], c[2]])
    };
    let (grass, leaves) =
        (climate("misc/grasscolor.png", [145, 189, 89]), climate("misc/foliagecolor.png", [119, 171, 47]));
    let mut tiles: Vec<Option<Tile>> = vec![None; TILES];
    for &(tile, from, how) in MAP {
        let mut first = Vec::new();
        let cut = match from {
            Terrain(n) => cut_out(&terrain, 256, (n % 16 * 16, n / 16 * 16, 16, 16)),
            Item(n) => items.as_ref().and_then(|i| cut_out(i, 256, (n % 16 * 16, n / 16 * 16, 16, 16))),
            Skin(name, face, body) => picture(&format!("mob/{name}.png")).and_then(|i| {
                first = hide(&cut_out(&i, 64, body)?).to_vec();
                cut_out(&i, 64, face)
            }),
        };
        let Some(mut pixels) = cut.filter(|p| p.iter().any(|c| c[3] >= 128)) else { continue };
        change(&mut pixels, how, if how == Do::Leaves { leaves } else { grass });
        tiles[tile] = Some(reduce(&pixels, &first, how == Do::Wool));
    }
    let mut out = b"VXTP\x01".to_vec();
    out.extend([TILES as u8, 0, 0]);
    let mut bits = vec![0u8; TILES.div_ceil(32) * 4];
    for (t, _) in tiles.iter().enumerate().filter(|t| t.1.is_some()) {
        bits[t / 8] |= 1 << (t % 8);
    }
    out.extend(bits);
    for (palette, texels) in tiles.iter().flatten() {
        out.extend(palette.iter().flat_map(|c| c.to_le_bytes()));
        out.extend(texels.chunks(2).map(|p| p[0] | p[1] << 4));
    }
    Ok((out, tiles.iter().flatten().count()))
}

/// One file of a zip or jar.
pub fn unzip(zip: &[u8], name: &str) -> Option<Vec<u8>> {
    let two = |at: usize| Some(usize::from(u16::from_le_bytes(zip.get(at..at + 2)?.try_into().ok()?)));
    let four = |at: usize| Some(u32::from_le_bytes(zip.get(at..at + 4)?.try_into().ok()?) as usize);
    let end = (0..=zip.len().checked_sub(22)?).rev().find(|&i| zip[i..].starts_with(b"PK\x05\x06"))?;
    let mut at = four(end + 16)?;
    for _ in 0..two(end + 10)? {
        let (how, packed, called) = (two(at + 10)?, four(at + 20)?, two(at + 28)?);
        if zip.get(at + 46..at + 46 + called)? == name.as_bytes() {
            let head = four(at + 42)?;
            let from = head + 30 + two(head + 26)? + two(head + 28)?;
            let data = zip.get(from..from + packed)?;
            return match how {
                0 => Some(data.to_vec()),
                8 => inflate::inflate(data).ok(),
                _ => None,
            };
        }
        at += 46 + called + two(at + 30)? + two(at + 32)?;
    }
    None
}

/// Put the pack at `from` (a folder, or a zip or jar) on the card image at `card`,
/// which is made if there is none. What else is on it stays. Returns what to say.
pub fn run(from: &Path, card: &Path) -> Result<String, String> {
    let zip = if from.is_dir() { None } else { Some(std::fs::read(from).map_err(|e| format!("{}: {e}", from.display()))?) };
    let (file, tiles) = build(|name| {
        let bytes = match &zip {
            Some(zip) => unzip(zip, name)?,
            None => std::fs::read(from.join(name)).ok()?,
        };
        png::decode(&bytes).map_err(|e| eprintln!("{name} left out: {e}")).ok()
    })?;
    let mut disk = if card.exists() {
        let image = std::fs::read(card).map_err(|e| format!("{}: {e}", card.display()))?;
        Card::new(RamCard::from_image(&image).map_err(|e| format!("{}: not a card image: {e:?}", card.display()))?)
    } else {
        let mut new = Card::new(RamCard::new());
        new.format().map_err(|e| format!("{e:?}"))?;
        new
    };
    // The grass block's side is the picture the card manager shows.
    let side = file.get(8 + 20 + 160..8 + 20 + 320).ok_or("no grass in the pack")?;
    let mut colours = [0u16; 16];
    for (c, b) in colours.iter_mut().zip(side[..32].chunks(2)) {
        *c = u16::from_le_bytes([b[0], b[1]]);
    }
    let mut pixels = [0u8; 128];
    pixels.copy_from_slice(&side[32..]);
    disk.write_with_icon(CARD_FILE, "VoXide textures", &file, &SaveIcon::new(colours, pixels)).map_err(|e| match e {
        psx_mc::Error::NoSpace => "no room on that card: a pack takes two or three free blocks".to_string(),
        e => format!("could not write to the card: {e:?}"),
    })?;
    // Written beside and moved over, so that a card with saves is never half written.
    let beside = card.with_extension("new");
    std::fs::write(&beside, disk.device().image()).map_err(|e| format!("{}: {e}", beside.display()))?;
    std::fs::rename(&beside, card).map_err(|e| format!("{}: {e}", card.display()))?;
    Ok(format!("{tiles} of {TILES} pictures, {} bytes, on {}", file.len(), card.display()))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn image(width: usize, height: usize, f: impl Fn(usize, usize) -> Rgba) -> png::Image {
        let rgba = (0..width * height).map(|i| f(i % width, i / width)).collect();
        png::Image { width, height, rgba }
    }

    #[test]
    fn a_pack_goes_on_a_card_and_comes_back() {
        // Every cell its own shade, with a hole in the corner.
        let sheet = |name: &str| {
            (name == "terrain.png").then(|| {
                image(256, 256, |x, y| [(x / 16 * 16) as u8, (y / 16 * 16) as u8, (x % 16 * 16) as u8, if x % 16 + y % 16 == 0 { 0 } else { 255 }])
            })
        };
        let (file, n) = build(sheet).unwrap();
        assert_eq!(n, MAP.iter().filter(|m| matches!(m.1, Terrain(_))).count());
        assert_eq!(file.len(), 8 + 20 + n * 160);
        let mut card = Card::new(RamCard::new());
        card.format().unwrap();
        card.write(CARD_FILE, "t", &file).unwrap();
        let mut back = vec![0; 30_000];
        assert_eq!(card.read(CARD_FILE, &mut back).unwrap(), file.len());
        assert_eq!(back[..file.len()], file[..]);
        // Dirt, the third tile: cell 2 of the first row.
        let dirt = &file[28 + 2 * 160..28 + 3 * 160];
        assert_eq!(dirt[32] & 15, 0, "the hole");
        assert_eq!(dirt[..2], [0, 0], "is see-through");
        let c = dirt[32] >> 4;
        let c = u16::from_le_bytes([dirt[2 * c as usize], dirt[2 * c as usize + 1]]);
        assert_eq!((c & 31, c >> 5 & 31), (4, 0));
    }

    #[test]
    fn a_mob_begins_with_four_near_shades_of_its_body() {
        // A black and white face on a pink body with a few black spots.
        let sheet = |name: &str| match name {
            "terrain.png" => Some(image(256, 256, |_, _| [9, 9, 9, 255])),
            "mob/pig.png" => Some(image(64, 32, |x, y| match (x, y) {
                (8..=15, 8..=15) => [[0, 0, 0, 255], [255, 255, 255, 255]][(x + y) % 2],
                (x, y) if x % 7 == 0 && y % 5 == 0 => [0, 0, 0, 255],
                (x, _) => [240 - (x % 3) as u8 * 8, 150, 160, 255],
            })),
            _ => None,
        };
        let (file, n) = build(sheet).unwrap();
        let pig = MAP.iter().filter(|m| m.0 < 23 && matches!(m.1, Terrain(_))).count();
        assert!(pig < n);
        let pig = &file[28 + pig * 160..];
        let shade = |i: usize| u16::from_le_bytes([pig[2 * i], pig[2 * i + 1]]);
        for i in 0..4 {
            let (r, g) = (shade(i) & 31, shade(i) >> 5 & 31);
            assert!((22..=31).contains(&r) && (13..=21).contains(&g), "shade {i} is {r} {g}");
        }
        assert!(shade(2) < shade(0) && shade(0) < shade(3));
    }

    #[test]
    fn black_is_not_see_through_and_few_colours_stay_exact() {
        let px: Vec<Rgba> = (0..256).map(|i| if i % 3 == 0 { [0, 0, 0, 255] } else { [(i % 14 * 8) as u8, 99, 200, 255] }).collect();
        let (palette, texels) = reduce(&px, &[], false);
        for (t, c) in texels.iter().zip(&px) {
            let got = palette[usize::from(*t)];
            assert_ne!(got, 0);
            if c[2] != 0 {
                assert_eq!(i32::from(got & 31), (i32::from(c[0]) * 31 + 127) / 255);
            }
        }
    }
}
