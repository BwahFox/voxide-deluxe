# Mega-edits experiment (branch `wip/mega-edits`)

How big can the edit store get before the PS1 runs out of RAM, and what does
each byte cost? This branch is a throwaway stress experiment: no save-format
compatibility work, no PC-port work, and the render settings are deliberately
sacrificed to the store.

## Result

| | 1.1.3 | mega-edits |
| --- | ---: | ---: |
| RAM records (`edits::CAP`) | 4,096 | **65,535** (u16 ceiling) |
| Named home/protected chunks (`CHUNKS`) | 256 | **2,560** |
| Record RAM | 8 B + 1 B kind = 9 B | 8 B + 5/8 B kind = **8.625 B** |
| Edit-store `.bss` | 38,144 B | **578,576 B** |
| Records per card save | 4,096 (boxes) | **4,096 boxes / 8,192 single cells** by byte budget |
| Chunk headers per card save | 256 | 256 (unchanged) |
| `.text` | 797,496 B | 794,768 B |
| `.data` | 93,064 B | 92,968 B |
| `.bss` | 1,094,160 B | 1,098,288 B |
| Boot-overlay headroom | 872 B | **2,488 B** |

That is **16x** the records for **+4,128 B** of total `.bss`. Everything else
came from other tables.

`__bss_end` is `0x801F4DE8`, leaving 12,568 B below the `0x801F7F00` line
`LIMITS.md` uses as the free-RAM reference. The boot overlay is the tighter
side: it ends at `0x801F8148`, only 2,488 B below `BOOT_RUN_END` (`0x801F8B00`).
Both `make compile` gates (cache, inline) pass and the `no64` scan is clean.

## Where the RAM came from

These are the measured steps, not estimates. Each row is a build that linked.

| Trade | Freed |
| --- | ---: |
| Jukebox CD-DA support removed (soundtrack is XA only) | 2,856 B `.text`, 64 B `.data` |
| `GRID` 5x5 -> 3x3 loaded chunk ring (render ring was already 3x3) | ~105,700 B |
| `CHUNKS` 8,000 (first draft) -> 2,560 home/protected-chunk tables | 27,200 B vs the 8,000 draft (1.1.3 held 256) |
| World quads 1536 -> 512, near tris 1536 -> 512 | 180,224 B |
| AO quads 384 -> 32 | 39,424 B |
| Plant quads 256 -> 32, max plants/chunk 192 -> 96 | 23,552 B |
| `UI_POOL` 7168 -> 3072 words | 32,768 B |
| Face arena 1224 -> 1150 faces/slot | 4,440 B |
| 5-bit packed shape kind (was one byte per record) | 24,574 B at 65,535 |
| Draw distance 20 -> 16 blocks (`DRAW_BLOCKS`; `RENDER_R` 2 -> 1) | mesh ring, plant and AO pools sized from it |

The load-bearing ones are the draw distance and the chunk ring. At
`DRAW_BLOCKS = 16` the render ring is 3x3 chunks, so the fifth ring of loaded
chunks was never drawn; cutting `GRID` to 3 removed the whole 4-chunk-wide
margin. It also drops `BLK` (the RLE arena, 6,016 B per chunk) by 96 KB.

## How the store is laid out

* `lo: [u32; CAP]` - x0 15 bits | z0 15 bits | y0 low 2 bits.
* `hi: [u32; CAP]` - y0 high 4 | ex 7 | ez 7 | y1 6 | block 8.
* `kind: [u8; CAP*5/8]` - shape kind 0..=16 (box, line, ribbon 2..16), packed
  five bits each; one spare byte lets a read span two bytes safely.

A record still costs 8 bytes plus 5 bits. `get_rec`/`put_rec` mask the packed
kind; only four places touched the array directly, so the change is small. The
cost is a few extra ALU ops per record read (the PS1 has no data cache) and an
8-bit-at-a-time block move when records shift on insert/remove.

`dim_n` is `[u16; 3]`, which is what pins `CAP` at 65,535. Going past it needs
a wider dimension counter and more RAM; there is no cheaper ceiling nearby.

## Save behaviour

The card layout is untouched in size and shape (VOXS v26, 6 B world records,
`CARD_MAX = 2 + 256*7 + 4096*6 = 26,370 B`, 256 chunk headers). `BUF` and `JOB`
keep their 1.1.3 sizes, so raising the save cap would have cost roughly 2.4x its
size in RAM (both buffers hold a copy).

What changed is how that budget is spent. `card_representable()` used to require
`n <= 4096`, which threw away most of the 26,370 B whenever the records were
small (a single cell is 3 B on the card, a world box 6 B). It now admits by
exact packed bytes (`Edits::packed_bytes()`), with an O(1) fast path for the old
all-boxes case:

