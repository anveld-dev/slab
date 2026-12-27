"""One bit goes bad at every STEP bytes of a small recording. What do the real readers say?

    flips.py SLAB SMALL.rrd SMALL.slab STEP WORK OUT.json      (with a Python that has rerun-sdk and pandas)

Rerun's reader opens the file by its index, as its viewer and its queries do, and every value it gives is compared with
the undamaged file. `rerun rrd verify` gets the same damaged files. Slab's side is `slab check` and `slab dump`.
What each says is kept word for word, and for a wrong value, which one it was and what became of it."""
import sys, os, json, random, subprocess, multiprocessing as mp, numpy as np, pyarrow as pa
import pandas      # pyarrow needs it to turn nanoseconds into values. Without it, wrong times would count as errors.
exe, rrd, slab, step, work, out = *sys.argv[1:4], int(sys.argv[4]), *sys.argv[5:7]
def load(p):
    import rerun.chunk as rc
    r = rc.RrdReader(p); got = []
    for e in list(r.recordings()) + list(r.blueprints()):
        for c in r.store(store=e).stream(): b = c.to_record_batch(); b.validate(full=True); got.append((c.entity_path, tuple(b.schema.names), b))
    return sorted(got, key=lambda x: (x[0], x[1], x[2].num_rows))
def rows(col):
    """A column as one plain value for each row."""
    if isinstance(col, pa.ExtensionArray): col = col.storage
    return col.to_pylist()
def plain(v):
    while isinstance(v, list) and len(v) == 1: v = v[0]
    if isinstance(v, bytes) and len(v) == 16: return 'id ' + v.hex()
    return v
def compare(good, got):
    if [(p, n, b.num_rows) for p, n, b in good] != [(p, n, b.num_rows) for p, n, b in got]: return dict(kind='missing', said=f'{sum(b.num_rows for *_, b in good) - sum(b.num_rows for *_, b in got)} rows are gone, and no error')
    bad = []
    for (p, names, a), (_, _, b) in zip(good, got):
        for i, n in enumerate(names):
            if a.column(i).equals(b.column(i)): continue
            x, y = rows(a.column(i)), rows(b.column(i)); d = [k for k in range(len(x)) if repr(x[k]) != repr(y[k])]
            if d: bad.append((p, n, d, plain(x[d[0]]), plain(y[d[0]])))
        if a.schema.metadata != b.schema.metadata and not bad: bad.append((p, 'the notes about the chunk', [0], '', ''))
    if not bad: return dict(kind='fine')
    p, n, d, x, y = bad[0]; r = dict(kind='wrong', path=p, column=n, row=d[0], count=sum(len(z[2]) for z in bad), columns=len(bad))
    if isinstance(x, list) and x and isinstance(x[0], int) and len(x) > 1000: r['bytes'] = sum(a != b for a, b in zip(x, y)) + abs(len(x) - len(y))
    elif isinstance(x, list): k = next((k for k in range(min(len(x), len(y))) if repr(x[k]) != repr(y[k])), 0); r['was'], r['now'], r['part'] = x[k], y[k], k
    else: r['was'], r['now'] = x, y
    return r
GOOD = None
def one(job):
    global GOOD
    which, at, bit = job; src = rrd if which == 'rrd' else slab; b = bytearray(open(src, 'rb').read()); b[at] ^= 1 << bit; f = f'{work}/flip{os.getpid()}.{which}'; open(f, 'wb').write(b)
    try:
        if which == 'rrd':
            if GOOD is None: GOOD = load(rrd); assert compare(GOOD, load(rrd))['kind'] == 'fine'
            try: r = compare(GOOD, load(f))
            except BaseException as e: r = dict(kind='error', said=str(e).split('\n')[0][:300])
        else:
            c = subprocess.run([exe, 'check', f], capture_output=True, text=True); d = subprocess.run([exe, 'dump', f, f + '.dump'], capture_output=True, text=True); same = d.returncode == 0 and open(f + '.dump', 'rb').read() == open(f'{work}/right.dump', 'rb').read()
            r = dict(kind='error' if d.returncode else 'fine' if same else 'missing' if c.returncode else 'wrong', noticed=c.returncode != 0, said=(c.stdout + c.stderr).strip(), reading=(d.stdout + d.stderr).strip()[:120])
    finally:
        for x in (f, f + '.dump'):
            if os.path.exists(x): os.remove(x)
    return dict(which=which, at=at, bit=bit, **r)
if __name__ == '__main__':
    random.seed(25); subprocess.run([exe, 'dump', slab, f'{work}/right.dump'], check=True, capture_output=True)
    jobs = [(w, min(at + random.randrange(step), os.path.getsize(p) - 1), random.randrange(8)) for w, p in (('rrd', rrd), ('slab', slab)) for at in range(0, os.path.getsize(p), step)]
    with mp.get_context('spawn').Pool(6) as pool: R = pool.map(one, jobs, 16)
    json.dump(dict(step=step, sizes=dict(rrd=os.path.getsize(rrd), slab=os.path.getsize(slab)), flips=R), open(out, 'w'), default=str)
    import collections
    for w in ('rrd', 'slab'): print(w, collections.Counter(r['kind'] for r in R if r['which'] == w), 'noticed by check', sum(r.get('noticed', False) for r in R if r['which'] == w))
