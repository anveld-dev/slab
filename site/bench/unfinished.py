"""How much of an unfinished recording has to be read before a program knows what's in it?

    unfinished.py SLAB PYTHON GROWING.slab GROWING.rrd GROWING.mcap WORK OUT.json

The three hold the same drive, logged again and again. A recorder only ever adds to its file, so cutting it anywhere is
what `kill -9` would have left there. Slab is counted with strace around `slab info`, Rerun with strace around its Python
reader (PYTHON has rerun-sdk and mcap), and MCAP by what its official Python reader asks for."""
import sys, os, re, json, subprocess, concurrent.futures as cf
exe, python, slab, rrd, mcap, work, out = sys.argv[1:8]
def asked(cmd, name):
    log = f'{name}.trace'; p = subprocess.run(['strace', '-f', '-y', '-e', 'trace=pread64,read,preadv,readv,mmap', '-o', log] + cmd, capture_output=True, text=True); got = n = 0
    for l in open(log, errors='replace'):
        if f'<{name}>' not in l: continue
        assert 'mmap(' not in l
        m = re.search(r'= (\d+)$', l); got += int(m[1]) if m else 0; n += 1
    os.remove(log); return got, n, p.returncode, (p.stdout + p.stderr)[-200:]
RRD = "import sys, rerun.chunk as rc; r = rc.RrdReader(sys.argv[1]); e = r.recordings()[0]; print(len(r.stream(store=e).to_chunks()), 'chunks')"
MCAP = '''import sys, io, mcap.reader, mcap.stream_reader, mcap.records
class Count(io.BytesIO):
    got = 0
    def read(s, n=-1): r = super().read(n); s.got += len(r); return r
c = Count(open(sys.argv[1], 'rb').read())
try: s = mcap.reader.make_reader(c).get_summary(); assert s; print(c.got, 'by its summary')
except Exception as x:
    n = 0
    try:
        for r in mcap.stream_reader.StreamReader(c, skip_magic=False).records if not c.seek(0) else []: n += isinstance(r, mcap.records.Message)
    except Exception as y: pass
    print(c.got, 'no summary', n, 'messages')'''
def cut(kind, path, at):
    name = f'{work}/cut_{kind}_{at}'
    with open(path, 'rb') as f, open(name, 'wb') as t: left = at; 
    with open(path, 'rb') as f, open(name, 'wb') as t:
        left = at
        while left: b = f.read(min(left, 1 << 24)); t.write(b); left -= len(b)
    if kind == 'slab': got = asked([exe, 'info', name], name)
    elif kind == 'rrd': got = asked([python, '-c', RRD, name], name)
    else: p = subprocess.run([python, '-c', MCAP, name], capture_output=True, text=True); got = (int(p.stdout.split()[0]), 0, p.returncode, p.stdout[-200:] + p.stderr[-200:])
    os.remove(name); return dict(kind=kind, size=at, read=got[0], calls=got[1], code=got[2], said=got[3].strip()[-120:])
size = os.path.getsize; jobs = [('slab', slab, size(slab) * k // 48 + 1234) for k in range(1, 48)] + [(k, p, size(p) * i // 4 + 1234) for k, p in (('rrd', rrd), ('mcap', mcap)) for i in (1, 2, 3)]
with cf.ThreadPoolExecutor(4) as pool: R = list(pool.map(lambda j: cut(*j), jobs))
json.dump(R, open(out, 'w'), indent=0)
for r in R: print(r['kind'], f"{r['size']:>12,} {r['read']:>12,}", r['calls'], r['code'], r['said'][:90].replace('\n', ' '))
