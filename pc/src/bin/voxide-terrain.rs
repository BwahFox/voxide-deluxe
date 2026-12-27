//! voxide-terrain: look at what the generator actually makes.
//!
//!   voxide-terrain map out.png [--seed N] [--blocks N] [--scale PX]
//!                              [--origin X,Z] [--shape NAME] [--flat|--sky]
//!   voxide-terrain view out.png --from X,Y,Z --look X,Y,Z [--seed N]
//!                              [--eye X,Z] [--radius N] [--size WxH]
//!                              [--fov DEG] [--shape NAME] [--flat|--sky]
//!
//! Both call `terrain::height_at`/`biome_at` -- the game's own generator -- and
//! colour each column with `terrain::top_block`, the block `gen_column` really
//! places on top, so what you see is the world the seed makes and not an
//! artist's idea of it. `--shape` renders one of the 1.3 retune candidates
//! (`current` is what the game builds) so two generator revisions can be
//! compared through the same camera.
//!
//! `map` is a top-down shaded relief; `view` is a software-rasterised 3D still
//! from any camera, with no chunk streaming, no fog wall and no draw-distance
//! limit: the only cost is the radius you ask for. `view` is deliberately not
//! interactive -- it needs no window, no GPU and no driver, so it runs over
//! ssh or in a build log and produces the same pixels every time.
//!
//! `map` also prints what "easier to build on" means in numbers: adjacent
//! column steps, and the share of 8x8 footprints within three blocks of level.

use std::process::ExitCode;
use std::thread;

use voxide_pc::mode::{self, FLAG_FLAT, FLAG_SKY};
use voxide_pc::terrain::{self, SEA};
use voxide_pc::{GRASS, SAND, SNOW, STONE};

const USAGE: &str = "usage:
  voxide-terrain map OUT.png [--seed N] [--blocks N] [--scale PX] [--origin X,Z] [--flat|--sky]
  voxide-terrain view OUT.png --from X,Y,Z --look X,Y,Z [--seed N] [--radius N]
                              [--size WxH] [--fov DEG] [--haze F] [--haze-from F] [--flat|--sky]

map   shaded top-down relief over a square of blocks, plus the numbers that say
      how buildable it is (adjacent steps, 8x8 footprints within 3 blocks).
view  a software-rasterised 3D still from any camera: no chunk streaming, no fog
      wall, no draw distance. Cost is the radius you ask for and nothing else.
      --radius is the half-width sampled around --look; --haze 0 turns the
      distance wash off entirely.";

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    match args.first().map(String::as_str) {
        Some("map") => cmd_map(&args[1..]),
        Some("view") => cmd_view(&args[1..]),
        Some("-h" | "--help" | "help") | None => {
            println!("{USAGE}");
            ExitCode::SUCCESS
        }
        Some(other) => {
            eprintln!("voxide-terrain: unknown command {other:?}\n{USAGE}");
            ExitCode::FAILURE
        }
    }
}

/// `--shape current|calm|middle|open`: the 1.3 retune candidates (see
/// `terrain::set_shape`). `current` is what the game builds.
fn parse_shape(arg: Option<&String>) -> Option<u8> {
    match arg.map(String::as_str) {
        Some("current") => Some(0),
        Some("calm") => Some(1),
        Some("middle") => Some(2),
        Some("open") => Some(3),
        Some("ranges") => Some(4),
        Some("grand") => Some(5),
        Some("alpine") => Some(6),
        Some("wild") => Some(7),
        Some("crags") => Some(8),
        _ => None,
    }
}

fn fail(msg: &str) -> ExitCode {
    eprintln!("voxide-terrain: {msg}\n{USAGE}");
    ExitCode::FAILURE
}

/// The generator reads the shared mode flags for flat/sky worlds.
fn set_mode(flat: bool, sky: bool) {
    let mut flags = 0;
    if flat {
        flags |= FLAG_FLAT;
    }
    if sky {
        flags |= FLAG_SKY;
    }
    mode::apply_flags(flags);
}

// --- the sampled ground ------------------------------------------------------

