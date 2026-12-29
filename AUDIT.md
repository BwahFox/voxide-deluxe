# VoXide tuning audit

VoXide matches Minecraft Java Edition values. Each fix below cites minecraft.wiki

## 2026-12-28: caves get rooms from an ellipsoid lattice, not 3D noise

Java 1.18 carves "cheese caves" from a 3D density field: several noise octaves
sampled on a lattice and interpolated per cell, then a squeeze that pinches
caverns shut near the surface. The *quality* this project wanted for 1.3 is the
room -- a wide open cavern a tunnel opens into -- not the noise function, and
the PS1 cannot afford the sampling: a 4x4x32 lattice is 512 noise samples a
chunk on top of ten wanderers that already cost ~8 gen ticks, and it needs a
scratch lattice the size of the chunk. So 1.3 does the same job with one
ellipsoid per 32-block (two-chunk) lattice cell: a jittered centre, a
horizontal radius of 8..13 and a vertical one of 4..7 from five hashes, one cell
in four left solid. Overlapping cells read as one cavern system, the existing
wanderers cut tunnels through them, and the carve is column-major -- a column
only needs `isqrt(rx^2 - d^2)` once to know its vertical span, so there is no
3D loop and no scratch array.

Deliberate deviations from Java, all for the same reason (no per-cell 3D field):

- rooms are ellipsoids, not the eroded noise blobs; they are rounder and more
  regular than Java's, which is the price of a per-column decision;
- rooms are spread from y 12 towards the column's own surface (a mountain's
  rooms sit inside the mountain) instead of Java's per-cave-biome y range, so
  they follow the V2 retune's terrain;
- the roof guard is the tunnel disc's: carve only where `y < top - 2` for that
  column, so a room never opens a hole to the sky. Water is not carved through,
  which makes a room that meets the sea read as an aquifer wall;
- V2 only. A V1 world must regenerate the 1.2 underground it was saved
  with, and a Sky Islands world's columns are too thin to hold a room.

Saved takes: every committed demo snapshot except DEMO7 is VOXS v25 with the
V2 bit clear (Castle Town, Metropolis, Cathedral, Sun Pyramid, Harbor, the
mine), so it still regenerates the 1.2 underground byte for byte -- a V1 world
cannot see a chamber. (The Sky Citadel take was retired from the 1.3 disc
after it desynced.) DEMO7 (`THEWORLD`, v28, V2, recorded
on this tree before the chambers landed) was replayed against the generators
with and without chambers on the host: eleven checkpoints spread over the whole
take (frames 1354..14663, including the loop back to the start) were identical
in player position, health and air. The take's start column is a wander, not a
room, and the 1.18-style rooms it passes over are held under the ground guard.

