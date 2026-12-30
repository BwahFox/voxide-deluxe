# Where the 2 MB goes

The PlayStation 1 image is one 2 MB region: `LOAD_ADDR` (`0x80010000`) up to
`STACK_INIT` (`0x801FDF00`), with 32 KiB below the stack reserved for it.
`.text`, `.rodata` and `.data` are copied into it at load and `.bss` is added on
top, so **all four cost the same RAM** — moving a function onto the disc saves
its bytes only until something else in RAM has to hold them back.

Free RAM is the gap between the end of `.bss` and the top of that budget:

```
free = 0x801F5F00 - __bss_end      # STACK_INIT - 32 KiB stack reserve
```

`psoxide-pgo ram <map>` prints exactly that, and it is the number in
`LIMITS.md`. At 1.3.0 (after the work below) it is **43,560 B**.

1.4.0 is at **28,952 B** (2026-12-28, `hot=500+order`). The demo-audit
build is the tight one: with a profile that inlined 2 KB more, its boot code no
longer fit the memory it borrows and it did not link. The 14.6 KB since 1.3.0 went
on code and tables for repeaters, buttons, sticky pistons and pressure plates,
their tiles, the cell/kind split, the tutorial world (2,008 B of data then; a file on the disc since) and
drawing large near faces in quarters. No single symbol dominates; the table
below is still 1.3.0's.

After 1.5.0-pre1 (2026-12-30) three things of that table are gone or smaller:
`PACK_TABLES` (a take is packed in the mesher's scratch, lent by
`world::lend_mesh_scratch`), `RAY_DIRS` (256 bytes by symmetry) and a second card
reader in the code. The splitscreen program leaves out the code for demos
(`demo_run::CAN`), 50 KB with what hangs on it. The far view (`FAR-VIEW.md`) took
most of it again: **43,952 B** are free in the one-player program and **40,648 B**
in the splitscreen one.

**Keep at least 32 KiB free in both**, for the blocks, items and features to come.
For the one-player program the boot code is the limit before the heap is: it must
end below `BOOT_RUN_END`, and its figure above is up to there.

## The largest residents

Sizes from `llvm-size -A` on the shipping ELF (`1.3.0` working tree,
`text 874,304 / data 96,520 / bss 996,400`, the boot segments included in
text).

| Bytes | Symbol | Live when |
| --- | --- | --- |
| 190,860 | `EDITS` | always: the 20,000-record edit store |
| 133,012 | `save::JOB` | memory-card jobs only |
| 114,416 | `save::BUF` | world load/save, demo record/playback |
| 54,144 | `world::rle::BLK` | always: the 9 packed chunks |
| 46,000 | `world::ARENA_F` | always: mesh faces |
| 45,056 | `QUADS` | every frame: world quads |
| 45,056 | `NEAR_TRIS` | every frame: near shell |
| 32,768 | `world::MESH_SCRATCH` | every frame: the chunk being meshed |
| 32,768 | `world::GEN_SCRATCH` | every frame: the chunk being generated |
| 24,576 | `UI_POOL` | menus/HUD |
| 24,576 | `save::PACKED` | packing a world |
| 23,000 | `world::ARENA_S` | always: per-face AO/light |
| 16,384 | `save::PACK_TABLES` | packing a world or a demo |
| 15,552 | `world::LIGHT_MAPS` | always: light floods |
| 13,824 | `MOB_QUADS` | every frame: mobs |
| 13,040 | `world::POOL_PLANE_BOUNDS` | every frame: per-plane cull rects |
| 12,167 | `world::BSNAP` | a blast in flight |
| 12,000 | `world::SURV_F` | every frame: faces past the cull |
| 12,000 | `world::MESH_FACES` | every frame: a chunk's faces |
| 11,264 | `PLANT_QUADS` | every frame: plants |
| 10,816 | `blast::RAY_DIRS` | a blast in flight |

Two pairs look mergeable and are not:

