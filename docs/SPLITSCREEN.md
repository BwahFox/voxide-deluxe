# Splitscreen

A program of its own from the same source (`make compile FEATURES=duo PGO_VARIANT=hot=500`,
`duo::ON`), so that the one-player game pays nothing for it. `make pack PACK_DUO=<abs path>` puts it on
the disc beside the one-player game; the scene core switches between them (`change_program` in main.rs).

- `duo.rs`: a frame is two passes of the game loop, one per seat; seat 0 is port 1. Statics that belong
  to a player are named in a `seat_swap!` list and exchanged between passes. The world steps on the first.
- `avatar.rs`: the other player's model. Nothing in it may be `#[optimize(size)]` (crashes LLVM).
- `profiles.rs`: the PLAYERS screen. Profiles follow the settings record in the settings file. 1.4.0 cannot
  read a settings file that has them and falls back to the default settings.
- `guests.rs`: the players in a world's save, after its vehicles. The one-player game carries them untouched.

## Two dimensions at once

While two play, RAM's world is one space: the Inferno lies 24,576 blocks east of the Overworld and the
Void as far west (`STRIP` in world.rs), so blocks, mobs, fluids and drops keep apart by distance. Such
"placed" coordinates fit an i16. The edit store, the save and what a player reads are true ones: convert
with `world::true_x`, `true_cx` and `off`; ask `world::dim_of(x)` for a place's dimension, and
`world::dimension()` only for the pass's player. All of it folds away in the one-player build.
The world's border is 16,384 blocks from the middle in every dimension, the most the edit store can hold
(`world::EDGE`; one-player too). Side by side there is less room east and west: `room_x` ends 32 blocks
before the next dimension, at 16,352 in the Overworld and 8,160 in the others.
In an old world split into region files only one dimension fits in
RAM, so nobody travels there in splitscreen.

## Raising the draw distance

8 blocks (`DRAW_BLOCKS`). Speed is not the limit: Castle Town runs at 22-30 fps in the emulator against a
target of 15-20. Chunks are: RAM holds 9, two players far apart need the 2x2 nearest each, and a 2x2 always
reaches 8 blocks and no more. Ways on: 12 or more chunk slots (each needs room in `rle::BLK`, about 6 KB,
`ARENA_F`/`ARENA_S` and `LIGHT_MAPS`), with a third pair of chunks on the side a player looks at; or all
nine chunks and a longer view while the two are close together.

## The UI in a half

SPLIT UI SIZE (`duo::UI_SIZE`, a player's own, in his profile's `game_bytes[2]` above the split's bit) shrinks
the HUD and slot screens of one half to 50%; UI SAFE AREA still caps it and alone sets the margin at the
television's edge. Below 88% text uses the small alphabets in font.rs. The name over a player's head
(`avatar::draw_tag`) ignores both. Neither HUD is drawn while a
pause menu is open: with both, a full page of settings ran out of `UI_WORDS` and lost its last rows. Two
sign keyboards at once are the other heavy case, so look at both after adding to the UI.

## Known gaps

- Lightning only hurts player 1, and storms (strikes, the sound of rain) are where player 1 is.
- Potion effects of the second player are not saved.
- The pause menu and a portal's loading take the whole screen from both.
- In a wide view the crafting screen has no room for the CLOSE hint (O closes it, as everywhere).
- Not on the PC port.
- Not tested: sleeping with two players, and old region worlds.
- Never run on a console.

Free RAM (`psoxide-pgo ram MAP`): 67 KB here, 87 KB in the one-player game (2026-12-29).
