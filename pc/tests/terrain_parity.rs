//! Terrain parity between the two generators this repository ships.
//!
//! `voxide-game` is `game/src/main.rs` compiled for the host, so the running
//! game *is* the PlayStation 1 generator (`game/src/world.rs`). The map editor
//! and the CLI use the standalone copy in `voxide_pc::terrain` / `world`. Both
//! must build the same world for the same seed.
//!
//! The oracle is the spawn search, which is the one place the game publishes a
//! generated-world decision to the outside world (the agent snapshot's block
//! column). `world::pick_spawn` walks out from (8, 8) testing shape noise,
//! temperature and local relief at every candidate; `spawn_player` then walks
//! out from that column to the first one in ±22 whose surface is 30..=40 blocks
//! high, is real ground (grass/dirt/sand/snow/stone, not a tree canopy) and has
//! two clear blocks above it. This test runs the same two searches on the PC
//! generator and compares the column the game actually stands on, so a
//! disagreement in `height_at`, `biome_at`, `surface_y`, the 128-tall shape
//! clamp, tree/decoration placement or block ids anywhere in that region moves
//! the answer.

use std::io::{BufRead, BufReader, Write};
use std::net::{TcpListener, TcpStream};
use std::process::{Command, Stdio};

fn bin() -> &'static str {
    env!("CARGO_BIN_EXE_voxide-pc")
}

fn temp_dir(tag: &str) -> std::path::PathBuf {
    let d = std::env::temp_dir().join(format!(
        "voxide-parity-{}-{}-{}",
        tag,
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    std::fs::create_dir_all(&d).unwrap();
    d
}

/// The block column the game starts a new seed on, read out of the agent
/// snapshot: `(bx, by, bz)` of the player's feet.
fn game_spawn(
    dir: &std::path::Path,
    seed: i32,
    sky: bool,
    classic: bool,
) -> (i32, i32, i32) {
    let card = dir.join(format!(
        "card-{seed}-{}{}.mcd",
        sky as u8,
        classic as u8
    ));
    let port = {
        let l = TcpListener::bind("127.0.0.1:0").unwrap();
        l.local_addr().unwrap().port()
    };
    let addr = format!("127.0.0.1:{port}");
    let mut cmd = Command::new(bin());
    cmd.env("VOXIDE_CONFIG", "/dev/null")
        .args([
            "--headless",
            "--skip-intro",
            "--new-world",
            "--seed",
            &seed.to_string(),
            "--card",
            card.to_str().unwrap(),
            "--agent-listen",
            &addr,
        ])
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    if sky {
        cmd.arg("--sky");
    }
    if classic {
        cmd.arg("--classic");
    }
    let mut child = cmd.spawn().unwrap();
    let mut stream = None;
    for _ in 0..400 {
        if let Ok(s) = TcpStream::connect(&addr) {
            stream = Some(s);
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(25));
    }
    let Some(stream) = stream else {
        let _ = child.kill();
        panic!("agent server did not listen for seed {seed}");
    };
    stream
        .set_read_timeout(Some(std::time::Duration::from_secs(30)))
        .unwrap();
    let mut reader = BufReader::new(stream.try_clone().unwrap());
    let mut writer = stream;
    let mut line = String::new();
    reader.read_line(&mut line).unwrap();
    assert!(line.contains("\"in_world\":true"), "seed {seed}: {line}");
    let _ = writer.write_all(b"{\"op\":\"quit\"}\n");
    let _ = child.wait();
    let field = |key: &str| -> i32 {
        let pat = format!("\"{key}\":");
        let at = line.find(&pat).unwrap_or_else(|| panic!("no {key}: {line}")) + pat.len();
        let rest = &line[at..];
        let end = rest
            .find(|c: char| !(c.is_ascii_digit() || c == '-'))
            .unwrap();
        rest[..end].parse().unwrap()
    };
    (field("bx"), field("by"), field("bz"))
}

/// `spawn_player`'s walk out from the world spawn, replayed on the PC world.
fn pc_spawn_column(seed: i32, wbx: i32, wbz: i32) -> (i32, i32) {
    use voxide_pc::world::World;
    use voxide_pc::{kind_of, AIR, DIRT, GRASS, SAND, SNOW, STONE};
    let edits = voxide_pc::edits::Edits::new();
    let mut w = World::new(seed, 0);
    // The search reaches ±22 columns, so ±2 chunks hold every column it reads.
    w.ensure_around(wbx, wbz, &edits, 2);
    let ground = |b: u8| {
        matches!(kind_of(b), GRASS | DIRT | SAND | SNOW | STONE)
    };
    for r in 0..=22i32 {
        for dz in -r..=r {
            for dx in -r..=r {
                if dx.abs().max(dz.abs()) != r {
                    continue;
                }
                let (x, z) = (wbx + dx, wbz + dz);
                let h = w.surface_y(0, x, z);
                if (30..=40).contains(&h)
                    && ground(w.get(0, x, h - 1, z))
                    && w.get(0, x, h, z) == AIR
                    && w.get(0, x, h + 1, z) == AIR
                {
                    return (x, z);
                }
            }
        }
    }
    (wbx, wbz)
}

/// One generator row, both builds: is the column the game spawns on the one the
/// PC generator chooses, and is it a walkable plains column?
fn check_row(dir: &std::path::Path, seeds: &[i32], alpha: bool) {
    let row = if alpha { "Alpha" } else { "Classic" };
    voxide_pc::mode::set_alpha(alpha);
    voxide_pc::terrain::set_shape(if alpha { 8 } else { 0 });
    for &seed in seeds {
        let (bx, by, bz) = game_spawn(dir, seed, false, !alpha);
        let (wbx, wbz) = voxide_pc::terrain::pick_spawn(seed, 8, 8);
        let want = pc_spawn_column(seed, wbx, wbz);
        assert_eq!(
            (bx, bz),
            want,
            "{row}, seed {seed}: game spawn ({bx}, {bz}) at y {by}, PC generator {want:?}"
        );
        // Both builds call that column open plains at a walkable height.
        let h = voxide_pc::terrain::height_at(seed, bx, bz);
        assert!(
            (29..=41).contains(&h),
            "{row}, seed {seed}: spawn height {h} is outside the plains band"
        );
    }
}

/// The column the game spawns on for a seed is the one the PC generator
/// chooses for the same seed, in both generator rows (Alpha, the 1.3 default,
/// and Classic, the shipped 1.2 row) and in the Sky Islands world type.
#[test]
fn spawn_column_agrees_with_the_ps1_generator() {
    let dir = temp_dir("spawn");
    check_row(&dir, &[0, 42, 1234], true);
    check_row(&dir, &[0, 42, 1234], false);

    voxide_pc::mode::set_alpha(true);
    voxide_pc::terrain::set_shape(8);
    let (bx, by, bz) = game_spawn(&dir, 42, true, false);
    voxide_pc::mode::set_sky(true);
    let (wbx, wbz) = voxide_pc::terrain::pick_spawn(42, 8, 8);
    let want = pc_spawn_column(42, wbx, wbz);
    voxide_pc::mode::reset();
    voxide_pc::terrain::set_shape(0);
    assert_eq!(
        (bx, bz),
        want,
        "sky spawn differs: game ({bx}, {by}, {bz}), PC generator {want:?}"
    );
    let _ = std::fs::remove_dir_all(&dir);
}
