#!/usr/bin/env python3
"""Play the PC port from a script, by reading the world instead of pictures,
and keep the play as a demo the PlayStation plays too.

    from importlib.machinery import SourceFileLoader
    play = SourceFileLoader('play', 'tools/agent-play.py').load_module()
    with play.Game('assets/worlds/TUTORIAL.VXS') as g:
        print(g.map())                  # the blocks at the player's feet
        print(g.look()['target'])       # what the crosshair is on
        g.look_at(4, 2, 9); g.walk_to(4.5, 20.5); g.tap(play.L2)
        g.save_take('walk.VXD')         # needs `make -C tools/voxide-tools`

Run as a program with a save, it prints what is around the player and stops.
The protocol is in docs/PC-PARITY.md, "Structured agent I/O".
"""
import json
import math
import os
import socket
import struct
import subprocess
import sys
import tempfile
import time

ROOT = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
EXE = os.environ.get('VOXIDE_PC', ROOT + '/pc/target/release/voxide-pc')
MAKE_DEMO = ROOT + '/tools/voxide-tools/target/release/make-demo'
SELECT, L3, R3, START = 0x1, 0x2, 0x4, 0x8
UP, RIGHT, DOWN, LEFT = 0x10, 0x20, 0x40, 0x80
L2, R2, L1, R1 = 0x100, 0x200, 0x400, 0x800
TRIANGLE, CIRCLE, CROSS, SQUARE = 0x1000, 0x2000, 0x4000, 0x8000
C = 128  # a stick at rest
TURN = 4096  # angle units in a circle


