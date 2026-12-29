# Edit pages (experiment, branch `exp/edits`)

1.4.0 keeps every edit of a world in RAM, 20,000 at most. Here only the ones near
the player are kept that way. The rest stay compressed, and that compressed form is
also what goes on the card, so what limits a world is the card and not a count.

| | 1.4.0 | pages |
|---|---|---|
| edits in a world | 20,000 | what fits 106,000 bytes |
| VoXide Kingdoms (19,260 edits), edit section | 90,749 B | 39,017 B |
| VoXide Kingdoms on a card | 9 blocks | 5 blocks |
| a card filled with real worlds | - | 50,194 edits, 13 blocks |
| worst case, random single blocks | 20,000 | 34,373 |

The largest world and the settings file fit one 15 block card together: the world
takes 14 at the very most (`MAX_PAYLOAD <= MAX_DEMO_LEN` is checked at build time).

## How it works (`game/src/pages.rs`)

- A page is one chunk wide and four long. Each is compressed on its own by an
  adaptive binary range coder that predicts a record from the ones before it. Its
  starting odds (`pageodds.rs`) come from real worlds: `train_odds`.
- `hot` is the 1.4.0 store with 11,000 slots, and it holds the unpacked pages.
  `Store::tick` runs once a frame and keeps three chunks each way around the player
  unpacked, one page at a time and only when the frame has time for that many edits.
- `VOXIDE_EDIT_SLOTS` sets the slots, nine bytes of RAM each. `make pgo-collect`
  needs 8000: its twin of the game is larger and runs out of RAM at 11,000.
- A page is packed again two chunks further out, and only if it was changed.
- Where a place is too dense to unpack whole, blocks are read from the packed copy.
  Only a *new* edit is refused there, with the usual toast. Nothing already built is
  dropped.
- A page has one byte of tags (torches, crops, circuits), so a load can find those
  without unpacking the whole world.

## Saves

Format 31. Everything 1.4.0 reads still loads, whatever its size: an old world is
packed as it is read. 1.4.0 cannot read a format 31 world, so keep a copy of a card
before saving on this branch. If the edits of a world cannot be read the load is
refused; it never goes on with an empty list.

## Checks

- `cargo test --lib edits::pages` in `tools/voxide-tools`: twelve random worlds
  built, dug and blasted while walking about, against a plain map.
- `pages_check <cards>`: real worlds through load, save and load, cell by cell.
- `big_world OUT.mcd <cards>`: fills a card with real worlds side by side.
- `VOXIDE_AUDIT_BLOCKS=1` with `demo-audit` adds the blocks around the player to
  the fingerprints, in no particular order.

DEMO8's tape differs from tick 2640 on, and is left as it is. 1.4.0 logged cells of
its craters twice (fixed on `exp/perf`), which changes the fingerprint of the edit
list. The blocks around the player are the same at all 70 of the take's checks.

## The save queue

`psx_mc::CardJob` queued the 128 bytes of every frame of a save, a second copy
of a payload that already sits in `BUF`. `game/src/cardjob.rs` queues a word a
frame instead: an offset into `BUF`, or one of 64 frames kept whole (titles,
icons, directory entries, the two ends of a file). Boot headroom goes from about
4.5 KB to about 119 KB.

* A frame is only referred to when its bytes have been compared and are equal,
  so a wrong guess costs room and never a wrong frame.
* `BUF` must not change between the plan and `Step::Done`. Every save holds the
  screen for that time. A save that ran behind gameplay would break this rule.
* Tests run it beside the SDK's job and compare every read, write and wait, for
  one- and two-file saves at the frame and block edges and up to the largest
  payload, and for a card pulled after each write.
* A take's compressed body is proved with `fastlz_v2::v2_decodes_to`, which
  compares while it decodes; the old proof decoded into the queue.

## Saving to another card

A world's number is only its place on one card. Before a save replaces a file
it reads the seed and name out of it (`game/src/cardhead.rs`; three to nine
frames, whichever codec the file uses):

* no file with that number: the world is saved there under its own number;
* the same world, in any state: replaced in place;
* another world: left alone, and this one takes the first free number.

A world of regions, from the versions that made them, is still refused on a card
without its other files.