Mesh budget, measured rather than assumed (the roadmap's open question):
`MAX_FACES = 3000` per chunk. With chambers live, walking two seeds across ~20
chunks each through the host build of the real PS1 mesher, the largest committed
mesh was **1316 faces** (1285 and 1316; the pre-chamber 48-chunk survey peak was
1219). Greedy merging charges one face per surface rectangle, not per carved
cell, so a 26-block-wide room is a few hundred faces, not thousands. The counter
(`world::faces_peak`) is published in the agent snapshot as `world.faces_peak`
so a future room size can be priced the same way.

## 2026-12-28: a collision box that grows into the body pushes sideways

Java never leaves an entity inside a block's collision shape: a door is a block
state that swaps one box for another, and the next move resolves the overlap
sideways before anything vertical happens. VoXide has the same boxes and the
same move order (x, then z, then gravity), so the same rule applies -- but the
move code tested the start position for a collision and treated a "blocked"
axis as "no move", which is not the same thing as being *inside* the box. A
door opened from inside its own cell (L2), a door shut by redstone, or a piston
head extended through the player therefore had no legal move on either axis,
and the landing branch's `landing_top` -- a search for the highest surface
under the footprint -- answered the *growing box's own top*. The feet snapped
up 64 units a tick, out through the door and into the upper half, where the
same snap met the upper cell's box.

Two rules fix it, both local to `update_player`:

- the landing snap only moves the feet *up to* a top at or below them
  (`top <= player.y`). A "floor" above the body is the box the body is inside,
  not a floor;
- when both axes are blocked and the finished position still collides, the
  body is slid out of the box at its current height (`push_out_sideways`: four
  directions in 4-unit steps up to a block, smallest clearing distance). This
  is cheaper and more predictable than a full Java-style depenetration and only
  runs in the overlap case. Overlap means colliding one unit lower as
  well: the box test counts the top edge as inside, so a head touching a
  ceiling after a jump also "collides" and must not be pushed.

`unstuck_player` (load, respawn, dimension change) keeps its old lift-out
behaviour: it runs once, from a save that may predate a block's shape, and a
sideways slide could put the player in the void.

## 2026-12-27: 1.2.0 world height, caves and edit budget (deliberate deviations)

- **128-tall chunks, not Java's 384-tall dimension.** A chunk is 16x16x128 with
  no vertical section split, because the PS1 streams and meshes whole columns
  and the save stores world-coordinate edits rather than block grids. Sea
  level and the surface profile are unchanged, so a 1.1.x world lands in the
  same landscape with 64 extra blocks of depth beneath it.
- **Caves are Alpha-style wanders, seeded per chunk edge.** Java seeds a 17x17
  grid of origins a chunk, walks each ~112 steps and splits trunks at their
  midpoint. VoXide keeps the walk, the sine swell, the stone/dirt/grass-only
  carve, the water abort and the sub-y-10 lava, but seeds ten wanderers a chunk
  instead of 289 (two per edge, hashed from the *line* the two chunks share so
  the halves meet at the seam, plus two short branches inside it), takes peak
  half-width 3 rather than 8, drops the midpoint split and adds no water or
  lava pockets -- the sea and the cave lava table are the only pockets. 289
  branchy walkers is far past the streaming budget; ten costs about what the
  tiled band it replaces did and streams in 128-step batches. See
  `docs/1.2-ROADMAP.md`.
- **The edit budget is a card budget.** 20,000 records is chosen so a full
  store of five-byte world boxes fits 14 of the 15 card data blocks; the format
  refuses to save past it rather than truncate a build. See `LIMITS.md`.

## 2026-12-28: a recorded demo frame is one loop pass (DEMO7)

A 1.3 take recorded on DuckStation (`DEMO7`, the personal-world tour) desynced
when played back, in DuckStation and on the console alike. Not hardware and not
frame timing: a change of ours. The mine-demo fix below played a recorded frame
that owed more than two sim ticks over several display frames
(`PLAY_TICKS_MAX`). Every frame of a take is recorded as exactly one pass of
the game loop, and the loop's per-frame state is what keeps a replay
deterministic: `frame` (which seeds action, drop and particle rolls), the fixed
demo `slack` budget (`DEMO_UNITS`), the deterministic streaming slice count,
and `day += sim_n`. A spread frame ran each of those once per displayed frame
instead of once per recorded frame, so from the first frame that owed more than
two ticks the replay simulated a different world. DEMO7 has 1,766 such frames;
its first is recorded frame 76, which owed 30 ticks. The same disc desyncs the
same way in the emulator and on the console, which is what ruled out the host.

The spread is gone: playback is one loop pass per recorded frame again, with
the pre-1.3 catch-up path that skips rendering (but keeps the input, simulation,
deterministic streaming budget and `frame += 1`) for frames behind the clock,
so a 60 Hz take keeps its recorded duration on a slower console. A frame that
owed many ticks holds or skips its picture for as long as it took. A take that
must not hitch has to be recorded on a tree where the work is cheap -- the
crater pass below -- not split at playback. DEMO8 is re-recorded; DEMO7's
existing take replays correctly with its recorded hitches.

## 2026-12-27: the frozen mine demo (DEMO8)

Manny: "im looking at the mine demo and its still frozen for a good while." No
rule changed. Two separate things were in the frame:

- **The hitch is baked into the recording, and playback played it as one
  step.** `assets/demos/DEMO8.VXD` holds 3,020 frames and 4,191 sim ticks: 52
  recorded frames ran more than two ticks on the machine that recorded them
  (up to 30, half a second). Playback steps one recorded tick per VBlank, so a
  30-tick frame was thirty VBlanks showing the previous picture -- the demo
  looked frozen, then jumped. One loop pass per recorded frame is also what
  makes a replay deterministic (see 2026-12-28 above), so this cannot be fixed
  in playback: the take has to be recorded where its frames do not owe thirty
  ticks, which is what the crater pass below is for. Splitting a recorded frame
  over several passes was tried here and removed the next day; it replays a
  different world.
- **The crater log was still expensive enough to make those frames heavy.**
  What a crater costs is the edit store, not the blast: `record` shifts the
  stored tail once a cell, and the join that re-cuts a crater's holes into the
  few boxes it always held re-inserts a record each merge. In order, each
  measured on the demo's own worst guest frame (diag build, `PGO_VARIANT=off`,
  cycles at 33.87 MHz):

  | Change | Worst frame |
  | --- | --- |
  | z-spanning crater boxes (`edits::Run::dz`), batch prechecked by the caller | 24.5 M -> 18.5 M |
  | join deferred out of the frame (`Edits::merge_pending`, one record a tick) | 18.5 M -> 9.58 M |
  | the blast cube holds only changed cells (`blast::Cube::unset`), one walk for the batch's overlap flags | 9.58 M -> 9.02 M |
  | crater cells logged plain (`Edits::record_plain`: no per-cell grow probes) | 9.02 M -> 6.01 M |

  Gating `Edits::sync_chunk` came before that table and is not a row on it: it
  removed three frames of their own -- the 125 M cycle catch-up frame and the
  55.9 M / 31.5 M generation frames the reconciliation used to land in.

  The blast cube used to hold every cell of the crater's reach, so a run could
  name a cell the blast left standing (already air, above the sky, TNT it could
  not light) and log it as an edit the terrain already matched -- the log now
  says exactly what changed. The join pass walks the store by key rather than
  by index, because a merge removes two records and inserts their union, and
  it stops when a crater's records are joined or when its key range is behind
  the cursor; dropping it entirely would only leave a crater as one record a
  logged box, never a wrong world.

Result on the demo, per guest frame (1,762 rows): median 0.83 M, 52 frames over
1.6 M, 11 over 3 M, worst 6.01 M -- against 24.5 M before. The cost is 5,232 B
of free RAM (see `docs/RAM.md`, and `PGO_RAM_FLOOR` moves with it), because all
of it is code: `record_runs`, `runs_overlap_flags`, `merge_pending` and
`record_plain` in `edits.rs`, plus the caller side in `world.rs`.

Confirmed on hardware, 2026-12-28 (attract mode, 60 fps capture card, the disc
built at `06aa5c7`): the demo plays through with no held picture. The longest
near-static stretch in a 96-second take is about 0.35 s, and it is a slow pan
close to a wall rather than a repeated frame; the 0.5 s-plus holds the report
was about do not occur. That disc's playback also carried the frame-spreading
change, which desynced takes recorded before it (see 2026-12-28 above), so the
cadence result stands but the playback code did not; the crater pass is what
lets a fresh DEMO8 take play without hitching.

## 2026-12-27: the twenty-second stall in the explosion lab