- **`GEN_SCRATCH` / `MESH_SCRATCH`.** Generation and meshing both advance every
  frame (`world::gen_tick` and `world::stream_tick`), one chunk each, so one
  chunk is being generated while a *different* one is meshed. They were split
  for exactly that reason; merging them makes the mesher read the generator's
  half-built chunk.
- **`save::JOB` / `save::BUF` / `save::PACKED` against the render scratch.** The
  saving and loading screens still draw, and packing walks the live world
  (`EDITS`, `BLK`) to serialise it. There is no frame in which the card scratch
  is idle while the world is not being read.

## What a disc code overlay would buy (measured)

The SDK supports simple fixed-address overlays: code the linker leaves out of
the EXE (`-T psoxide-overlay.ld`, `.text.overlay.N`) and `psx-exe --overlay`
writes to a separate file, read from the disc into a host buffer in `.bss`.
The buffer is as large as the **largest** overlay in the slot, so *n* mutually
exclusive overlays return `sum(sizes) - max(sizes)`.

Four overworld generators exist (V2, V1, Flat, Sky) and only one is
needed at a time, so the idea was to put all four in one slot. The cost of each
was measured by making one `mode` accessor return a constant, rebuilding, and
diffing `psoxide-pgo ram` (see *How to measure* below):

| Constant | Extra free RAM | Means |
| --- | --- | --- |
| `alpha() = false` | 16,672 B | V2-only code |
| `flat() = false`, `sky() = false` | 1,936 B | Flat + Sky column generators |
| `alpha() = true` | 10,752 B | V1 + Flat + Sky |
| all four | 27,424 B | every overworld generator |

On paper a four-overlay slot is worth `27,424 - 16,672 = 10,752 B`. It is worth
much less than that in practice, and not worth building:

- **V2 and V1 are not separable functions.** Since 1.3 they are one
  `gen_column`/`shape_from` with a two-row const table; the 16,672 B and 8,816 B
  above are the `if mode::alpha()` bodies the compiler folds away, sitting
  inside the same hot functions. Moving them would mean dispatching every such
  branch — i.e. putting a trampoline in the per-column inner loop of a 33 MHz
  R3000.
- **The only code that is genuinely a separate function** is
  `gen_flat_column` / `sky_column`, which is the 1,936 B.
- A resident trampoline per entry point (`gen_columns`, `height_at`,
  `biome_at`, `pick_spawn`, …), the `.bss` host buffer rounding, and the
  `hazard-scan`/`check-mfc0` constraints on overlay code all come *out* of
  that 1,936 B.

So the ceiling is a couple of kilobytes for a disc-file format, a loader, a
swap point in the world-open path and a new way for a build to fail. The
generator also runs during play (chunk streaming), so it can never be swapped
out mid-session anyway: the only swap point is the loading screen.

## What actually came back

- **One match-finder table set for the save and the demo (16,384 B).** The
  world save and a demo take each carried a 16 KiB `fastlz::Tables`; they never
  pack at the same time and every packing call resets the tables, so one set in
  `save::PACK_TABLES` serves both. `23,080 -> 39,464 B` free. Host tests,
  `make compile`, the link gates and a disc smoke boot all pass.
- **DEMO7 retired (`legacy` + `hand` + the demo-only v24 reader, 13,440 B).**
  Greenvale's snapshot was the last v24 payload, and the demo-only exception
  kept the pre-v25 count-per-kind inventory screen, its input grammar and the
  v24 loader linked. The old demo is replaced by a fresh four-block take on the
  current format and the whole path is deleted. `39,464 -> 57,096 B` free.
- **The explosion stall fix spends 5,040 B of that (52,056 B free).** Logging a
  crater's holes in one pass needs a run buffer and a merge path in the edit
  store (`Edits::record_runs`, `world::BJ_RUNS` 768 B, 5 KB in all with its
  code), and replaying a chunk's edits onto `GEN_SCRATCH` before packing costs
  a second copy of that loop (`world::replay_edits`). It buys the fix in
  `AUDIT.md`: the six 2.5-to-5 s lab freezes and the 0.8 s stream hitch are
  gone, frames over 6 M cycles 23 -> 3, worst 170 M -> 38 M (the lab's own
  block writes, 81 M before). The `ram-stress` and PGO gates both still pass
  with 3,824 B over `PGO_RAM_FLOOR`.
