#!/bin/bash
# Do two copies of a two-player game stay the same, given the same input? Online
# play (docs/PC-ONLINE.md) rests on it. Plays random input for both players in
# copies with different windows and renderers, one tick a frame, and compares the
# fingerprints of every second. `make pc-net-audit` builds the program and calls
# this.
#
# Environment: EXE, OUT (scratch folder), SEEDS, FRAMES, CARD (a memory card
# image whose first world is used; without one a new world is made), SEATS (2 to
# 8 players).
set -u
ROOT=$(cd "$(dirname "$0")/.." && pwd)
EXE=${EXE:-$ROOT/pc/target/net/release/voxide-pc}
OUT=${OUT:-$ROOT/build/pc-net-audit}
SEEDS=${SEEDS:-1 2 3}
FRAMES=${FRAMES:-5000}
SEATS=${SEATS:-2}
mkdir -p "$OUT"
run() { # name seed-of-player-2 seed arguments
	local n=$1 two=$2 s=$3
	shift 3
	rm -f "$OUT/$n.mcd"
	[ -n "${CARD:-}" ] && cp "$CARD" "$OUT/$n.mcd"
	VOXIDE_CONFIG=/dev/null timeout -s KILL 120 "$EXE" --headless --fixed-ticks --skip-intro \
		$([ -n "${CARD:-}" ] || echo --new-world) --card "$OUT/$n.mcd" --assets "$ROOT/assets" \
		--script "$OUT/$s-1.tape" --script2 "$OUT/$two-2.tape" \
		--seats="$SEATS" $(for w in $(seq 3 "$SEATS"); do echo "--script-more=$OUT/$s-$w.tape"; done) \
		--shot "$OUT/$n.ppm" --frames "$FRAMES" "$@" >"$OUT/$n.log" 2>&1
	grep -a -o 'NET .*' "$OUT/$n.log" >"$OUT/$n.txt"
}
python3 - "$OUT" "$FRAMES" $SEEDS other <<'PY'
import random, sys
out, frames = sys.argv[1], int(sys.argv[2])
B = [0x4000, 0x8000, 0x2000, 0x1000, 0x400, 0x800, 0x100, 0x200, 0x10, 0x20, 0x40, 0x80, 2, 0]
for seed in sys.argv[3:]:
    for who in "12345678":
        r = random.Random(seed + who)
        lines, t = ["0 0"], 400
        while t < frames:
            b = r.choice(B) | (r.choice(B) if r.random() < 0.3 else 0)
            s = [r.choice([128, 128, 0, 255, 60, 200]) for _ in range(4)]
            if r.random() < 0.5:
                s[1] = 0
            lines.append(f"{t} {b:#x} {s[0]} {s[1]} {s[2]} {s[3]}")
            t += r.choice([4, 8, 15, 30, 60])
        open(f"{out}/{seed}-{who}.tape", "w").write("\n".join(lines) + "\n")
PY
for s in $SEEDS; do
	run "$s-a" "$s" "$s" --renderer ps1 &
	run "$s-b" "$s" "$s" --renderer ps1 --window 1280x720 &
	run "$s-c" "$s" "$s" --renderer pc &
	run "$s-x" other "$s" --renderer ps1 & # another player 2: has to differ
	# One view on the whole screen, as a player online has; none, as a server.
	run "$s-v0" "$s" "$s" --renderer ps1 --view=0 &
	run "$s-v1" "$s" "$s" --renderer pc --window 1280x720 --view=1 &
	run "$s-vn" "$s" "$s" --renderer ps1 --view=-1 &
	wait
done
bad=0
for s in $SEEDS; do
	n=$(wc -l <"$OUT/$s-a.txt")
	for pair in "a b" "a c" "vn v0" "vn v1"; do
		read -r a c <<<"$pair"
		if [ "$n" -gt 20 ] && [ "$(wc -l <"$OUT/$s-$a.txt")" -gt 20 ] && cmp -s "$OUT/$s-$a.txt" "$OUT/$s-$c.txt"; then
			echo "ok   $s: copy $c the same as $a for $n lines"
		else
			echo "FAIL $s: copy $c, $n lines, first difference from $a:"
			diff "$OUT/$s-$a.txt" "$OUT/$s-$c.txt" | head -4
			bad=1
		fi
	done
	if cmp -s "$OUT/$s-a.txt" "$OUT/$s-x.txt"; then
		echo "FAIL $s: another player 2 made no difference, so this proves nothing"
		bad=1
	fi
done
exit $bad