Manny: "it freezes for a solid 20 seconds in the explosion demo." No rule
changed; the work the demo asks for was landing in a handful of frames. This
was profiled on the `tnt-lab` disc, headless (`--profile-log`, 5e9 steps,
cycles at 33.87 MHz), and bisected with A/B images. Two causes, and the first
is the lab's own doing:

- **The lab meshed the whole ring by hand.** `firelab::stage()` built each
  scene and called `world::remesh_loaded()`, which meshes every loaded chunk in
  range *in one call*: 81 chunks, 80 to 170 M cycles (2.4 to 5 s) a stage. The
  lab builds six stages, and six of those is the twenty seconds. It now calls
  `world::dirty_loaded()`, which only flags the chunks; the streaming mesher
  drains the same cells a budget at a time, and the lab already leaves 300
  ticks (5 s) between building a stage and lighting it. The only callers left on
  the shipping path are the world load (`save::apply_edits`) and the return
  portal at a dimension change, both of which run inside the loading screen.
- **A chunk finishing generation replayed its edits a cell at a time.**
  `publish_chunk` ran `Edits::for_chunk` over the *packed* chunk, and `rset`
  per cell unpacks and repacks a whole 128-block RLE column: 790 ms in one
  `gen_tick` (26 M cycles) for a chunk at the crater's edge, 9.6 s over a 111 s
  run, every time the crater streamed back in. The edits now go onto the
  unpacked `GEN_SCRATCH` before it is packed, one array store a cell, and the
  pack builds the runs once (`replay_edits` in `world.rs`). This one is in the
  shipping path: it is the hitch when terrain with a build in it re-streams.

Same disc, same steps, per-frame cycles:

| | frames | mean | p99 | max | frames > 6 M | > 20 M |
|---|---|---|---|---|---|---|
| before | 4,595 | 774k | 2,157k | 169,817k | 23 | 20 |
| after | 6,703 | 543k | 1,354k | 38,209k | 3 | 1 |

"Before" is the tree without either change. The edit replay alone took the mean
to 735k and left all twenty giant frames, so the lab's remesh was the twenty
seconds and the replay is the steady cost under it. The whole run is about
3.6e9 cycles either way; the frames are just spread evenly now.

The three frames over 6 M are the lab's own block writes, not the crater. The
first frame of the run builds `arena()` -- 650 columns of 17 `set_raw_pub`
calls into chunks that also mesh -- and costs 38 M (1.1 s); while that frame
still meshed the ring by hand it was 81 M. The two largest stage builds
(`boxed()`) are 6.6 and 7.2 M (0.2 s). Everything between runs at a p99 of
1.35 M (40 ms), and the backlog stays shallow: across the run `VOXIDE_LAB_TNT`
word 8 (`lab_dirty`) never passed 10 chunks and word 14 (`view_pending`) never
passed 8, so the mesher is finished well before each stage's 300-tick ignition.
A capture that needs the whole ring meshed before it is taken must still wait
on the backlog, as it always had to once the mesher became incremental.

## 2026-12-25: 1.1.3 playtest fixes (deliberate deviations)