class Game:
    """A running game: a world save to play, or a demo (.VXD) to watch."""

    def __init__(self, save, exe=EXE):
        self.dir = tempfile.TemporaryDirectory(prefix='voxide-agent-')
        self.save = os.path.abspath(save)
        self.pads = []
        env = dict(os.environ)
        card = self.dir.name + '/card.mcd'
        subprocess.run([exe, 'card', 'new', card], check=True, stdout=subprocess.DEVNULL)
        if save.upper().endswith('.VXD'):
            assets = self.dir.name + '/assets'
            os.makedirs(assets + '/demos')
            for name in os.listdir(ROOT + '/assets'):
                if name != 'demos':
                    os.symlink(f'{ROOT}/assets/{name}', f'{assets}/{name}')
            os.symlink(self.save, assets + '/demos/DEMO1.VXD')
            env['VOXIDE_ASSETS'] = assets
            start = ['--demo', '1']
        else:
            subprocess.run([exe, 'save', 'import-card', card, '1', self.save], check=True,
                           stdout=subprocess.DEVNULL)
            start = ['--load-slot', '1']
        with socket.socket() as s:
            s.bind(('127.0.0.1', 0))
            port = s.getsockname()[1]
        self.log = open(self.dir.name + '/log', 'w+')
        self.proc = subprocess.Popen(
            [exe, '--headless', '--skip-intro', '--card', card, *start,
             '--agent-listen', f'127.0.0.1:{port}'],
            stdout=self.log, stderr=self.log, cwd=ROOT, env=env)
        for _ in range(400):
            try:
                self.sock = socket.create_connection(('127.0.0.1', port), timeout=30)
                break
            except OSError:
                if self.proc.poll() is not None:
                    raise RuntimeError(open(self.log.name).read()) from None
                time.sleep(0.02)
        self.file = self.sock.makefile('r')
        self.state = json.loads(self.file.readline())

    def __enter__(self):
        return self

    def __exit__(self, *_):
        self.sock.close()
        self.proc.kill()  # the card is a scratch copy: nothing to save
        self.proc.wait()
        self.log.close()
        self.dir.cleanup()

    def ask(self, **msg):
        self.sock.sendall((json.dumps(msg) + '\n').encode())
        return json.loads(self.file.readline())

    # ---- Playing. One step is one frame, a sixtieth of a second.

    def step(self, frames=1, buttons=0, rx=C, ry=C, lx=C, ly=C):
        """Hold this pad for some frames. Returns the state after them."""
        self.pads += [struct.pack('<H4B', buttons, rx, ry, lx, ly)] * frames
        self.state = self.ask(op='step', frames=frames, buttons=buttons, rx=rx, ry=ry, lx=lx, ly=ly)
        return self.state

    def tap(self, buttons, after=6):
        self.step(3, buttons)
        return self.step(after)

    def angles_to(self, x, y, z):
        """Yaw and pitch from the eye to a point, in blocks."""
        p = self.state['player']
        dx, dy, dz = x - p['x'] / 64, y - (p['y'] + 104) / 64, z - p['z'] / 64
        yaw = math.atan2(dx, dz) / math.tau * TURN
        return yaw, math.atan2(dy, math.hypot(dx, dz)) / math.tau * TURN

    def aim(self, yaw, pitch, walk=C, tolerance=8, limit=240):
        """Turn until the camera is within `tolerance` units of both angles."""
        for _ in range(limit):
            p = self.state['player']
            ey = (yaw - p['yaw'] + TURN / 2) % TURN - TURN / 2
            ep = pitch - ((p['pitch'] + TURN // 2) % TURN - TURN // 2)
            if abs(ey) <= tolerance and abs(ep) <= tolerance:
                return True
            self.step(1, rx=self.stick(ey), ry=self.stick(-ep), ly=walk)
        return False

    @staticmethod
    def stick(err):
        if abs(err) <= 5:
            return C
        push = min(127, 45 + abs(err) * 2.2)
        return int(C + math.copysign(push, err))

    def look_at(self, x, y, z, up=0.5, along=(0.5, 0.5)):
        """Aim at a block, `up` of the way from its foot (a sign's board is at
        0.75, a plate at 0) and `along` it on x and z (a button on the wall at
        +Z is at 0.95). True if the crosshair is then on it."""
        self.aim(*self.angles_to(x + along[0], y + up, z + along[1]))
        t = self.look()['target']
        return bool(t) and t.get('at') == [x, y, z]

    def walk_to(self, x, z, near=0.3, limit=900):
        """Walk to a point in blocks, straight, turning to face it. False if
        something is in the way for half a second."""
        was, stuck = None, 0
        for _ in range(limit):
            p = self.state['player']
            dx, dz = x - p['x'] / 64, z - p['z'] / 64
            if math.hypot(dx, dz) < near:
                self.step(4)
                return True
            here = (p['x'], p['z'], p['yaw'])
            was, stuck = here, stuck + 1 if here == was else 0
            if stuck > 30:
                return False
            yaw = math.atan2(dx, dz) / math.tau * TURN
            err = (yaw - p['yaw'] + TURN / 2) % TURN - TURN / 2
            a = err / TURN * math.tau  # the stick points there before the eyes do
            self.step(1, rx=self.stick(err), lx=int(C + 127 * math.sin(a)),
                      ly=int(C - 127 * math.cos(a)))
        return False

    # ---- Seeing.

    def look(self):
        """Target, entities and blocks. `block(x, y, z)` reads the last look."""
        self.view = self.ask(op='look')
        return self.view

    def block(self, x, y, z):
        v, (w, h, d) = self.view, self.view['size']
        i, j, k = (a - b for a, b in zip((x, y, z), v['origin']))
        if not (0 <= i < w and 0 <= j < h and 0 <= k < d):
            return None
        return v['names'][str(v['cells'][(j * d + k) * w + i])]

    def map(self, *dys):
        """Text maps of layers relative to the feet (default: floor, feet, head).
        +Z is up and +X is right; @ is the player."""
        v = self.look()
        p = self.state['player']
        w, _, d = v['size']
        ox, _, oz = v['origin']
        legend, out = {'AIR': '.'}, []
        letters = iter('abcdefghijklmnopqrstuvwxyzABCDEFGHIJKLMNOPQRSTUVWXYZ0123456789#%&*+=')
        for dy in dys or (-1, 0, 1):
            y = p['by'] + dy
            out.append(f'y={y}, x={ox}..{ox + w - 1}')
            for z in range(oz + d - 1, oz - 1, -1):
                row = ''
                for x in range(ox, ox + w):
                    name = self.block(x, y, z) or '?'
                    if name not in legend:
                        legend[name] = next(letters, '?')
                    me = dy >= 0 and (x, z) == (p['bx'], p['bz'])
                    row += '@' if me else legend[name]
                out.append(f'{z:5} {row}')
        out += [f'  {c} {n}' for n, c in legend.items()]
        out += ['  {class} {name} x{count} at '.format(**e)
                + ' '.join(f'{e[a] / 64:.1f}' for a in 'xyz') for e in v['entities']]
        return '\n'.join(out)

    # ---- Keeping it.

    def save_take(self, out, layout=3):
        """Write everything played so far as a demo (from the save, not from a
        point in the middle)."""
        tape = self.dir.name + '/take.pxtape'
        with open(tape, 'wb') as f:
            f.write(b'PXITAPE1' + struct.pack('<I', len(self.pads)) + b''.join(self.pads))
        subprocess.run([MAKE_DEMO, '--snapshot', self.save, '--tape', tape, '--out', out,
                        '--layout', str(layout)], check=True, stdout=subprocess.DEVNULL)


if __name__ == '__main__':
    if len(sys.argv) != 2:
        sys.exit(__doc__)
    with Game(sys.argv[1]) as game:
        print(game.map())
        print('target:', game.look()['target'])
