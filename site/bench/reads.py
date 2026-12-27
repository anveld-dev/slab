"""Which bytes of the file does a question take? Both programs run under strace, and every read of the file counts.

    reads.py SLAB RERUN_NATIVE RECORDINGS WORK OUT.json

"open" is what comes before the first answer: the index, wherever it is. Rerun's reader opens the file by its footer, then
gets whole chunks. A video jump of Rerun's also reads 1,425 bytes that say where the whole pictures are."""
import sys, os, re, json, subprocess, concurrent.futures as cf
exe, native, home, work, out = sys.argv[1:6]; sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
from questions import CASES, moment, whole, jump
def reads(tag, cmd, file):
    log = f'{work}/st_{tag}.txt'; name = os.path.realpath(file)
    p = subprocess.run(['strace', '-f', '-y', '-e', 'trace=openat,pread64,read,preadv,readv,mmap', '-o', log] + [str(c) for c in cmd], capture_output=True, text=True); assert p.returncode == 0, p.stderr[-400:]
    got = []
    for l in open(log, errors='replace'):
        if f'<{name}>' not in l and f'<{file}>' not in l: continue
        if 'openat(' in l: got.append(None); continue
        m = re.search(r'pread64\(.*, (\d+), (\d+)\) = (\d+)$', l)
        if m: got.append((int(m[2]), int(m[3]))); continue
        assert 'mmap(' not in l, 'mapped: can\'t count that'
        m = re.search(r' read\((\d+)<.* = (\d+)$', l)
        if m: break      # the timing program also tries reading the whole file; by its index comes first
    os.remove(log); return got, p.stdout + p.stderr
def ask(n, kind, name):
    f = f'{home}/{n}'; q = f'{work}/q_{name}.txt'; res = {}
    if kind == 'jump': open(q, 'w').write(jump(name)); verb = 'clips'
    else: open(q, 'w').write((moment if kind == 'moment' else whole)(name)); verb = 'ask' if kind == 'moment' else 'table'
    for who, cmd, file in (('rrd as recorded', [native, verb, f'{f}/a.rrd', q], f'{f}/a.rrd'), ('rrd optimized', [native, verb, f'{f}/b.rrd', q], f'{f}/b.rrd'), ('slab', [exe, verb, q, f'{work}/a_{name}', f'{f}/s.slab'], f'{f}/s.slab')):
        if verb == 'clips' and 'recorded' in who: continue      # Rerun's clips need the marks that `rrd optimize` makes
        got, said = reads(f'{name}_{who[-9:].strip()}', cmd, file); res[who] = dict(size=os.path.getsize(file), raw=got, said=said[-300:])
    return name, res
jobs = [('abc', 'jump', 'frame'), ('abc', 'whole', 'joint'), ('nuscenes', 'moment', 'sweep'), ('quad_raw', 'whole', 'gyro'), ('hiw', 'moment', 'photo'), ('nuscenes', 'moment', 'pose')]
with cf.ThreadPoolExecutor(3) as pool: R = dict(pool.map(lambda j: ask(*j), jobs))
def first(raw, jump):
    """One go: what was read up to where the same reads start again."""
    seen, one = set(), []
    for x in raw:
        if x is None: continue
        if x in seen: break
        if x[1] > 40e6:
            if jump: continue      # the timing program goes over the file once, so that the OS has it
            break                  # it goes on to load the whole recording into memory, for its next way of asking
        seen.add(x); one.append(x)
    return one
for k, v in R.items():
    for x in v.values(): x['reads'] = first(x.pop('raw'), k == 'frame'); x['bytes'] = sum(l for _, l in x['reads'])
json.dump(R, open(out, 'w'))
for k, v in R.items():
    for w, x in v.items(): print(f"{k:6} {w:16} file {x['size']:>11,}  read {x['bytes']:>10,} in {len(x['reads'])}", x['reads'][:9])
