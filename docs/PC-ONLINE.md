# Online play for the PC port (built; what is left is under Steps)

Wanted: servers that anyone can host, as in Minecraft, beside splitscreen. PC only.

## What there is to build on

- The game is one binary's statics, and a frame is one pass of the loop per player
  (`game/src/duo.rs`). What belongs to a player is already listed (`seat_swap!`, 18 mentions of
  `seat_statics`), kept in the save by name (`guests.rs`) and drawn as a model (`avatar.rs`).
- A demo is a world snapshot and the buttons of every tick, and it replays exactly: on 2026-12-29 the
  PC matched the PlayStation's tapes for all 16 takes that `make pc-demo-audit` runs.

## Proposal: the server is the clock

The server and every client run the same simulation. A client sends its buttons, and its look angles
from the mouse; the server puts everyone's into numbered ticks and sends those to all. Nobody advances
without a tick from the server.

- **Joining** sends the world as a save plus what a save leaves out (creatures' exact state, the random
  number, timers), then ticks from there.
- **Little traffic**: some bytes a player a tick, whatever is built or blown up.
- **A slow or lost client does not stop the others**: the server repeats that player's last input for a
  moment, then lets go of the buttons. The client catches up without drawing, or joins again.
- **Going out of step is noticed**: clients send the fingerprints of `demo_audit.rs` every second, and the
  server sends a new snapshot to one that differs.
- **The cost** is delay: a step or a block answers after a trip to the server and back. Turning the head
  is drawn at once. Drawing one's own steps ahead of the server can come later.
- Every client holds the whole world, so a changed client could look through walls. It cannot give itself
  items: the others would not agree.

The other way, a server that alone runs the world and sends clients what changed, hides the delay better
and is safer with strangers. It needs a message for every kind of change in the game and a client that
does not simulate, which this code has no part of yet.

## Steps

1. **Fixed ticks for two players: done** (2026-12-29). `--fixed-ticks` advances the game one tick a frame.
   `make pc-net-audit` plays random input for both players in copies with another window shape and another
   renderer, and compares a fingerprint of each player, the world and the creatures every second: all the
   same. It runs the copies on one computer with one program; two different computers are not tested. A
   frame has to be one tick on every copy: one that is behind runs more frames without drawing them, not
   longer ones (longer ones are not tested).
2. **More than two seats: done** (2026-12-29), up to 8 (`duo::MAX`) in the PC's two-player program; the console
   keeps two. A frame is a pass a seat; who is not in play is kept at a place of his own (`duo::change_to`).
   Two players give the fingerprints they gave before. `SEATS=8 make pc-net-audit` plays eight in matching
   copies: all the same. `--seats=N` and a `--script-more=TAPE` for each seat from the third are for such
   tests: the screen is then in quarters, and from the fifth seat views are drawn over the first ones. The
   PLAYERS screen still chooses two.
3. **`voxide-server`: done** (2026-12-29): `pc/host/voxide-host/src/net.rs` (the wire, both ends), `online.rs`
   beside it (input, clock, the small menu), `game/src/online.rs`. How to host: `PC-SERVER.md`.
4. **The client: done.** SERVERS on the title. Only one's own seat is drawn, on the whole screen; a copy that
   is behind plays ticks without drawing until it has caught up.
5. **Joining, leaving, going out of step: done**, and all the same thing: everyone starts again from one save
   the server makes. It costs a short loading screen for all; joining without one can come later.
   `tools/pc-online-test.sh` plays random input over real connections: `LAG=30` gives one player a slow,
   uneven line, `ROUGH=1` freezes another for three seconds and then kills it.
6. **Chat, kicking, a guide for hosts: done.**

Still to do: two different computers, and a line over the internet, have not been tried. Footsteps and
digging of other players are not heard. The jukebox does nothing online. Settings cannot be changed while playing.

## Decided

- The host sets how many players a server takes. 8 unless changed.
- A server asks for a password unless its host turns that off. It never starts open by accident: with no password set and none refused, it makes one and shows it to the host.
- The PC may outgrow the console's limits; bringing a world back inside them is in `PC-SAVES.md`.
- Each player's view distance is their own picture only. Which chunks are loaded decides what grows and spawns, so an online game has to load the same ones on every copy (`far.rs`).