/// Height and biome of an `n`x`n` block square, rows spread over the cores.
struct Ground {
    ox: i32,
    oz: i32,
    n: usize,
    h: Vec<i32>,
    b: Vec<u8>,
}

impl Ground {
    fn sample(seed: i32, ox: i32, oz: i32, n: usize) -> Ground {
        let mut g = Ground {
            ox,
            oz,
            n,
            h: vec![0; n * n],
            b: vec![0; n * n],
        };
        let threads = thread::available_parallelism()
            .map(|v| v.get())
            .unwrap_or(1)
            .clamp(1, 16);
        let per = n.div_ceil(threads);
        let rows: Vec<usize> = (0..n).collect();
        let (h, b) = (&mut g.h, &mut g.b);
        let span = per * n;
        thread::scope(|s| {
            let pairs = rows
                .chunks(per)
                .zip(h.chunks_mut(span))
                .zip(b.chunks_mut(span));
            for ((row0, hc), bc) in pairs {
                s.spawn(move || {
                    for (i, &row) in row0.iter().enumerate() {
                        let wz = oz + row as i32;
                        for col in 0..n {
                            let hh = terrain::height_at(seed, ox + col as i32, wz);
                            let at = i * n + col;
                            hc[at] = hh;
                            bc[at] = terrain::biome_at(seed, ox + col as i32, wz, hh);
                        }
                    }
                });
            }
        });
        g
    }

    /// Height at a grid vertex, clamped at the sampled edge.
    fn h_at(&self, x: i32, z: i32) -> i32 {
        let x = (x - self.ox).clamp(0, self.n as i32 - 1) as usize;
        let z = (z - self.oz).clamp(0, self.n as i32 - 1) as usize;
        self.h[z * self.n + x]
    }

    fn b_at(&self, x: i32, z: i32) -> u8 {
        let x = (x - self.ox).clamp(0, self.n as i32 - 1) as usize;
        let z = (z - self.oz).clamp(0, self.n as i32 - 1) as usize;
        self.b[z * self.n + x]
    }

    /// Colour of the block on top of a column: the same rule `gen_column`
    /// uses, so a "mountain" is grass until it is tall enough to snow.
    fn surface(&self, x: i32, z: i32) -> (f32, f32, f32) {
        let h = self.h_at(x, z);
        let bm = self.b_at(x, z);
        if h < SEA {
            // The sea floor: sand, seen through the water.
            return (168.0, 158.0, 122.0);
        }
        match terrain::top_block(bm, h) {
            SAND => (222.0, 210.0, 158.0),
            SNOW => (232.0, 238.0, 246.0),
            STONE => (136.0, 132.0, 126.0),
            GRASS => (104.0, 166.0, 66.0),
            _ => (104.0, 166.0, 66.0),
        }
    }
}

// --- map ---------------------------------------------------------------------

