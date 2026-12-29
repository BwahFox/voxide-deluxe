#!/bin/bash
# Replay demos in the PC port and hold every second against the PS1's own tape
# (assets/demos/tapes, assets/demos/library/tapes). `make pc-demo-audit` builds
# the program and calls this. All takes run at once; nothing is ever blessed
# here, because the tapes are the PS1's.
#
#   EXE=voxide-native tools/pc-demo-audit.sh [DEMO.VXD [TAPE]]
#
# With a take and no tape its lines are printed, for `make-demo` work.
# Environment: EXE, OUT (scratch folder), SPEED (times real time),
# TIMEOUT (seconds a take).
set -u
ROOT=$(cd "$(dirname "$0")/.." && pwd)
EXE=${EXE:-$ROOT/pc/target/audit/release/voxide-native}
OUT=${OUT:-$ROOT/build/pc-demo-audit}
export ROOT EXE OUT SPEED=${SPEED:-50} TIMEOUT=${TIMEOUT:-120}
one() {
	take=$1 tape=$2 tag=$3
	d="$OUT/$tag"
	rm -rf "$d"
	mkdir -p "$d/assets/demos"
	: >"$d/log"
	for f in "$ROOT"/assets/*; do
		[ "$(basename "$f")" = demos ] || ln -s "$f" "$d/assets/"
	done
	n=$(basename "$take" .VXD)
	cp "$take" "$d/assets/demos/DEMO1.VXD"
	# The audit halts on its last frame, so stop the program when it says DONE.
	VOXIDE_ASSETS="$d/assets" timeout -s KILL "$TIMEOUT" "$EXE" --headless --skip-intro \
		--card "$d/card.mcd" --speed "$SPEED" >"$d/log" 2>&1 &
	pid=$!
	while kill -0 $pid 2>/dev/null && ! grep -qE 'AUDIT (DONE|NONE|STOPPED|LOAD)' "$d/log"; do
		sleep 0.2
	done
	pkill -KILL -P $pid 2>/dev/null
	wait $pid 2>/dev/null
	grep -aoE 'AUDIT (BEGIN |END )?DEMO1.*' "$d/log" | sed 's/^AUDIT //' >"$d/lines"
	if ! grep -q 'AUDIT DONE' "$d/log"; then
		echo "FAIL $tag: did not finish ($(wc -l <"$d/lines") lines)"
		return 1
	fi
	if [ "$tape" = - ]; then
		cat "$d/lines"
		return 0
	fi
	# The take plays as DEMO1 whatever its number.
	sed "s/$n\.VXD/DEMO1.VXD/" "$tape" | grep -v '^ *$' >"$d/tape"
	if cmp -s "$d/tape" "$d/lines"; then
		echo "ok   $tag: $(wc -l <"$d/lines") lines"
	else
		echo "FAIL $tag: first difference (PS1 tape, then PC)"
		diff "$d/tape" "$d/lines" | grep '^[<>]' | sort -s -k1,1 | awk '!s[$1]++'
		return 1
	fi
}
export -f one
if [ $# -gt 0 ]; then
	one "$1" "${2:--}" "$(basename "$1" .VXD)"
	exit
fi
for t in "$ROOT"/assets/demos/DEMO*.VXD "$ROOT"/assets/demos/library/DEMO*.VXD; do
	d=$(dirname "$t") n=$(basename "$t" .VXD)
	printf '%s\0%s\0%s\0' "$t" "$d/tapes/$n.tape" "$(basename "$d")-$n"
done | xargs -0 -n 3 -P "$(nproc)" bash -c 'one "$@"' _
