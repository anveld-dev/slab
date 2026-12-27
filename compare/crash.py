"""kill -9 the recorder at random moments, then simulate power cuts on what it left.
Usage: crash.py SLAB LOG.bin TMPDIR TRIALS SEED

`verify` is told what the recorder last promised (bytes synced, rows in them) and fails unless exactly
those rows are in that part of the file with the right values. To show it can fail, every trial also
damages the promised part on purpose and expects a complaint."""
import subprocess,sys,random,time,os,re
exe,log,tmp,trials,seed=sys.argv[1],sys.argv[2],sys.argv[3],int(sys.argv[4]),int(sys.argv[5]); R=random.Random(seed)
def verify(p,to,rows):
    r=subprocess.run([exe,'verify',log,p,str(to),str(rows)],capture_output=True,text=True); return r.returncode,dict(re.findall(r'(\w+)=(\S+)',r.stderr)),r.stderr[:300]
def record(f,secs):
    p=subprocess.Popen([exe,'record',log,f,'30',str(R.choice([1,10])),'5','100',R.choice(['plain','mixed'])],stderr=subprocess.DEVNULL); time.sleep(secs); p.kill(); p.wait()
bad=cuts=controls=missed=empty=0; extra=[]
# A different recording, whose blocks turn up as leftovers in the simulated cuts.
old=f'{tmp}/old_{seed}.bin'; record(old,2.5); stale=open(old,'rb').read()
for t in range(trials):
    f=f'{tmp}/crash_{seed}_{t}.bin'; record(f,R.uniform(.02,.5) if t%4==0 else R.uniform(1.2,4))
    lines=open(f+'.saved').read().rsplit('\n',1)[0].split('\n') if os.path.exists(f+'.saved') else ['']
    # The last complete line is the last promise the recorder made. Killed early, it may have made none.
    if not lines[-1]: empty+=1; continue
    to,rows=map(int,lines[-1].split()); d=open(f,'rb').read()
    if to>len(d): bad+=1; print('PROMISED MORE THAN WAS WRITTEN',to,len(d)); continue
    rc,m,e=verify(f,to,rows); ok=rc==0 and m['refused_columns']=='0' and m['lost_blocks']=='0' and m['bad_index']=='0'
    bad+=not ok
    if not ok: print('KILL FAIL',t,to,rows,e)
    else: extra.append(int(m['rows'])-rows)
    g=f+'.cut'
    for v in range(6):
        # Disks write in sectors, in any order. Each may be new, old, zero, or noise.
        tail=bytearray(d[to:]); unit=R.choice([512,4096])
        for a in range(0,len(tail),unit):
            k=R.random(); n=len(tail[a:a+unit])
            if k<.2: tail[a:a+n]=bytes(n)
            elif k<.3: tail[a:a+n]=R.randbytes(n)
            elif k<.5: s=stale[to+a:to+a+n]; tail[a:a+len(s)]=s
        if v%3==1: tail=tail[:R.randint(0,len(tail))]
        if v%3==2: tail=tail+stale[to+len(tail):]
        open(g,'wb').write(d[:to]+tail); rc,m,e=verify(g,to,rows); cuts+=1
        if rc: bad+=1; print('CUT FAIL',t,v,to,rows,e)
    if rows:
        # Wipe one sector of the promised part, away from the file header and schemas.
        at=R.randrange(60000,max(60001,to-512)); h=bytearray(d[:to]); h[at:at+512]=bytes(512)
        open(g,'wb').write(h); rc,m,e=verify(g,to,rows); controls+=1
        if bytes(h)!=d[:to] and rc==0 and m['refused_columns']=='0' and m['lost_blocks']=='0' and m['lost_bytes']=='0' and m['bad_index']=='0': missed+=1; print('DAMAGE NOT NOTICED',t,at,e)
    for x in(f,g,f+'.saved'):
        if os.path.exists(x): os.remove(x)
for x in(old,old+'.saved'): os.remove(x)
print(f'seed {seed}: {trials} kills ({empty} before any promise), {cuts} simulated power cuts, {bad} failures; {controls} deliberate damages, {missed} not noticed; rows beyond the promise after a kill: {min(extra)}..{max(extra)}')
sys.exit(bool(bad+missed))