fn cmd_map(args: &[String]) -> ExitCode {
    let Some(out) = args.first() else {
        return fail("map needs an output path");
    };
    let mut seed = 0i32;
    let mut blocks = 1024usize;
    let mut scale = 1usize;
    let mut origin = None;
    let mut flat = false;
    let mut sky = false;
    let mut shape = 0u8;
    let mut cliffs = 0u8;
    let mut it = args[1..].iter();
    while let Some(a) = it.next() {
        match a.as_str() {
            "--seed" => seed = it.next().and_then(|v| v.parse().ok()).unwrap_or(0),
            "--blocks" => blocks = it.next().and_then(|v| v.parse().ok()).unwrap_or(1024),
            "--scale" => scale = it.next().and_then(|v| v.parse().ok()).unwrap_or(1),
            "--origin" => {
                let Some(v) = it.next() else {
                    return fail("--origin needs X,Z");
                };
                let Some((x, z)) = v.split_once(',') else {
                    return fail("--origin wants X,Z");
                };
                origin = Some((x.trim().parse().unwrap_or(0), z.trim().parse().unwrap_or(0)));
            }
            "--flat" => flat = true,
            "--sky" => sky = true,
            "--shape" => {
                let Some(v) = parse_shape(it.next()) else {
                    return fail("--shape wants current, calm, middle, open, ranges, grand, alpine, wild or crags");
                };
                shape = v;
            }
            "--cliffs" => cliffs = it.next().and_then(|v| v.parse().ok()).unwrap_or(8),
            other => return fail(&format!("unknown argument {other:?}")),
        }
    }
    blocks = blocks.clamp(16, 8192);
    scale = scale.clamp(1, 8);
    let n = blocks as i32;
    let (ox, oz) = origin.unwrap_or((-n / 2, -n / 2));
    set_mode(flat, sky);
    terrain::set_shape(shape);
    terrain::set_cliffs(cliffs);
    let g = Ground::sample(seed, ox, oz, blocks);

    let w = blocks * scale;
    let h_px = blocks * scale;
    let mut rgb = vec![0u8; w * h_px * 3];
    for py in 0..h_px {
        let bz = (py / scale) as i32;
        for px in 0..w {
            let bx = (px / scale) as i32;
            let hh = g.h_at(ox + bx, oz + bz);
            let (r, gr, b) = if hh < SEA {
                // Water: darker with depth, and flat -- relief through it is a
                // lie about what the surface looks like.
                let d = (SEA - hh).min(24) as f32 / 24.0;
                let t = 1.0 - d * 0.55;
                (70.0 * t + 12.0, 128.0 * t + 20.0, 196.0 * t + 30.0)
            } else {
                let base = g.surface(ox + bx, oz + bz);
                let gx = (g.h_at(ox + bx + 1, oz + bz) - g.h_at(ox + bx - 1, oz + bz)) as f32 * 0.5;
                let gz = (g.h_at(ox + bx, oz + bz + 1) - g.h_at(ox + bx, oz + bz - 1)) as f32 * 0.5;
                let inv = 1.0 / (gx * gx + 1.0 + gz * gz).sqrt();
                let (nx, nz, up) = (-gx * inv, -gz * inv, inv);
                let lit = (-0.577 * nx + 0.577 * up - 0.577 * nz).max(0.0);
                let shade = 0.42 + 0.78 * lit;
                (base.0 * shade, base.1 * shade, base.2 * shade)
            };
            let at = (py * w + px) * 3;
            rgb[at] = r.clamp(0.0, 255.0) as u8;
            rgb[at + 1] = gr.clamp(0.0, 255.0) as u8;
            rgb[at + 2] = b.clamp(0.0, 255.0) as u8;
        }
    }
    if let Err(e) = std::fs::write(out, encode_png(w, h_px, &rgb)) {
        eprintln!("voxide-terrain: {out}: {e}");
        return ExitCode::FAILURE;
    }
    println!(
        "wrote {out}: {blocks}x{blocks} blocks at {scale} px/block, seed {seed}, origin {ox},{oz}"
    );
    stats(&g);
    ExitCode::SUCCESS
}

