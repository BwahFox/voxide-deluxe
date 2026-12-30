# The far view (experiment, branch exp/lod)

Past the full chunks (16 blocks) the land goes on as untextured shapes in the
average colour of their blocks, up to 10 chunks (160 blocks) each way.
PS1 only: the PC port draws real chunks instead (`lod::ON`). It only draws: the simulation never reads it.

## How it works (`game/src/world/lod.rs`)

- **Shapes.** A chunk is a grid of cells 2, 4 or 8 blocks wide by distance (up to
  2, 5, and past 5 chunks). Bare ones come straight from the generator's noise. One
  the player changed is put together in full in `GEN_SCRATCH`, edits on top, and
  averaged. Equal neighbours merge. A face or a tree is one 32-bit word.
- **Building** goes in small steps (most under 60K cycles) in the time a frame has
  left; the nearest chunks are built behind the loading screen.
- **Underground** the ring is another: rock and the empty cells in it, 3 to 4 chunks.
- **Insides.** Buildings in the nearest 2 chunks have ceilings and rooms; the
  ceilings are drawn only from under a roof.
- **Light.** Lumistone and lava keep their brightness at night, torches do not.
- **Splitscreen.** Each player has a ring of their own, 5 chunks at most, cells 4 or
  8 wide. The reach may go to nothing, and in a dense new world it often does.
  Walks in the emulator: 19.7 to 19.9 fps, 1 to 6% of the frames late (1 to 5%
  without the far view); in the worst of ten, 19.5 fps and 7% (1% without).
- **Memory.** The faces (up to 14,000, 9,000 in splitscreen) lie in the idle end of the card buffer
  `save::BUF`. A save is laid out in front of them; if it does not fit, or
  anything else takes the buffer (`card_buf`), they go and are built again. A
  demo keeps its own part (`demo_run::idle`). Packets use what the near world
  left of its pools.
- **Keeping 30 fps.** The reach shrinks a ring at a time when a frame is full.
  Late frames take time from the building first, then from the reach: the clock
  alone does not see what the GPU takes.
  In splitscreen it goes in only after two or three full frames in a row, and a
  ring that comes back and does not last ten seconds makes the next try wait twice as
  long: in a new world there is just about time for one, and it flickered.

## Levers

`VOXIDE_LOD` (0 turns it off), `VOXIDE_LOD_R` (chunks), `VOXIDE_LOD_WORDS`,
`VOXIDE_LOD_AFTER`, `VOXIDE_LOD_MIN`,
`VOXIDE_LOD_EASE` (clock ticks the building gives up after late frames).

The profile build is larger than the game: `VOXIDE_EDIT_SLOTS=8000 make pgo-collect`.
