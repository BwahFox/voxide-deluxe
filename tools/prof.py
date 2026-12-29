#!/usr/bin/env python3
"""prof.py ELF TAG NAME: where the cycles of one bench take go, by function (uses the disc files bench.py left)."""
import sys,os,subprocess,csv,bisect,time,collections
L=os.path.join(os.environ.get('VOXIDE_BENCH',os.path.expanduser('~/.cache/voxide-bench')),''); FE=os.path.expanduser('~/.build/psoxide-emu/target/release/frontend')
elf,tag,n=sys.argv[1:4]; TOP=int(sys.argv[4]) if len(sys.argv)>4 else 22; d=f'{L}bn/{tag}/{n}'
START='1100'
logs=[('--pc-line-log','pc'),('--ram-load-stall-line-log','ram'),('--icache-stall-line-log','ic')]
a=[FE,'launch','--config-dir',d+'/cfg','--no-memcard','--path',d+'/voxide.cue','--guest-debug-log','--pc-log-words','--steps',os.environ.get('STEPS','700000000'),'--cpu-cycle-profile-log',d+'/cyc.csv']
for f,k in logs: a+=[f,f'{d}/{k}.csv',f.replace('-log','-start-route-tick'),START]
subprocess.run(a,stdout=open(d+'/prof.log','w'),stderr=subprocess.STDOUT)
sy=[]
for l in subprocess.run(['nm','-n','-S','-C',elf],capture_output=True,text=True).stdout.splitlines():
    p=l.split(None,3)
    if len(p)==4 and p[2] in 'tT': sy.append((int(p[0],16)&0x1fffffff,int(p[1],16),p[3]))
A=[s[0] for s in sy]; name=lambda pc:(lambda i: sy[i][2] if i>=0 and pc<sy[i][0]+sy[i][1] else '?')(bisect.bisect_right(A,pc)-1)
T=collections.defaultdict(lambda:[0,0,0])
for j,(f,k) in enumerate(logs):
    for r in csv.DictReader(open(f'{d}/{k}.csv')):
        v=list(r.values()); pc=int(next(r[c] for c in r if 'pc' in c),0)&0x1fffffff
        c=next((r[x] for x in r if 'cycles' in x or x=='instructions'),v[-1]); T[name(pc)][j]+=int(float(c))
S=sum(map(sum,T.values())) or 1
print(n,'total',S,'| issue/ram/icache %',[round(100*sum(t[j] for t in T.values())/S) for j in range(3)])
for k,t in sorted(T.items(),key=lambda x:-sum(x[1]))[:TOP]: print(f'{100*sum(t)/S:5.1f}%  issue {100*t[0]/S:4.1f} ram {100*t[1]/S:4.1f} ic {100*t[2]/S:4.1f}  {k[:90]}')
