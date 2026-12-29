#!/bin/bash
# Replay every take of a folder against its tape, each on its own disc and
# several at once: a take starts from its own snapshot, so the order does not
# matter and the whole set takes as long as the longest one. `make demo-audit`
# builds the audit exe and calls this.
#
# Environment: ROOT, EXE, OUT (scratch folder), DEMOS (DEMO*.VXD), TAPES,
# FRONTEND, STEPS, TIMEOUT, JOBS (0: one per core).
set -u
AUDIT="$ROOT/tools/voxide-tools/target/release/demo-audit"
JOBS=${JOBS:-0}
[ "$JOBS" -gt 0 ] || JOBS=$(nproc)
export ROOT EXE OUT TAPES FRONTEND STEPS TIMEOUT AUDIT
one() {
	n=$(basename "$1" .VXD)
	d="$OUT/$n"
	rm -rf "$d"
	mkdir -p "$d/demos" "$d/tapes"
	cp "$1" "$d/demos/"
	if ! cp "$TAPES/$n.tape" "$d/tapes/"; then
		echo "FAIL $n: no tape"
		return 1
	fi
	if ! make --no-print-directory -C "$ROOT" pack PACK_FLAGS=--diag PACK_DEMOS_DIR="$d/demos" \
		PACK_EXE="$EXE" PACK_OUT="$d/voxide.bin" >"$d/pack.log" 2>&1; then
		tail -n 5 "$d/pack.log"
		echo "FAIL $n: could not pack its disc"
		return 1
	fi
	if "$AUDIT" --disc "$d/voxide.bin" --tapes "$d/tapes" --frontend "$FRONTEND" \
		--steps "$STEPS" --timeout-secs "$TIMEOUT" >"$d/audit.log" 2>&1; then
		echo "ok   $n: $(tail -n 1 "$d/audit.log")"
		rm -f "$d/voxide.bin"
	else
		cat "$d/audit.log"
		echo "FAIL $n"
		return 1
	fi
}
export -f one
shopt -s nullglob
takes=("$DEMOS"/DEMO*.VXD)
if [ ${#takes[@]} -eq 0 ]; then
	echo "demo-audit: no takes in $DEMOS"
	exit 1
fi
if printf '%s\0' "${takes[@]}" | xargs -0 -P "$JOBS" -I{} bash -c 'one "$1"' _ {}; then
	echo "demo-audit: all ${#takes[@]} takes replay exactly"
else
	echo "demo-audit: at least one take failed"
	exit 1
fi
