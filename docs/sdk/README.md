# SDK patches

Ready-to-apply changes to the pinned PSoXide tree. `.psoxide/` is hydrated from
`components.lock.json` and is not tracked here, so an SDK change is made on
`BwahFox/PSoXide` (`voxide-opt`) and then pulled in by bumping the pin.

## `psx-mc-lzss-chain.patch` — a compression encoder a player can wait on

**Why.** `psx_mc::compress::compress` searches its 4 KB window byte by byte at
every position. On the console that is 0.45 KB/s: 32 KiB of incompressible data
holds the screen for **72 s**, measured (`docs/MEGA-EDITS.md`). Save payloads
here run to 100 KB, so the codec cannot be used as shipped. There is also no way
to give `psx-mc` bytes it did not compress itself, and `write_compressed`
allocates the whole new file before releasing the old one — on a full card,
which is exactly the card compression exists for, it returns `NoSpace`.

**What it does.**

* `compress::compress_with(src, dst, &mut Tables)` — a hash-chain finder in the
  same bitstream: three-byte hash, 16 candidates per position, 16 KiB of `u16`
  rings. **1.27 s** for the same 32 KiB on the console, 56× faster, same stored
  length. The token loop both finders use is now one private `encode` behind a
  two-method `Finder` trait, so the format cannot drift; `compress` keeps its
  exact signature and behaviour.
* `Card::write_compressed_with`, `Card::write_compressed_in_place` and
  `Card::write_compressed_in_place_with` — the in-place variants reuse the
  file's own block chain, so a card with no free block still takes a compressed
  re-save. Reads are unchanged, so an already-compressed file keeps loading.
* Two crate tests: both finders decode identically and stay within a quarter of
  the scan's stored size; a compressed in-place re-save succeeds on a card with
  **zero** free blocks where `write_compressed` fails.

### Apply it

```bash
cd ~/.build/psoxide                 # or wherever the fork is checked out
git checkout voxide-opt
patch -p1 < /path/to/voxide-deluxe/docs/sdk/psx-mc-lzss-chain.patch
cargo test -p psx-mc --features compress
git commit -am "psx-mc: hash-chain encoder and in-place compressed writes"
git push origin voxide-opt
```

The patch is rooted at the fork top, so paths are `sdk/crates/psx-mc/src/...`.
`patch -p1 --dry-run` against a clean checkout of the pinned revision applies
without fuzz.

### Then, in this repo

1. Bump `components.lock.json`'s `sdk` revision to the new commit.
2. `make psoxide` and check the gate: `psx-gate.toml`'s `psx-mc/compress`
   exception is still the only one needed.
3. In `game/src/save.rs::plan`, keep a `psx_mc::compress::Tables` static and
   swap the write for `card.write_compressed_in_place_with(target, FILE_TITLE,
   main, scratch, tables)`. `PACKED` stays at 24 KiB: a payload that does not
   shrink into it is still stored verbatim.
4. Delete `game/src/fastlz.rs` and its `cmp-lab-chain` variant — the game-side
   copy and the console lab exist only until the fork carries the finder.
5. `make host-tests`, `make pc-test` (on `pc-port`), `make compile`, `make disc`.

### Numbers to keep honest when the pin moves

| case | store |
| --- | --- |
| Great Sprawl (99,843 B, 19,681 records) | 16,166 B — 13 blocks → **2 blocks** |
| worst case, 32 KiB incompressible | 36,864 B, `NoSpace`-safe verbatim fallback |
| host encode time, sprawl | 0.57 ms (chain) vs 24 ms (scan) |
| console encode time, 32 KiB worst case | **1.27 s** (chain) vs 72.0 s (scan) |

If a future edit changes the finder, re-measure the console number with the
`cmp-lab` / `cmp-lab-chain` features before trusting the table.
