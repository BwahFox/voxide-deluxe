# Splitscreen

A program of its own from the same source (`make duo-exe`; `make disc` and `make release` do it too;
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

## The draw distance

12 blocks (`DRAW_BLOCKS`). RAM holds 12 chunks (`NCHUNKS`). The 2x2 nearest each player is always wanted; the
rest go to the players in turn, for the chunks each is looking at (`world::duo_choose`). A chunk nobody wants
stays, mesh and all, until its slot is claimed, so turning back costs nothing at first.

Faces and blocks are shared pools (`ARENA_PER_SLOT`, `BLK_BUDGET`), sized just over the most seen on wooded
hills with the players apart: 14,464 faces, 56 KB of blocks. When one is full `duo_shed` throws out a chunk,
the last extra if need be, and fewer are wanted until a player moves on: the view is shorter, the ground near
by stays whole. Try it with budgets of 800 and 4,000. Castle Town runs at 18-27 fps in the emulator (22-30 at
8 blocks), new terrain at 23-28.

The target is an even 20 fps. The frame limit, on for new players, holds a frame for three VBlanks here
(`FPS_LIMIT_VBLANKS`); without it the rate swings between 30 and 15 with the view.

## The UI in a half

The locator bar (`avatar::find_locator`, `compass::draw`) is drawn after the kept bars, not into them: it
moves every frame.

SPLIT UI SIZE (`duo::UI_SIZE`, a player's own, in his profile's `game_bytes[2]` above the split's bit) shrinks
the HUD and slot screens of one half to 50%; UI SAFE AREA still caps it and alone sets the margin at the
television's edge. Below 88% text uses the small alphabets in font.rs. The name over a player's head
(`avatar::draw_tag`) ignores both. Neither HUD is drawn while a
pause menu is open: with both, a full page of settings ran out of `UI_WORDS` and lost its last rows. Two
sign keyboards at once are the other heavy case, so look at both after adding to the UI.

## Known gaps

- The sound of rain is player 1's, or the other's while player 1 is in another dimension.
- The pause menu and a portal's loading take the whole screen from both.
- In a wide view the crafting screen has no room for the CLOSE hint (O closes it, as everywhere).
- Not on the PC port.
- Old worlds of several regions: neither portals nor region edges can be crossed in splitscreen.
- Test disc 8 runs on a console; what was added after it has only run in the emulator.

`hot=300` would free 5 KB more but costs 3 to 7 fps in Castle Town.

Free RAM (`psoxide-pgo ram MAP`): 18 KB here, 75 KB in the one-player game (2026-12-29).
