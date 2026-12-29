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

## Raising the draw distance

8 blocks (`DRAW_BLOCKS`). Speed is not the limit: Castle Town runs at 22-30 fps in the emulator against a
target of 15-20. Chunks are: RAM holds 9, two players far apart need the 2x2 nearest each, and a 2x2 always
reaches 8 blocks and no more. Ways on: 12 or more chunk slots (each needs room in `rle::BLK`, about 6 KB,
`ARENA_F`/`ARENA_S` and `LIGHT_MAPS`), with a third pair of chunks on the side a player looks at; or all
nine chunks and a longer view while the two are close together.

## Known gaps

- Experience from a kill by arrow goes to player 1. Lightning only hurts player 1.
- Potion effects of the second player are not saved.
- Names are only shown on the PLAYERS screen.
- In a wide view the crafting screen has no room for the CLOSE hint (O closes it, as everywhere).
- Not on the PC port.
- Never run on a console.
