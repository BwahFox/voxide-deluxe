#!/usr/bin/env python3
"""imgcmp.py TAG_A TAG_B NAME...: the same demo frames from two bench builds, pixel by pixel."""
import sys,os,subprocess
from concurrent.futures import ThreadPoolExecutor
L=os.path.join(os.environ.get('VOXIDE_BENCH',os.path.expanduser('~/.cache/voxide-bench')),''); FE=os.path.expanduser('~/.build/psoxide-emu/target/release/frontend')
A,B=sys.argv[1:3]; P=[int(x) for x in os.environ.get('POLLS','120,240,360,480,600,720,840,960').split(',')]
def shot(j):
    t,n,p=j; d=f'{L}bn/{t}/{n}'; o=f'{d}/f{p}.ppm'
    subprocess.run([FE,'launch','--config-dir',f'{d}/cfg{p}','--no-memcard','--path',d+'/voxide.cue','--stop-at-poll',str(p),'--dump-hw',o,'--steps','1500000000'],stdout=subprocess.DEVNULL,stderr=subprocess.DEVNULL); return o
def read(o):
    b=open(o,'rb').read(); i=0; f=[]
    while len(f)<4:
        j=i
        while b[j:j+1] not in(b' ',b'\n'): j+=1
        f.append(b[i:j]); i=j+1
    return int(f[1]),int(f[2]),b[i:]
J=[(t,n,p) for n in sys.argv[3:] for p in P for t in (A,B)]
with ThreadPoolExecutor(12) as ex: R=dict(zip(J,ex.map(shot,J)))
for n in sys.argv[3:]:
    o=[]
    for p in P:
        try:
            w,h,a=read(R[A,n,p]); _,_,b=read(R[B,n,p]); ds=[i//3 for i in range(0,len(a),3) if a[i:i+3]!=b[i:i+3]]
            o.append(f'{p}:{100*len(ds)/(w*h):.2f}%'+(f'(x{min(i%w for i in ds)}-{max(i%w for i in ds)} y{ds[0]//w}-{ds[-1]//w})' if ds else ''))
        except Exception as e: o.append(f'{p}:{e!r}'[:60])
    print(n,' '.join(o))