- **Smelting 5 s a item (Java 10 s).** Restored the old pre-clock-pass VoXide
  compression (half Java's 200 game ticks) after playtesting; `SMELT_TIME` in
  `game/src/main.rs`.
- **Furnace fuel display/return.** The fuel slot shows the fuel item and whole
  smelts left; Cross withdraws remaining fuel (partial rounds up to one item),
  Square withdraws half or deposits one. Fuel item kind is stored in the
  furnace record's reserved pad byte (0 in older saves = coal); layout and
  record size stay VOXS v25/v26.
- **Chests: 24 chests x 27 slots x 127-item double stacks (~3x old total
  capacity).** A deliberate VoXide storage rule using the existing v26 stack
  count byte; taking splits a 64-item hand stack and leaves the rest. Paid for
  by trimming the block-run arena budget 6,144 -> 6,016 B/chunk (~50% over the
  largest measured chunk at 4,018 B).
- **Movement stick outer radius 100 counts.** Full joystick throw saturates at
  100 centred counts (clamped above the configured deadzone) so it matches
  D-pad walking/sprinting on worn sticks; recordings encode the same radius.
- **Demo pause determinism.** Non-recorded pause frames (opening/closing and
  pause pages) do not run simulation, streaming, world ticks, tutorial/swing or
  bow reset, and recording locks RESET CHUNK during a take. Before this, the
  opening pause frame still advanced one streaming slice (and tutorial/visual
  state), and the old menu latch hid a still-held pause-close Circle/Cross/Square
  on recording while playback saw it as a fresh world press (a Circle tail
  replayed as a sneak toggle in the 1.1.2 playtest demo, shifting the player path
  onto a lava pocket). Existing takes made before the fix can still differ.

## 2026-12-23: snow spreading (0.9.0)

Dirt spreading uses the same 3x3x3 neighbourhood and 5/20 roll as grass. If an
open dirt cell touches both grass and snow, grass wins; snow is only used when
there is no grass neighbour. The grass path keeps the same RNG call order as
before (a cell with no grass or snow neighbour consumes no roll), and a snow
conversion is logged as a normal edit like grass so it survives save/load. This
is a deliberate VoXide rule requested for 0.9.0, not a Java parity claim.

## 2026-12-23: colored wool and drop push (0.9.0)

VoXide has no separate dye items, so colored wool is a deliberate VoXide rule
rather than a Java parity claim: 15 new colored wool kinds (plus existing white
`WOOL`) share the one wool texture through per-color CLUTs, and one white wool
plus an existing colored material crafts each color at a crafting table. The
material-to-color mapping is listed in `CHANGELOG.md` and `README.md`; it uses
only items already in the game's fixed 128-kind palette and leaves VOXS v24 and
the 128-tile texture atlas unchanged.

Placing a block into a cell occupied by an item drop lifts the drop to the top
of the new block (and upward past any solid blocks above it) and settles it
there, matching the requested Java-like surface push behaviour. Drops retain
their normal pickup and despawn timers.

## Earlier tuning notes

VoXide matches Minecraft Java Edition values. Each fix below cites minecraft.wiki
(`W:` is `https://minecraft.wiki/w/`). Clocks: everything in `update_survival` and
`mob::update` runs on the 60 Hz sim tick, and `units::java_ticks(n)` converts Java
game ticks (20 a second) to it, so a 20 TPS constant cannot run at 60 Hz by accident.

## 2026-10-19: the bow, bed, door, redstone and piston values

Rules and numbers of the shaped blocks, from the pages named (W: as above).
A value marked "to confirm" was written from memory of the game and has not
been checked against the page; one that is not on the wiki is named as ours.

| Item | Code | Java value | Result |
|---|---|---|---|
| Bow draw | `bow::power_q12`: f = (t^2 + 2t) / 3, t = held / 20 game ticks, capped at 1 | W:Bow, same curve | matches |
| Shortest shot | no arrow and no use below f = 0.1 (9 sim ticks, 3 game ticks) | 0.1 (W:Bow) | matches |
| Arrow speed | 3 blocks a game tick x f; gravity 0.05, drag 0.99 (existing) | 3.0 at full draw (W:Arrow) | matches |
| Arrow damage | ceil(2 x speed in blocks a game tick), full draw 6; a full draw is critical, up to half again | W:Arrow | matches |
| Drawing slows the player | movement x 1/5, sprint stops | W:Walking, from memory of the game: using an item 0.2 (to confirm) | matches |
| Drawn string | 40 units back over the 1 s draw; rings out in 14 sim ticks | our own: the animation, not a value | n/a |
| Bow shoot sound | pitch 0.85 to 1.10 by pull (Java: 1 / (random x 0.4 + 1.2) + f x 0.5) | W:Sounds, from memory (to confirm) | deterministic, no random |
| Sleep | allowed when sky light is 11 or less or in a thunderstorm; refused with a hostile within 8 blocks sideways, 5 up or down | W:Bed | matches |
| Respawn point | set beside the bed on any use, daytime too | W:Bed, from memory of the game: any use sets it (to confirm) | matches |
| Sleep length | fade out 1 s, dark 0.7 s, fade in 1 s | ours; Java's sleep is a longer wait (to confirm) | ours |
| Door | 2 blocks, 3/16 thick panel on the near edge, opens to the hinge edge | W:Door | matches (no hinge side: always the placer's left) |
| Door needs | a solid block under it; breaking one half takes both | W:Door | matches |
| Torch, lever, ladder | hang on a solid face or stand on one, drop when it goes | W:Torch, W:Lever, W:Ladder | matches |
| Dust power | 15 at a source, 1 less a block; steps up and down | W:Redstone_Dust | matches |
| Redstone tick | torches re-read every 2 game ticks (0.1 s) | W:Redstone_Torch | matches |
| Piston push limit | 12 blocks | W:Piston | matches |
| Piston face | toward the player who placed it | W:Piston | matches |
| Repeater | 1 to 4 redstone ticks, 15 out, stretches short pulses; no locking (after 1.0) | W:Redstone_Repeater | matches |
| Stone button | 20 game ticks (1 s), walls only | W:Button | matches |
| Sticky piston | pulls one block back; no block dropped by a short pulse | W:Sticky_Piston | matches, but for the pulse |
| Pressure plates | look again every 20 game ticks; stone creatures, wood anything; 1/4-block-high box | W:Pressure_Plate | matches |
| Not in: | comparators, torch burnout, quasi-connectivity, door hinge sides, iron doors, trapdoors | | open |

## 2026-10-15: hunger and mob attack speed (GitHub issue 1)

The issue was filed on 2026-08-30 against 0.1.11, before the Java parity pass
(hunger by exhaustion in `c3414e1`, attack cooldown in `a3bedcc`, both 2026-09-24).
The rows below check the current code.

| Item | Code | Java value | Result |
|---|---|---|---|
| Exhaustion threshold | 4.0 costs 1 saturation, else 1 hunger (`update_survival`) | 4.0, same order (W:Hunger) | matches |
| Sprinting | 0.1 per block (`EXH_SPRINT_PER_UNIT`) | 0.1 per metre (W:Hunger) | matches |
| Swimming | 0.01 per block | 0.01 per metre (W:Hunger) | matches |
| Jump, sprint jump | 0.05, 0.2 | 0.05, 0.2 (W:Hunger) | matches |
| Attack landed, damage taken, block broken | 0.1, 0.1, 0.005 | 0.1, 0.1, 0.005 (W:Hunger) | matches |
| Walking | 0 | not listed (W:Hunger) | matches |
| Regeneration, hunger 18+ | 1 hp per 80 game ticks (240 sim ticks), 6.0 exhaustion | 1 hp per 80 ticks, 6.0 (W:Hunger) | matches |
| Saturation boost, hunger 20 | every 10 game ticks, min(saturation, 6) / 6 hp | every 10 ticks, 1.5 saturation per heal (W:Hunger) | matches |
| Starvation | 1 hp per 80 game ticks, stops at 1 hp | 1 hp per 80 ticks, stops at 1 hp on Normal (W:Hunger) | matches |
| Skeleton fire interval | 3 s | once every 3 s on Easy and Normal (W:Skeleton) | matches |
| Creeper (sapper) fuse | 30 game ticks | 30 ticks (1.5 s) | matches |
| Hostile melee damage | zombie 3, spider 2, enderman 7 | Normal values (W:Zombie, W:Spider, W:Enderman) | matches |
| Player invulnerability after a hit | 10 game ticks | 10 game ticks, 0.5 s (W:Damage) | matches |
| Hostile melee swing interval | a touching mob hit every time the player's invulnerability ended, so every 0.5 s | one swing per 20 game ticks (1 s) | **mismatch, fixed** |

### Fixed: hostile melee interval

`mob::contact_damage` returned the damage of every mob touching the player on every
sim tick, and the player's 10-tick invulnerability was the only brake. A zombie in
reach therefore hit every 0.5 s (6 hp a second). In Java the invulnerability is a
second, separate limit: the melee goal strikes once per 20 game ticks. Each mob now
carries an `atk` countdown, set to 20 game ticks (60 sim ticks) when it strikes, so
one mob in reach deals at most 3 hp a second. Several mobs still strike
independently, and the strongest one inside the player's invulnerability window
still decides the hit, as before.

The 20-tick interval is Java's `MeleeAttackGoal`, the figure `WOLF_BITE_TICKS`
already uses. The wiki does not state it on W:Zombie or W:Damage, so this one value
is cited from the game source rather than the wiki. If a playtest shows it feels
wrong, `MELEE_TICKS` in `game/src/mob.rs` is the only constant to change.

### Not changed

Hunger drain already matches Java. Before 0.2.0 the clock was `FOOD_DRAIN`, one
hunger point every 10 s (a tick-rate bug), which is the likely source of "you die very
quickly from hunger". Starvation cannot kill on Normal (it stops at 1 hp). Music is
checked below.

## 2026-10-15: how fast an explosion shows (TNT, creepers)

Manny: "the TNT does explode, but the world is taking a lot to update". The
rules did not change, only when the work happens. `W:` is
`https://minecraft.wiki/w/`.

| Rule | VoXide | Source | Status |
|---|---|---|---|
| Block damage | 1,352 rays from the centre, each power x (0.7 to 1.3), 0.3 block steps, 0.225 lost a step and (resistance + 0.3) x 0.3 in a block | W:Explosion | matches, unchanged |
| TNT power, fuse | power 4, 80 game tick fuse | W:TNT | matches, unchanged |
| Chained TNT | fuse of 10 to 29 game ticks (0.5 to 1.5 s) | W:TNT | matches, unchanged |
| Drops | each broken block keeps its drop with chance 1 / power | W:Explosion | matches, unchanged |
| When the crater exists | Java removes the blocks in the tick the TNT goes off and the client remeshes the next frame | W:Explosion | deviation, below |

The faster ray is the same ray: a host test (`blast.rs`, `trace_marks_what_it_always_marked`)
marks the same cells as the old code for every ray direction, strengths from
nothing to a charged sapper's, any start inside the centre cell and a world of
mixed resistance. The 1,352 directions are a table built when the game is
compiled (`RAY_DIRS`), so a blast casts the same rays with the same
(seed, grid point) rolls.

Where the time went (cycle profile and the tnt-lab words, PGO build, one blast
of 79 cells on the flat arena at 30 fps): the idle time a frame could spare
was shared out at about a third of a vblank a frame. A blast is 3.1M cycles of
rays (a third of it the per-ray square root and divides for the direction),
0.3M of snapshot and 0.9M of breaking, then about a million cycles of remesh
for each chunk the crater touches (one to four), and the mesh got three slices
a frame. Each phase of the job also ended its frame, and every blast of a
chain restarted the mesh of whatever chunk was in flight, so a chain remeshed
a crater it had not yet finished.

Ticks after the first TNT's fuse ends (60 a second; PGO build, headless;
`tnt-lab`, `tnt-meadow`; 4 TNT is a 2 x 2 flat, 16 a 4 x 2 x 2, only the first lit):

| | TNT | blocks gone | crater meshed in view | chain done |
|---|---|---|---|---|
| flat arena, before | 1 | 32 to 37 | 129 | 37 |
| flat arena, after | 1 | 9 | 17 | 9 |
| flat arena, before | 4 | 34 | 397 | 309 |
| flat arena, after | 4 | 8 | 185 | 143 |
| flat arena, before | 16 | 36 | not in 960 | 943 |
| flat arena, after | 16 | 8 | 482 | 475 |
| spawn meadow, before | 1 | 53 to 77 | 168 | 77 |
| spawn meadow, after | 1 | 5 to 9 | 34 | 9 |
| spawn meadow, before | 4 | 58 | 605 | 509 |
| spawn meadow, after | 4 | 5 | 262 | 214 |
| spawn meadow, before | 16 | 97 | not in 960 | 905 |
| spawn meadow, after | 16 | 6 | 790 | 751 |

("Crater meshed in view" is the last tick a chunk the player faces waited for
its new mesh. A chain's first column is the first blast; its last column is the
last blast's blocks. "Not in 960": the 1,500 tick phase ended before the last
chunk was meshed.) The frame strips (a single TNT and a 4-chain on the meadow, before above
after, at matched ticks) were viewed for this audit and are not committed.

Deviations, deliberate:

- The crater is not there the tick the TNT goes off. The R3000 spends about 3M
  cycles on one blast's rays and block work and 1M a crater chunk on the mesh
  (a frame is 1.1M), so the work is spread: the blocks are gone 5 to 9 ticks
  later, the drops with them, and the crater is on
  screen 17 to 34 ticks (0.3 to 0.6 s) after the fuse ends for one TNT, where it
  was 129 to 168. Java is instant.
- Craters in view are meshed first, in a burst; chunks of the crater behind the
  player or off to the side mesh at the old pace (three slices a frame), so
  turning round within a second of a blast can show a stale mesh.
- A frame spends the idle time it would have had without the blast (13/16 of
  it, against the period the scene kept before the blast), so a chain does not
  change the vblank rate in a scene with room, and in a scene with none it
  takes `URGENT_MIN`, 160,000 clocks a frame, which makes a 2 vblank scene 3
  vblanks for the length of the chain. A chain of four on the meadow ran at 3
  vblanks for about 3 s.
- The first six frames after a quiet spell (90 frames) may take two vblanks
  more: one TNT cost 4 to 5 vblank frames four times on the arena and six
  4 vblank frames then seven 3 vblank frames on the meadow, about 0.15 to 0.3
  s of lost time, against a crater 2 to 3 s late before. This dip is the price
  of the crater arriving 5 to 34 ticks after the fuse instead of 53 to 168.
- Flames wait while a blast near the player is urgent (they share the frame's
  allowance); they catch up after.
- Chained TNT still explode in the order the queue admits them, one blast job
  at a time, so a chain of 16 took 8 to 12 s to finish where Java takes 1.5 s.
  Work per blast was 3M cycles; the 0.4.1 section below makes the blast cheaper
  and lets a long chain borrow more of the frame.
- Blasts farther than the render range (`near` false) keep the old idle share.

Measured outside explosions (unseen walking tape, the RC disc against this
branch, same tool chain as the release notes): work per frame 930,955 and
931,081 cycles (+0.014 percent), train tape 1,133,205 and 1,133,331
(+0.011 percent), the same frames on screen (display hashes identical) and the
same vblank counts.

New gates: `tests/journey.toml` and `tests/save-repin.toml` wait for the fuse,
then require the crater's blocks gone within 30 ticks (the old build takes 37
to 77 and fails it; this one takes 5 to 9 in the lab).

