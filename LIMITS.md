# Fixed limits

VoXide has no allocator. Every table below is a static array, sized at build time, and every one that
can fill up has a stated behaviour when it does. Numbers are as of 1.2.0 (2026-12-27).

## RAM

The image region is 2 MB less 64 KB reserved and 32 KB of stack. `.bss` is not in the PS-X EXE size, so
free RAM is read from the linker map (`__bss_end` against 0x801F7F00), not from the file.

| Build | Free |
| --- | --- |
| 0.4.1 (ac39270) | 166 KB |
| Block states, shapes, redstone, bow, edit store | 37,800 B |
| 0.5.1 | 10,856 B |
| 0.5.2 (face/AO arena trim) | 30,200 B |
| 0.6.0 (boxed edit store, AO pool 640) | 17,416 B |
| 0.6.1 (world-coordinate edit boxes, AO pool 384) | 17,960 B |
| 0.6.2 (grass growth, no spawn pocket carve) | 19,752 B |
| 0.7.0 (QOL features, refreshed PGO) | 34,088 B |
| 0.7.1 (diagonal line edits, v23; direct packed load) | 14,376 B |
| 0.7.2 (AIR coalescing on save/load, card-reading notice, new defaults) | 9,144 B |
| 0.7.3 (tamed wolf sit/stand; leaf saplings; grown-tree edits) | 8,248 B |
| 0.8.0 (Sky Islands, ores, cheats, v24 ribbons, size pass) | 9,656 B |
| 0.8.1 (loading backdrop repaint with brightness overlay; reset loading screen) | 9,560 B |
| 0.9.0 (demo system, entity sync, raw-axis v1 convert, attract no-repeat, snow spread, menu latch, plant caps, colored wool, drop push, virtual creative fix, PCSLOGO2001 intro, frozen UI layout revisions) | 13,992 B |
| 0.9.1 (calibrated DualShock demo-cancel deadzone, compact boot intro helpers) | 14,376 B |
| 1.0.0 (v25 slot inventory, boats/rails + vehicle icons, world copy, textured/spinning drops, refreshed demos, cold-helper size pass) | 17,416 B (7,336 B boot-overlay headroom; diagnostic receipts disc also links) |
| 1.1.0 (v26 sloped-rail states + minecart slope physics, auto-shaping, PGO layout refresh) | 15,464 B (5,384 B boot-overlay headroom; diagnostic receipts disc also links) |
| 1.1.1 (shaped-block/off-screen culling, sign modal settle, minecart coast tuning) | 6,024 B (`psoxide-pgo ram`; cache/inline gates pass) |
| 1.1.2 (demo pacing/menu-close replay, startup jump fix, PC-port merge) | 2,728 B (`psoxide-pgo ram`; cache/inline gates pass) |
| 1.1.3 (furnace fuel return/display, 24 chests x 127-stack slots, stick outer radius, demo pause determinism, quick move, furnace texture/UI) | 2,760 B (`psoxide-pgo ram`; 872 B boot-overlay headroom; cache/inline gates pass) |
| 1.2.0 (128-tall world, 20,000-record edit store, VOXS v28 + v2 payload codec, title skybox, unified screens, card titles, sign/rail/cart art, cached hotbar/bars, frame-cost ports, wander caves, whole-card demos) | 47,272 B (`psoxide-pgo ram`; 45,384 B boot-overlay headroom; cache/inline gates pass) |
| 1.3.0 work in progress (fence gates + joined fences, V2 generator retune with V1/Flat/Sky, shared encoder table set, DEMO7 retired) | 52,056 B (`psoxide-pgo ram`; cache/inline gates pass) |
| 1.3.0 work in progress (mine demo crater-log pass; one loop pass per recorded demo frame) | 46,824 B (`psoxide-pgo ram`; cache/inline gates pass) |
| 1.3.0 (1.18-style cave chambers, drawn square/triangle badges, door push-out, Sky Citadel demo retired) | 43,560 B (`psoxide-pgo ram`; 41,672 B boot-overlay headroom; cache/inline gates pass) |
| 1.3.1 (ceiling push-out fix; demo audit is a separate build) | 43,144 B (`psoxide-pgo ram`; cache/inline gates pass) |
| 1.4.0 (repeaters, buttons, sticky pistons, pressure plates, cells and items as separate id spaces, tutorial world, VOXS v30) | 28,952 B (`psoxide-pgo ram`; cache/inline gates pass) |

1.2.0 spends draw distance and the world-quad/AO/UI pools on the 128-tall world
and the 20,000-record edit store, keeping most of 1.1.3's plant density (128
plant quads vs 256; 192 per-chunk entries unchanged): a 3x3 loaded chunk ring,
512 world quads and 32 AO quads. The taller world costs 58,576 B of static RAM
and the store 147,691 B; `docs/MEGA-EDITS.md` has the full budget, the trades
that pay for it and the save-cap behaviour.

