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

Both start in the Harbor Lighthouse world on open sand with doors in hotbar
slot 1. They are scripted pad input built with `make-demo`, not a recording.

- `DEMO1.VXD`: place a door, open it, stand in the doorway and shut it on
  yourself. The player must be slid out of the panel (4 units) and walk off.
- `DEMO2.VXD`: the same door opened while standing in its own cell. The player
  must be slid out of the leaf (12 units), not lifted, and walk out.

Without `push_out_sideways` the player stays stuck in the door in both.
