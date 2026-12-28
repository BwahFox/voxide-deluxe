//! Replay the disc's demos headlessly and diff their state fingerprints against
//! the tapes they were blessed with.
//!
//! The `demo-audit` guest build (never shipped) boots straight into the disc's
//! CD demos in slot order and prints one fingerprint line per sim second:
//! player/inventory, world/queues, and mobs/entities. This tool runs that disc
//! through the emulator, collects the lines, and reports the first tick at which
//! a take differs from its tape — which is the first moment the demo desynced —
//! instead of "the demo looks wrong at the end".
//!
//! Usage:
//!   demo-audit --disc build/demo-audit/voxide.bin [--tapes assets/demos/tapes]
//!   demo-audit --disc ... --bless      # (re)write the tapes from this run
//!
//! A tape is one text file per take (`DEMO4.tape`), the fingerprint lines with
//! the tool's prefix stripped. `--bless` is how an existing, known-good take
//! gets its tape: replay it on the build that shipped (or the build under test,
//! when the take is new), save, commit. Tapes are written as each take ends, so
//! a run cut short keeps the takes that finished.

use std::collections::BTreeMap;
use std::io::{BufRead, BufReader};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::mpsc::{self, RecvTimeoutError};
use std::time::{Duration, Instant};

struct Args {
    disc: PathBuf,
    tapes: PathBuf,
    frontend: String,
    steps: u64,
    timeout: Duration,
    bless: bool,
    only: Option<String>,
}

fn usage() -> ! {
    eprintln!(
        "usage: demo-audit --disc <voxide.bin> [--tapes <dir>] [--frontend <path>]\n\
         \x20                  [--steps N] [--idle-secs N] [--bless] [--only DEMO4]"
    );
    std::process::exit(2);
}

fn parse_args() -> Args {
    let mut disc = None;
    let mut tapes = PathBuf::from("assets/demos/tapes");
    let mut frontend = std::env::var("FRONTEND").unwrap_or_else(|_| "frontend".to_string());
    let mut steps: u64 = 500_000_000_000;
    let mut timeout = Duration::from_secs(1800);
    let mut bless = false;
    let mut only = None;
    let mut it = std::env::args().skip(1);
    while let Some(arg) = it.next() {
        let mut value = |name: &str| {
            it.next()
                .unwrap_or_else(|| panic!("{name} needs a value"))
        };
        match arg.as_str() {
            "--disc" => disc = Some(PathBuf::from(value("--disc"))),
            "--tapes" => tapes = PathBuf::from(value("--tapes")),
            "--frontend" => frontend = value("--frontend"),
            "--steps" => steps = value("--steps").parse().expect("--steps is a number"),
            "--timeout-secs" | "--idle-secs" => {
                timeout = Duration::from_secs(value("--timeout-secs").parse().expect("seconds"))
            }
            "--only" => only = Some(value("--only")),
            "--bless" => bless = true,
            "-h" | "--help" => usage(),
            other => panic!("unknown argument {other}"),
        }
    }
    Args {
        disc: disc.unwrap_or_else(|| usage()),
        tapes,
        frontend,
        steps,
        timeout,
        bless,
        only,
    }
}

/// One take's fingerprints in order: the BEGIN line, the per-second records and
/// the END line.
type Segment = (Vec<String>, RunTotals);

#[derive(Default, Debug)]
struct RunTotals {
    frames: u64,
    ticks: u64,
}

