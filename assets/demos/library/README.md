# Demo library (extra coverage takes)

These takes are **not** part of the shipped attract pool and are never packed
into a release disc. Each one exercises a system the shipped tour does not, so
the desync audit has evidence for the simulation rules that the attract demos
never touch: pistons and rails, a furnace/crop/fishing loop, weather and
lightning, mob breeding and combat, portals, TNT blasts, and so on.

They exist to prove the rules replay identically; if a take here desyncs, that
is a bug report about the simulation, and the take is re-recorded once the rule
is fixed (or retired, like DEMO5 was).

Rules for a library take:

- One subject per take. If it needs a special setup (a stocked chest, a
  pre-lit furnace, a tamed pack), the setup must be part of the take's snapshot,
  not performed outside the recording.
- Names must be `DEMO<n>.VXD` with `<n>` in `1..=8` — the disc pool holds eight
  names — and the set is packed alone on its own audit disc.
- Same size policy as a shipped take: 2–3 card blocks for a normal minute-long
  take; more only when deliberately filling the buffer.
- Record on the normal build, then bless the tape with the audit build.

Audit the set with:

```sh
make demo-audit \
    AUDIT_DEMOS=$PWD/assets/demos/library \
    AUDIT_TAPES=$PWD/assets/demos/library/tapes
```

Tapes live in `tapes/` beside the takes, one `DEMO<n>.tape` per file, and are
committed with them.

## Takes

DEMO1 to DEMO6 start in the Harbor Lighthouse world on open sand with what they need in
the hotbar. They are scripted pad input built with `make-demo`, not a recording.

- `DEMO1.VXD`: place a door, open it, stand in the doorway and shut it on
  yourself. The player must be slid out of the panel (4 units) and walk off.
- `DEMO2.VXD`: the same door opened while standing in its own cell. The player
  must be slid out of the leaf (12 units), not lifted, and walk out.

Without `push_out_sideways` the player stays stuck in the door in both.

- `DEMO3.VXD`: a button on a stone with a door on top, pressed twice. The door
  opens at once each time and shuts by itself a second later.
- `DEMO4.VXD`: lever, repeater, door in a line. The repeater is cycled to its
  longest delay and the lever thrown on and off: its torches and the door follow
  0.4 s later both times.
- `DEMO5.VXD`: a sticky piston with a stone in front, its lever thrown on and off
  twice. The stone goes out and comes back both times.
- `DEMO6.VXD`: a wooden pressure plate before a door. The door opens when the
  player steps on, stays open while they stand there, and shuts after they back
  off.
- `DEMO7.VXD`: the whole tutorial world, start to finish, doing what each sign
  says: jump, dig, bridge, chop, craft, smelt, eat, then every circuit and the
  cart. The circuits stream in on the way, so a chunk that loses its redstone
  leaves the player in front of a shut door.
- `DEMO8.VXD`: a dog told to sit, left 21 blocks behind on ground that unloads,
  and visited again. It must still be there.

DEMO7 and DEMO8 were played by a script in the PC port (`tools/agent-play.py` on
the `pc-agent-view` branch); DEMO7 starts in the tutorial and DEMO8 beside it.