## 2026-10-15: long TNT chains (0.4.1)

Manny: a 16 TNT chain takes 8 to 12 s to settle where Java takes about 1.5 s.
The rules did not change (power 4, a fuse of 0.5 to 1.5 s for TNT a blast
lights, W:TNT and W:Explosion as in the table above); only when and at what
cost the blasts run. Measured with the `tnt-lab` and `tnt-meadow` discs (a
4 x 2 x 2 block of 16, only the first lit), the PGO build, headless, 60 ticks a
second, ticks counted from the first TNT going off.

Where the ticks went in the 16 chain on the flat arena (cycle counts over the
window from the first blast to the last crater meshed, 330 frames of 1.2M):

| | before | after |
|---|---|---|
| blast job, ray stage | 27.9M (1.74M a blast) | 16 to 20M |
| blast job, snapshot of the blocks around the centre | 4.3M | 5.3M (it now also finds which heights hold a block) |
| blast job, breaking (column rewrites, drops, edit log) | 15.2M, 7.0M of it `record_edit` scanning the edit log | 8.5 to 10M |
| the TNT tick (fall, fuse, the blast's hit on mobs, player, drops, smoke) | 4.8M | 5.0M |
| remesh of the craters | 25.7M | 22M (two bursts of four chunks: after the first blast, which costs nothing because the fuses are still burning, and after the last) |
| lighting (`flood_light`) | 1.5M of 249M profiled cycles | 1.4M of 178M, not changed |
| admission (the queue of eight blasts) | no wait: a primed block is admitted on the first free unit of a frame | same |

The admission queue was never the limit: the blast job is, one at a time, and a
frame spared it about 0.25M of its 1.14M. 83M of work at 0.25M a frame is 330
frames, the 7 s. Three changes, none of which alters a cell a blast breaks:

- A frame may run longer while blasts wait (`slack.rs`, `STRETCH_AT`,
  `STRETCH_VBLANKS`). A backlog of 2 (queued and running blasts, primed blocks
  whose fuse is out, and, for a run of four or more blasts, the craters waiting
  for their mesh) lets the frame take one vblank more than the scene's own
  period, a backlog of 5 two more. The backlog is the throttle: a chain the
  quiet spare time keeps up with never stretches, and a single TNT still gets
  its existing boost.
- A ray whose whole height band holds only air marks nothing and is not walked
  (`blast::band_is_air`; the snapshot records which heights hold a block). On
  open ground that is every upward ray, half of them and the longest. The
  snapshot also reads only the columns the blast's power can reach (19 x 19 for
  power 4, not 23 x 23). A host test (`air_band_rays_mark_nothing`) casts all
  1,352 rays both ways over scattered, floored and ceilinged snapshots at every
  power and asserts the same set of broken cells.
