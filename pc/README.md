# VoXide Deluxe — PC port

Native desktop port of VoXide Deluxe on the `pc-port` branch. The PC port is a
**true port**: it compiles and runs the actual PS1 game source (`game/src`,
including `main.rs`, world generator, mob AI, survival rules, UI screens, demo
recording/playback, save format, intro and soundtrack) through a host platform
layer. There is no parallel PC gameplay implementation.

The native game renders from the PS1 game's own GPU command stream (ordering
tables, textures, sprites and text drawn through the PS1 GPU rasterizer), reads
and writes the exact PS1 memory-card format over a host model of the PS1
controller/memory-card port, and plays SPU ADPCM sound effects and XA music
through SDL2_mixer.

See `docs/PC-PARITY.md` for the architecture and parity matrix.

## Build and run

Requirements:

- Rust (the repo's pinned nightly is used for the PS1 SDK crates)
- SDL2 and SDL2_mixer development libraries (`sdl2`, `sdl2_mixer` on Arch,
  `libsdl2-dev` / `libsdl2-mixer-dev` on Debian/Ubuntu)
- `make psoxide` once, so the SDK crates are present under `.psoxide/`

From the repository root:

```bash
make psoxide     # import the SDK crates (only needed once)
make pc          # release build -> pc/target/release/voxide-pc
make pc-test     # workspace tests: tools, host shims and true-port smoke tests
make pc-run      # build and run
```

Or directly:

```bash
cd pc
cargo run --release --bin voxide-pc
cargo test --workspace
```

The `voxide-pc` binary is the game (plus card/save CLI utilities);
`voxide-native` is the same true-port runner under a standalone binary name.
The PS1 ordering-table/DMA format stores 24-bit addresses, so the game's code and
static data have to stay under 16 MiB together; see `docs/PC-PARITY.md`.

## Memory card and saves

The game uses the real PS1 save code and filesystem (`psx-mc` /
`psx-settings`) through a host SIO0 memory-card model, so saves are
byte-compatible with the console:

- Card image: raw 128 KiB `.mcd`/`.mcr` with the standard PS1 BIOS filesystem
  and PMC1 file headers.
- World files: `BESLES-00000VOXIDE01` .. `BESLES-00000VOXIDE99`, title = the
  world's own name plus its two-digit file number (`MYWORLD1 01`), exactly as
  the console's BIOS manager lists them.
- Settings file: `BESLES-00000VOXSET1`, title `VoXide Settings`.
- Payload: `VOXS` version 29 -- the same layout as v28 (128-tall chunks and
  the v28 packed edit section); v29 exists so a 1.2 build refuses a 1.3 card
  instead of generating V1 terrain under it. Read window v25/v26/v28/v29
  identical to PS1 (unreleased v27 is refused); older saves convert through
  `docs/SAVE-CONVERSION.md`.
- Worlds are stored with the PS1 v2 codec (`psx_mc::Codec::V2`) when it shrinks
  the payload, verbatim otherwise, so a full edit store still fits one card
  file and loads on the console unchanged.

Default card path, in order:

1. `--card PATH` or `$VOXIDE_CARD`
2. `$XDG_DATA_HOME/voxide-pc/memorycard.mcd`
3. `~/.local/share/voxide-pc/memorycard.mcd`

**CARD TEXTURES** in SETTINGS reads a texture pack from this card file, as on the
console. `make-texture-card PACK memorycard.mcd` puts one on it beside the saves
([docs/TEXTURE-CARD.md](../docs/TEXTURE-CARD.md)); close the game first.

A missing/blank card behaves like an empty PS1 card; saves are written
through the game's normal memory-card job and UI.

## Controls

The game itself receives a PS1 DualShock 1 state from the host platform. The
default PC mapping is:

- **Move**: `W A S D` (D-pad + left stick)
- **Look**: relative mouse or arrow keys (right stick). Live gameplay uses an
  uncapped direct mouse look (about 0.176 deg/px at 100%, scaled by
  `--mouse-sensitivity PCT` and the in-game LOOK SPEED options) so fast flicks
  work; while recording/playing PS1 demos the game automatically falls back to
  the original mouse->right-stick mapping so takes stay reproducible.
- **Cross** (jump / confirm / swim up): `Space` or `Enter`
- **Circle** (sneak / back): `Left/Right Shift` or `Backspace`
- **Start** (pause / menu): `Tab` or `Escape`
- **Select** (drop held item / toggle list filters): `Delete`
- **Square** (crafting / take half / quick actions): `V` or `J`
- **Triangle** (inventory / quick move / page): `C`
- **L2** (use / place / open / eat / ride): `E` or right mouse button
- **R2** (mine / attack / hold to draw bow): `F` or left mouse button
- **L1 / R1** (hotbar slot / page): `Q` / `R`
- **L3 / R3** (sprint / pick or keyboard shortcuts): `Z` / `X`

An SDL gamepad is also supported: `A` = Cross, `B` = Circle, `X` = Square,
`Y` = Triangle, Back = Select, Start = Start, stick clicks = L3/R3, bumpers =
L1/R1, triggers = L2/R2, D-pad and both sticks map to the DualShock controls.

### Worlds

Worlds are files in `~/.local/share/voxide-pc/worlds`, a folder each, such as
`01 CASTLETN/world.voxs`; the save before the last is kept as `world.voxs.bak`.
Copy, back up or share the folder as you like. `--worlds=DIR` or
`VOXIDE_WORLDS` puts them somewhere else.

Worlds on the memory card file beside it (`memorycard.mcd`) are listed too, as
MEMORY CARD. Playing and saving one, or COPY, makes a folder of it; the one on
the card stays as it is, and is not deleted or renamed from here. Settings,
profiles and demos are still on the card file. With `--card FILE` everything is
on that card, as on the console, and no folder is used.

R1 on a world in the list opens MOVE TO PS1: it shows what is over a memory
card's limits, lets you pick the chunks, chests and furnaces to leave out, from
lists or on a map, and writes the rest to a new card in
`~/.local/share/voxide-pc/ps1 cards`. Your world stays as it is.

A new world has the PC's limits: about seven times the edits a card holds, 255
chests and 255 furnaces. With PS1 MODE on, when making it or later in OPTIONS,
GAMEPLAY, it keeps the console's limits, so it always fits a memory card. A
world that came from a card starts with it on. Demos can only be recorded in a
world within the console's limits.

### Splitscreen

SERVERS on the title is online play, which is experimental: it has not been
tried between two computers yet. `voxide-server`, which `make pc` builds too, hosts a world
(`docs/PC-SERVER.md`).

SPLITSCREEN on the title changes to the splitscreen game in the same window, and ONE
PLAYER goes back; `make pc` puts the files for it, `voxide-one.so` and
`voxide-split.so`, beside `voxide-pc` (without them, and not on Linux, the other
program is started, in a window of its own). Player 1 has the keyboard and mouse, player 2
the gamepad. With two gamepads, player 1 can use the first as well. SPLIT in the
pause menu puts the views one above the other or side by side, and both fill a
window of any shape. For tests, `--script2` is `--script` for player 2.

Window and display options:

- **F2 in-game PC settings menu**: a host-rendered overlay (pauses the game
  while open; centred 320x240 logical layout scaled to the actual window
  drawable) with three pages:
  - **VIDEO**: **renderer** (PC GPU = default modern OpenGL renderer;
    PS1 = faithful 320x240 software rasterizer), resolution (PS1 renderer
    only: 1x 320x240 .. 4x 1280x960; widescreen adds 106 native columns),
    texture filter, geometry correction (PS1 renderer; PC GPU is always
    geometry-corrected), true widescreen 16:9 (PS1 renderer), window scale
    (Auto/1x..6x), fullscreen, and **frame rate** (render rate cap: 60 = PS1
    speed; 90/120/144/240 or UNLIMITED). Simulation always runs on a fixed
    60 Hz tick clock; higher rates render interpolated frames between ticks,
    so the game does not speed up. Frame pacing is relative to the previous
    present, so a slightly slow frame no longer snaps to 30 fps.
    **Render distance**: 32 blocks unless you change it, twice the console's;
    16 (PS1), 32, 48, 64, 96 or 128. It applies when the menu closes. Each half
    of a splitscreen sees three quarters of it, up to 96. Demos are recorded and
    played at the console's distance, whatever is set.
  - **CONTROLS**: mouse sensitivity (10..500%), mouse UI cursor toggle,
    mouse flick-look toggle, reset key bindings.
  - **KEYS**: rebind all 20 keyboard actions (move, look, jump, sneak, use,
    mine, hotbar, inventory, crafting, pause, drop, sprint, pick); select a
    row and press Enter, then press the new key (Esc cancels).
  Navigate with arrows/Enter/Tab or mouse hover/click/wheel; F2/Esc/right
  click closes. Settings persist to `$VOXIDE_CONFIG` or
  `$XDG_CONFIG_HOME/voxide-pc/settings.conf` (default
  `~/.config/voxide-pc/settings.conf`).
- The window auto-fits at an integer scale by default; `--scale N` (1..16, or
  `auto`), `--window WxH` (explicit initial window/framebuffer size, e.g.
  `--window 5120x1440`) and `--fullscreen`/`--windowed` are launch options.
  F11-style display settings also live in the in-game OPTIONS tree (the PS1
  UI).
- **Memory card**: card frames are served from a 128 KiB in-memory image and
  frame writes go straight to the card file as 128-byte updates (no whole-card
  temp-file rewrite per frame). On PC the shared `psx-mc` save/copy/format job
  drains its queued frames immediately instead of one card frame per 60 Hz
  VBlank, so saves, copies and card formatting finish without the console
  flash-settle waits while keeping the same PS1 card filesystem and exact
  preflight checks.
- **Demo recordings**: the PC mouse UI is disabled during VXDM recording and
  playback so the pad-only input stream matches PlayStation playback exactly;
  a demo recorded on PC (including inventory/chest/furnace screens) plays back
  on PS1 and vice versa. Playback is paced by a 60 Hz VBlank tick clock
  (skipping intermediate renders when the host/console is slower), so a
  60 fps PC-recorded take keeps its real duration on PS1, and recorded START
  presses that close crafting/inventory/container menus are replayed while the
  pause tree stays blocked. Starting a recording/playback baselines the first
  frame's held buttons and resets the held-jump delay, so the confirm key still
  held from the start prompt does not make the player jump. Use the normal
  controls or a gamepad while recording.
- **PC GPU renderer (default)**: `--renderer pc` (also `--pc-renderer`) draws
  the game through OpenGL 3.3 in a framebuffer that follows the window's
  drawable size, so a 5120x1440 window renders at 5120x1440 (not a fixed 320x240
  or 1280x960 buffer). The native 240-line width is derived from the window
  aspect (853 native pixels at 32:9) with a matching wider horizontal FOV and
  centred 320x240 UI, so resizing/ultrawide works edge-to-edge. Primitives are
  recorded from the shared game's GPU calls as floating-point vertices with
  homogeneous camera depth (PGXP quad groups for projected quads and
  three-vertex groups for software-projected near-cell triangles, matched as
  complete groups so clipped corners cannot borrow another surface's depth;
  vertices use the true pre-seal float projection so the PS1 seal does not
  make geometry snap by whole pixels), and the fragment shader decodes the PS1
  VRAM texture pages + CLUTs into
  modern perspective-correct GPU triangles; UI/held-item quads with no
  projected group stay affine screen-space. `--texture-filter` enables
  bilinear filtering (nearest/crisp by default, matching Minecraft's default
  look). The first-person arm/held item anchors to the right edge of the
  actual framebuffer in widescreen/PC modes.
- **PS1 renderer option**: `--renderer ps1` (also `--ps1-renderer` or
  `--native-res`) uses the faithful PS1 software rasterizer at 320x240 with
  affine textures; `--res N` (1..=4), `--geometry-correction`,
  `--no-geometry-correction` and `--texture-filter` can re-enable the
  enhanced software resolution/geometry-corrected path. `--widescreen` adds a
  true 426x240 16:9 framebuffer with wider FOV and centred UI.
- **Headless captures**: PC-renderer `--shot` still renders through the GL
  path into an off-screen framebuffer at native size × `--res` (640x480
  default), then reads back to PPM; if OpenGL is unavailable it falls back to
  the PS1 software renderer. `--fps N` caps the render rate (60 = PS1 speed
  default; 90/120/144/240 or 0/unlimited render extra interpolated frames
  while the 60 Hz simulation stays fixed).
- **Mouse UI**: in menus/inventory and on the title screen/title menus
  (WORLDS, DEMOS, CREATE NEW WORLD, CONTROLS, SETTINGS, CREDITS) the software
  cursor hovers slots and rows; left click acts as Cross (take/place/swap,
  activate), right click acts as Square in slot grids or Circle/Back in
  option/craft/cheat/controls/title menus, and the wheel pages lists/tabs.
  `--no-mouse-ui` disables the cursor bridge.
- **Keyboard text entry**: the sign editor and CREATE NEW WORLD name/seed
  fields accept direct keyboard typing on PC (printable ASCII, Backspace,
  Enter to commit, Escape to cancel); demo recording/playback keeps the
  pad-driven on-screen keyboard so takes remain cross-platform.
- `--skip-intro` skips the boot intro/splash for automation.

## Scripted input and AI/headless experiments

`--script FILE` feeds a deterministic pad tape alongside the normal host
clock. Each line is:

```
<vblank_frame> <buttons_hex_or_dec> [lx ly rx ry]
```

`buttons` is the PS1 active-high mask (bit 0 Select, 1 L3, 2 R3, 3 Start,
4 Up, 5 Right, 6 Down, 7 Left, 8 L2, 9 R2, 10 L1, 11 R1, 12 Triangle,
13 Circle, 14 Cross, 15 Square); optional stick bytes are `0..=255` with
`128` centred. For example `30 0x4010` holds Up + Cross from frame 30 until
the next entry. Mouse directives drive the menu cursor in 320x240 screen
pixels:

```
mouse 48 94 117          # move cursor
mouse 55 94 117 1        # left button down (bit 0 left, bit 1 right)
mouse 57 94 117 0        # release
wheel 62 1               # wheel delta (+1 up / -1 down)
```

Structured agent I/O (no screenshots needed):

```bash
pc/target/release/voxide-pc --headless --skip-intro --new-world --seed 42 \
    --card /tmp/agent.mcd --agent-listen 127.0.0.1:7777
```

The server speaks line-delimited JSON over TCP. On connect and after each
step it sends a `{"type":"state",...}` snapshot (player/world/menu/hotbar/
inventory/UI). Send
`{"op":"step","frames":N,"buttons":B,"lx":128,"ly":128,"rx":128,"ry":128}`
to advance N frames with PS1 pad input (same button bits as `--script`),
`{"op":"mouse","x":127,"y":116,"click":"left"}` to drive the UI cursor,
`{"op":"state"}` for an immediate snapshot, and `{"op":"quit"}` to exit.
While waiting for a step the game freezes at the frame boundary, so turns are
deterministic and reproducible.

Host launch shortcuts enter game states without walking the menus:

- `--new-world --seed N [--flat|--sky]` starts a fresh world directly.
- `--load-slot N` loads world slot `N` (1-based file slot) from the card.
- `--demo N` starts CD demo `N` (1-based `DEMO<n>.VXD`).

Headless captures use SDL's dummy drivers and write a PPM screenshot:

```bash
make pc
pc/target/release/voxide-pc --card /tmp/test.mcd --shot /tmp/world.ppm \
    --new-world --seed 42 --frames 30 --skip-intro --speed 4 --headless
pc/target/release/voxide-pc --card /tmp/card.mcd --load-slot 7 \
    --shot /tmp/loaded.ppm --frames 20 --skip-intro --speed 4 --headless
```

`--speed N` scales the wall-clock VBlank rate (1 = normal 60 Hz); `--frames N`
counts presented frames; `--exit-after-frames` exits after that many frames
even without `--shot`.

## Implemented on PC

Because the game code is shared, every PS1 feature is present on PC:
world streaming/generation (V2/V1/Flat/Sky Islands,
Overworld/Inferno/Void, the same seam-seeded cave wanderers and 1.3 cave
chambers),
block breaking/placing and shaped blocks, crafting/furnaces/chests/signs/
jukebox, mobs and combat/bows/fishing/sleeping, fluids/fire/TNT/blasts,
redstone/pistons, weather/lightning, crops/saplings, boats/minecarts/rails,
slot inventory/armor/off-hand, VOXS v29 saves (v28's 128-tall layout), VXDM demo
recording/playback,
DEMOS list, CD `DEMO*.VXD` demos, title-song-end attract, ATTRACT MODE,
the Purring Cat Studios intro and the frozen `LAYOUT<n>.DAT` layout
revisions. The map editor and card/save CLI remain PC extras.

## Music and sound effects

- The game uploads the cooked SFX bank from the virtual disc's `WORLD.PAK`
  chunk into host SPU RAM and triggers voices through the real PS1 SPU
  register writes. The host decodes those ADPCM samples on key-on and plays
  them through SDL2_mixer at the PS1 pitch/volume.
- `assets/music/MUSIC<n>.XA` (and `assets/intro/INTRO.XA`) are decoded from
  the XA ADPCM channels on demand into cached temporary WAVs under the system
  temporary directory, streamed through SDL2_mixer. Track scheduling, delays,
  jukebox modes (`ONCE`/`LOOP`/`ALL`) and volume follow the shared
  `music_plan.rs`/`musicdata.rs` tables and settings profile.
- Audio-CD drive playback is intentionally absent (the game disc's built-in
  soundtrack works).

## How it stays in sync with the PS1 code

`pc/host/voxide-game` compiles `game/src/main.rs` directly as the host game
library (no copies). The game imports the same `psx_*` crates as on PS1;
`pc/host/` provides host shims only where the console hardware must be
replaced:

- `psx-io` (host GPU/DMA/SPU/CD-ISO/SIO0/timers; GPU command stream goes to
  `voxide-ps1-gpu`)
- `psx-rt` (VBlank clock, synchronous presenter, tty, scratchpad no-op)
- `psx-spu` (build-time patched `.psoxide` source routed to host SPU registers)
- `psx-pack` (build-time copy with the MIPS cfg gates removed)
- thin SDK wrapper packages whose `[lib] path` points directly at the
  `.psoxide` crate sources (GPU/VRAM/font/display/pad/sfx/mc/settings/splash/fx)
- `voxide-host` (window/input/screenshot/virtual disc/card file/audio/agent
  server/F2 PC settings overlay + persistent `settings.conf`)
- `voxide-pgxp` + `pc/host/psx-gte` (high-precision GTE vertex cache for
  geometry correction; `psx-gte` compiles the `.psoxide` GTE sources with our
  host shim)
- `voxide-agent` (no_std state snapshot shared with the agent server)
- `voxide-native` (CLI and entry point)

`pc/build.rs` remains only for the separate map editor/tooling modules in
`pc/src/` (shared table copies and the old top-down world preview). The game
binary no longer uses those copies.

The PS1-only hooks in `game/src/main.rs` are compiled out on MIPS: host
`main` export, launch shortcuts (`--new-world`/`--load-slot`/`--demo`) and
`--skip-intro`. Keep changes to `game/src` compiling on both targets and run
`make host-tests`, `make compile` and `make pc-test`.

## Map editor

The crate also builds a native GUI map editor, `voxide-map-editor`, for making
VoXide maps without playing. It remains a separate host tool with its own
top-down preview and writes the same VOXS edit list (v29 now), so saved maps load
directly on PS1 or in the true PC port:

```bash
make pc-map-editor
pc/target/release/voxide-map-editor --card map.mcd --seed 0
```

The editor shows the world top-down using the game's block textures and edits
the same VOXS v29 edit list as the game. Save to a PS1 memory-card image with
`Ctrl+S`; changes are stored as seed + edits, exactly like a normal save.

Editor controls:

- Left click: apply the selected tool (drag to paint)
- Right click: lower/erase the top block
- Middle drag / `W A S D` / arrow keys: pan
- Mouse wheel: zoom around the cursor
- Sidebar: tools (`PAINT`, `RAISE`, `LOWER`, `REVERT`, `SPAWN`, `PICK`) and
  block palette
- `Ctrl+S` save world, `Ctrl+O` load a world from the card, `Ctrl+N` new world
- `Esc` close overlay / quit

Useful command-line options:

```bash
voxide-map-editor --card card.mcd --load-slot 1
voxide-map-editor --card card.mcd --seed 42 --flat --name "MY MAP"
voxide-map-editor --card card.mcd --seed 0 --paint 10,10,STONE --save
voxide-map-editor --shot preview.ppm --seed 0 --frames 2
```

`--paint X,Z,BLOCK` applies a surface edit before opening (repeatable) and
`--save` writes the card and exits, which makes scripted or batch map creation
possible too.

## Terrain inspector

`voxide-terrain` looks at what the world generator actually produces, without
the PS1 draw distance, the fog wall or the chunk streamer. It calls
`terrain::height_at`/`biome_at` — the same functions the game generates with —
and colours every column with the block `gen_column` really places on top, so
what you see is the seed's world and not an artist's impression of it:

```bash
# Top-down shaded relief over 1024x1024 blocks, plus buildability numbers.
pc/target/release/voxide-terrain map /tmp/terrain.png --seed 0 --blocks 1024

# A 3D still from any camera; --radius is the only cost.
pc/target/release/voxide-terrain view /tmp/terrain-3d.png --seed 0 \
    --from -700,420,700 --look 0,30,0 --radius 1024 --size 1920x1080
```

`map` prints three numbers that make "easier to build on" measurable instead of
felt: the mean/median/p95 height step between adjacent columns, and the share of
8x8 footprints whose whole patch sits within three blocks of level.

`--shape` selects a 1.3 shape candidate (`current` is what the game builds;
`calm`, `middle`, `open` and `ranges` are the retune on the bench — see
`docs/1.3-ROADMAP.md`). Same seed, same camera, five worlds to compare:

```bash
for s in current calm middle open ranges grand alpine; do
  pc/target/release/voxide-terrain map  /tmp/map-$s.png  --seed 0 --blocks 2048 --shape $s
  pc/target/release/voxide-terrain view /tmp/view-$s.png --seed 0 --shape $s \
      --from 560,190,560 --look 0,40,0 --radius 620 --size 1200x675
done
```

`--cliffs N` terraces a slow mask into `N`-block plateaus, so the same shape
gets real walls to walk around instead of only slopes (`--cliffs 0` is off):

```bash
pc/target/release/voxide-terrain view /tmp/walls.png --seed 0 --shape grand \
    --cliffs 9 --from 0,170,-800 --look 0,40,0 --radius 900 --size 1600x900
```

`map` also prints the biome shares it sampled, and `view --eye X,Z` stands the
camera on the ground at that column (surface + 2 blocks) instead of taking
`--from`, which is the cheapest way to see what a player would see:

```bash
pc/target/release/voxide-terrain view /tmp/eye.png --seed 0 --eye 420,260 \
    --look 420,40,-260 --radius 700 --size 1280x720 --fov 72
```


`view` is a software rasteriser, so it needs no window, no GPU and no driver —
it runs over ssh, in a build log, or headless, and produces the same pixels
every time. The far plane is whatever you ask for: `--radius 1024` samples
2049x2049 columns (about a second), `--radius 2048` samples four times that.
Useful extras: `--haze F` sets how strongly distance washes to sky colour
(0.55 by default, `--haze 0` removes it entirely) and `--haze-from F` where the
wash starts as a fraction of `--radius` (0.55 by default); `--fov DEG` sets the
field of view, and `--flat` / `--sky` inspect those world types.

Both share `--seed`, and `map` also takes `--origin X,Z` and `--scale PX`.

## Example world generator

`pc/examples/kingdoms.rs` builds the showcase world shipped as
`VoXide Kingdoms/` in `VoXide-Example-Saves.zip`: four 161x161 walled towns
(curtain wall, towers, gatehouse, stepped keep, cathedral, market plaza, then
~60 townhouses, cottages and pocket parks each) joined by double-track rail to
a central glazed terminus. It reserves town lots per kingdom, builds them
round-robin in a scattered order, merges the packed store as it goes and then
tops the store up with street furniture:

```bash
cd pc && cargo run --release --locked --example kingdoms -- kingdoms.mcd kingdoms.voxs
```

That writes a formatted card plus the exact `.voxs` payload; the result holds
19,258 records of the 20,000-record store and 379,082 cells in 9 card blocks.
An optional `-- X Y Z YAW DAY` suffix moves the spawn (and time) so the
generated world can be framed and screenshotted with `voxide-pc --load-slot`.

## CLI

```
voxide-pc [--card PATH] [play]
voxide-pc [--card PATH] [--scale N|auto] [--window WxH] [--fullscreen|--windowed]
          [--skip-intro] [--renderer pc|ps1] [--texture-filter] [--fps N] [--widescreen]
          [--render-distance=16..128]
voxide-pc --card PATH --shot out.ppm --frames N [--new-world] [--seed N] [--flat] [--sky]
          [--load-slot N] [--demo N] [--speed N] [--script FILE] [--headless]
          [--mouse-sensitivity PCT] [--res N]

voxide-terrain map OUT.png [--seed N] [--blocks N] [--scale PX] [--origin X,Z] [--flat|--sky]
voxide-terrain view OUT.png --from X,Y,Z --look X,Y,Z [--seed N] [--radius N]
                [--size WxH] [--fov DEG] [--haze F] [--haze-from F] [--flat|--sky]

voxide-pc card new PATH                     create a formatted 128 KiB PS1 card
voxide-pc card list PATH                    list files on a PS1 card image
voxide-pc card extract PATH NAME OUT        extract a file payload from a card
voxide-pc card import PATH NAME FILE        write a file payload into a card

voxide-pc save inspect FILE                 inspect a .voxs/.mcd save
voxide-pc save extract-card CARD SLOT OUT   extract world slot (1..99)
voxide-pc save import-card CARD SLOT FILE   write a world payload into a card
voxide-pc save info                         print save format details
```

`--assets DIR` or `$VOXIDE_ASSETS` overrides the cooked asset directory
(`assets/`, found by walking up from the working directory or executable by
default).

## Known platform differences

- No Sony PlayStation system-area logo/license screen in public PC builds.
- No optical drive/audio-CD track playback; game-disc XA soundtrack works.
- Host window scaling/input mapping and the map editor/CLI are PC extras.
- Headless runs are silent and use SDL dummy drivers.
