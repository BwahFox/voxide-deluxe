#!/bin/bash
# A server and players on this computer, over real connections, playing random
# input: somebody joins later, somebody leaves. Every copy has to stay the same:
# the server compares fingerprints each second and says "out of step" if one is
# not. Uses the tapes of tools/pc-net-audit.sh.
#
# Environment: BIN (folder of voxide-pc and voxide-server, built with `split`),
# OUT, TAPES, SPEED, PORT, LAG (milliseconds each way, through a relay).
set -u
ROOT=$(cd "$(dirname "$0")/.." && pwd)
BIN=${BIN:-$ROOT/pc/target/split/release}
OUT=${OUT:-$ROOT/build/pc-online-test}
TAPES=${TAPES:-$ROOT/build/pc-net-audit}
SPEED=${SPEED:-4}
PORT=${PORT:-24710}
rm -rf "$OUT" && mkdir -p "$OUT"
server() {
	"$BIN/voxide-server" --world TEST --worlds "$OUT/worlds" --seed 7 --port "$PORT" --password pw \
		--assets "$ROOT/assets" --speed "$SPEED" >>"$OUT/server.log" 2>&1 &
	SERVER=$!
	for _ in $(seq 100); do grep -q 'world ready' "$OUT/server.log" && break; sleep 0.1; done
}
player() { # name tape frames
	VOXIDE_CONFIG=/dev/null timeout -s KILL 100 "$BIN/voxide-pc" --headless --skip-intro --card "$OUT/$1.mcd" \
		--assets "$ROOT/assets" --renderer ps1 --connect="127.0.0.1:$PORT" --name="$1" --password="${4:-pw}" \
		--script "$TAPES/$2.tape" --shot "$OUT/$1.ppm" --frames "$3" >"$OUT/$1.log" 2>&1
}
server
T=${TAPE:-1} # which tapes
player ANNA $T-1 5000 & A=$!
sleep 4
player BOB $T-2 1500 & B=$!
player CARL $((T % 3 + 1))-1 2500 & C=$!
wait $A $B $C
player WRONG 1-1 100 nope
kill -INT $SERVER; (sleep 10; kill -KILL $SERVER 2>/dev/null) & wait $SERVER
bad=0
check() { if eval "$2"; then echo "ok   $1"; else echo "FAIL $1"; bad=1; fi; }
log=$OUT/server.log
check "all three joined" "[ $(grep -c 'JOINED' "$log") -eq 3 ]"
check "all three left" "[ $(grep -c 'LEFT' "$log") -eq 3 ]"
n=$(sed -n "s/^\([0-9]*\) checks of the players' worlds, 0 out of step$/\1/p" "$log")
check "nobody was out of step in ${n:-no} checks" "[ ${n:-0} -gt 60 ]"
check "a wrong password is turned away" "grep -q 'WRONG PASSWORD' '$OUT/WRONG.log' && ! grep -q WRONG '$log'"
check "every player saw a picture" "[ -s '$OUT/ANNA.ppm' ] && [ -s '$OUT/BOB.ppm' ] && [ -s '$OUT/CARL.ppm' ]"
check "the world was saved" "[ -s '$OUT/worlds/01 TEST/world.voxs' ]"
check "the server stopped when asked" "grep -q '^STOPPED' '$log'"
exit $bad