1.3.0's second generator, the fence gates and their layout revision cost about
25 KB between them, most of it the V2 generator's own branches (16,672 B of
`if mode::alpha()` bodies folded into the shared `gen_column`); one match-finder
table set shared by the world save and the demo encoder gives 16,384 B back.
Retiring DEMO7's pre-v25 inventory path returned 13,440 B and the mine demo's
crater-log pass spent 5,232 B of it (nearly all code: `Edits::record_runs`,
`runs_overlap_flags`, `merge_pending`, `record_plain`), leaving 46,824 B.
The rest of the 1.3 finish costs 2,912 B: the door push-out (352 B), the
1.18-style cave chambers (`chamber_at`, `chamber_column` and the resumable
`GEN_PHASE` 4 pass) and the drawn square/triangle badges, leaving **43,560 B**
free with 41,672 B of boot-overlay headroom.
`ARENA_PER_SLOT` 1150 -> 1000 is the next lever (9,000 B).
Code overlays are not a lever here — a four-generator overlay slot nets 10,752 B
on paper and under 2 KB in practice, because V2 and V1 are one function
with a different const row — see `docs/RAM.md` for the measurement and for the
options that are left.

The diagnostic receipts/gate disc adds state blocks and helper code on top of
the shipping image; its build uses `GATE_PGO_VARIANT=hot=250` (less inlining
than shipping's `hot=500`) so it fits again (the old `hot=500` receipts link
overflowed `.bss` by ~1 KB). The lab discs keep `GATE_PGO_VARIANT=off`.

The 2026-12-21 trim keeps the same gameplay limits: the shared face arena 1280 -> 1248
in 0.5.2 and -> 1224 in 0.6.0 (still fits a ring of survey-maximum chunks plus the
streaming reserve), and `MAX_AO_QUADS` 1024 -> 896 -> 768 -> 640 -> 384 (0.6.1, faces
past the budget draw flat, as before). `MAX_FACES` stays 3000 so the per-chunk mesh cap
keeps its original sea-floor headroom.

The 0.6.1 edit store is 8 B per world box plus a small protected-chunk list, and the
6 B world-box card record grows `CARD_MAX` (and `BUF`/`JOB`) by about 8.6 KB; the AO trim
above offsets that. 0.7.2 adds a 512 B bit-packed 16x16x16 edit-coalescing scratch grid to the edit store
and the save/load reboxing pass (about 4.6 KB code; generalized to every block kind in 0.8.0 with 0 B
extra store RAM), leaving 9,144 B free in 0.7.2, 9,656 B in 0.8.0 and 9,560 B in the 0.8.1 shipping link. 0.6.2 adds the amortized grass sweep and removes the spawn/arrival
pocket carve, leaving 19,752 B free. The lab discs (block-lab and friends) overflow `.bss`
with the profile-ordered layout and are built with `PGO_VARIANT=off`; they are never
shipped.

0.9.0 adds the demo system without a new large buffer: recording/playback use the existing
`save::BUF` (`32,560 B`) and the idle `save::JOB` scratch, with `save::JOB`'s first 32 B
left intact so `busy()` stays false while recording; the only new static state is the
256 B visited-chunk bitset plus small encoder/decoder/loader fields. A single demo file is
at most 4 card blocks (`payload_capacity(4)` = 32,496 B), matching the `BUF` practical
ceiling (`VXDM` v2 header 44 B + up to 256 B audio + event stream + sim-tick RLE + pruned snapshot); the semantic stick tables add about 0.6 KB of `.rodata` and the codec adds about 4.5 KB of text; materialising the creative inventory into the saved INV adds a few hundred bytes of code. Release
codegen moved to `opt-level = 2` to pay for the demo/menu code and the refreshed PGO
layout leaves 13,992 B free in the shipping link: the deterministic demo
entity/reset hooks add 304 B, the raised plant render caps (256 plant-pool quads
and 192 per-chunk plant/shape entries) add 12,544 B of `.bss` so dense wheat
fields do not drop cells; the adaptive cross-plant far-distance state adds a few words and
gracefully pulls in plant sprites when a field still nears the quad pool cap, the raw-axis decode/attract-last hooks add
1,056 B, and the demo-only virtual-creative backup adds the 256 B saved `INV`
plus a small restore helper. Frozen UI layout revisions replace the hard-coded
catalogue/recipe tables with the compiled-in `LAYOUT0.DAT` (2672 B) and
`layout.rs`/`layoutfile.rs` accessors; a demo's older revision is read from the
game disc into the idle `save::JOB` scratch during playback, so only one
revision is in RAM and no new large buffer is added. Colored wool adds 15 extra material rows and the three vehicle icons add three
atlas tiles (three 146-entry `MAT_*` tables and expanded `BlockTex` CLUT words);
the wool CLUTs live in free VRAM at `x=640..655`, `y=256..270`, and the three
icon CLUTs at `x=400..447`, `y=256..257`; the extra 15 recipes and lookup code
are small `.rodata`/`.text` additions. Drop push adds a
small helper over the existing 24-drop pool; no new save fields or buffers.

