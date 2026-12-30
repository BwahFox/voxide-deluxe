# PC worlds as files, and "convert to PS1"

Asked for by BwahFox, 2026-12-29. Step 1 is built for worlds (settings, profiles and demos are still on the card file), and steps 2 to 4.

## Worlds

- The PC keeps worlds as VOXS files in a folder, one folder a world, instead of inside a 128 KB `.mcd`.
- The contents stay VOXS: the same writer and reader as the console's, with larger limits. A world within the console's limits is byte for byte what a card would hold.
- A save is written beside the old file and then renamed over it, so a crash leaves one whole save.
- Settings, profiles and demos move to files too. Demos keep the console's limits: they have to play there.
- A memory card image can still be opened: its worlds are listed, and are copied into the folder when played. The card is not changed.
- A file that is not a card image is never written to (done, 8aa7734).

## Limits

| | PS1, and PS1 mode | PC |
|---|---|---|
| Edits, packed | 106,000 bytes | 800,000 bytes |
| Pages of 16 x 64 blocks with edits | 1,536 | 12,288 |
| Chests | 24 | 255 |
| Furnaces | 8 | 255 |

The tables are always the PC's size, so any world loads; `big_world()` in `main.rs` says which limits hold. Signs, crops, saplings, drops, mobs, vehicles and guests keep the console's numbers for now. Marking a world that is over the limits in the list of worlds is still to do. A demo of a world over the limits is refused.

Chest and furnace counts are one byte each in the save, so more than 255 needs a wider field, which the console's reader has to refuse cleanly.

## PS1 mode

A switch kept in each save. While it is on, the world has the console's limits, with the console's own messages when one is reached, so it always fits a card and never needs cutting.

- Chosen when a world is made. A world opened from a card starts with it on.
- Bit 7 of the save's flags (`mode::FLAG_PC`) is set while it is off. The console ignores the bit, and its saves never have it.
- PS1 MODE is on the CREATE NEW WORLD page and under OPTIONS, GAMEPLAY.
- With `--card` it is always on.
- It can be turned off at any time. It can be turned on when the world is within the limits; otherwise the game says so and names the convert screen.
- It holds the limits only. View distance and resolution stay the player's own.

## Convert to PS1

R1 on the world's row in the list (`worldlist/to_ps1.rs`, `save/to_ps1.rs`). It works on the bytes of the save, on a copy; the PC world is not touched.

1. What is over: each limit with the world's figure beside the console's (save size in card blocks, chests, furnaces, edited chunks). Nothing over: go straight to 4.
2. What to give up, each with what it frees, the total updating as rows are ticked:
   - chunks to reset, largest first, with a mark on protected ones and on those holding chests
   - chests and furnaces, with where they are and what is in them
3. A map of the edited part of the world from above, the chunks coloured by the room they take. Chunks can be picked on it as well as in the list. 
   TICK TO FIT ticks from the top of the list until 95% of a card is used: farthest from the spawn first, or largest first. Protected chunks are never ticked by it.
4. Write it to a new card image, `ps1 cards/NAME.mcd` beside the worlds folder, with the console's own card writer, and read it back before saying it worked. No existing file is written over; a card that failed is removed. Writing to a card that is already in use is not offered.

## Order

1. Folder storage at the console's limits, and opening worlds from a card.
2. Larger limits with PS1 mode beside them, and tests at the new sizes.
3. The convert screen with lists.
4. The map.
