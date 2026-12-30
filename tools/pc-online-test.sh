#!/bin/bash
# A server and players on this computer, over real connections, playing random
# input: somebody joins later, somebody leaves. Every copy has to stay the same:
# the server compares fingerprints each second and says "out of step" if one is
# not. Uses the tapes of tools/pc-net-audit.sh.
#
# Environment: BIN (folder of voxide-pc and voxide-server, built with `split`),
# OUT, TAPES, SPEED, PORT, LAG (milliseconds each way for one player), CARD (a
# memory card whose settings that player has), ROUGH=1 (another player freezes for
# three seconds and is then killed).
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
		--assets "$ROOT/assets" --renderer ps1 --connect="127.0.0.1:${5:-$PORT}" --name="$1" --password="${4:-pw}" \
		--script "$TAPES/$2.tape" --shot "$OUT/$1.ppm" --frames "$3" >"$OUT/$1.log" 2>&1
}
# BOB's line: slow and uneven, if LAG is set.
FAR=$PORT
if [ -n "${LAG:-}" ]; then
	FAR=$((PORT + 100))
	python3 - "$FAR" "$PORT" "$LAG" <<'PY' &
import random, socket, sys, threading, time, queue
far, near, lag = (int(a) for a in sys.argv[1:])
door = socket.create_server(("127.0.0.1", far))
def pipe(a, b):
    q = queue.Queue()
    def send():
        while (m := q.get()):
            time.sleep(max(0, m[0] - time.time()))
            try: b.sendall(m[1])
            except OSError: return
        try: b.shutdown(socket.SHUT_WR)
        except OSError: pass
    threading.Thread(target=send, daemon=True).start()
    due = 0
    try:
        while (d := a.recv(65536)):
            wait = lag * random.uniform(0.7, 1.3) + (lag * 8 if random.random() < 0.004 else 0)
            due = max(due, time.time() + wait / 1000)
            q.put((due, d))
    except OSError: pass
    q.put(None)
while True:
    a, _ = door.accept()
    b = socket.create_connection(("127.0.0.1", near))
    for s in (a, b): s.setsockopt(socket.IPPROTO_TCP, socket.TCP_NODELAY, 1)
    for x, y in ((a, b), (b, a)): threading.Thread(target=pipe, args=(x, y), daemon=True).start()
PY
	RELAY=$!
fi
server
T=${TAPE:-1} # which tapes
player ANNA $T-1 5000 & A=$!
sleep 4
[ -n "${CARD:-}" ] && cp "$CARD" "$OUT/BOB.mcd" # another player's settings
player BOB $T-2 1500 pw "$FAR" & B=$!
player CARL $((T % 3 + 1))-1 2500 & C=$!
if [ -n "${ROUGH:-}" ]; then
	player DAVE 3-2 9999 & D=$!
	sleep 3
	P=$(pgrep -f -- "voxide-pc .*--name=DAVE .*$OUT/DAVE.ppm" | tail -1)
	kill -STOP "$P"; sleep 3; kill -CONT "$P"; sleep 3; kill -KILL "$P"
	wait $D 2>/dev/null
fi
wait $A $B $C
player WRONG 1-1 100 nope
kill -INT $SERVER; (sleep 10; kill -KILL $SERVER 2>/dev/null) & wait $SERVER
bad=0
check() { if eval "$2"; then echo "ok   $1"; else echo "FAIL $1"; bad=1; fi; }
[ -n "${RELAY:-}" ] && kill $RELAY
# The same world on a server started again: ANNA comes back and does nothing.
WORLD="$OUT/worlds/01 TEST/world.voxs"
cp "$WORLD" "$OUT/before.voxs"
mv "$OUT/server.log" "$OUT/first.log"
server
printf '0 0\n' >"$OUT/idle.tape"
TAPES=$OUT player ANNA idle 300
kill -INT $SERVER; wait $SERVER
mv "$OUT/server.log" "$OUT/second.log"
mv "$OUT/first.log" "$OUT/server.log"
kept=$(python3 - "$OUT/before.voxs" "$WORLD" <<'PY'
import sys
def pack(path):
    d = open(path, "rb").read()
    at = d.rindex(b"GST1")
    rec = d[at + 16 :]
    size = (len(d) - at - 16) // d[at + 4]
    for i in range(d[at + 4]):
        r = rec[i * size : (i + 1) * size]
        if r[:8] == b"ANNA    ":
            return r[48:]
a, b = pack(sys.argv[1]), pack(sys.argv[2])
print("yes" if a and any(a) and a == b else "no")
PY
)
log=$OUT/server.log
all=$((3 + ${ROUGH:-0}))
check "all $all joined" "[ $(grep -c 'JOINED' "$log") -eq $all ]"
check "all $all left" "[ $(grep -c 'LEFT' "$log") -eq $all ]"
n=$(sed -n "s/^\([0-9]*\) checks of the players' worlds, 0 out of step$/\1/p" "$log")
check "nobody was out of step in ${n:-no} checks" "[ ${n:-0} -gt 60 ]"
check "a wrong password is turned away" "grep -q 'WRONG PASSWORD' '$OUT/WRONG.log' && ! grep -q WRONG '$log'"
check "every player saw a picture" "[ -s '$OUT/ANNA.ppm' ] && [ -s '$OUT/BOB.ppm' ] && [ -s '$OUT/CARL.ppm' ]"
check "the world was saved" "[ -s '$OUT/worlds/01 TEST/world.voxs' ]"
check "ANNA has her things after the server was started again" "[ $kept = yes ] && grep -q 'ANNA JOINED' '$OUT/second.log'"
check "the server stopped when asked" "grep -q '^STOPPED' '$log'"
exit $bad
