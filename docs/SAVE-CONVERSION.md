# Converting older saves

Status: 1.2 / VOXS v28 (128-tall chunks and the packed-edit card squeeze).

From VOXS **v25** onward, new builds keep a rolling compatibility window of the
current save format plus the **previous two released formats**:

- **v28** (1.2) reads and converts **v26** and **v25** saves on load. It
  keeps the v25/v26 layout and changes only the packed edit section: 128-tall
  chunks carry a seventh `y` bit per record (runs, boxes, lines and ribbons),
  single cells at `y >= 64` are written as a zero-length run, extended world
  boxes are 8 B, and the packed tag is `0xFFFE`.
- **v27** was an in-development card-squeeze format and was **never
  released**; the game refuses it. Cards written by a v27 build must go
  through `save-convert` (below) once.
- **v26** (1.1.0) reads and converts **v25** and **v24** saves on load. It
  keeps the v25 slot-inventory layout and adds the sloped-rail palette states
  (ids 233..238; all older cell ids stay put).
- v25 (1.0.0) read and converted v24 and v23.
- Saves older than **v25** are not read by v28; convert them in an older
  compatible build first. For example **0.9.1** reads VOXS v1..v24 and writes
  v24, which v26 reads directly; or **1.0.0** reads v23/v24/v25 and writes
  v25. Pre-v23 saves also pass through **0.9.1** -> v24 -> v26 -> v28, and a
  v24 save goes through v26 (or 1.1.x) -> v28.

Old builds do not need to read new saves; v26 and earlier reject v27/v28 at
the version field, and v25 rejects v26. This is expected (the same way an
older Minecraft release cannot read a newer save).

## Before converting

1. **Back up the memory-card image.** On PS1, use a memory-card manager or
   copy the card image on PC. On PC, copy the `.mcd`/`.mcr` file.
2. Keep the card with free space available for the re-save.

## PS1 memory card

1. Boot the older compatible build (for example 0.9.1).
2. Load the world from the card, then use `SAVE WORLD` or
   `SAVE AND QUIT TO TITLE` to write it back in a format the newer build reads:
   0.9.1 writes v24, or 1.0.0 writes v25.
3. Boot the 1.1.0 (v26) build, load the world, and save again to write v26.
4. Verify the world and keep the backup until you are satisfied.

## PC card image

The same steps work entirely on the PC port with the corresponding older and
newer builds and `--card PATH` pointing at the card image. The card files keep
the same names and titles, so no export/import is required for a normal
conversion. You can also use the CLI `voxide-pc card extract` / `import` tools
if you want to move a payload without booting the game.

## Demos

The demo files on the disc each embed a starting snapshot and the recorded
input; the snapshot is only ever read, never converted or re-saved.

- DEMO1..DEMO6 and DEMO8 embed VOXS v25 snapshots, inside the v28 window.
- DEMO7 (Greenvale) was the last demo carrying a v24 snapshot and was
  **retired in 1.3**, together with the demo-only reader and the pre-v25
  inventory path it kept linked. Its slot now holds a fresh four-block take
  recorded on the 1.3 tree (VOXS v28 snapshot, layout revision 1), so the
  attract pool stays DEMO1..8. A v24 *world* is still not read; convert it in
  an older build.
- `demo-inspect assets/demos/DEMO*.VXD` prints each file's body codec and the
  VOXS version of its embedded snapshot, so this table can be re-checked
  whenever the reader window changes. Keep every committed demo's snapshot
  inside the current two-version window (v26/v25 for v28) so `make pack` never
  ships a file the game refuses.
- The old exception was not free: it re-linked the count-per-kind inventory
  input/draw code and `hand::decide`, **13,440 B** in all. Only data
  (`LAYOUT<n>.DAT`, the demo file) is read from disc, and the build has no
  code-overlay loader, so a demo that needs an older reader has to be
  re-recorded, not replayed from the disc.

## The v27 converter (`save-convert`)

v27 cards exist only from in-development builds, so the game does not spend
RAM on a reader for them. The host tool rewrites them instead:

```bash
cd tools/voxide-tools
cargo run --release --bin save-convert -- in.mcd out.mcd [--world BESLES-00000VOXIDE01]
```

- It reads a raw `.mcd`/`.mcr` image, walks every world file (or just the one
  named by `--world`), and rewrites v27 payloads as v28: the packed edit
  section is parsed record by record and re-emitted with the v28 high-`y`
  bits, so every edit cell survives (the tool compares the cell maps before
  writing). `--world` takes the card file name itself, for example
  `BESLES-00000VOXIDE01`.
- v25/v26/v28 files are left untouched, and the result is re-compressed with
  the SDK's v1 LZSS (`write_compressed_in_place`). A v27 Sprawl card of 1
  block converts to 3 blocks because only the game links the v2 encoder.
- It writes `out.mcd` (via a temporary and a rename) and never modifies the
  input; keep a copy of the original card anyway.
- `save-inspect` prints a converted file's version, records, cells and blocks;
  `save-vacuum` drops edits whose chunk no longer exists (the console's
  in-place prune already does this on a same-name save).

The PS1 build stays lean with only the rolling two-format reader; the host
tool can carry the longer historical conversion path.