fn stats(g: &Ground) {
    let n = g.n as i32;
    let (mut lo, mut hi, mut sum) = (i32::MAX, i32::MIN, 0i64);
    for &v in &g.h {
        lo = lo.min(v);
        hi = hi.max(v);
        sum += v as i64;
    }
    let water = g.h.iter().filter(|&&v| v < SEA).count();
    // Adjacent-column steps: the "is a hillside a staircase" number. One block
    // per column is a 45-degree slope.
    let mut steps: Vec<i32> = Vec::with_capacity(2 * g.h.len());
    for z in 0..n {
        for x in 0..n {
            // `h_at` takes world coordinates, not indices.
            let (wx, wz) = (g.ox + x, g.oz + z);
            let v = g.h_at(wx, wz);
            if x + 1 < n {
                steps.push((v - g.h_at(wx + 1, wz)).abs());
            }
            if z + 1 < n {
                steps.push((v - g.h_at(wx, wz + 1)).abs());
            }
        }
    }
    steps.sort_unstable();
    let big = steps.iter().filter(|&&s| s >= 3).count();
    // 8x8 footprints within three blocks of level: "can I put a house here".
    let mut flat = 0usize;
    let mut count = 0usize;
    let mut z = 0;
    while z + 8 <= n {
        let mut x = 0;
        while x + 8 <= n {
            let (mut mn, mut mx) = (i32::MAX, i32::MIN);
            for dz in 0..8 {
                for dx in 0..8 {
                    let v = g.h_at(g.ox + x + dx, g.oz + z + dz);
                    mn = mn.min(v);
                    mx = mx.max(v);
                }
            }
            if mx - mn <= 3 {
                flat += 1;
            }
            count += 1;
            x += 8;
        }
        z += 8;
    }
    println!(
        "height {lo}..{hi}, mean {:.1}, {:.1}% water, {} blocks of the 128 in use",
        sum as f64 / g.h.len() as f64,
        water as f64 * 100.0 / g.h.len() as f64,
        hi - lo + 1
    );
    println!(
        "adjacent step: mean {:.2}, median {}, p95 {}, {:.1}% of pairs step 3+ blocks",
        steps.iter().map(|&s| s as f64).sum::<f64>() / steps.len() as f64,
        steps[steps.len() / 2],
        steps[(steps.len() - 1) * 95 / 100],
        big as f64 * 100.0 / steps.len() as f64
    );
    if count > 0 {
        println!(
            "8x8 footprints within 3 blocks of level: {:.1}% of {count}",
            flat as f64 * 100.0 / count as f64
        );
    }
    let mut per_biome = [0usize; 6];
    for &bm in g.b.iter() {
        per_biome[(bm as usize).min(5)] += 1;
    }
    let name = ["ocean", "plains", "desert", "mountain", "snow", "?"];
    let mut shares = String::new();
    for (i, &n) in per_biome.iter().enumerate() {
        if n * 1000 >= g.b.len() {
            shares.push_str(&format!(
                "{}{} {:.1}%",
                if shares.is_empty() { "" } else { ", " },
                name[i],
                n as f64 * 100.0 / g.b.len() as f64
            ));
        }
    }
    println!("biomes: {shares}");
}

// --- view --------------------------------------------------------------------

/// A software rasteriser with a 1/z buffer. Enough for a heightfield still:
/// no GPU, no window, and identical pixels on any machine.
struct Raster {
    w: usize,
    h: usize,
    rgb: Vec<u8>,
    zb: Vec<f32>,
}

impl Raster {
    fn new(w: usize, h: usize) -> Raster {
        // Sky: a plain vertical gradient, bright at the horizon.
        let mut rgb = vec![0u8; w * h * 3];
        for y in 0..h {
            let t = y as f32 / (h - 1) as f32;
            let (r, g, b) = (88.0 + 84.0 * t, 132.0 + 74.0 * t, 200.0 + 40.0 * t);
            for x in 0..w {
                let at = (y * w + x) * 3;
                rgb[at] = r as u8;
                rgb[at + 1] = g as u8;
                rgb[at + 2] = b as u8;
            }
        }
        Raster {
            w,
            h,
            rgb,
            zb: vec![0.0; w * h],
        }
    }