- `trace` is a function of its own (its state stays in registers: a quarter
  off the ray stage) and `record_edit` finds a position through a hash index
  (`EDIT_HASH`, 4 KB) instead of scanning up to 1,024 entries a hole.

Ticks after the lab lights the first TNT (60 a second; the first goes off at
tick 240), before and after (flat arena; spawn meadow, whose scene runs at 3
vblanks to begin with). "In view" is the last tick a chunk the player faces
waited for its new mesh.

| | chain | all blasts done | craters in view meshed | settled |
|---|---|---|---|---|
| flat | 1 | 249 to 247 | 268 to 255 | 279 to 255 |
| flat | 4 | 380 to 328 | 425 to 352 | 425 to 360 |
| flat | 16 | 679 to 421 | 694 to 450 | 705 to 450 |
| meadow | 1 | 254 to 253 | 279 to 278 | 294 to 293 |
| meadow | 4 | 479 to 370 | 536 to 403 | 551 to 403 |
| meadow | 16 | 1,015 to 439 | 1,105 to 473 | 1,105 to 473 |

(Each cell is before to after.) A chain of 16 is done 3.0 s after its first
blast on the flat arena and 3.3 s on the meadow, where it took 7.3 s and 12.9
s. Java's is done at about 1.5 s, the longest fuse of the blocks the first
blast lights (87 ticks here); what is left is the blast job, about 2M clocks a
blast against a frame that has 1.1M to give, so the tail is work, not waiting.

