# The far view (experiment, branch exp/lod)

Past the full chunks (16 blocks) the land goes on as untextured shapes in the
average colour of their blocks, up to 10 chunks (160 blocks) each way.
One player, Overworld, PS1. Splitscreen and the PC port do without
(`lod::ON`). It only draws: the simulation never reads it.

## How it works (`game/src/world/lod.rs`)

- **Shapes.** A chunk is a grid of cells 2, 4 or 8 blocks wide by distance (up to
  2, 5, and past 5 chunks). Bare ones come straight from the generator's noise. One
  the player changed is put together in full in `GEN_SCRATCH`, edits on top, and
  averaged. Equal neighbours merge. A face or a tree is one 32-bit word.
- **Building** goes in small steps (most under 60K cycles) in the time a frame has
  left; the nearest chunks are built behind the loading screen.
- **Memory.** The faces (up to 14,000) lie in the idle end of the card buffer
  `save::BUF`. A save is laid out in front of them; if it does not fit, or
  anything else takes the buffer (`card_buf`), they go and are built again. A
  demo keeps its own part (`demo_run::idle`). Packets use what the near world
  left of its pools.
- **Keeping 30 fps.** The reach shrinks a ring at a time when a frame is full.
  Late frames take time from the building first, then from the reach: the clock
  alone does not see what the GPU takes.

## Levers

`VOXIDE_LOD` (0 turns it off), `VOXIDE_LOD_R` (chunks), `VOXIDE_LOD_WORDS`,
`VOXIDE_LOD_AFTER`, `VOXIDE_LOD_MIN`.

The profile build is larger than the game: `VOXIDE_EDIT_SLOTS=8000 make pgo-collect`.