    /// One triangle; vertices are screen x, y and 1/z (bigger is nearer).
    fn tri(&mut self, a: [f32; 3], b: [f32; 3], c: [f32; 3], col: [f32; 3]) {
        let area = (b[0] - a[0]) * (c[1] - a[1]) - (b[1] - a[1]) * (c[0] - a[0]);
        if area.abs() < 1e-6 {
            return;
        }
        let (b, c, area) = if area < 0.0 {
            (c, b, -area)
        } else {
            (b, c, area)
        };
        let minx = a[0].min(b[0]).min(c[0]).floor().max(0.0) as usize;
        let maxx = (a[0].max(b[0]).max(c[0]).ceil() as i64)
            .min(self.w as i64 - 1)
            .max(0) as usize;
        let miny = a[1].min(b[1]).min(c[1]).floor().max(0.0) as usize;
        let maxy = (a[1].max(b[1]).max(c[1]).ceil() as i64)
            .min(self.h as i64 - 1)
            .max(0) as usize;
        if minx > maxx || miny > maxy {
            return;
        }
        // A pixel on a shared edge must be filled by BOTH triangles that own
        // it, or every cell boundary and quad diagonal is a one-pixel hole that
        // shows the sky through a snowfield. The epsilon makes the edges
        // inclusive; the z-buffer then keeps whichever is nearer.
        const EDGE: f32 = 1e-4;
        for py in miny..=maxy {
            let fy = py as f32 + 0.5;
            for px in minx..=maxx {
                let fx = px as f32 + 0.5;
                let w0 = ((b[0] - fx) * (c[1] - fy) - (b[1] - fy) * (c[0] - fx)) / area;
                if w0 < -EDGE {
                    continue;
                }
                let w1 = ((c[0] - fx) * (a[1] - fy) - (c[1] - fy) * (a[0] - fx)) / area;
                if w1 < -EDGE {
                    continue;
                }
                let w2 = 1.0 - w0 - w1;
                if w2 < -EDGE {
                    continue;
                }
                let invz = w0 * a[2] + w1 * b[2] + w2 * c[2];
                let at = py * self.w + px;
                if invz <= self.zb[at] {
                    continue;
                }
                self.zb[at] = invz;
                let o = at * 3;
                self.rgb[o] = col[0] as u8;
                self.rgb[o + 1] = col[1] as u8;
                self.rgb[o + 2] = col[2] as u8;
            }
        }
    }
}

struct Camera {
    pos: [f32; 3],
    right: [f32; 3],
    up: [f32; 3],
    fwd: [f32; 3],
    focal: f32,
    cx: f32,
    cy: f32,
}

fn sub(a: [f32; 3], b: [f32; 3]) -> [f32; 3] {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}
fn dot(a: [f32; 3], b: [f32; 3]) -> f32 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}
fn cross(a: [f32; 3], b: [f32; 3]) -> [f32; 3] {
    [
        a[1] * b[2] - a[2] * b[1],
        a[2] * b[0] - a[0] * b[2],
        a[0] * b[1] - a[1] * b[0],
    ]
}
fn norm(a: [f32; 3]) -> [f32; 3] {
    let l = dot(a, a).sqrt().max(1e-6);
    [a[0] / l, a[1] / l, a[2] / l]
}

impl Camera {
    fn new(from: [f32; 3], look: [f32; 3], w: usize, h: usize, fov_deg: f32) -> Camera {
        let fwd = norm(sub(look, from));
        let world_up = if fwd[1].abs() > 0.98 {
            [0.0, 0.0, 1.0]
        } else {
            [0.0, 1.0, 0.0]
        };
        let right = norm(cross(fwd, world_up));
        let up = cross(right, fwd);
        let focal = (h as f32 * 0.5) / (fov_deg.to_radians() * 0.5).tan();
        Camera {
            pos: from,
            right,
            up,
            fwd,
            focal,
            cx: w as f32 * 0.5,
            cy: h as f32 * 0.5,
        }
    }

    /// Screen x, screen y, 1/z; None when the point is behind the eye.
    fn project(&self, p: [f32; 3]) -> Option<[f32; 3]> {
        let d = sub(p, self.pos);
        let z = dot(d, self.fwd);
        if z < 0.15 {
            return None;
        }
        let x = dot(d, self.right);
        let y = dot(d, self.up);
        Some([
            self.cx + x * self.focal / z,
            self.cy - y * self.focal / z,
            1.0 / z,
        ])
    }

    fn dist(&self, p: [f32; 3]) -> f32 {
        dot(sub(p, self.pos), sub(p, self.pos)).sqrt()
    }
}

fn parse3(v: &str) -> Option<[f32; 3]> {
    let mut it = v.split(',');
    let x = it.next()?.trim().parse().ok()?;
    let y = it.next()?.trim().parse().ok()?;
    let z = it.next()?.trim().parse().ok()?;
    Some([x, y, z])
}