## World edits

**On `exp/edits` this section is out of date: see `docs/EDIT-PAGES.md`.**

Edits are kept (edits.rs) as disjoint axis-aligned boxes of one block each in world
coordinates: 20,000 records across at most 2,560 home chunks, 8 B per record (x/z 15-bit offset, 7-bit extents, block u8; dimension implicit
in sorted runs) plus a 7-bit kind stream that also carries the y0/y1 high bit for the
128-tall chunks. A single cell, line, wall, floor, roof or filled cuboid of one block is
one record, even across chunk borders, up to 128 cells (8 chunks) per horizontal axis
and x/z ±16,384 blocks. Overwriting a cell splits its box around it. A save
(VOXS v28; reads and migrates v26/v25, not the unreleased v27) writes packed records:
single cell 3 B (4 B as a zero-length run at y >= 64), x-run 4 B, chunk-local box 5 B,
small world box 5 B, a 7 B extended record for lines and ribbons, and an 8 B one for
oversized world boxes; chunk headers are 5 B and a save may name 1,280 of them. Older saves go through
`docs/SAVE-CONVERSION.md`; adjacent same-block v21 boxes merge into one world box on
load. When the store is full an edit that needs a new or split record is refused and
the toast WORLD EDIT LIMIT shows; a blast logs its craters only if all of them fit, so
a crater never comes back half filled. On chunk regeneration `sync_chunk` drops matching cells inside that chunk (clipping
a cross-chunk box if needed); `clear_chunk` clips boxes to the rest of the world and is
atomic if the split cannot fit.

Rails (1.1.0) use seven palette states per cell: legacy state 0 (id 125, kept
with its 1.0 four-way flat connection), flat NS, flat EW, and four slopes
ascending +Z/+X/-Z/-X. The six extra states take ids 233..238 after the 16-id
tool-item reserve (217..232), so no old world-cell or inventory stack id moved.
No new pool, buffer or save section is added: rail state is the existing block
byte in the edit store and save payload.

1.2.0 raises the in-RAM store to 20,000 records across 2,560 chunk names and
packs the shape kind to 5 bits a record. It pays
for the extra RAM from the render side (draw distance, world quads, AO) and
keeps 1.1.3's plant density: 224 quads for cross plants, 160 for built shapes and drops (shared 128 up to 1.4) and 192 per-chunk
plant/shape entries. VOXS v28 spends 14 of the card's 15 data blocks on a world
and keeps one for the settings file: `CARD_MAX` 106,404 B over 1,280 five-byte
chunk headers. That holds 35,461 single-cell edits, a full 20,000-record store
of small world boxes, or about 15,200 extended (7 B) records; anything over the
budget gets an explicit `WORLD EDIT LIMIT - NOT SAVED`. `save::BUF` (114,416 B)
and `save::JOB` (133,012 B) are about 242 KB of `.bss`, paid from the banked
render trades; `BUF` is sized for the largest demo a card can hold as well, so a
recorded take is limited by the card rather than by a four-block scratch ceiling
(`demo::MAX_BLOCKS` 14). A coalescing
pass runs before the check, so fragmented pieces are repacked first. Proven on
the PS1 build: a full 20,000-record world loads and re-saves in its 14 blocks
with one block free, and again with the settings file in the last free block
(a same-name save reuses its own chain). The card file is written through the
game's own codec, so those 14 blocks are the ceiling, not the norm: the Sprawl
writes back as **one** block, and the raw budget is what the preflight reserves
for a store the encoder cannot shrink. The v2 encoder adds a 16 KiB `SAVE_TABLES` static (the 24 KiB `PACKED` scratch
was already there); with the 1.2 title/menu, upstream and 1.2.0 frame-cost work
folded in (plus the whole-card demo buffer and the cave wanderer), the shipping
variant leaves 47,272 B free RAM with 45,384 B of boot-overlay headroom
(`psoxide-pgo ram`).
Details and the RAM trades are in `docs/MEGA-EDITS.md`.

## Redstone

256 emitters (dust, redstone torches, levers). Power is derived and not saved. A redstone tick is
0.1 s (6 sim ticks); a torch re-reads its block once per tick, so a ring of torches is a clock.

## Shapes in view