Frames, 16 chain on the flat arena (from the first blast on, the lab's route log): before, 35 of 505 frames longer than two vblanks,
41 extra vblanks, worst streak 10 frames, longest frame 4 vblanks. After, 54 of
478 frames, 93 extra vblanks, worst streak 42 frames (about 2.7 s at 15 to 20
fps), longest frame 5 vblanks (3 frames). The 4 chain: 20 of 337 before,
25 of 334 after; the single TNT: 9 of 293 before, 5 of 295 after. Outside the
explosions the lab's frames stay at two vblanks (6,519 of 6,552 before, 6,301
of 6,701 after; the 366 one-vblank frames after are the title and loading frames of the
lab script, which now draws a menu that is cheaper to run).

Not changed, as before: the first six frames after a quiet spell may run two
vblanks long; blasts beyond the render range keep the idle share; the crater
is not there the tick the TNT goes off.

Outside explosions (same tool chain and tapes as the release notes, the
pre-0.4.1 integration BIN `b831110` against the final 0.4.1 BIN): train tape
1,122,775 and 1,122,356 work cycles a frame (display hashes identical), Manny's
tape of 2026-10-15 1,122,832 and 1,123,470 (+0.06 percent; frames at 2, 3 and 5
vblanks 1,721, 12, 1 and 1,718, 15, 1), unseen tape 906,079 and 924,319 (+2.0
percent). The unseen tape's display hash differs: the title now looks at the
card, which moves the route by a few ticks, and that tape walks the sticks and
meets different ground. The train tape, whose route does not diverge, shows no
cost. Instruction-cache stall cycles are 4 to 6 percent higher on all three
tapes (code layout; the work totals are level).

## 2026-10-15: 20 block view distance (0.4.1)

Manny: ship 20 blocks. `DRAW_BLOCKS` in main.rs is 20 (it is the one knob: far
plane, side cut, fog ramp and the meshed ring, `world::RENDER_R`, follow it).
Above 16 the ring is 5x5 chunks and its outer chunks mesh as the existing far
LOD, `mesh_lod_tops` (two-block cells, tops and skirts, no plants); nothing new
was written. Frames of the far band on the recorded walk at poll 991 and in the
title fly-over show the extra ring as terrain and whole trees with no holes at
the join; `vista-manny-poll991-20blocks.png` (in the work directory) is one.

Real cadence on the three tapes, the frames longer than two vblanks (below 30
fps) over the frames drawn, PGO builds with the profile re-collected for each,
`psoxide-pgo measure`, polls 252..1990 (Manny) and 252..1200:

| tape | 16 blocks | 20 blocks |
|---|---|---|
| Manny's walk, 2026-10-15 | 20 of 1,734 (1.2%), work 1,128,828 a frame | 108 of 1,734 (6.2%), 1,152,911 |
| train | 2 of 947 (0.2%), 1,126,808 | 10 of 947 (1.1%), 1,127,910 |
| unseen | 0 of 947, 907,102 | 3 of 947 (0.3%), 902,787 |

(The view-distance work measured 9.9 percent below 30 fps on Manny's walk at 20
with its own builds; the share swings by several points between builds of the
same code, so read these as a range.) The two pixel-identical rejects it found
(faces wholly off screen before the seal, far plants by axis distance) are in
this branch; its PGO profile and crater literal are not, both were taken again
here.

Journeys: the 20 block title takes longer to settle (its first frames run 4 to 8
vblanks while the ring streams, then 3), so a press in the first two seconds
can fall between two polls; the journeys that press the pad first wait 120
ticks after the title shows, and the two loads in `settings-menu-quit` and
`save-repin` wait 500 ticks for the 5x5 ring to come back. The crater of
`save-repin` is still 138 edits.

## 2026-10-15: music (GitHub issue 1, item 3)

Music is scheduled like Java's (`game/src/music_plan.rs`, `music.rs`). `W:` is
`https://minecraft.wiki/w/`; the page is W:Music, section "Background music".

| Item | Code | Java value | Source | Result |
|---|---|---|---|---|
| Title screen | one piece starts immediately when the title appears, `enter_title` | "a random menu track starts playing after 1 to 30 seconds" | wiki | deliberate deviation |
| Joining a world | the menu piece stops when the world loads; `enter_world` | "Menu music stops playing" at the loading world screen | wiki | matches |
| Gap between pieces | a random 12,000 to 24,000 game ticks (10 to 20 min) after a piece finishes, `GAME_DELAY` | "randomly plays 10 to 20 minutes" after the current track | wiki (minutes); the tick figures are the same span at 20 ticks a second | matches |
| First piece in a world | 12,000 to 24,000 game ticks (10 to 20 min) after joining, the same `GAME_DELAY` as the gap between pieces | not on the wiki; the client's 100 tick starting delay is not used | deliberate deviation | changed |
| Looping | a piece plays once, then the gap | background music is not looped | wiki (jukebox music loops, background music does not) | matches |
| Pause menu | the music and the gap carry on | "When the game is paused, game music continues to play in Java Edition" | wiki | matches |
| MUSIC slider | 0 plays nothing and the gap runs on; changing it never restarts a piece; saved only by SAVE SETTINGS | Java has a music volume slider; the wiki does not describe its behaviour at 0 | slider position at 0 follows the client's sound engine as recalled, not the wiki | unverified |
| Quit | no world to quit to; the pieces stop at the title only when a world loads | "Game music stops playing when the player quits the world" | wiki | not applicable |

Deviations, deliberate:

- One shared pool. Java picks "a random general track" for the overworld and
  keeps separate lists only for some biomes (caves with dripstone or lush
  growth, the Deep Dark, oceans, the Nether, the End) and Creative mode. VoXide has
  eleven pieces, so the title screen, the overworld by day and night, caves, the
  Inferno and the Void all draw from the same eleven, with no mood tags.