fn cmd_view(args: &[String]) -> ExitCode {
    let Some(out) = args.first() else {
        return fail("view needs an output path");
    };
    let (mut seed, mut radius) = (0i32, 384i32);
    let (mut w, mut hh) = (1600usize, 900usize);
    let mut fov = 65.0f32;
    let mut from = None;
    let mut look = None;
    let mut eye = None;
    let (mut flat, mut sky) = (false, false);
    let (mut haze, mut haze_at) = (0.55f32, 0.55f32);
    let mut shape = 0u8;
    let mut cliffs = 0u8;
    let mut it = args[1..].iter();
    while let Some(a) = it.next() {
        match a.as_str() {
            "--seed" => seed = it.next().and_then(|v| v.parse().ok()).unwrap_or(0),
            "--shape" => {
                let Some(v) = parse_shape(it.next()) else {
                    return fail("--shape wants current, calm, middle, open, ranges, grand, alpine, wild or crags");
                };
                shape = v;
            }
            "--cliffs" => cliffs = it.next().and_then(|v| v.parse().ok()).unwrap_or(8),
            "--haze" => haze = it.next().and_then(|v| v.parse().ok()).unwrap_or(0.55),
            "--haze-from" => haze_at = it.next().and_then(|v| v.parse().ok()).unwrap_or(0.55),
            "--radius" => radius = it.next().and_then(|v| v.parse().ok()).unwrap_or(384),
            "--fov" => fov = it.next().and_then(|v| v.parse().ok()).unwrap_or(65.0),
            "--size" => {
                let Some(v) = it.next() else {
                    return fail("--size needs WxH");
                };
                let Some((a, b)) = v.split_once(['x', 'X']) else {
                    return fail("--size wants WxH");
                };
                w = a.trim().parse().unwrap_or(1600);
                hh = b.trim().parse().unwrap_or(900);
            }
            "--from" => {
                let Some(v) = it.next() else {
                    return fail("--from needs X,Y,Z");
                };
                let Some(p) = parse3(v) else {
                    return fail("--from wants X,Y,Z");
                };
                from = Some(p);
            }
            "--look" => {
                let Some(v) = it.next() else {
                    return fail("--look needs X,Y,Z");
                };
                let Some(p) = parse3(v) else {
                    return fail("--look wants X,Y,Z");
                };
                look = Some(p);
            }
            "--eye" => {
                // Stand on the ground at X,Z: eye height is the column's own
                // surface plus two blocks, so a shot sees what a player would.
                let Some(v) = it.next() else {
                    return fail("--eye needs X,Z");
                };
                let Some((x, z)) = v.split_once(',') else {
                    return fail("--eye wants X,Z");
                };
                eye = Some((
                    x.trim().parse::<i32>().unwrap_or(0),
                    z.trim().parse::<i32>().unwrap_or(0),
                ));
            }
            "--flat" => flat = true,
            "--sky" => sky = true,
            other => return fail(&format!("unknown argument {other:?}")),
        }
    }
    let Some(look) = look else {
        return fail("view needs --look");
    };
    if from.is_none() && eye.is_none() {
        return fail("view needs --from or --eye");
    }
    let mut from = from.unwrap_or([0.0; 3]);
    w = w.clamp(64, 7680);
    hh = hh.clamp(64, 4320);
    radius = radius.clamp(16, 2048);
    set_mode(flat, sky);
    terrain::set_shape(shape);
    terrain::set_cliffs(cliffs);
    if let Some((x, z)) = eye {
        let y = terrain::height_at(seed, x, z).max(SEA) + 2;
        from = [x as f32, y as f32, z as f32];
    }

    // Sample the square around the look target. Beyond it there is sky, which
    // is the point of the exercise: the far plane is whatever you ask for.
    let ox = look[0] as i32 - radius;
    let oz = look[2] as i32 - radius;
    let n = (radius * 2 + 1) as usize;
    let g = Ground::sample(seed, ox, oz, n);

    let cam = Camera::new(from, look, w, hh, fov);
    let mut r = Raster::new(w, hh);

    // Project every grid vertex once; cells reuse the corners.
    let mut pts: Vec<Option<[f32; 3]>> = vec![None; n * n];
    for iz in 0..n {
        for ix in 0..n {
            let x = ox + ix as i32;
            let z = oz + iz as i32;
            let y = g.h_at(x, z) + 1;
            pts[iz * n + ix] = cam.project([x as f32, y as f32, z as f32]);
        }
    }

    // Terrain: a top plate per cell plus a wall where a neighbour is lower, so
    // slopes read as cliffs rather than as gaps. Both are lit by a fixed sun, so
    // a hillside reads as a slope and not as a flat blob of colour -- on smooth
    // terrain the wall is only one block tall and the top's own tilt is the
    // whole cue.
    let sun = norm([0.48, 0.78, 0.40]);
    let haze_from = radius as f32 * haze_at;
    let haze_to = radius as f32 * (haze_at + 0.45);
    let sky = [150.0, 186.0, 226.0];
    // Ambient + diffuse. The ambient is deliberately high: at 0.36 an unlit
    // snow wall is 85/255 against a 255 top, and the shape drowns in contrast.
    // Upward faces must also stay under 255 or every snowfield clips to flat
    // white and the hills vanish.
    let tint = |base: (f32, f32, f32), lit: f32, d: f32| -> [f32; 3] {
        let shade = 0.46 + 0.54 * lit.max(0.0);
        let t = ((d - haze_from) / (haze_to - haze_from).max(1.0)).clamp(0.0, 1.0) * haze;
        [
            (base.0 * shade) * (1.0 - t) + sky[0] * t,
            (base.1 * shade) * (1.0 - t) + sky[1] * t,
            (base.2 * shade) * (1.0 - t) + sky[2] * t,
        ]
    };
    for iz in 0..n - 1 {
        for ix in 0..n - 1 {
            let x = ox + ix as i32;
            let z = oz + iz as i32;
            let hh_here = g.h_at(x, z);
            if hh_here < SEA {
                continue; // under the water plate
            }
            let (p00, p10, p01, p11) = (
                pts[iz * n + ix],
                pts[iz * n + ix + 1],
                pts[(iz + 1) * n + ix],
                pts[(iz + 1) * n + ix + 1],
            );
            let (Some(p00), Some(p10), Some(p01), Some(p11)) = (p00, p10, p01, p11) else {
                continue;
            };
            // Cell normal from the height gradient, same as the map's shading.
            let gx = (g.h_at(x + 1, z) - g.h_at(x - 1, z)) as f32 * 0.5;
            let gz = (g.h_at(x, z + 1) - g.h_at(x, z - 1)) as f32 * 0.5;
            let inv = 1.0 / (gx * gx + 1.0 + gz * gz).sqrt();
            let nrm = [-gx * inv, inv, -gz * inv];
            let base = g.surface(x, z);
            let d = cam.dist([x as f32 + 0.5, hh_here as f32, z as f32 + 0.5]);
            let top = tint(base, nrm[0] * sun[0] + nrm[1] * sun[1] + nrm[2] * sun[2], d);
            r.tri(p00, p10, p11, top);
            r.tri(p00, p11, p01, top);

            // Walls: only where the neighbour stands lower. Each face's normal
            // is horizontal, so the sun gives it a fixed brightness.
            let walls = [
                (g.h_at(x, z - 1), p00, p10, [0.0, 0.0, -1.0]),
                (g.h_at(x, z + 1), p01, p11, [0.0, 0.0, 1.0]),
                (g.h_at(x - 1, z), p00, p01, [-1.0, 0.0, 0.0]),
                (g.h_at(x + 1, z), p10, p11, [1.0, 0.0, 0.0]),
            ];
            for (hn, pa, pb, wn) in walls {
                if hn >= hh_here {
                    continue;
                }
                let drop = (hh_here - hn) as f32;
                // Both corners already project (the top plate used them); the
                // wall's bottom is the same screen point pushed down by its
                // height at that depth.
                let lit = wn[0] * sun[0] + wn[1] * sun[1] + wn[2] * sun[2];
                let col = tint(base, lit, d);
                let a1 = [pa[0], pa[1] + cam.focal * drop * pa[2], pa[2]];
                let b1 = [pb[0], pb[1] + cam.focal * drop * pb[2], pb[2]];
                r.tri(pa, pb, b1, col);
                r.tri(pa, b1, a1, col);
            }
        }
    }

    // Water: one flat plate at sea level over every drowned column.
    let water = (52.0, 104.0, 178.0);
    for iz in 0..n - 1 {
        for ix in 0..n - 1 {
            let x = ox + ix as i32;
            let z = oz + iz as i32;
            if g.h_at(x, z) >= SEA {
                continue;
            }
            let y = (SEA + 1) as f32;
            // Reproject at sea level: the stored points sit on the sea floor.
            let corners = [
                cam.project([x as f32, y, z as f32]),
                cam.project([x as f32 + 1.0, y, z as f32]),
                cam.project([x as f32 + 1.0, y, z as f32 + 1.0]),
                cam.project([x as f32, y, z as f32 + 1.0]),
            ];
            let (Some(a), Some(b), Some(c), Some(d)) =
                (corners[0], corners[1], corners[2], corners[3])
            else {
                continue;
            };
            let dist = cam.dist([x as f32, y, z as f32]);
            let col = tint(water, 0.9, dist);
            r.tri(a, b, c, col);
            r.tri(a, c, d, col);
        }
    }

    if let Err(e) = std::fs::write(out, encode_png(w, hh, &r.rgb)) {
        eprintln!("voxide-terrain: {out}: {e}");
        return ExitCode::FAILURE;
    }
    println!(
        "wrote {out}: {w}x{hh} from {},{},{} looking at {},{},{}, seed {seed}, radius {radius} blocks, fov {fov}",
        from[0], from[1], from[2], look[0], look[1], look[2]
    );
    ExitCode::SUCCESS
}

