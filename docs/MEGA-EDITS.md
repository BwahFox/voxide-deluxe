# Mega-edits: the 1.2.0 edit store

> **Status: shipped as VoXide Deluxe 1.2.0.** `CAP = 20_000`, the 2,560 home
> chunks, the packed card section and the v2 payload codec are the 1.2 format,
> and the PC port matches them. While this document was written the card
> format was called **v27**; the shipped format is **VOXS v28** -- v27 is the
> same layout without the y high bits for 128-tall chunks, never released, and
> 1.2 refuses it (`save-convert` rewrites such a card once). Read "v27" below
> as "the packed-edit section" unless the paragraph is explicitly about that
> intermediate layout. The `wip/mega-edits` branch is retired.

How big can the edit store get before the PS1 runs out of RAM, and what does
each byte cost? It began as a throwaway stress experiment -- no save-format
compatibility work, no PC-port work, render settings deliberately sacrificed to
the store -- and 1.2.0 is what it turned into.

## Result

Two passes were built. The first raised `CAP` to 65,535 (the `dim_n` u16
ceiling, a 578,576 B store) by cutting the renderer to the bone; it linked
with 2,488 B of boot headroom but a meadow rendered as bare dirt. The second,
and the one this doc describes, is `CAP = 20,000` with 1.1.3's plant density
restored: five times the records and **375,936 B less `.bss`** than 1.1.3.

| | 1.1.3 | mega-edits |
| --- | ---: | ---: |
| RAM records (`edits::CAP`) | 4,096 | **20,000** |
| Named home/protected chunks (`CHUNKS`) | 256 | **2,560** |
| Record RAM | 8 B + 1 B kind = 9 B | 8 B + 5/8 B kind = **8.625 B** |
| Edit-store `.bss` | 38,144 B | **185,835 B** |
| Records per card save | 4,096 (boxes) | **20,000 small boxes / 35,461 single cells** by byte budget |
| Chunk headers per card save | 256 | **1,280** |
| `.text` | 797,496 B | 796,468 B |
| `.data` | 93,064 B | 93,576 B |
| `.bss` | 1,094,160 B | **883,136 B** |
| Boot-overlay headroom | 872 B | **223,512 B** |

The store is 4.9x 1.1.3's for +147,691 B, and the v27 save buffers (`BUF` and
`JOB`, both `CARD_MAX`-sized) add +164,912 B on top; the render trades below
still pay for both. `__bss_end` is `0x801C0E88`; the boot overlay ends at
`0x801C41E8`, 223,512 B below `BOOT_RUN_END` (`0x801FAB00`). Both `make
compile` gates (cache, inline) pass and the `no64` scan is clean.

## Where the RAM came from

These are the measured steps, not estimates. Each row is a build that linked.