fn main() {
    let args = parse_args();
    if args.bless {
        if let Err(e) = std::fs::create_dir_all(&args.tapes) {
            eprintln!("demo-audit: cannot create {}: {e}", args.tapes.display());
            std::process::exit(1);
        }
    }
    let (lines, outcome, mut collector) = run_guest(&args);
    collector.finish(&args);
    if !collector.done {
        if let Some(name) = outcome.strip_prefix("AUDIT STOPPED ") {
            eprintln!(
                "demo-audit: {name} stopped before its last frame ({}) — the take \
                 cannot be trusted: re-record it, or give the audit disc what it \
                 needs (a recorded music command needs the soundtrack packed)",
                "DEMO STOPPED: REINSERT GAME DISC"
            );
        } else {
            eprintln!(
                "demo-audit: the guest never printed AUDIT DONE ({outcome}) — \
                 the disc is not an audit build, or the run was cut short"
            );
        }
        std::process::exit(1);
    }
    if collector.segments.is_empty() {
        eprintln!("demo-audit: no demo played (AUDIT NONE, or the disc has no DEMO*.VXD)");
        std::process::exit(1);
    }
    let played = collector
        .segments
        .iter()
        .filter(|(n, _)| keep(&args, n))
        .count();
    if let Some(pool) = collector.pool {
        if args.only.is_none() && played != pool {
            eprintln!("demo-audit: the disc has {pool} take(s) but {played} played");
            std::process::exit(1);
        }
    }
    if args.bless {
        println!(
            "demo-audit: {played} tape(s) written to {}, {} guest lines",
            args.tapes.display(),
            lines.len()
        );
    } else {
        compare(&args, &collector.segments);
    }
}

/// Accumulates the log into per-take segments as the lines arrive, so a tape is
/// on disk as soon as its take ends and a long run shows progress.
struct Collector {
    current: Option<(String, Vec<String>, RunTotals)>,
    segments: Vec<(String, Segment)>,
    done: bool,
    pool: Option<usize>,
}

impl Collector {
    fn new() -> Collector {
        Collector {
            current: None,
            segments: Vec::new(),
            done: false,
            pool: None,
        }
    }

    fn push(&mut self, line: &str, args: &Args) {
        let rest = line.strip_prefix("AUDIT ").unwrap_or(line);
        if let Some(rest) = rest.strip_prefix("POOL ") {
            self.pool = rest.trim().parse().ok();
        } else if let Some(rest) = rest.strip_prefix("BEGIN ") {
            let mut words = rest.split_whitespace();
            let name = words.next().unwrap_or("?").to_string();
            let mut totals = RunTotals::default();
            for w in words {
                if let Some(v) = w.strip_prefix("frames=") {
                    totals.frames = v.parse().unwrap_or(0);
                } else if let Some(v) = w.strip_prefix("ticks=") {
                    totals.ticks = v.parse().unwrap_or(0);
                }
            }
            if !args.bless {
                println!("play  {name}");
            }
            self.current = Some((name, vec![format!("BEGIN {rest}")], totals));
        } else if let Some(rest) = rest.strip_prefix("END ") {
            let name = rest.split_whitespace().next().unwrap_or("?").to_string();
            let Some((cur, mut kept, totals)) = self.current.take() else {
                eprintln!("demo-audit: END for {name} with no BEGIN");
                return;
            };
            kept.push(format!("END {rest}"));
            if args.bless && keep(args, &cur) {
                write_tape(&args.tapes, &cur, &kept, &totals);
            }
            self.segments.push((cur, (kept, totals)));
        } else if rest.starts_with("DONE") {
            self.done = true;
        } else if let Some((_, kept, _)) = self.current.as_mut() {
            kept.push(rest.to_string());
        }
    }

    /// A take that never printed END was cut off: do not keep a tape for it.
    fn finish(&mut self, _args: &Args) {
        if let Some((name, _, _)) = self.current.take() {
            eprintln!("demo-audit: {name} ended without an END line (truncated run)");
        }
    }
}

