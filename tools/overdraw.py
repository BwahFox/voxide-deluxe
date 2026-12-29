#!/usr/bin/env python3
"""overdraw.py TAG NAME POLL...: how many of one frame's textured polygons end up hidden behind later ones."""
import sys,os,subprocess
from concurrent.futures import ThreadPoolExecutor
L=os.path.join(os.environ.get('VOXIDE_BENCH',os.path.expanduser('~/.cache/voxide-bench')),''); FE=os.path.expanduser('~/.build/psoxide-emu/target/release/frontend')
t,n=sys.argv[1:3]; d=f'{L}bn/{t}/{n}'
def s16(v): return v-65536 if v&32768 else v
def pt(w): return ((w&0x7ff)-2048 if w&0x400 else w&0x7ff, ((w>>16)&0x7ff)-2048 if w>>16&0x400 else w>>16&0x7ff)
def one(p):
    f=f'{d}/dd{p}.csv'
    subprocess.run([FE,'launch','--config-dir',f'{d}/cfgd{p}','--no-memcard','--path',d+'/voxide.cue','--stop-at-poll',p,'--dump-draws',f,'--dump-hw',f+'.ppm','--steps','1500000000'],stdout=subprocess.DEVNULL,stderr=subprocess.DEVNULL)
    D=[l.rstrip().split(',') for l in open(f)]; os.remove(f); E=[i for i,x in enumerate(D) if x[1]=='1F']; F=[D[a:b] for a,b in zip(E,E[1:]) if b-a>100][-1]
    ids=[[-1]*320 for _ in range(240)]; P=[]
    for x in F:
        op=int(x[1],16); w=[int(v,16) for v in x[2:]]
        if op&0xE0!=0x20: continue
        g,q,tx=op>>4&1,op>>3&1,op>>2&1; st=1+tx+g; k=3+q
        v=[pt(w[1+i*st]) for i in range(k)]; me=len(P); area=abs(sum((v[a][0]*v[b][1]-v[b][0]*v[a][1]) for a,b in zip([0,1,3,2][:4] if q else [0,1,2],[1,3,2,0] if q else [1,2,0])))/2
        P.append([op,0,area,0])
        for a,b,c in ([(0,1,2),(1,3,2)] if q else [(0,1,2)]):
            A,B,C=v[a],v[b],v[c]
            for y in range(max(0,min(A[1],B[1],C[1])),min(240,max(A[1],B[1],C[1]))):
                X=[]
                for (x0,y0),(x1,y1) in ((A,B),(B,C),(C,A)):
                    if (y0<=y)!=(y1<=y): X.append(x0+(y-y0)*(x1-x0)/(y1-y0))
                if len(X)==2:
                    lo,hi=max(0,int(min(X)+.999)),min(320,int(max(X)+.999)); P[me][3]+=max(0,hi-lo)
                    if op&2: P[me][1]+=1
                    else: ids[y][lo:hi]=[me]*max(0,hi-lo)
    for r in ids:
        for i in r:
            if i>=0: P[i][1]+=1
    # What-if: tiles fully covered by the inner rectangle of one of the nearest K opaque quads hide farther polygons.
    Q=[]
    for x in F:
        op=int(x[1],16)
        if op&0xE4!=0x24: continue
        w=[int(v,16) for v in x[2:]]; st=2+(op>>4&1); Q.append((op,[pt(w[1+i*st]) for i in range(3+(op>>3&1))]))
    sim=[]
    for K in (25,50,100):
        cov=set(); hid=0; N=len(Q)
        for j in range(N-1,-1,-1):
            op,v=Q[j]; xs=[a for a,_ in v]; ys=[b for _,b in v]; x0,x1,y0,y1=max(0,min(xs)),min(320,max(xs)),max(0,min(ys)),min(240,max(ys))
            if N-j>K and x1>x0 and y1>y0 and all((a,b) in cov for a in range(x0//10,(x1-1)//10+1) for b in range(y0//8,(y1-1)//8+1)): hid+=1
            if N-j<=K and len(v)==4 and not op&2:
                for (l,r) in (((0,2),(1,3)),((1,3),(0,2)),((0,1),(2,3)),((2,3),(0,1))):
                    t,bm=[(a,b) for a,b in ((((0,1),(2,3))),((2,3),(0,1)),((0,2),(1,3)),((1,3),(0,2))) if len({a[0],a[1]}&{l[0],l[1]})==1][0:2],0
                    for tp,bt in t:
                        X0,X1,Y0,Y1=max(xs[l[0]],xs[l[1]]),min(xs[r[0]],xs[r[1]]),max(ys[tp[0]],ys[tp[1]]),min(ys[bt[0]],ys[bt[1]])
                        if X1>X0 and Y1>Y0:
                            for a in range(max(0,-(-X0//10)),min(32,X1//10)):
                                for b in range(max(0,-(-Y0//8)),min(30,Y1//8)): cov.add((a,b))
        sim.append(f'{K}:{hid} ({len(cov)*100//960}% tiles)')
    W=[x for x in P if x[0]&4]; H=[x for x in W if x[1]==0]
    return f"{n} poll {p}: textured {len(W)}, hidden {len(H)} ({100*len(H)/max(1,len(W)):.0f}%), of them never on screen {sum(x[3]==0 for x in H)}; pixels drawn {sum(x[3] for x in P)/76800:.1f}x; tile test {' '.join(sim)}"
with ThreadPoolExecutor(6) as ex:
    for r in ex.map(one,sys.argv[3:]): print(r)