| Trade | Freed |
| --- | ---: |
| `GRID` 5x5 -> 3x3 loaded chunk ring (render ring was already 3x3) | ~105,700 B |
| `CHUNKS` 8,000 (first draft) -> 2,560 home/protected-chunk tables | 27,200 B vs the 8,000 draft (1.1.3 held 256) |
| World quads 1536 -> 512, near tris 1536 -> 512 | 180,224 B |
| AO quads 384 -> 32 | 39,424 B |
| Plant quads 256 -> 128, max plants/chunk 192 -> 192 | 11,648 B (23,552 B at the first draft's 32/96) |
| `UI_POOL` 7168 -> 3072 words | 32,768 B |
| Face arena 1224 -> 1150 faces/slot | 4,440 B |
| 5-bit packed shape kind (was one byte per record) | 7,499 B at 20,000 (24,574 B at 65,535) |
| Draw distance 20 -> 16 blocks (`DRAW_BLOCKS`; `RENDER_R` 2 -> 1) | mesh ring, plant and AO pools sized from it |

CD-DA playback was dropped for a while (2,856 B `.text`, 64 B `.data`) and has
since been restored: with 219.7 KB of boot overlay and the store's own headroom
left, 2.9 KB of code buys back a player feature and costs no RAM.

The load-bearing ones are the draw distance and the chunk ring. At
`DRAW_BLOCKS = 16` the render ring is 3x3 chunks, so the fifth ring of loaded
chunks was never drawn; cutting `GRID` to 3 removed the whole 4-chunk-wide
margin. It also drops `BLK` (the RLE arena, 6,016 B per chunk) by 96 KB.

Against 1.1.3 the books balance like this: the store costs +147,691 B and
`CHUNKS` costs +11,520 B, plants give back 11,648 B, the rows above free about
380 KB, and the draw-distance cut frees more indirectly because the face arena,
plant pool and plane bounds are sized from the loaded ring's slot count
(26 -> 10 slots). Measured net: `-375,936 B` of `.bss` and 2,828 B less
`.text`.

## How the store is laid out

* `lo: [u32; CAP]` - x0 15 bits | z0 15 bits | y0 low 2 bits.
* `hi: [u32; CAP]` - y0 high 4 | ex 7 | ez 7 | y1 6 | block 8.
* `kind: [u8; CAP*5/8]` - shape kind 0..=16 (box, line, ribbon 2..16), packed
  five bits each; one spare byte lets a read span two bytes safely.

A record still costs 8 bytes plus 5 bits. `get_rec`/`put_rec` mask the packed
kind; only four places touched the array directly, so the change is small. The
cost is a few extra ALU ops per record read (the PS1 has no data cache) and an
8-bit-at-a-time block move when records shift on insert/remove.

`dim_n` is `[u16; 3]`, which caps the store at 65,535 records; the first draft
used that ceiling. At 20,000 the store sits deliberately below it: the card
budget, not the u16, is what limits a save.

## Save behaviour

The card format is VOXS v27. The edit section is self-describing (a `0xFFFF`
marker word, then the header count) and packs tighter:

* chunk header 5 B (dim 2 bits, chunk x/z biased by 1,024 in 11 bits each,
  count 15 bits with the protected flag on top), up from 7 B;
* single cell 3 B, x-run 4 B, chunk-local box 5 B (unchanged);
* world box 5 B when its extents are <= 63 and its height <= 15: tag, the
  block's full byte, then 6+6+4 bits of extents and height;
* 7 B only for the hard cases (extents over 63, height over 15, every line and
  ribbon): `0xFF` marker, then a u32 with the block and a shape nibble.

`CARD_MAX = 4 + 1,280*5 + 20,000*5 = 106,404 B`, so a store of `CAP = 20,000`
five-byte world boxes fits a **14-block** card file beside the one-block
settings file (14 blocks hold 114,432 B; the non-edit sections take 6,178 B).
`SAVE_CHUNKS` rises to 1,280 headers (a 640x640-block square). `BUF` and `JOB`
grow to `MAX_PAYLOAD = 112,582 B`, about +163 KB of `.bss` over 1.1.3; the render
trades banked 382,648 B, so it fits. `BUF` later grows to 114,416 B so a recorded
demo can use the whole card (`JOB` follows it to 133,012 B, +3,886 B).

What changed is how that budget is spent. `card_representable()` used to require
`n <= 4096`, which threw away most of the budget whenever the records were
small (a single cell is 3 B on the card, a world box 5 B). It now admits by
exact packed bytes (`Edits::packed_bytes()`), with an O(1) fast path for stores
of 4,096 records or fewer:

| form | B/rec | 1 header | 3 headers | 14-block budget |
| --- | ---: | ---: | ---: | ---: |
| single cell (`EDIT_REC`) | 3 | 35,461 | 35,461 | 35,461 |
| x-run (`RUN_REC`) | 4 | 26,596 | 26,595 | 26,595 |
| chunk-local box (`BOX_REC`) | 5 | 21,276 | 21,275 | 21,275 |
| small world box (`SMALL_BOX_REC`) | 5 | 21,276 | 21,275 | 20,000 (`CAP`) |
| extended line/box (`EXT_REC`) | 7 | 15,197 | 15,196 | 15,196 |

So a build of single cells still saves far more than `CAP` records, a full
`CAP` store of small world boxes fits exactly, and only stores dominated by
extended records (long lines, ribbons, huge boxes) stop at ~15,200.

`save::start` runs a coalescing pass *before* the fit test when, and only when,
the store does not already fit: AIR leaf decay and remodel splits can leave
fragments a repack covers, and the repack is often what brings a store back
under the budget. Demo recording checks the same thing and refuses with
`WORLD TOO LARGE FOR DEMO` rather than recording a snapshot without its edits.
See below for why the pass is gated on the byte estimate.

### Saving no longer repacks a store that already fits

`save::start` ran `Edits::compact_blocks()` on every save (and every world
load, and every demo snapshot). The greedy box pass is much more expensive than
the pack itself; on the 20,000-record showcase one save spent about 11 seconds
of PS1 time (660 vblanks) in it while producing **zero** merges, because the
store was already maximal boxes. On the host the same pass over the showcase
takes 57 ms where the pack takes 1.3 ms, so it is a ~40:1 tax on the one job
that has to happen to save at all.

Compaction is a fit remedy, not housekeeping, so it is now gated on the packed
byte count: `Edits::compact_for_card()` returns at once when
`card_representable()`, and only a store whose packed layout would not fit the
card is repacked. A save of a store that fits (the common case, including a
world just loaded from a card) now costs the pack alone, well under a second;
a fragmented store that would not fit still gets the full coalescing pass.

### The saving screen moves while the payload is packed

`compact_blocks` and `write_packed` used to run inside one `save::begin` call.
On a store that needs the repack that is a long CPU burst with the saving
screen already on the display, and the bar cannot move through it because no
frame is drawn between the first `present_saving` and the start of the card
job: the game looks hung for as long as the pack takes.

Both passes now take a progress callback (`compact_blocks_ticked`,
`write_packed_ticked`), called once per home chunk, every 64 records of the
greedy window scan, and once per packed chunk. `save::begin_with` scales those
onto the first quarter of the bar (`PREP_SPLIT = 64`) against a work estimate
taken from the store's records and chunks, and calls the caller's frame tick at
most every 3 vblanks, which draws the loading screen and flips, so the block
keeps turning and the bar advances through the work. The card job fills the
other three quarters; `save::progress()` is monotone across both phases. Jobs
that do no packing (demo writes, card copies, region arrival saves) leave
`PREP_SPLIT = 0`, so their bar still starts at zero. The "large world" warning
is set before the pack from the record count (`PREP_SLOW_EDITS`), instead of
appearing only once the packed size is known.

Measured on the showcase through the PSoXide frontend, before and after: the
old build stopped flipping for 665 consecutive vblanks (11 s) right after
SAVE and then showed the bar; the new one has no gap longer than a few vblanks
anywhere in the save (53 non-flipping ticks in the whole save, the longest run
16, all in the first 80). The remaining ~120 s of the save is the card itself — 14
blocks of 64 frames each with the 8-vblank commit wait — and that part draws
through its own job, one frame per frame, as it always has.

### The loading screen moves while the card is read

Loading a 14-block world is a blocking `Card::read`: the drive moves ~900
frames of 128 B one after another and nothing is drawn between them, so the
loading screen sat still for the whole read. A still screen for ten-plus seconds
looks exactly like a crash, which is the complaint the saving screen earned.

`save::load` now wraps the card in `PacedCard`, a `psx_mc::Block` that forwards
every `read_frame` to the hardware and reports progress after it, at most every
6 vblanks (`PACE_DRAW_VBLANKS`), so the caller draws the loading screen while the
drive works. The bar is sized from the block chain of the file being read
(`Card::find` + `Card::chain`, a score of frames) before the read proper, and
re-sized for a region file if the world carries one. One repaint in six rather
than one per frame keeps the read at its old speed: a frame read is about a
display period already, so every repaint costs the read the time it takes.

Measured on the 13-block showcase: the 600-vblank load screen used to hold **one
pixel-identical frame** for the whole read (consecutive captures at 3400, 3500,
3600, 3700 and 3800 all compare 0 pixels different). It now repaints ~10 times a
second, so the block turns and the bar climbs 0 to 100% across the read, and the
total load time is unchanged. The route log's flip column is not usable as the
measure here — it reports 0 for stretches that provably redraw — so this was
checked by comparing captures.

What is left still after the read is a ~150-vblank burst that comes after the
bar fills: the store walks that follow the parse (`note_torches` /
`regrow_from_edits`, one `for_each` over the shape-expanded cells — ~597k of
them on the showcase — plus the torch pass). Windowed PC samples put it in
`Edits::for_each` / `Edits::shape` / `get_rec`, not in the transport. That is
pre-existing and the same in both builds; giving `for_each` a tick the way
`compact_blocks` has one would cover it too, if 2.5 s of still screen after a
moving bar ever matters.

A store that still does not fit is refused **before any card I/O**:

* `Edits::card_representable()` = byte estimate within `CARD_MAX` and at most
  `SAVE_CHUNKS` headers; a cheap lower bound rejects the clearly-too-big case
  without walking the table.
* `Edits::write_packed()` returns 0 when it does not fit (and bounds-checks
  every write against the caller's slice).
* `save::start()` sets `REFUSE_SAVE`; `pump()` reports the new
  `save::Outcome::TooManyEdits`, shown as `WORLD EDIT LIMIT - NOT SAVED`
  (hardware-test outcome code 10).

`save::plan` now preflights exact file sizes with `demo::blocks_for_len` (the
first card block holds less than the rest) and reserves one block for the
settings file when the card has none, so a 14-block world cannot leave the
profile homeless.

### Card capacity, proven on the PS1 build

A card holding the worst realistic case — `CAP = 20,000` small world boxes
(40,000 cells) in one dimension — was written on the host and loaded and
re-saved by the PS1 build in the PSoXide frontend:

* file `BESLES-00000VOXIDE01`: `VOXS v27`, 20,000 records, 1,250/2,560 headers,
  106,254 B of edits, **14 blocks**, 106,753 B;
* the card is left with **1 of 15 blocks free** for `BESLES-00000VOXSET1`;
* with that settings file in the last block (0 blocks free) the world still
  loads and **re-saves in place**: a same-name replacement reuses its own
  block chain, so `plan` needs only the blocks beyond what the file owns and
  the save succeeds with no free block at all.

`present_saving` shows the amber "Large world: saving may take a minute or
more." line (and moves the bar down to make room) once the staged payload is
`SLOW_SAVE_BYTES = 60,000` or more. The first saving frame is drawn before
`save::begin` packs the payload, so the flag is refreshed every frame rather
than latched with the screen.

### Showcase save: the Great Sprawl

`great-sprawl.mcd` (and its bare `great-sprawl.voxs`) in the example-saves
folder is the playable counterpart: a 40 x 32 grid of 16 x 16 districts over
**640 x 512 blocks**, each with streets, a cobble alley and a lot holding a
townhouse, cottage, park, wheat farm, market plaza or watchtower, plus lamps.

| | |
| --- | ---: |
| records | 19,681 of 20,000 |
| edit cells | 596,861 |
| home chunks | 1,280 (one per 16 x 16 district; the store holds 2,560) |
| edit section | 99,344 B of 106,404 |
| payload / card file | 99,843 B / **13 blocks** |
| records kind | 2,175 single, 1,435 x-run, 15,911 local box, 160 world box |
| cells per record | 30.3 |

The city form is denser per record than a straight line of world boxes (30.3
cells vs 2), so the same 106 KB buys 597k cells and it lands at 13 blocks with
2 free: 1 left for `BESLES-00000VOXSET1` and 1 of headroom, and 7,060 B of
edit budget still unspent. What stops this shape of world is the `CAP` record
count (319 free), not bytes. It is generated by
`pc/examples/sprawl.rs` (`cargo run --release --example sprawl -- out.mcd`),
which walks the grid, compacts through a packed round trip, then spends the
remainder on alleys and lamps; `sprawl_map` renders a top-down PPM of the
edited columns.

### The cell ceiling: how many edited cells one save can describe

A save stores shapes, not cells, so "how many edited cells" has no single
answer; it has a floor and a ceiling.

* **One cell per record** (what a player's hand makes): 20,000 records ->
  20,000 cells.
* **The Sprawl's mix**: 30.3 cells a record -> 596k.
* **One huge record**: a 128 x 128 x 64 world box is 7 B. 954 of them is
  **1,000,341,504 cells** in 11,452 B; v2 makes 2,217 B and the card file is
  **one block**.
* **The ceiling** is the card's 1,280 named chunk headers, not `CAP` or bytes:
  a record's minimum corner must sit in its home chunk, so it can reach
  15 + 128 = 143 blocks on each horizontal axis and 64 in y, and four
  full-height quadrants (15+128 by 15+128) tile that 143 x 143 x 64 box with
  4 records. 1,280 chunks -> **1,675,182,080 cells** in 5,120 records, 39,684 B
  packed (3,555 B on v2), again one block. Two billion needs more than 1,280
  headers.
* Height 128 doubles the same layout to 3,350,364,160 cells.

`tools/host-tests/tests/cell_ceiling.rs` builds the billion-cell store, a
1.5-billion store and the exact ceiling, then runs each through `write_packed`,
`card_representable` and a v2 round trip. None of this is what normal play
looks like: a placed block starts as a one-cell record, and the merge rule is
what turns runs of them into boxes, so a hand-built city still lands around
the Sprawl's 30 cells a record.


## What a world file costs, and what compression would buy

Measured on the Great Sprawl with `tools/host-tests/examples/bench_sizefmt.rs`
(`cargo run --release --example bench_sizefmt -- save.voxs`):

| | |
| --- | ---: |
| payload | 99,843 B |
| edit section | 99,344 B (**99.5%** of the file) |
| header, player, signs, vehicles | 499 B |
| per record | 5 B (19,681 records, 1,280 named chunks) |
| per cell | 0.17 B (596,861 cells) |

The edit section is the file. Everything else a world carries — player, time,
signs, vehicles, chests, seed — is under 0.5% of a big save, so size work is
edit-record work and nothing else.

`psx_mc::compress` (the LZSS the card already knows how to read back, behind
the SDK's `compress` feature) takes that section from 99,344 B to **15,870 B
(16.0%)**, byte-identical on the round trip, and the whole payload from 99,843
to 15,976 B. The records are highly redundant — the same kinds, coordinates
that step by one, repeated chunk headers — which is exactly what a 4 KB-window
LZSS eats.

That is the single largest lever available for card capacity:

* **Blocks.** The 13-block showcase would be ~3 blocks, and the full 14-block
  budget (106,404 B of edits) would hold roughly **600 KB of packed records** —
  six times the cells, or the same world plus room for height, regions and
  whatever the next feature wants.
* **RAM.** `JOB` is a `CardJob<JOB_FRAMES>` sized to stage the whole payload,
  ~112 KB of `.bss`. A compressed file is a sixth of that, so the staging
  buffer could shrink to ~19 KB and hand ~90 KB back to the game.
* **What it costs.** The encoder is the open question: the SDK's `compress` is
  a naive O(n·window) scan that takes 22 ms on the host for this section, so
  the PS1 estimate is a second or two — fine for a save if it runs through the
  same packing bar (`save::begin_with` already paces exactly this kind of
  work), but it should be measured on the frontend before it is promised, and
  a hash-chain finder is the obvious fallback. The decoder is already the read
  path (`Card::read` decompresses into the caller's buffer with no scratch).

The one structural snag is that `Card::write_compressed` wants a scratch buffer
as large as the payload, because the container header needs the compressed
length before the first frame is staged. The clean fix is a staging sink: the
job builds files as frames through `Card<Staged>`, so an encoder that emits into
the stage instead of a scratch array needs no payload-sized buffer at all.

### Compression switched on and measured

Built with the codec in a shipping build (`game/Cargo.toml` enables
`psx-mc/compress`, `save::start` calls `Card::write_compressed` for the world
file with a 24 KiB static scratch, and the icon is patched back afterwards).
`tools/host-tests/examples/pack_card.rs` builds the same card on the host.

Image, `hot=500`, shipping:

| | before | after | |
| --- | ---: | ---: | ---: |
| `.text` | 804,440 | 810,724 | **+6,284** |
| `.data` | 93,752 | 93,864 | +112 |
| `.bss` | 883,152 | 907,728 | +24,576 |

The 24 KiB is `PACK_SCRATCH`, the encoder's output buffer. It is a threshold,
not a promise: a payload whose compressed form fits is stored compressed,
anything else is stored verbatim by `write_compressed`, so no world can be lost
to a codec surprise. (Going to a staged encoder would remove both this buffer
and most of `JOB`; see above.)

Card, the Great Sprawl, written and read back through the card container:

| | blocks |
| --- | ---: |
| plain | 13 |
| LZSS | **2** |

`Card::read` returns the 99,843 B payload **byte-identical** from the 2-block
file, and the in-game WORLDS list simply shows `1: SPRAWL  2 BLOCKS`.

Load, same route and card, on the frontend: the world is up at tick ~3725
against ~4100 for the 13-block file, so ~6 s shorter. The codec costs no extra
freeze of its own — `Card::read` pulls compressed bytes one at a time from the
paced frames and feeds them straight to the decoder, so decompression is spread
across the same bar the read draws. The still stretch that is left after the bar
fills is the post-parse store walk described above, unchanged.

One more win falls out for free: `save::worlds()` reads the **whole world file**
to pick the name, day and edit count out of its header, so the WORLDS list pays
a card read per world. On the frontend that is a 4.3 s no-poll stall for the
13-block Sprawl and under a second for the 2-block one — the list gets faster
in proportion to the file, not just the save.

What the v1 stage left open (all three are closed by the v2 world path below):

* **It did not buy records.** `save::plan` preflighted
  `blocks_for_len(payload)` on the *uncompressed* payload, so the card budget
  was spent as if nothing compressed. Compression bought time and headroom (a
  sprawling world that used 13 blocks left 11 free), not a bigger `CAP`. The
  fix is to encode once into `PACKED` *before* the preflight and stage those
  bytes, which is what the v2 world path does; `CAP` stays 20,000 by choice.
* **`SLOW_SAVE` keyed on the wrong number.** It warned whenever the
  *uncompressed* payload passed 60,000 B, so a compressed save that took 0.7 s
  still told the player it might take a minute. It now keys on the stored bytes.
* **The shipping build needed the fork.** Until `psx-mc` carried the patch, this
  branch's save path was the copy-first `write_compressed`, which a full card
  refuses. See "Both changes belong in the fork" below.

### What it does to the shipped example worlds

The ratio is a property of the *world*, not the codec, and the spread is wide.
`tools/voxide-tools/examples/compress_report.rs` reads each card's payload back
through `psx_mc` and compresses it with the game's chain finder:

| world | payload | blocks | stored | blocks | ratio |
| --- | ---: | ---: | ---: | ---: | ---: |
| SPRAWL | 99,721 | 13 | 16,209 | **3** | 16.3% |
| THE HALL | 16,518 | 3 | 3,509 | **1** | 21.2% |
| METROPOL | 12,291 | 2 | 5,922 | **1** | 48.2% |
| SUNPYRMD | 5,385 | 1 | 3,050 | 1 | 56.6% |
| DEEPMINE | 2,586 | 1 | 1,716 | 1 | 66.4% |
| HARBOR | 3,333 | 1 | 2,380 | 1 | 71.4% |
| **CASTLETN** | **22,788** | **3** | **17,793** | **3** | **78.1%** |
| CATHEDRL | 3,114 | 1 | 2,456 | 1 | 78.9% |
| GREENVAL | 2,182 | 1 | 1,733 | 1 | 79.4% |
| SKYCITDL | 2,680 | 1 | 2,220 | 1 | 82.8% |

Sprawling procedural edits collapse: the Sprawl's records are a handful of
shapes repeated over a huge grid, so the codec finds long matches everywhere.
Hand-built architecture barely moves: Castle Town's 3,911 records carry 209,676
cells across many distinct block kinds and extents, so there is much less to
match.

**CASTLETN goes 3 blocks to 3 blocks.** It lands at 17,793 B against a two-block
payload limit of 16,112 B, so it misses by **1,681 B**. A `save-vacuum` repack to
v27 first gets it to 16,984 B — still 872 B short. That is the data, not the
codec: zlib-9 gets the same payload to 62.0% (14,119 B, which *would* fit two
blocks) and to 6.4% on the Sprawl, and even zlib confined to our 4 KiB window
reaches 65.3% on Castle Town. The difference between 78% and 65% is literal
entropy coding, which this LZSS token stream does not have; the difference
between 65% and 62% is window size, and a bigger window is not worth its RAM
here (8 KiB buys 0.8 of a point).

So compression is a large win for the world this work targets — a sprawling
procedural one, where it turns 13 blocks into 3 — and close to free for a dense
hand-built one. It is not a universal shrink, and the one-block floor means
small worlds gain nothing in blocks at all, only in read time.

### End to end: the game itself wrote the Sprawl at 3 blocks

The patch above was applied to `.psoxide/sdk/crates/psx-mc` and `save::plan`
flipped to `write_compressed_in_place_with`, with `PACK_TABLES` as a 16 KiB
static. Then a card holding the Sprawl **verbatim at 13 blocks** was booted on
that disc and driven by pad pulses (PLAY GAME, one DOWN, OPEN, START, 4x
DOWN, SAVE WORLD):

| | before | after |
| --- | ---: | ---: |
| blocks on the card | 13 | **3** |
| payload | 99,843 B | 99,813 B |
| records | 19,681 | 19,675 |

`save-inspect` reads the new file back through the SDK decoder — 3 blocks,
99,813 B, a valid v27 header and edit section — so the chain finder's stream is
what the shipping reader accepts. The file is 6 records smaller, and that part
is *not* the codec: it is `sync_chunk`'s base-match drop, checked below.

The save's synchronous part is two no-poll spans in the route log, **0.453 s**
(pack and encode) and **0.239 s** (the rest of the plan), after which the card
frames pace as usual; the SDK scan would have spent ~3.5 s on the encode of
this payload alone. The 13-block read before the save was a 7.6 s no-poll span on
the load screen. Nothing was lost: the card had 2 free blocks and the in-place
write needed none.

#### Nothing was lost in the six records

A smaller file is only good news if the world is the same. Checked four ways,
with `tools/voxide-tools`' `save-diff` and `cells_dump`:

| check | result |
| --- | --- |
| cell diff, plain card vs saved card | 354 missing, **0 added, 0 changed** |
| the missing cells, grouped | 3 stone slabs 10x1x11 at y=3, 3 air pockets (3x3x1, 3x3x1, 2x3x1) — 6 records |
| `Edits::read_packed` vs the tools' independent parser, on the plain card | **596,861 cells both** |
| load -> `write_packed` -> reload, on the host | **596,861 cells, 99,344 B both ways** |

So the loss is 6 whole records dropped *before* the writer, and the writer
itself round-trips losslessly. `world.rs::replay_edits` says why, on the frame a
chunk completes:

```rust
EDITS.sync_chunk(dim, cx, cz, |cell, b| bstate::migrate(b) != rget(s, cell as usize));
```

An edit is discarded only when it equals the block the generator just produced
in memory, and `for_chunk` then applies everything that survived. Dropping a
cell that equals the base cannot change the chunk, so the three stone slabs
inside generated stone and the three air pockets in generated air were already
no-ops. That is the invariant; it needs no generator parity to hold, because the
comparison is against the terrain actually in memory.

Confirmed visually as well: the plain card and the saved card loaded with the
same inputs, screenshots at ticks 2600/2800/3000, and the terrain band differs
by **0 pixels** — the only deltas are drifting clouds, the held-item arm and one
mob that wandered in, none of which a save stores.

### The encoder's finder is the real blocker, and it has a measured fix

The SDK encoder's match search is a linear scan of the whole 4 KB window at
every position. On the showcase that is cheap because long matches skip most
positions, but a world whose records share little has no such luck: every
position scans 4096 bytes and finds nothing. Host release, 100 KB:

| payload | linear scan | hash chain (16 candidates) |
| --- | ---: | ---: |
| Great Sprawl | 24 ms → 15,976 B (16.0%) | **0.78 ms** → 16,166 B (16.2%) |
| incompressible (`--random`) | **419 ms** → 112,470 B | **1.9 ms** → 112,470 B |

Host milliseconds do not say what a save feels like, so the encoder was also
timed on the console. `--features cmp-lab` builds a disc whose only difference
is one call on the way into the title screen that encodes 32 KiB of
incompressible bytes; the emulator's route log then shows the stall directly,
because the game stops polling the pad and the row that resumes polling is the
end of the encode.

**72.0 seconds** (2.44 G cycles at 33.8688 MHz), i.e. 0.45 KB/s. A 100 KB
payload of the same character is 3.7 minutes, with the save screen dead for all
of it. Real edit stores are nothing like that — the Great Sprawl's 100 KB costs
about 3.5 s of console time, since the console does ~17× less work than the
worst case — but "real" is the player's world, not the one you measured, and a
world of unique records walks into the worst case.

The hash chain is ~30× faster on real data and ~220× faster on the worst case,
which turns those 72 s into a fraction of a second, for the same bitstream (the
decoder does not change, so the format does not change) and essentially the same
ratio: the budget goes to plausible candidates instead of every byte in the
window.

Measured on the console, same 32 KiB, same buffers, two discs that differ only
in the finder (`cmp-lab` against `cmp-lab-chain`, both in `game/src/main.rs`):

| finder | console stall | stored |
| --- | ---: | ---: |
| SDK linear scan | 72.0 s | 36,864 B |
| `game/src/fastlz.rs` hash chain | **1.27 s** | 36,864 B |

56× on the console against 220× on the host: the chain walks 16 candidates
instead of 4,096 bytes, but each step is now a random load from a 4 KB window
and a 16 KB table, which the 1 KB data cache does not like. Even so, the
worst-case 100 KB payload lands at ~3.9 s, inside the 10 s budget, and real
stores are far cheaper per byte. This is the number that says compression can
ship — on that finder.

A shorter scan window is *not* a substitute, which is worth knowing before
anyone tries it as the cheap option — the ratio collapses and the time does not
improve, because fewer matches means more positions to scan:

| encoder window | ratio | host time |
| --- | ---: | ---: |
| 4096 | 16.0% | 16.6 ms |
| 1024 | 24.3% | 11.9 ms |
| 256 | 67.7% | 13.3 ms |

Both finders are measured by `bench_sizefmt --window` and `--chain`; the chain
one is a prototype in that example, not in the SDK. Shipping it means replacing
`longest_match` and adding `head`/`prev` tables (~32 KB of `.bss` for absolute
positions, halved with ring indices) — the encoder's only real RAM cost, and one
that the staged-sink rewrite above would pay for out of the buffer it removes.

The console stall is reproduced with the `cmp-lab` feature (never ship): it
encodes 32 KiB of xorshift bytes once at the title screen, and

```bash
frontend launch --path <cmp-lab disc>.cue --memcard /tmp/m.mcd \
    --pad-pulses '0x8000@200+8' --route-log r.csv --steps 20000000000
```

then the gap between the route tick where `port1_polls` stops and the row where
it resumes is the encode, in `cpu_tick`. Deleting that one call restores the
1.1.3 boot timeline, which is the control.

### The patch, and the local commit that carries it

`docs/sdk/psx-mc-lzss-chain.patch` carries both changes against `psx-mc` at the
pinned revision, applied at the fork root (`git apply`):

* **`compress_with(src, dst, &mut Tables)`** — the hash-chain finder. `Tables`
  is 16 KiB of `u16` rings; the token loop moved into a private `encode` shared
  with the existing scan through a small `Finder` trait, so both finders emit
  the same bitstream and `compress` keeps its signature and behaviour.
* **`Card::write_compressed_with`**, **`Card::write_compressed_in_place`** and
  **`Card::write_compressed_in_place_with`**. The in-place pair is the one a
  crowded card needs: the copy-first path allocates the whole new file before
  releasing the old, and a card with no free block refuses it — which is
  precisely the case compression exists for.
* **Two crate tests**: both finders decode identically and stay within a quarter
  of the scan's stored size, and a compressed in-place re-save succeeds on a
  card with zero free blocks where `write_compressed` fails.

On the game side the write becomes three lines in `save::plan`: keep a
`psx_mc::compress::Tables` static, and call

```rust
card.write_compressed_in_place_with(target_name, FILE_TITLE, main, scratch, tables)?;
```

`game/src/fastlz.rs` is the reference implementation and the console lab until
then; after the pin bump the lab can call the SDK's `compress_with` and the
module goes away.

Checked against the pinned tree, not just reasoned about: the patch applied to
`.psoxide/sdk/crates/psx-mc` with no fuzz, `cargo test -p psx-mc
--no-default-features --features compress` ran **62 passed** in 0.16 s (the two
new ones included), the two `tools/host-tests` suites that touch compression
still passed against it, and the PS1 build of `game` with `save::plan` flipped
to `write_compressed_in_place_with` completed with cache-gate and inline-gate
both `PASS`. The pinned tree was then restored byte for byte.

It is also already a commit, not just a diff: a local clone of the fork at
`~/.build/PSoXide-voxide` has it as **`845d12f`** on `voxide-opt`, parent
`15fa85b` (the exact revision the lock pins), 62 tests passing, with nothing
pushed. `make psoxide` auto-detects that directory and hydrates `.psoxide/`
from it, so the flip can be built before the pin moves; `PSOXIDE_FROM=` forces
the pinned tree back. After `git push origin voxide-opt`, the remaining work is
the one-line `components.lock.json` bump. `docs/sdk/README.md` has the exact
commands.

### Both changes belong in the fork

Two pieces belong inside `psx-mc` itself, not in this game:

* the match finder (`longest_match` → hash chain with `head`/`prev` tables);
* an entry point that stores bytes the *game* compressed. `write_inner` is
  private and `write_compressed` always compresses internally, so a game-side
  encoder has nowhere to put its output. `write_compressed_in_place` is the same
  gap seen from the other side (the in-place caveat above).

`.psoxide/` is hydrated from the pin and is not tracked here, so the change
lands on `BwahFox/PSoXide` (`voxide-opt`) followed by a lock bump; this branch
carries everything around it: the v27 store, the card plan, the paced screens,
the warning, and the numbers that say what the fork has to do.

The staged write itself is proved on the host instead: `tools/host-tests/
tests/staged_compressed_write.rs` plans a `Card::write_compressed` into a
`CardJob` whose staging queue is smaller than the payload (so only the
compressed form can fit), then reads the file back byte-identical; a second test
checks that a payload the codec cannot shrink is refused with `NoSpace` and
leaves the card image unchanged.

One player-facing wrinkle: `SLOW_SAVE` still decides on the *uncompressed* payload
size (`SLOW_SAVE_BYTES = 60_000`), so a world that now writes in a few seconds
still gets the "saving may take a minute or more" warning. If this ships, the
warning should key on what the save will actually do — the record count, or the
stored size once that is known.

The gate needs `psx-gate.toml` to hold one `psx-mc/compress` exception
(`kind = "feature"`, rule 2). That file is the SDK's sanctioned per-program
escape and keeps `make psoxide` valid; editing `.psoxide/sdk/profile.toml`
directly makes the next hydration refuse the tree.

## The v2 codec: entropy coding on top of the matches

The chain finder made compression affordable; it did not make it small. Three
things still wasted bytes, and all three are measurable on the shipped worlds:

1. **A match is capped at 18 bytes.** The token's length field is four bits
   (`len - 3`), so a 273-byte run of identical cells costs fifteen tokens.
2. **Literals and token bytes share one raw 8-bit space.** On the Sprawl a
   literal is worth 6.05 bits and a distance 9.39, but both cost 8 and 12.
3. **A match is taken greedily**, even when the next position starts a longer
   one.

`game/src/fastlz_v2.rs` fixes all three and keeps the same 4 KiB window:

* lengths 3..=18 are direct symbols; 19..=274 are seven graded classes with
  2..7 extra bits (a flat 8-bit escape cost 1.4 KB on the Sprawl, because 1,461
  of its matches are long);
* literal bytes and length symbols share one canonical Huffman tree of 279
  symbols, which also removes the flag byte entirely;
* distances are one of twelve geometric buckets plus raw low bits (a six-byte
  header gets within 3% of the distance entropy; a full 4,096-symbol distance
  table would need a 2 KB header);
* one-step lazy matching: a literal now is worth it if the next byte starts a
  strictly longer match.

Code lengths are packed two to a byte and capped at 15 bits with zlib's
Kraft-repair, falling back to nothing (the caller stores the payload verbatim)
only if a tree cannot be built at all.

### Each lever, measured on the Sprawl

Every step is a real store measured by `tools/voxide-tools/examples/codec_sweep.rs`
and `codec_v2.rs`, each decoded back to the original bytes before its size
counts:

| build | stored | blocks | what it added |
| --- | ---: | ---: | --- |
| SDK as shipped | 16,209 | 3 | — |
| chain finder | 16,166 | 3 | hash-chain search, same bitstream |
| + long matches | 9,554 | 2 | length escape (up to 274 B) |
| + lazy matching | 9,157 | 2 | one-step lookahead |
| + one Huffman tree over the stream | 8,864 | 2 | byte entropy only |
| + split tables | 8,243 | 2 | literals, lengths and distances coded separately |
| + graded length classes | **7,603** | **1** | seven classes instead of a flat escape |

The single-tree result is why the split matters: one shared tree cannot see
whether a byte is a literal or half a token, so it leaves 700 B on the table
that three tables collect.

### Every world, measured

`codec_v2` on all ten shipped examples plus the two early worlds from the
maintainer's card (`i7:0w201` and the 2,809-byte `WORLD1`):

| world | payload | v1 stored | blocks | **v2 stored** | blocks |
| --- | ---: | ---: | ---: | ---: | ---: |
| i7:0w201 | 677 | 310 | 1 | 352 | 1 |
| greenvale-farm | 2,182 | 1,698 | 1 | 1,468 | 1 |
| dwarven-deep-mine | 2,586 | 1,672 | 1 | 1,420 | 1 |
| sky-citadel | 2,680 | 2,182 | 1 | 1,858 | 1 |
| WORLD1 (card) | 2,809 | 2,368 | 1 | 2,021 | 1 |
| grand-cathedral | 3,114 | 2,435 | 1 | 2,106 | 1 |
| harbor-lighthouse | 3,333 | 2,313 | 1 | 1,991 | 1 |
| sun-pyramid | 5,385 | 2,883 | 1 | 2,408 | 1 |
| metropolis | 12,291 | 5,666 | 1 | 5,060 | 1 |
| the-hallway | 16,518 | 2,484 | 1 | 2,195 | 1 |
| castle-town | 22,788 | 17,586 | 3 | **14,968** | **2** |
| great-sprawl | 99,843 | 9,157 | 2 | **7,603** | **1** |

Two results matter:

* **CASTLETN now fits two blocks** (14,968 of 16,112 B, 1,144 B spare). Without
  entropy coding it needed three no matter what the finder did.
* **The Sprawl fits one block** (7,603 of 7,920 B, 317 B spare). One block is
  the floor: the card's table of contents is block-granular, so a 100 KB world
  and a 7 KB world cost the same on the card.

Small worlds are a wash or slightly worse: `i7:0w201` grows 42 B because two
trees plus a 151-byte header cannot pay for themselves on 677 bytes of scattered
single-cell edits. That is the expected shape — entropy coding needs something
to be skewed — and it is why the save path keeps whichever of "v2" and "verbatim"
is smaller rather than assuming compression always wins.

### What it costs

* **RAM.** The encoder's two Huffman tables are built on the stack
  (`[u32; 558]` weights, `[i16; 558]` parents, plus 279-entry length/code
  arrays) and the decoder needs `279 + 12` code lengths and a canonical order
  array per tree. Under 4 KB, against a 162 KB budget. A shipping
  implementation would make them statics and shrink the depth-first decode with
  a 9-bit lookup table (512 entries, 1.5 KB), which is the difference between
  roughly 15 branches and one table read per symbol. The save path's one new
  static is the encoder's hash-chain `Tables` (16 KiB); the world payload and
  its stored form already fit `BUF` and `PACKED`.
* **Encoder time.** Host: 2.1 ms for the 100 KB Sprawl, 1.8 ms for Castle Town.
  The chain finder alone was 0.55 ms, so entropy coding and the second pass over
  the tokens cost about 3x the search. The console figure is the one that
  matters and is measured below.
* **A format decision.** v2 is a new bitstream. Old v1-compressed saves would
  stop decoding, so a shipping version must carry a format byte (v2 writes `2`
  at offset 4 already) and keep the v1 reader for one release, or compress
  nothing that is already stored.

### Status

Shipping for demos and for worlds. `game/src/fastlz_v2.rs` is the encoder and
ships in every build; the decoder lives in the card crate (`psx_mc::v2`), so a
world read and a demo read decode through one implementation. `save::plan`
packs the payload into `PACKED` before the block preflight, uses the stored
length for the exact block count, and writes the bytes through
`Card::write_packed_in_place` with `Codec::V2`; a payload the encoder cannot
shrink (or that would not fit `PACKED`) is written verbatim, exactly as before.

### Worlds on v2

The save path encodes *before* it plans (`save::plan`), so the block count is
the number the packed bytes actually take:

* `plan` packs the serialized payload into `PACKED` with `compress_v2_stream`
  (16 KiB `SAVE_TABLES` static, only touched while saving), preflights
  `blocks_for_len(stored)` instead of the raw payload, and stages
  `write_packed_in_place(main, stored, Codec::V2)`.
* The container carries `FLAG_COMPRESSED | FLAG_CODEC_V2`, and the game keeps no
  decoder of its own: loading goes through `psx_mc::v2`, the same module the
  demos decode with.
* Nothing new can be lost. An empty or non-shrinking stream falls back to the
  verbatim write, and so does a stream that would overflow `PACKED` (24 KiB);
  the only refusal is still the raw-budget one (`WORLD EDIT LIMIT`). A save can
  use fewer blocks than before, never more.
* `SLOW_SAVE` now comes from the stored bytes, so a world that packs into a
  block keeps the plain saving screen. The record-count estimate still shows the
  warning while a 12k+ record store is being packed.
* Link cost: `SAVE_TABLES` +16,384 B `.bss` (`PACKED` was already there, 24 KiB).
  The shipping variant left **124,104 B** free RAM before the 128-tall change
  and passes both gates; height alone leaves **65,528 B** (see below), and the
  DEMO7 v24 demo exception takes another 13,440 B.

Host, on real payloads (`codec-v2`): the Sprawl 99,843 -> **7,603 B** (7,920 B
is one block, so 317 B spare) and the synthetic 20,000-record world
106,753 -> **4,421 B**, both one block. After the 128-tall change the same
Sprawl payload is 100,631 -> **7,815 B**, still one block (105 B spare).

### End to end: the console wrote the Sprawl at one block

A card holding the Sprawl **verbatim at 13 blocks** was booted on the branch
disc and driven by pad pulses (PLAY GAME, one DOWN, OPEN, START, 4x DOWN, SAVE
WORLD):

| | before | after |
| --- | ---: | ---: |
| blocks on the card | 13 | **1** |
| payload | 99,721 B | 99,721 B |
| records | 19,657 | 19,657 |
| cells | 595,853 | 595,853 |

`save-inspect` reads the new file back through the SDK decoder - 1 block, VOXS
v27, a valid header and edit section - and `save-diff` reports **0 missing, 0
added, 0 changed** across all 595,853 cells, so this time nothing was dropped
either: the world had already been loaded and synced once, and the repack has
nothing left to remove.

The save's synchronous part is two no-poll spans in the route log, **0.85 s**
(encode) and **1.90 s** (the rest of the plan), and the SAVED toast follows
about 13 s after the press: one block is ~62 frames at eight vblanks a frame,
and the frames, not the codec, are the wait. The saving screen shows no
"may take a minute" warning, which is the stored-size rule working.

Booting that card back on the final disc: the list shows `01 SPRAWL 1 BLOCK`,
the load's no-poll span is **6.25 s** where the 13-block file took **13.53 s**,
and the world is up at tick ~7900 with the same terrain (screenshots at
7200-8800). The read, not the decoder, is again the wait: the card pulls 62
frames instead of 779.

Saving again from that one-block card exercises the in-place re-save: the file
stays **1 block / 99,721 B / 19,657 records**, the same two no-poll spans
(0.85 s + 1.90 s) appear, and `save-diff` between the two cards again reports
**0 missing, 0 added, 0 changed**. `card-cmp` (new, next to `save-diff`) reads
both payloads back and finds **7 differing bytes**: the world clock (offset
360), the rain/thunder state and timers (432-441) and the save sequence number
(448). Player, chests, furnaces and the whole edit section are byte-identical;
everything that differs is live state that moved between the two runs.

## Demos: the same codec inside the file (v3)

A demo is a 44-byte header plus a body: the event stream, the sim-tick RLE, the
jukebox table and the world snapshot. Nothing about the container needs to
change to compress it, because the card stores a demo as one opaque file — the
SDK never looks inside. So demos ship v3 today, without waiting for `psx-mc`:

* **v3** adds a codec byte at offset 43 (v2 left it zero, which is exactly
  `CODEC_NONE`, so v2 files keep reading unchanged). `CODEC_V2` means the body is
  one `fastlz_v2` stream.
* The header's `input_len` / `sim_len` / `audio_len` / `snapshot_len` keep
  describing the **logical** body, so every consumer works on it after
  decompression exactly as before, and the card block count changes only because
  the stored file is shorter.
* The checksum covers the bytes **as stored**, which is what `parse_stored`
  verifies. The streams are validated separately on the logical body
  (`validate_body`), so a damaged stream is caught after the checksum already
  proved the bytes are the ones written.

The encoder writes into `BUF`'s own tail (a demo starts at byte 44 and the
largest is 32 KiB of a 112 KiB buffer), decodes that stream back into the idle
`JOB` scratch, and only patches the codec byte and reseals when the decoded
bytes are identical. Any failure — bigger than verbatim, encoder refused,
round trip differed — leaves the verbatim file, so a demo can never be lost to
the codec. Two passes over the tokenizer replace the 32 KiB token scratch, and
`tests/codec_v2.rs` proves the streaming encoder is byte-identical to the
buffered one.

Playback and the demo list share one reader (`demo_run::read_demo_header`):
it moves the stored body to the end of `BUF`, decompresses it to offset 44, and
validates the streams. Renaming reads only the stored form, so it patches a
compressed demo without decoding it. `make-demo` and `demo-convert` emit v3
through `voxide_tools::demo_pack`, and `tools/voxide-tools/tests/demos.rs`
re-packs every committed demo and compares the body byte for byte.

### What it does to the eight CD demos

| demo | verbatim | blocks | **v3** | blocks |
| --- | ---: | ---: | ---: | ---: |
| DEMO1 | 14,547 | 2 | 8,442 | 2 |
| DEMO2 | 17,997 | 3 | **9,837** | **2** |
| DEMO3 | 17,617 | 3 | **12,942** | **2** |
| DEMO4 | 15,804 | 2 | 10,854 | 2 |
| DEMO5 | 20,943 | 3 | **14,125** | **2** |
| DEMO6 | 18,038 | 3 | **13,790** | **2** |
| DEMO7 | 25,654 | 4 | **16,686** | **3** |
| DEMO8 | 10,139 | 2 | **6,597** | **1** |
| **total (1.2 pack)** | **140,739** | **22** | **93,273** | **16** |

66 % of the original, and six of the eight drop a block. Where the bytes are
matters: measured per section (`tools/voxide-tools/examples/demo_report.rs`),
the event stream is already a delta codec and only loses 13 % (the retired
Greenvale DEMO7 15,144 -> 13,149), the world snapshot loses a third (DEMO7
2,176 -> 1,467), and the sim-tick RLE, which is long runs, loses the most
(DEMO7 8,290 -> 1,637).

The 1.3 pack replaces the retired Greenvale demo with a new four-block take
(`THEWORLD`): 48,534 -> 28,788 B, 6 -> 4 blocks. DEMO5 (Sky Citadel) was then
retired for the 1.3.0 release, so the disc carries seven takes, DEMO1..4 and
DEMO6..8: **142,676 -> 91,250 B (21 -> 15 blocks)**, 64% of the original. 1.5
puts a tour of the tutorial world in DEMO5 (18,712 -> 11,943 B), for eight
takes: **161,388 -> 103,193 B (24 -> 17 blocks)**.

A recorded demo on the card uses the same codec, so a card holds noticeably
more of them: the eight 1.2 CD demos together went from 22 blocks to 16. With
the 1.3 sizes the seven takes total 15 blocks, so a card with its settings
file taking the last of 15 blocks cannot hold DEMO7 alongside the rest; the
six remaining takes total 11 and fit. Before compression, only five 1.2 demos
fit.

### Proved on the console

A card was built with the four converted demos (8 blocks) and booted on the
branch disc in the PSoXide frontend:

* the title opened WORLDS on Cross; Triangle ran the card demo list, and the
  four reads took **244 ticks** (about 4 s, dominated by the card protocol, not
  the decompressor);
* Triangle on the selected row opened the rename keyboard, Square deleted a
  letter and Cross typed `q`; Start committed `CASTLETq`. The commit rewrites
  the file in place, so the editing screen holds still for the write, then the
  list re-reads the card and shows `1 CASTLETq 1128 2B`;
* `demo-card --list` on the card image afterwards reports slot 1 `CASTLETq`,
  codec 1, 8,442 B, 2 blocks, with all four demos still valid — the rename
  changed the name field and the checksum over the **stored** bytes, nothing
  else, and the stored length (and so the block chain) is unchanged;
* with no further pad input, Cross on that row played the renamed demo: the
  screenshots show Castle Town with the `DEMO` HUD, so a compressed file that
  was renamed on the console still lists, validates and plays;
* a card whose file names and header slots disagree lists all four as
  `BAD DEMO` and refuses to rename them, which is the guard working;
* the title attract started and played a **compressed CD demo** on its own
  (route tick ~32000), so the CD path decodes v3 with no card involved;
* a card built from the **old v2 (verbatim) demos** - header codec byte 0 - still
  lists all four (`CASTLETN 1128 2B`, `METROPOL 1778 3B`, ...) and Cross plays
  the first: Castle Town with the `DEMO` HUD on the current disc, so a v2 file
  reads as `CODEC_NONE` exactly as designed.

Loading a card demo costs a **250-tick** read plus a **107-tick** disc layout
read; the attract CD demo costs **243 + 157**. The card read, not the decoder,
is the wait: decompression is noise next to the PS1 card protocol.

## Height 128

The world is 128 blocks tall: `CH`/`CHU` are 128 (was 64). Terrain generation
still produces the old profile, so the new rows are one air run per column --
this buys headroom for builds (and for a later terrain pass), not taller
mountains.

Measured from the shipping `hot=500` link (SDK 15fa85b5 plus the local `psx-mc`
fork), it costs **58,576 B**: the branch had 124,104 B free before and leaves
**65,528 B** free with 63,640 B of boot-overlay headroom after. Where it goes:

* **Scratch.** `CHUNK_VOL` doubles (16,384 -> 32,768), so `MESH_SCRATCH` and
  `GEN_SCRATCH` each double: +32,768 B, and `SPEC` doubles (+2,048 B).
* **Masks.** `Mask64` becomes a game-local `Mask128([u32; 4])` with the same
  API (the SDK type is untouched). `FMASK`, `FMASK_BITS`, `Y_COLS`,
  `COL_MESH` and `COL_SEE` all double: +11,264 B.
* **Edit records.** `y0`/`y1` need 7 bits each (`MAX_Y = 128`). The byte-packed
  kind stream goes from 5 bits to 7 (`Y0_HI` bit 5, `Y1_HI` bit 6), so a record
  goes from 8.625 to 8.875 B: about +5,000 B at `CAP = 20,000`.
* **Plane bounds** widen from 7-bit fields to four bytes (shifts 0/8/16/24), the
  light tiers hold four words, and the face word is repacked for a 7-bit `ly`:
  `lx` 0..3, `ly` 4..10, `lz` 11..14, direction 15..17, block 18..24, `w-1`
  25..28, `h-1` 29..31. The plant/source packings use the same split (`x` 4,
  `y` 7, `z` 4). Together with the wider decoders this is about 7.7 KB.
* The **RLE arena** needs no new `.bss`: a column gains one `(AIR, n)` pair
  (512 B a chunk), inside the existing `BLK_BUDGET` headroom.

Height no longer competes with the edit store: at the 65,535-record draft, 128
high would have meant dropping `CAP` to about 62,600 to pay for it.

### The DEMO7 v24 exception costs 13,440 B

Rejecting v24 in `save::readable` lets the linker drop the whole 0.9.x demo
inventory path. The demo-only exception for Greenvale makes it live again:
`legacy::inventory_input` (3,228 B), `legacy::draw_inventory` (1,288 B),
`legacy::tab_list` (788 B), `legacy::load_v24` (844 B) and `hand::decide`
(1,308 B), plus the strings and read-only tables that path needs. Measured by
building the same tree with `demo_snapshot`
forced to `false`: free RAM **65,528 -> 52,088 B**, boot-overlay headroom
63,640 -> 50,200 B. The price is paid knowingly: it is what keeps the
hand-recorded Greenvale demo playing, and 52 KB is still far above anything the
1.1.x line shipped with. Retiring DEMO7 would reclaim the 13 KB.

That is what 1.3 did: the Greenvale take is replaced by a fresh four-block
recording on the current format, and `legacy.rs`, `hand.rs` and the demo-only
v24 reader are deleted. On the 1.3 tree the removal measured **39,464 ->
57,096 B** free, the larger win including the shared fastlz table set described
in `docs/RAM.md`. The 1.3 explosion stall fix then spends 5,040 B of it
(batching a crater's edits, `docs/RAM.md`), leaving **52,056 B**.

The 1.2 title/menu pass (title skybox, live-sky backdrop, WORLDS/DEMOS restyle)
settles 992 B under that. Folding in the upstream 0.4.6 correctness fixes (the
carried stack settled when a screen closes, joined drops, the full furnace
output, the death/ride and unloaded-vehicle fixes) costs a further 1,328 B: the
shipping `hot=500` + lockstep link measured **49,768 B** free with
**47,880 B** of boot-overlay headroom. The 1.2 sign, rail and cart art (a sign
that faces a way and is drawn as a post and a board, the words of the nearest
sign painted on its board, two iron rails over plank ties, an open iron tub of a
cart) cost a further 2,992 B (46,776 B free). Keeping the hotbar and the bars
above it built once per change instead of every frame then paid 2,544 B back:
the shipping build then measured 49,320 B free. Naming tools by their material
(a table of sixteen names, 224 B) settles it at **49,096 B** free with
**47,208 B** of boot-overlay headroom. The 1.2.0 frame-cost ports fold in next
(about even on RAM), then the whole-card demo scratch (3,886 B) and the cave
wanderer (400 B): the shipping link lands at **47,272 B** free with **45,384 B**
of boot-overlay headroom, and the lockstep variant the `PGO_RAM_FLOOR` is taken
from measures 48,232 B, which is the value the Makefile carries.

The wide-but-mechanical part was exactly that: every column mask, light tier,
sky/pick/mob loop and the meshers now walk 128 planes. Two spots caught array
literals turning into 1024 B stack temporaries under the scratchpad guard
(`clear_light` and the column-mask reset); they use `core::ptr::write_bytes`
instead.

### The packed card form (v28)

A 3 B single cell is `y << 8 | z << 4 | x` with the record type in bits 14..15,
which has nowhere to put a 7-bit `y`, so the packed form moves:

* The section opens with `V28_MARK = 0xFFFE` (an impossible legacy chunk count),
  then the real one. `V27_MARK` sections are no longer read; a v27 card goes
  through `save-convert` (see `docs/SAVE-CONVERSION.md`).
* A single cell at `y >= 64` is written as a **zero-length run** (4 B).
* Runs carry `y0` bit 6 in length-byte bit 7 (the length is at most 8, so the
  upper bits were free).
* Chunk-local boxes carry `y0`/`y1` bit 6 in tag bits 14/15.
* Small world boxes stay `y1 < 64`; an extended world box is 8 B
  (`EXT_BOX_REC_V28`) with a fifth payload byte for both high bits.
* Line and ribbon records carry `y0` bit 6 in payload bit 23 (thickness stays in
  bits 19..22; bits 24..27 are zero).

`walk_packed`, `validate_packed` and `prune_packed_in_place` understand v28
only, and the reader window is v25/v26/v28 (`save::readable`).

### Proven

* `tools/host-tests` `blocks` suite, including
  `packed_records_round_trip_above_y_63`, the blast-capacity fill at 128 high
  and the light tier tests.
* The v27 Sprawl card (1 block, 19,657 records) converts with
  `save-convert` to v28: 19,848 records, **595,853 cells identical** (the tool
  compares the cell maps before writing) and 0 protected chunks.
* The converted card boots on the branch disc, the World list names it, it
  loads, and the world renders with 128-high chunks.
* In-game edits above y 63 -- a box straddling y 64, a box wholly above it, an
  x-run above 63, and a single glass block in the top row at y 127 -- save to
  the card and read back as v28 with every cell present.
* The game's own writer keeps the Sprawl at **1 block** at 128 high (100,631 B
  raw -> 7,815 B stored, 105 B spare in the block).

## What it costs in play

All of these were already tight on 1.1.3; the branch spends them on the store.

* 512 world quads and 512 near tris per frame (from 1536 each) and 32 AO quads
  (from 384). Plants are back to 128 quads and 192 plants a chunk (from
  256/192 in 1.1.3), because at 32 quads a meadow rendered as bare dirt.
* 1150 face-arena entries per chunk slot (from 1224).
* 3072 UI words per arena (from 7168); the UI already skips a packet that does
  not fit.
* A loaded ring of 3x3 chunks: exactly the drawn ring, with no prefetch row.
  Crossing a chunk border now remeshes/loads immediately, so watch for hitches.
* The title screen, terrain and attract demo render in the PSoXide emulator, but
  this is not a playable-quality configuration: geometry past the caps is
  dropped, not drawn.
* On the castle-town example world (2,328 local + 1,387 world boxes, 53.6 cells
  a record) the visible leftovers are AO flicker on shaped blocks and walls or
  ceilings dropping out at grazing angles. Fields and gardens look normal with
  plants back at 128/192.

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
  packed shift, the byte budget (`packed_cap_of_world_boxes_fills_the_card_budget`
  fills `CAP` five-byte world boxes across `SAVE_CHUNKS` headers to exactly
  `CARD_MAX`, about 5 s in a debug build) and that the estimator equals the
  writer for the 3/4/5/7 B record forms. The v27 round-trip tests check both
  the small-box and extended-record paths and the old v24..=v26 sections still
  load.
* `make compile PGO_VARIANT=hot=500`: link, cache gate, inline gate and `no64`
  pass. The PGO layout is stale by design (code changed); regenerate with
  `make pgo-order` before this ever merges.
* PSoXide emulator (pinned emulator, no BIOS): boots to the title from the
  branch disc; the World list reads the card; the 4,096-record / 256-header
  `VASTX25` example save loads and the world renders.
* In-game refusal check (emulator, loaded `VASTX25`, run on the 65,535 draft
  with the v26 card layout): the pause menu read `EDITS FREE 61439 / 65535`,
  confirming all 4,096 card records loaded into the larger RAM store. Mining
  one block moved it to `61438` (one more record), and SAVE WORLD then showed
  `WORLD EDIT LIMIT - NOT SAVED`. The card file's mtime and hash were unchanged,
  so the refusal happens before any card I/O. The same path runs at 20,000;
  only `CAP` and the two display numbers changed.
* In-game acceptance check (emulator, a playable `VASTX25` payload whose edit
  section is replaced by 8,192 single cells, exactly the v26 `CARD_MAX` =
  26,370 B, run on the 65,535 draft): the world loaded and SAVE WORLD reported
  `SAVED`. The card still inspected as 8,192 records / 256 headers / 26,370 B,
  so the whole byte budget was written. The old `n <= SAVE_CAP` rule would
  have refused this store.
* The v28 writer is proved in the game, above `y` 63 as well as below it. A
  card copy of the Sprawl (19,851 records, 595,853 cells) was loaded, then the
  build placed twelve cells through `world::set` *and* `record_edit` -- glass
  at `y` 127 (the top row, a zero-length run), three stone at `y` 100..102, a
  2x2x2 cobble box at `y` 70..71 -- and SAVE WORLD wrote it back: the card held
  the same 19,851 records with 595,865 cells in 100,146 B, still one block.
  Loading that card and saving again round-tripped to the same 595,865 cells
  with all twelve above-`y`-63 cells present (a cell-by-cell diff of the two
  cards: 0 missing, 0 added, 0 changed). `world::set` alone is not enough to
  make an edit persist: the save only carries records, so anything placed
  directly still needs `record_edit`.
* The compressed card path is proved twice: in the game (`WORLDS` lists
  `1: SPRAWL  2 BLOCKS`, the world loads, `save-inspect` reports the same 19,681
  records / 596,861 cells for the compressed and plain cards) and on the host
  (`tools/host-tests/tests/staged_compressed_write.rs`, which runs the real
  `CardJob` staging path and both the fit and the refusal case).
* The encoder's console cost is measured, not extrapolated: `--features
  cmp-lab` encodes 32 KiB of incompressible bytes at the title screen and the
  route log shows **72.0 s** of no pad polling; `--features cmp-lab-chain` runs
  the same bytes through `src/fastlz.rs` and the stall is **1.27 s**. Removing
  the call restores the 1.1.3 boot timeline, so the difference is the codec.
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
  at 65,535 with the 3x3 ring it had 2,488 B; at 20,000 with plants restored
  it has 382,648 B.
* `MAX_PLANTS`/`PLANT_HIGH_WATER` were hardcoded against 192; the watermarks
  now derive from `CROSS_PLANT_QUADS`.
* The World list prints the record count only (`EDITS n`): a fixed `/4096`
  denominator would be wrong now that the card budget is bytes and a save can
  hold 35,461 single cells.
* Driving the menus from `--pad-pulses` takes a *hold*: Up/Down go through
  `nav_repeat` (first held frame, then every 4 after an 18-frame delay), so an
  8-frame tap never moves the pause cursor, and `menus::open` zeroes the cursor
  of the page it opens — press the direction and Cross *in the same hold* when
  scripting a save. `save-lab`/`cmp-lab`-style hooks are cheaper than fighting
  the tape for anything that needs a specific menu row.
* Do not raise `SAVE_CAP` while chasing RAM: `BUF` and `JOB` both hold
  `CARD_MAX`, so every save byte costs about 2.4 B of `.bss`.