/// Run the frontend, streaming its stderr, and stop as soon as the guest says it
/// is finished (it then sits in a vblank loop forever). `--steps` is only the
/// safety cap.
fn run_guest(args: &Args) -> (Vec<String>, String, Collector) {
    let mut child = launch(args);
    let stderr = child.stderr.take().expect("stderr piped");
    let (tx, rx) = mpsc::channel();
    std::thread::spawn(move || {
        for line in BufReader::new(stderr).lines().map_while(Result::ok) {
            if tx.send(line).is_err() {
                break;
            }
        }
    });
    let mut last = Instant::now();
    let mut lines = Vec::new();
    let mut collector = Collector::new();
    let outcome: String;
    loop {
        // An idle timeout, not a run cap: a long take keeps resetting it, a
        // stalled or crashed guest does not. The step cap is the hard bound.
        let left = args.timeout.saturating_sub(last.elapsed());
        match rx.recv_timeout(left) {
            Ok(line) => {
                let Some(audit) = audit_line(&line) else {
                    continue;
                };
                last = Instant::now();
                lines.push(audit.to_string());
                collector.push(audit, args);
                if audit == "AUDIT DONE"
                    || audit == "AUDIT NONE"
                    || audit.starts_with("AUDIT LOAD FAILED")
                    || audit.starts_with("AUDIT STOPPED")
                {
                    outcome = audit.to_string();
                    break;
                }
            }
            Err(RecvTimeoutError::Timeout) => {
                outcome = format!("no audit line for {:?} (stalled guest)", args.timeout);
                break;
            }
            Err(RecvTimeoutError::Disconnected) => {
                // The pipe closed without AUDIT DONE: the frontend hit its step
                // cap, crashed, or was killed.
                outcome = "the frontend exited before AUDIT DONE (step cap or crash)".to_string();
                break;
            }
        }
    }
    let _ = child.kill();
    let _ = child.wait();
    (lines, outcome, collector)
}

fn launch(args: &Args) -> Child {
    let mut cmd = Command::new(&args.frontend);
    cmd.arg("launch")
        .arg("--path")
        .arg(&args.disc)
        .arg("--guest-debug-log")
        .arg("--steps")
        .arg(args.steps.to_string())
        .stdout(Stdio::null())
        .stderr(Stdio::piped());
    cmd.spawn().unwrap_or_else(|e| {
        panic!(
            "cannot run {}: {e} (pass --frontend or set FRONTEND)",
            args.frontend
        )
    })
}

/// The audit text of a frontend stderr line, if it is one. The frontend prefixes
/// guest lines with `[guest f.. c..]`, so find the marker rather than expecting
/// it at column zero.
fn audit_line(line: &str) -> Option<&str> {
    let at = line.find("AUDIT ")?;
    Some(&line[at..])
}

fn tape_path(dir: &Path, name: &str) -> PathBuf {
    dir.join(format!("{}.tape", name.trim_end_matches(".VXD")))
}

fn keep(args: &Args, name: &str) -> bool {
    match &args.only {
        Some(only) => name.starts_with(only.as_str()),
        None => true,
    }
}

fn write_tape(dir: &Path, name: &str, kept: &[String], totals: &RunTotals) {
    let path = tape_path(dir, name);
    let mut text = kept.join("\n");
    text.push('\n');
    if let Err(e) = std::fs::write(&path, &text) {
        eprintln!("demo-audit: cannot write {}: {e}", path.display());
        std::process::exit(1);
    }
    println!(
        "bless {name}: {} fingerprints, {} frames / {} ticks -> {}",
        kept.len().saturating_sub(2),
        totals.frames,
        totals.ticks,
        path.display()
    );
}

fn compare(args: &Args, segments: &[(String, Segment)]) {
    let mut failed = BTreeMap::new();
    let mut checked = 0;
    for (name, (kept, totals)) in segments {
        if !keep(args, name) {
            continue;
        }
        let path = tape_path(&args.tapes, name);
        let tape = match std::fs::read_to_string(&path) {
            Ok(t) => t,
            Err(e) => {
                eprintln!(
                    "demo-audit: no tape for {name} at {}: {e}\n  \
                     replay this take on a known-good build and run with --bless",
                    path.display()
                );
                std::process::exit(1);
            }
        };
        let expected: Vec<&str> = tape.lines().filter(|l| !l.trim().is_empty()).collect();
        checked += 1;
        if let Some(report) = first_difference(&expected, kept) {
            failed.insert(name.clone(), report);
        } else {
            println!(
                "ok    {name}: {} fingerprints, {} frames / {} ticks",
                kept.len().saturating_sub(2),
                totals.frames,
                totals.ticks
            );
        }
    }
    if checked == 0 {
        eprintln!("demo-audit: --only matched no take");
        std::process::exit(1);
    }
    if failed.is_empty() {
        println!("demo-audit: {checked} take(s) replay exactly");
        return;
    }
    for (name, report) in &failed {
        println!("DESYNC {name}: {report}");
    }
    println!(
        "demo-audit: {} of {checked} take(s) diverged; each line above is the first \
         sim second that differs",
        failed.len()
    );
    std::process::exit(1);
}