- **The mine demo's crater log spends a second 5,232 B (46,824 B free).** The
  work was landing in single frames when DEMO8 ("Dwarven Deep Mine") played
  back. The crater log is now exact (the blast cube holds only the cells the
  blast changed, `blast::Cube::unset`), logs a z-spanning box for columns that
  lost the same rows (`edits::Run::dz`), and lands in the store in one shift
  while the join pass that re-cuts those boxes into the few the crater always
  held runs one record a frame (`Edits::merge_pending`, driven from
  `world::edit_merge_tick`). `Edits::sync_chunk`, which reconciles a chunk's
  saved edits with fresh terrain, only runs when the store is short of room and
  then on one chunk in four. The worst guest frame of the demo went
  24.5 M -> 6.0 M cycles (median 0.83 M) and all of it is code: `.bss` grew 432 B
  (`BJ_RUNS` 128 runs with a `dz`, `BJ_OV`, the join cursor), the rest is
  `record_runs`/`runs_overlap_flags`/`merge_pending`/`record_plain` and their
  callers. The floor moves with it (42,616 B); `ARENA_PER_SLOT` is the next
  lever.
- **The 1.3 finish costs 2,912 B (43,560 B free).** The door push-out is 352 B;
  the rest is the 1.18-style cave chambers and the drawn square/triangle badges.
  The chambers are nearly all code: `chamber_at`, `chamber_column`, the
  resumable `GEN_PHASE` 4 pass and its cursor (four `i32`, no scratch array --
  a column decides its vertical span with one `isqrt`, so there is no 3D noise
  lattice), and the host-only `FACES_PEAK` counter is compiled out of the
  console build. `AUDIT.md` has the mesh measurement (peak 1316 faces against
  `MAX_FACES` 3000) and the rationale for rooms instead of a density field.

## If more RAM is needed, in order of value per risk

1. **Mesh arena budget, `ARENA_PER_SLOT` 1150 -> 1000 (9,000 B).** −6,000 B of
   `ARENA_F` and −3,000 B of `ARENA_S`. Cost: denser chunks compact and then
   truncate sooner; the `ram-stress` feature (slot 500 + invariant checks) is
   the harness for measuring how often.
2. **`POOL_PLANE_BOUNDS` (13,040 B).** Two `u8` plane coordinates per entry
   instead of a `u32` would halve it, at the cost of a packing change in
   `commit_mesh` and the cull loop. The per-plane rect is a pure culling
   accelerator; dropping it entirely restores per-face testing.
3. **`save::JOB` staging (up to ~90 KB).** `psx_mc::CardJob` copies the payload
   into `Stage<N>` so it can step the write across frames from data the caller
   may not mutate. Writing from `BUF` in place needs a `psx-mc` API change,
   which means a commit on the pinned PSoXide fork (`voxide-opt`) and a
   `components.lock.json` bump — not a local edit to `.psoxide/`.
4. **Overlays.** See above: under 2 KB net.

## How to measure

```bash
T=~/.cache/voxide-toolchain
export RUSTUP_HOME=$T/rustup CARGO_HOME=$T/cargo PATH=$T/cargo/bin:$PATH
make compile
.psoxide/target/release/psoxide-pgo ram \
    "$(ls -t game/target/mipsel-sony-psx/psoxide-pgo-maps/*.map | head -1)"
```

To attribute code to one configuration, make a `mode` accessor return a
constant (`game/src/mode.rs`), rebuild, and compare: the difference is the code
reachable only through that branch — inlined bodies included, which is why this
over-reports what an overlay could take out. Revert with
`git checkout -- game/src/mode.rs`; the maps are keyed by hash, so a constant
build never overwrites the shipping map.
