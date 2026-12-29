# exp/perf results

Emulator figures. "Busy" is the CPU time a frame takes; 60 fps needs 565K cycles or less.
The running list of everything tried, including what failed, is in `LOG.md`.

| take | 1.4.0 busy | now | 1.4.0 frames at 60 fps | now | 1.4.0 worse than 30 fps | now |
|---|---|---|---|---|---|---|
| FOREST1 | 926K | 617K | 0% | 51% | 13% | 0% |
| FOREST2 | 929K | 634K | 0% | 32% | 10% | 0% |
| CAVE1 | 925K | 635K | 4% | 37% | 10% | 0% |
| CAVE2 | 1119K | 686K | 0% | 6% | 34% | 0% |
| CAVE3 | 875K | 546K | 0% | 60% | 4% | 0% |
| OPEN | 497K | 358K | 83% | 97% | 0% | 0% |
| DEMO8 | 872K | 515K | 4% | 73% | 5% | 1% |

The percentages count CPU time only; a frame can still wait for the GPU. DEMO8 gains a
little extra because the old bench also ran the demo audit's hash.

## Levers (set in the environment when building)

| lever | default | effect on a frame | what you see |
|---|---|---|---|
| `VOXIDE_WARP=0` | 1 | -5 to -30K | long near faces bend more |
| `VOXIDE_WARP=2` | 1 | +60 to +150K | less bend up to 6 blocks away |
| `VOXIDE_WARP=3` | 1 | +150 to +350K | less bend up to 9 blocks away |
| `VOXIDE_SEAL=0` | 1 | -6 to -32K | hairline gaps between blocks |
| `VOXIDE_AO_QUADS=0` | 32 | -9 to -16K | flatter corners up close |
| `VOXIDE_PLANTS=0` | 1 | 0 to -33K | no plants or shaped blocks at all |
| `VOXIDE_EDIT_SLOTS=8000` | 11000 | none | none; frees 27 KB (see `docs/EDIT-PAGES.md`) |
| `VOXIDE_COLOUR_LIGHT=1` | 0 | nothing measurable | torch light is amber |

No warp level removes the bending; each only makes it smaller.

Take the tools' working folder from `VOXIDE_BENCH` (default `~/.cache/voxide-bench`).