// --- PNG ---------------------------------------------------------------------
//
// Truecolour PNG with the deflate stream stored uncompressed: bigger files
// than the terrain deserves, but forty lines instead of a dependency.

fn encode_png(w: usize, h: usize, rgb: &[u8]) -> Vec<u8> {
    let mut raw = Vec::with_capacity((w * 3 + 1) * h);
    for row in 0..h {
        raw.push(0); // filter: none
        raw.extend_from_slice(&rgb[row * w * 3..(row + 1) * w * 3]);
    }
    let mut z = vec![0x78, 0x01];
    let mut off = 0;
    while off < raw.len() {
        let n = (raw.len() - off).min(0xFFF0);
        z.push(if off + n == raw.len() { 1 } else { 0 });
        z.extend_from_slice(&(n as u16).to_le_bytes());
        z.extend_from_slice(&(!(n as u16)).to_le_bytes());
        z.extend_from_slice(&raw[off..off + n]);
        off += n;
    }
    z.extend_from_slice(&adler32(&raw).to_be_bytes());

    let mut out = vec![0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A];
    let mut ihdr = Vec::new();
    ihdr.extend_from_slice(&(w as u32).to_be_bytes());
    ihdr.extend_from_slice(&(h as u32).to_be_bytes());
    ihdr.extend_from_slice(&[8, 2, 0, 0, 0]); // 8-bit truecolour
    chunk(&mut out, b"IHDR", &ihdr);
    chunk(&mut out, b"IDAT", &z);
    chunk(&mut out, b"IEND", &[]);
    out
}

fn chunk(out: &mut Vec<u8>, kind: &[u8; 4], data: &[u8]) {
    out.extend_from_slice(&(data.len() as u32).to_be_bytes());
    let start = out.len();
    out.extend_from_slice(kind);
    out.extend_from_slice(data);
    let crc = crc32(&out[start..]);
    out.extend_from_slice(&crc.to_be_bytes());
}

fn crc32(data: &[u8]) -> u32 {
    let mut c = 0xFFFF_FFFFu32;
    for &b in data {
        c ^= b as u32;
        for _ in 0..8 {
            c = if c & 1 != 0 {
                (c >> 1) ^ 0xEDB8_8320
            } else {
                c >> 1
            };
        }
    }
    !c
}

fn adler32(data: &[u8]) -> u32 {
    let (mut a, mut b) = (1u32, 0u32);
    for &v in data {
        a = (a + v as u32) % 65521;
        b = (b + a) % 65521;
    }
    (b << 16) | a
}