Per frame 256 quads across plants, shaped blocks and dust: cross-sprite plants have a separate 192-quad
budget and shaped blocks/drops keep the other 64 even when emitted first; when cross plants reach 188
quads, the adaptive plant far radius (11 blocks) shrinks by 7/8 per frame (minimum Q8 scale 64; the
two-quad 8-block distance and callback circle stay constant) and grows by 1/16 only after staying below
120 cross-plant quads for 60 frames, so dense fields do not flicker or drop plants silently. Shaped blocks
and drops do not count toward the adaptive plant budget. Per chunk 192 plant and shape entries, shapes
counted first, so a meadow cannot starve a door. 64 player-placed
torches are registered for the mob-spawn light rule and the close-range shell (a ring: the 65th replaces
the oldest).

## Block light

Torches, lava, fire and lumistone light the ground in three tiers, not Java's fifteen levels: a torch
(Java level 14) lights to 3, 6 and 9 blocks (Java levels 11, 8 and 5 and up, so 116, 88 and 56 of 128
of full brightness) where Java fades one level a block out to 13; lava, fire and lumistone (level 15)
reach 4, 7 and 10. A face carries its tier beside its sky bucket (four bits: sky bucket in 8..=9, tier in
10..=11 of its side word) and is shown at the brighter of the two, a channel at a time (never the sum),
in the neutral shade of the texture. This is a deliberate difference from the original: per-block
falloff would need 14 block levels against 4 sky buckets = 56 light levels, a colour table of
56 x 512 B = 28 KB (this one is 16 x 512 B = 8 KB: a face shade has four rows, not six) and 6 face bits, and a table build several times dearer.

Torch light is stopped by solid blocks, as Java's is, and goes round corners: it is a flood through
the cells that let light pass (air, water, glass, plants, shaped blocks such as doors and slabs,
leaves),
counted in steps, so the tiers are 3, 6 and 9 steps from the torch and a thin wall does not shorten
the way. A torch in a pit under a cover leaves the ground round it dark, a torch in a tunnel does
not light the tunnel behind two blocks of rock, a torch in a doorway lights what is in front of the
opening. The flood is worked out once for each torch and kept (212 B: the three tiers as columns of
bits). It is worked out again when the torch is placed, when a block within 9 of it changes between
letting light through and not (placing or breaking stone, a door is not either), and when a chunk
next to it comes into the loaded ring. Cells of a chunk that is not loaded count as stone: at the
edge of the ring the light stops at the border, and goes on when the neighbour streams in. One flood
a frame, about 100,000 cycles each (a block break beside a torch shows the old light for the edit's
remesh and one more frame, then the chunks the light reaches are remeshed). A chunk's mesh reads the
kept light of the torches near it for about 19,000 cycles a torch: a chunk with 32 torches in reach
sets its lighting up in about 620,000 cycles, spread over the streaming steps (one torch a step).
A face takes the light of the cell in front of it, so the tier maps carry a ring of columns round the
chunk.

Per chunk: 32 torches (those in it, then those of the eight around it whose light reaches in, read from
the edit store) and, apart from them, 6 other emitters (lava, fire, lumistone). When more torches than
that reach a chunk, the ones farthest from the player (taxicab, at the time of the mesh) are left unlit.
The kept lights are 32 in all (the 32 nearest the player when more are placed: a torch without a place
does not light until one frees). Fixed cost, not growing with torches: the tier maps are 7.8 KB of
scratch (one chunk at a time, ring included), the colour table 16 light levels (8 KB, was 3 KB), the
torch list 384 B, the kept lights 6.8 KB (32 x 212 B); the flood works in the first 3.5 KB of the mesh
face scratch, which is empty while a mesh sets its lighting up. Far-LOD chunks are skylit only.

Not stopped by walls: lava, fire and lumistone (their light still goes through blocks, within their
own chunk), and the light the mob-spawn rule sees (main.rs `block_light`, taxicab). Leaves, glass and
water let light through without dimming it (Java dims leaves and water one and two levels more).

## Chests and block storage (1.1.3)

A world holds up to 24 chests (was 16), each with its 27 real stack slots; a
chest slot stores up to 127 stackable items (`CHEST_STACK`, a double stack),
and taking fills the hand with a normal 64 stack and leaves the rest in the
slot. Total per-world chest capacity rises from 16 x 27 x 64 = 27,648 items to
24 x 27 x 127 = 82,296 items (~3x) with the VOXS v26 chest record unchanged
(still 27 x 4-byte stack records per chest). The per-chunk block-run arena
budget was trimmed from 6,144 to 6,016 B (still ~50% over the 4,018 B largest
measured chunk) to pay for the extra chest registry; the shipping link keeps
its 2,760 B free RAM and 872 B boot-overlay headroom.

## Block states

A cell is one byte. Ids below 128 are kinds; families (door 16 states, bed 8, torch 5, redstone torch 5,
lever 10, ladder 4, piston 12, piston head 6) use 58 of the 128 ids from 128 up. 70 are left.