| cheapest form | B/rec | 1 chunk header | 256 headers |
| --- | ---: | ---: | ---: |
| single cell (`EDIT_REC`) | 3 | 8,787 | 8,192 |
| x-run (`RUN_REC`) | 4 | 6,590 | 6,144 |
| chunk-local box (`BOX_REC`) | 5 | 5,272 | 4,915 |
| world box / line / ribbon | 6 | 4,393 | 4,096 |

So a build of small edits saves **2x** the records in the same card budget, and
a boxed build gains a few when it names few chunks (4,393 world boxes in one
chunk against 4,096 before), because the header allowance no longer has to be
spent to admit them.

`save::start` also runs `Edits::compact_blocks()` *before* the fit test (the
same pass `serialize_into` already ran): AIR leaf decay and remodel splits can
leave fragments a repack covers, and the repack is often what brings a store
back under the budget. Demo recording checks the same thing and refuses with
`WORLD TOO LARGE FOR DEMO` rather than recording a snapshot without its edits.

A store that still does not fit is refused **before any card I/O**:

* `Edits::card_representable()` = byte estimate within `CARD_MAX` and at most
  `SAVE_CHUNKS` headers; a cheap lower bound rejects the clearly-too-big case
  without walking the table.
* `Edits::write_packed()` returns 0 when it does not fit (and bounds-checks
  every write against the caller's slice).
* `save::start()` sets `REFUSE_SAVE`; `pump()` reports the new
  `save::Outcome::TooManyEdits`, shown as `WORLD EDIT LIMIT - NOT SAVED`
  (hardware-test outcome code 10).

The whole 65,535-record store does not fit even in the best case: 8,787 single
cells are about 26 KB, but 65,535 is 192-384 KB, i.e. 1.6x-3.2x a whole 120 KiB
card. A v27 card layout would be the next step; the cheap version is **8-byte
world records** by storing home-chunk-relative x0/z0 (chunk index + 4+4 local
bits instead of 15+15 world bits), which frees 10 bits a record and could also
shrink the existing payload by ~13%. That is a rewrite of the sort/merge/pack
paths, not a constant.

## Height (deferred, with the numbers)

The world is 64 blocks tall (`CHU`); raising it does **not** raise terrain, so
the extra rows are one air run per column. The costs are:

* **Edit records.** `y0` and `y1` are 6 bits each. 65..128 rows need 7 each, so
  the record needs two more bits. The cheapest home is the byte-packed kind
  stream (5 bits a record, three unused at the end): widen it to 7 bits, which
  takes a record from `8.625` to `8.875` B (`+16,382 B` at `CAP = 65,535`).
* **Mesher masks.** `Mask64` is `[u32; 2]`; 128 rows need `[u32; 4]`. The
  CHU-sized statics (`FMASK`, `FMASK_BITS`, `Y_COLS`, `SPEC`, `COL_MESH`,
  `COL_SEE`) grow by `+11,776 B` (`Mask96` would be `+5,760 B`, but it buys
  only 65..96 rows, so 128 is the better trade).
* **RLE arena.** No new `.bss`: each column gains one `(AIR, n)` pair (512 B a
  chunk), which fits the existing 6,016 B `BLK_BUDGET` headroom.

So 128 high adds about `28,158 B` if the store stayed at 65,535. The boot
overlay has 2,488 B free, so `CAP` must come down to about 62,600 to pay for
it; at `CAP = 62,000` the total edit store is actually 3.2 KB smaller than
today (5.7 KB of boot headroom), while keeping about 15x the 1.1.3 records and
doubling the build height. Height 96 would need `+22,142 B` and `CAP` ~63,300,
so the extra 6 KB for 128 buys the full range; there is no useful cheaper stop
between 64 and 128.

The remaining work is mechanical but wide: every `Mask64` that covers a column
becomes a 128-bit set (`plane`, `bits`, `COL_MESH`/`COL_SEE`, `rset_mask`), the
meshers walk 128 planes, and light/sky/pick/mob loops change from 64 to `CHU`.

The card form moves too, but only in one place. The 16-bit cell tag is
`y << 8 | z << 4 | x` with the record type in bits 14..15, so 7-bit `y0` has
nowhere to go in a 3 B single cell. Every other form has slack: a run length
is at most 15 (same-chunk x), box `hi` bits 14..15 are unused, plain world
boxes leave payload bits 20..23 free, and line/ribbon bits 11..15 are unused.
So a single cell at `y >= 64` can be written as a zero-length run (4 B) while
the other forms stay their current size; the cheapest-save table shifts to
6,590 cells in one chunk / 6,144 across 256 headers. That is a VOXS v27
change (the branch already refuses incompatible stores rather than truncating).

## What it costs in play

All of these were already tight on 1.1.3; the branch spends them on the store.

* 512 world quads and 512 near tris per frame (from 1536 each), 32 AO quads
  (from 384), 32 plant quads and 96 plants a chunk (from 256/192).
* 1150 face-arena entries per chunk slot (from 1224).
* 3072 UI words per arena (from 7168); the UI already skips a packet that does
  not fit.
* A loaded ring of 3x3 chunks: exactly the drawn ring, with no prefetch row.
  Crossing a chunk border now remeshes/loads immediately, so watch for hitches.
* The title screen, terrain and attract demo render in the PSoXide emulator, but
  this is not a playable-quality configuration: geometry past the caps is
  dropped, not drawn.

## Validation

* `tools/host-tests` `blocks` suite: all edits tests pass (including the
  card-layout round trip, the cap/refusal tests and the full-store fill at
  `CAP`). The two full-store fill tests are `#[ignore]`d because they insert
  tens of thousands of cells into one chunk in a debug build (minutes each);
  run them with `cargo test --release --test blocks edits:: -- --ignored`
  (about 2.5 min). The enlarged store is built on test thread stacks, so both
  `tools/host-tests/.cargo/config.toml` and `tools/voxide-tools/.cargo/config.toml`
  set `RUST_MIN_STACK = 32 MiB`; the PS1 build only ever uses the static. New
  tests cover the packed 5-bit kind at byte boundaries, both directions of the
  packed shift, the byte budget (`packed_single_cells_use_the_whole_card_budget`
  fills one chunk to exactly `CARD_MAX` and refuses the next cell, about 8 s in
  a debug build) and that the estimator equals the writer for the 3/4/5/6 B
  record forms.
* `make compile PGO_VARIANT=hot=500`: link, cache gate, inline gate and `no64`
  pass. The PGO layout is stale by design (code changed); regenerate with
  `make pgo-order` before this ever merges.
* PSoXide emulator (pinned emulator, no BIOS): boots to the title from the
  branch disc; the World list reads the card; the 4,096-record / 256-header
  `VASTX25` example save loads and the world renders.
* In-game refusal check (emulator, loaded `VASTX25`): the pause menu reads
  `EDITS FREE 61439 / 65535`, confirming all 4,096 card records loaded into the
  larger RAM store. Mining one block moves it to `61438` (one more record), and
  SAVE WORLD then shows `WORLD EDIT LIMIT - NOT SAVED`. The card file's mtime
  and hash are unchanged, so the refusal happens before any card I/O.
* In-game acceptance check (emulator, a playable `VASTX25` payload whose edit
  section is replaced by 8,192 single cells, exactly `CARD_MAX` = 26,370 B):
  the world loads, the pause menu reads `EDITS FREE 57343 / 65535` and SAVE
  WORLD runs its progress screen and reports `SAVED`. The card still inspects
  as 8,192 records / 256 headers / 26,370 B, so the whole byte budget was
  written. The old `n <= SAVE_CAP` rule would have refused this store.
* The emulator can snapshot the loaded world (`--save-state-at-tick 6500
  --save-state-out vast-loaded.pstate`) and resume it with `--savestate`: a
  check that otherwise needs ~4 billion instructions to reach the world takes
  about a second. Pad scripts then start at route tick 0 of the resumed run.
  The pause menu's selected row only changes its bevel brightness, which is
  easy to miss in a scaled PPM, so confirm the activated row from the outcome
  line/`OPT_MSG` rather than the highlight.

## Gotchas found along the way

* The first failure when `.bss` grows is the **boot overlay**, not the linker
  RAM region: `.boot` is copied to `__bss_end` and must leave
  `BOOT_STACK_OVERRIDE` (0x5400) below `BOOT_RUN_END`. A `.bss` byte costs a
  boot-overlay byte, so measure `BOOT_RUN_END - __boot_end`, not just the
  region size. At 40,960 records with a 5x5 ring the overlay missed by 168 B;
  at 65,535 with the 3x3 ring it has 2,488 B.
* `MAX_PLANTS`/`PLANT_HIGH_WATER` were hardcoded against 192; the watermarks
  now derive from `CROSS_PLANT_QUADS`.
* The World list prints the record count only (`EDITS n`): a fixed `/4096`
  denominator would be wrong now that the card budget is bytes and a save can
  hold 8,192 single cells.
* Do not raise `SAVE_CAP` while chasing RAM: `BUF` and `JOB` both hold
  `CARD_MAX`, so every save byte costs about 2.4 B of `.bss`.