- The pieces are eleven (four Mulula VGM Loops pieces and seven OpenGameArt
  tracks), not Java's fifty. With 10 to 20 minutes between them a session
  hears a piece or two an hour.
- The first piece in a world uses `GAME_DELAY` like every later gap, not the
  client's 100 game tick starting delay; the title screen starts its piece
  immediately instead of waiting 1 to 30 seconds.
- No Music Frequency option and no music toast (Java 25w20a and later).
- The pieces are made offline from loops (`tools/loop-mixer`) because the PS1
  drive decodes one XA stream at a time, so two loops cannot overlap at run time.

Level: the pieces are cooked at -16 LUFS integrated (EBU R128, turned down
only, true peak under -1.7 dBTP; `tools/loop-mixer`), and the drive mixer sits 6
dB under that at 100 percent (`MIXER_FULL` in `music_plan.rs`). A headless
capture of the SPU output on the title screen (2026-10-15) measured the music
alone at -32.5 dBFS RMS at that setting, seconds peaking at 0.11 of full scale
(0.19 at most); the sound effects in a walking capture peak at 0.1 to 0.25, and at
the cooked level the music's peaks (0.23 typical) would have been level with
them. Nobody listened to the result; the level is a measurement, not an ear.

## 2026-10-15: attack bar on a distant block

Pressing R2 at a block beyond the 4.5-block reach restarted the attack cooldown
(the swing "found nothing", which Java also does), so the 16 x 2 cooldown bar
flashed under the crosshair on every try at a far block. Manny read it as a
loading bar; `e51418e` had only stopped the flash for blocks inside reach.

Deviation, on purpose: only a swing at a mob (or a hotbar switch) restarts the
cooldown now. Java also restarts it on a swing at air, so a Java player who
swings and then hits a mob within the cooldown does less damage; here that
swing costs nothing. Holding R2 never repeated a swing in either game.
`tests/distant-mining.toml` asserts no bar after taps and a hold-and-press at
the far terrain, and that a hotbar switch does show it.

## 2026-10-17: frame time after the SDK repin (0.4.1)

Pinning the SDK (5219afbe, then b5365b18) moved Manny's walk from 15 to 131
frames longer than two vblanks at the 20 block view distance, the train walk from
1 to 10: the game sat at about 98 percent of its two-vblank budget at the 20
blocks and a fraction of a percent more work, or a different code layout, tipped
frames over. Measured in cycles the cause was never one crate. This pass cut the
work instead of re-rolling the layout.

Method: `psoxide-pgo measure` on the three tapes for the three-vblank counts
(frontend bc7c066f, tapes `voxide-2026-10-15.pxtape` c28bb7d8, `pgo/train.pxtape`
9106aa80, `pgo/unseen.pxtape` 4417f58d); for each code change a lockstep build
(`--features "emulator-telemetry lockstep"`) of both sides replayed on the three
tapes with a display hash logged for every frame, and the in-guest loop body
(stage 50) compared frame for frame. Every commit below but the last has 0
differing hashes over 1,708 / 1,398 / 1,398 frames.

| change | loop body, Manny / train / unseen (PGO off) |
|---|---|
| near-face patches and cells classified on positions before shading | -2.1% / -1.7% / -2.3% |
| face cull survivors emitted once per chunk, not per plane (the cull loop plus plane test plus packet builder are 5.4 KB hot against a 4 KB cache) | -7.7% / -6.5% / -6.7% |
| chunk statics read once per call, a dead box test dropped, whole scratchpad for the face stack | -3.1% / -3.0% / -2.9% |
| direction masks kept arithmetic in the cull loop | -0.5% / -0.6% / -0.6% |

The streaming change is a policy and was measured on the real cadence only: when
the clock refused a slice six frames running one was forced, and in a heavy scene
(face loop 850K and up) that slice was the one that pushed the frame past two
vblanks, a late frame in about six. It now waits for a frame with room for it
before the true frame limit and goes regardless after 24 starved frames. The
slices a visible hole or an edit guarantees are untouched. (48 to 38 on Manny's
tape.)

Result (three-vblank frames of the frames drawn, PGO re-collected on the train and
unseen tapes for the shipped commit; the 9bb73fc line is the installed build):

| tape | 9bb73fc | this branch |
|---|---|---|
| Manny's walk | 131 of 1,734 | 38 |
| train | 10 of 947 | 1 |
| unseen | 1 of 947 | 0 |

The 0.4.1 target was 15 and 1; Manny's walk is not there. What is left on it is
mostly the slices a hole near the player guarantees (3 slices, 100K to 400K cycles
in one frame) on top of a body that already sits near 0.95M of 1.14M. Before the streaming change the same
code gave 48 to 68 with different profiles (rebuilds of identical source move the
count by +-10), so read 38 as a range. Training the profile on Manny's own tape
did not help (68).

Tried, identical pixels, and slower or no better: plane flags that let the cull
skip tests per plane (+1.6%), the clip kernel shared out of line (+0.3%), a lean
emitter for cells inside all six clip planes with a proof that drops cells deeply
outside a later plane (clipper calls 30 to 16 a frame, but +1.4% overall), column
spans for the player's collision probe (+0.3 to 0.6%), the `+order` layout (121
against 131 before these changes), PGO variants other than `hot=500+profi` (all
within 0.3%).

Constraint worth knowing: the face pass runs on the scratchpad stack and the
deepest call chain was 1000 of 1004 bytes; any growth of the cull, the packet
builder, the near-face tessellation or the clipper stopped the link. The cull's
frame is now gone before the builder runs (800 bytes).
