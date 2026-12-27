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

### It is already a commit, waiting on a push

The change is staged on a local clone of the fork at
`~/.build/PSoXide-voxide`, as `845d12f` on `voxide-opt`, parent `15fa85b`
(exactly the revision `components.lock.json` pins):

```bash
cd ~/.build/PSoXide-voxide
git log --oneline -1              # 845d12f psx-mc: hash-chain LZSS finder and in-place compressed writes
git push origin voxide-opt        # the only step that needs the network
```

Nothing is pushed from an agent session. Until it is, the patch also applies to
a freshly pinned checkout, rooted at the fork top (`sdk/crates/psx-mc/src/...`)
and without fuzz:

```bash
git clone --branch voxide-opt https://github.com/BwahFox/PSoXide /some/dir
cd /some/dir && git apply /path/to/voxide-deluxe/docs/sdk/psx-mc-lzss-chain.patch
```

The crate's tests are host tests, so run them from the SDK workspace with the
`hw` transport off:

```bash
cd sdk && cargo test -p psx-mc --no-default-features --features compress
# 62 passed
```

### Then, in this repo

*(Historical: this is the v1 plan from the chain finder's own lab, kept for the
measurements. The branch ships the v2 path instead, built as described in the
next section — `save::plan` calls neither `write_compressed` nor this patch's
`write_compressed_in_place_with`.)*

`make psoxide` auto-detects `~/.build/PSoXide-voxide` (the Makefile's
`LOCAL_PSOXIDE`) and hydrates `.psoxide/` from it, so the game can be built
against the patched tree **before** the pin moves. It prints which source it
used (`psoxide-link: hydrated local:...`). To go back to the pinned revision,
override it empty: `make psoxide PSOXIDE_FROM=`. Until the pin is bumped the
lock and the local build differ, so a release build must use the pinned tree.

(The PS1 build that cleared the cache/inline gates — `hot=500`, 927,744 B —
was made by applying the patch to the hydrated `.psoxide` directly. Hydrating
from the local fork puts the same bytes there.)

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
`cmp-lab` / `cmp-lab-chain` features before trusting the table. With the v2
stage on top (next section) the Sprawl is **7,603 B / 1 block**, so this table
is the v1 half of the story.

## `psx-mc-v2-codec.patch` — the v2 reader and caller-compressed writes

**Why.** The game's v2 codec (`game/src/fastlz_v2.rs`: 4 KB window, matches to
274 bytes, one canonical Huffman tree for literals and lengths, 12 distance
buckets, lazy search) packs a world file into one or two card blocks where v1
uses five to fourteen. The game has the encoder; the card reader has to decode
it, and `Card::read` had no way to accept bytes the caller compressed itself.

**What it does.**

* `v2::decompress` / `v2::decompress_from` — the decoder, streaming straight
  into the load buffer (`dst` is also the match window, so no scratch). The
  container header's new `FLAG_CODEC_V2` (bit 1, set together with
  `FLAG_COMPRESSED`) selects it; v1 streams carry no magic and keep decoding
  from the flag alone.
* `Card::write_packed_in_place(name, title, data, stored, codec)` — write bytes
  the caller produced. An empty or non-smaller stream is written verbatim, so
  a codec surprise can never cost the payload.
* A fixed fixture set generated by the game's encoder (text, sparse, a short
  input whose stream is larger than itself), truncation and version-byte
  negative tests, and card round trips for both codecs.

As built in this repo: `save::plan` packs into `PACKED`, preflights
`blocks_for_len(stored)` and writes `Codec::V2`; the game keeps no decoder of
its own (`demo_run` and `save` both call `psx_mc::v2::decompress`); and the
`psx-mc/compress` gate exception stays because the **reader** is behind that
feature, not because this game encodes with the SDK.

Apply after `psx-mc-lzss-chain.patch` (it edits the signatures that patch
introduced). The fork commit is `498ceed` on `voxide-opt`, parent `845d12f`:

```bash
cd ~/.build/PSoXide-voxide
git log --oneline -2              # 498ceed v2 decoder, 845d12f hash-chain finder
git push origin voxide-opt        # the only step that needs the network
```

Tests: `cd sdk && cargo test -p psx-mc --no-default-features --features compress`
— **73 passed** (62 from the chain patch plus 11 here).
