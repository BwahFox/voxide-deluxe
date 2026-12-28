# Demo state tapes

One file per demo take: `<DEMO name>.tape`, produced by `make demo-bless` and
checked by `make demo-audit`. Each line is a state fingerprint from the
audit-only guest build (`game/src/demo_audit.rs`, cargo feature `demo-audit`,
never shipped):

```
BEGIN DEMO4.VXD frames=17103 ticks=17131
DEMO4.VXD 60 <player> <world> <entities>
DEMO4.VXD 120 <player> <world> <entities>
...
END DEMO4.VXD 17131 <player> <world> <entities>
```

One line per simulated second (60 sim ticks), the three hashes covering
player + inventory, world + queues + fixtures + nearby edits, and
mobs/arrows/drops/particles. `BEGIN`/`END` carry the take's frame and sim-tick
totals so a decoding regression is reported separately from a simulation
divergence.

The tapes cost the game nothing — they are host-side text, never packed. They
are small enough to read in a diff, which is the point: when a later build
diverges, the first differing line names the sim second and the group that
moved.

Blessing means replaying the take on a build whose behaviour is the reference
(the one that shipped it, or the one under test when the take is new):

```sh
make demo-bless FRONTEND=/path/to/frontend
```

An audit run stops with `AUDIT STOPPED <name>` if the game abandons a take
before its last frame; that take is re-recorded (or the audit disc given what
the take needs — a recorded music command needs the soundtrack packed).

Do not re-bless to silence a failure that was not understood. If a rule change
was deliberate, re-bless and say so in the commit; otherwise the take is retired
and re-recorded (DEMO5, 1.3) — a known divergence must not ship.
