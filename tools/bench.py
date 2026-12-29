#!/usr/bin/env python3
"""bench.py EXE TAG [NAME...]: render every frame of the bench takes, report cycles per frame."""
import sys,os,subprocess,csv,shutil,glob,statistics as st,time
from concurrent.futures import ThreadPoolExecutor
L=os.path.join(os.environ.get('VOXIDE_BENCH',os.path.expanduser('~/.cache/voxide-bench')),''); ROOT=os.path.expanduser('~/.build/voxide-perf'); FE=os.path.expanduser('~/.build/psoxide-emu/target/release/frontend')
VB=571236
CAP={'DEMO2':1500,'DEMO7':4000,'DEMO8':1500}  # frames looked at
if os.environ.get('NOCAP'): CAP={}
exe,tag=sys.argv[1:3]; T=L+'takes/'; names=sys.argv[3:] or sorted(os.path.basename(p)[:-4] for p in glob.glob(T+'*.VXD'))
env=dict(os.environ,RUSTUP_HOME=os.path.expanduser('~/.cache/voxide-toolchain/rustup'),CARGO_HOME=os.path.expanduser('~/.cache/voxide-toolchain/cargo')); env['PATH']=env['CARGO_HOME']+'/bin:'+env['PATH']; env.pop('LD_LIBRARY_PATH',None)
def one(n):
    d=f'{L}bn/{tag}/{n}'; shutil.rmtree(d,ignore_errors=True); os.makedirs(d+'/demos'); shutil.copy(T+n+'.VXD',d+'/demos/DEMO1.VXD')
    r=subprocess.run(['make','--no-print-directory','pack','PACK_FLAGS=--diag',*(['PACK_MUSIC=0'] if n!='DEMO7' else []),'PACK_DEMOS_DIR='+d+'/demos','PACK_EXE='+exe,'PACK_OUT='+d+'/voxide.bin'],cwd=ROOT,env=env,capture_output=True,text=True)
    if r.returncode: return n,r.stderr[-400:]
    log=open(d+'/out.log','wb'); p=subprocess.Popen([FE,'launch','--config-dir',d+'/cfg','--no-memcard','--path',d+'/voxide.cue','--guest-debug-log','--profile-log',d+'/p.csv','--steps','900000000000'],stdout=log,stderr=log)
    t=time.time()
    while p.poll() is None and time.time()-t<float(os.environ.get('LIM','900')):
        time.sleep(.4); s=open(d+'/out.log','rb').read()
        if b'AUDIT DONE' in s or b'AUDIT STOPPED' in s or b'panic' in s.lower(): break
        if CAP.get(n) and os.path.exists(d+'/p.csv') and os.path.getsize(d+'/p.csv')>CAP[n]*400: break
    time.sleep(.2); p.send_signal(2)
    try: p.wait(8)
    except subprocess.TimeoutExpired: p.kill()
    return n,None
def rep(n):
    f=f'{L}bn/{tag}/{n}/p.csv'; R=[r for r in csv.DictReader(open(f)) if r['cell_collect'] not in('','0')][20:CAP.get(n,99999)]
    c=lambda r,k: float(r.get(k) or 0)
    b=sorted(c(r,'cell_collect')-c(r,'update_window') for r in R); N=len(b)
    m=lambda k: st.mean(c(r,k) for r in R)/1e3
    return f"{n:9} n{N:5} busy {st.mean(b)/1e3:6.0f}K p50 {b[N//2]/1e3:5.0f} p90 {b[int(N*.9)]/1e3:5.0f} p99 {b[int(N*.99)]/1e3:6.0f} | <=1vbl {100*sum(x<=VB for x in b)/N:3.0f}% >2vbl {100*sum(x>2*VB for x in b)/N:3.0f}% | world {m('box_prop_debris'):4.0f} faces {m('update_actor'):4.0f} mesh {m('room_surface_cache'):4.0f} sim {m('update'):4.0f} logic {m('game_logic'):3.0f} mobs {m('box_prop_shards'):3.0f} sky {m('sim_solve'):3.0f} tail {m('image_cards'):3.0f} pad {m('cell_depth'):3.0f}"
if __name__=='__main__':
    if exe!='-':
        with ThreadPoolExecutor(int(os.environ.get('JOBS','11'))) as ex:
            for n,e in ex.map(one,names):
                if e: print('FAIL',n,e)
    for n in names:
        try: print(rep(n))
        except Exception as e: print(n,'ERR',repr(e))