/// Describe the first line that differs, with the field groups named so the
/// report points at a subsystem rather than just a line number.
fn first_difference(expected: &[&str], actual: &[String]) -> Option<String> {
    let n = expected.len().min(actual.len());
    for i in 0..n {
        let want = expected[i];
        let got = actual[i].as_str();
        if want == got {
            continue;
        }
        // BEGIN/END carry frame and tick totals; a difference there means the
        // take decoded differently, not that the simulation moved.
        if want.starts_with("BEGIN") || want.starts_with("END") {
            return Some(format!(
                "{}\n  tape: {want}\n  now:  {got}\n  (the take itself decoded differently)",
                header_of(want)
            ));
        }
        let (tick, groups) = describe(want, got);
        return Some(format!(
            "at sim tick {tick}: {groups}\n  tape: {want}\n  now:  {got}"
        ));
    }
    if expected.len() == actual.len() {
        return None;
    }
    let longer = if expected.len() > actual.len() {
        format!(
            "the tape has {} fingerprints the run never reached (stopped at tick {})",
            expected.len() - actual.len(),
            last_tick(actual)
        )
    } else {
        format!(
            "the run printed {} fingerprints the tape does not have (tape stops at tick {})",
            actual.len() - expected.len(),
            last_tick(expected)
        )
    };
    Some(longer)
}

fn header_of(line: &str) -> String {
    let name = line.split_whitespace().nth(1).unwrap_or("?");
    format!("take {name} no longer matches its tape")
}

fn last_tick(lines: &[impl AsRef<str>]) -> String {
    lines
        .last()
        .and_then(|l| l.as_ref().split_whitespace().nth(1))
        .unwrap_or("?")
        .to_string()
}

/// `AUDIT DEMO4.VXD <tick> <player> <world> <entities>`: compare the three
/// hashes and say which groups moved.
fn describe(want: &str, got: &str) -> (String, String) {
    let w: Vec<&str> = want.split_whitespace().collect();
    let g: Vec<&str> = got.split_whitespace().collect();
    let tick = w.get(1).copied().unwrap_or("?");
    let mut moved = Vec::new();
    for (i, label) in [
        (2, "player/inventory"),
        (3, "world/queues"),
        (4, "mobs/entities"),
    ] {
        if let (Some(a), Some(b)) = (w.get(i), g.get(i)) {
            if a != b {
                moved.push(label);
            }
        }
    }
    let groups = if moved.is_empty() {
        "line shape differs".to_string()
    } else {
        format!("{} changed", moved.join(", "))
    };
    (tick.to_string(), groups)
}

#[cfg(test)]
mod tests {
    use super::*;

    // Record lines carry the take name first, so the tick is field 1 and the
    // three hashes are fields 2..4. Getting this wrong reported a world
    // divergence as "player/inventory changed" and printed the player hash as
    // the tick.
    #[test]
    fn describe_names_the_group_that_moved() {
        let tape = "DEMO6.VXD 60 e6e4a226 1f1cbcfe f80a2fbe";
        let world = "DEMO6.VXD 60 e6e4a226 9f37fd57 f80a2fbe";
        assert_eq!(
            describe(tape, world),
            ("60".to_string(), "world/queues changed".to_string())
        );
        let player = "DEMO6.VXD 60 e6e4a226 1f1cbcfe 00000000";
        assert_eq!(
            describe(tape, player),
            ("60".to_string(), "mobs/entities changed".to_string())
        );
        assert_eq!(
            describe(tape, tape),
            ("60".to_string(), "line shape differs".to_string())
        );
    }

    #[test]
    fn last_tick_reads_the_tick_field() {
        let lines = [
            "DEMO6.VXD 60 e6e4a226 1f1cbcfe f80a2fbe",
            "DEMO6.VXD 120 1b60cde7 38f200bf dc6a3672",
        ];
        assert_eq!(last_tick(&lines), "120");
    }
}
