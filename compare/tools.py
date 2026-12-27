"""Do `split`, `filter` and `combine` give the right data, and the same as Rerun's `rrd split`, `filter` and `merge`?

    tools.py SLAB WORKDIR [SEED] FILE.rrd...

What comes out of our tools is turned back into .rrd, and both sides are read here without any Rerun code: every
row's ID, times and values. Each result is held against the original as well, with the rows it should have worked
out here. Files are done side by side.

Screen layouts are only held against the original. Rerun's tools bring old ones up to date, which changes them."""
import sys, os, struct, subprocess, hashlib, shutil, numpy as np, pyarrow as pa, pyarrow.compute as pc
sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
from rrd import fields, frames; from same import plain; from rrd_back import table, look, kept
RERUN = os.path.join(os.path.dirname(sys.executable), 'rerun')
BEFORE = b'slab:before'
wrong = 0; looked = 0

def bad(*what):
    global wrong; wrong += 1
    if wrong < 12: print('  WRONG', *what, flush=True)
def run(*a):
    r = subprocess.run([str(x) for x in a], capture_output=True, text=True)
    if r.returncode: raise SystemExit(f'{" ".join(map(str, a))[:300]} failed: {(r.stdout + r.stderr)[-600:]}')
    return r.stdout + r.stderr

def light(a):
    """Lists of bytes as plain bytes, all the way down, so that picking rows out of pictures is quick."""
    t = a.type
    if pa.types.is_dictionary(t): return light(a.dictionary_decode())
    big = pa.types.is_large_list(t)
    if (pa.types.is_list(t) or big) and a.values.null_count == 0:
        if t.value_type == pa.uint8():
            kid = a.values; assert kid.offset == 0; return pa.Array.from_buffers(pa.large_binary() if big else pa.binary(), len(a), [a.buffers()[0], a.buffers()[1], kid.buffers()[1] or pa.py_buffer(b'')], offset=a.offset)
        if pa.types.is_list(t.value_type) or pa.types.is_large_list(t.value_type):
            kid = light(a.values); return pa.Array.from_buffers((pa.large_list if big else pa.list_)(kid.type), len(a), a.buffers()[:2], offset=a.offset, children=[kid])
    return a

class Rows:
    """The rows of one path in one recording, either on clocks or true the whole time."""
    def __init__(s): s.ids, s.cols, s.n, s.early = [], {}, 0, []
    def add(s, t):
        n = t.num_rows; at = s.n; s.n += n; meta = t.schema.metadata or {}; cols = [c.chunk(0) if c.num_chunks else pa.array([], c.type) for c in t.columns]
        s.early.append(np.full(n, any(BEFORE in (f.metadata or {}) for f in t.schema) or BEFORE in meta))
        for f, c in zip(t.schema, cols):
            m = f.metadata or {}; kind = m.get(b'rerun:kind')
            if kind == b'control': s.ids.append(np.frombuffer(c.buffers()[1], '>u8').reshape(-1, 2)[c.offset:c.offset + n].astype('<u8')); continue
            name = (kind == b'index', m.get(b'rerun:index_name' if kind == b'index' else b'rerun:component', f.name.encode()).decode())
            s.cols.setdefault(name, []).append((at, look(f), light(c)))
    def done(s):
        s.ids = np.concatenate(s.ids); s.early = np.concatenate(s.early)
        for k, l in s.cols.items():
            rows = np.concatenate([np.arange(a, a + len(c)) for a, _, c in l]); c = pa.concat_arrays([c for _, _, c in l]) if len({c.type for _, _, c in l}) == 1 else None
            if c is None: raise SystemExit(f'{k} has more than one type')
            ok = np.ones(len(c), bool) if c.null_count == 0 else c.is_valid().to_numpy(zero_copy_only=False)
            s.cols[k] = sorted({repr(x[1]) for x in l}), rows[ok], c if ok.all() else c.filter(pa.array(ok))
        return s
    def clock(s, name):
        """The time of every row, and whether it has one."""
        t = np.zeros(s.n, 'i8'); on = np.zeros(s.n, bool)
        if (True, name) in s.cols: _, r, c = s.cols[True, name]; t[r] = c.cast(pa.int64()).to_numpy(); on[r] = True
        return t, on
    def said(s, name, among):
        """The IDs of the rows of `among` where a column has a value, in order, and a sum of those values."""
        global looked; what, r, c = s.cols[name]; at = np.nonzero(among[r])[0]; ids = s.ids[r[at]]; order = np.lexsort((ids[:, 1], ids[:, 0])); at = at[order]
        c = c if len(at) == len(c) and (np.diff(at) == 1).all() else c.take(pa.array(at)); out = []; plain(c, out); looked += len(at)
        return what if len(at) else [], ids[order].tobytes(), hashlib.sha256(b''.join(out)).hexdigest()

def load(path):
    out = {}; info = {}
    for k, _, b in frames(path):
        if k == 1:
            for n, v in fields(dict(fields(b))[2]):
                if n == 1: info[bytes(v)] = 1
        if k != 2: continue
        store, _, t = table(b); st = dict(fields(store)); app = bytes(dict(fields(st[3]))[1]).decode() if 3 in st else ''
        has = any((f.metadata or {}).get(b'rerun:kind') == b'index' for f in t.schema)
        out.setdefault((st[1] == 2, app, bytes(st[2]).decode()), {}).setdefault((t.schema.metadata[b'rerun:entity_path'].decode(), has), Rows()).add(t)
    return {k: {p: r.done() for p, r in s.items() if r.n} for k, s in out.items()}

def every(r): return np.ones(r.n, bool)
def alike(what, a, b, pick=every, pack=every, clocks=None, types=True):
    """Two recordings hold the same rows. `pick` and `pack` say which rows of each to look at."""
    one, two = ({p: m for p, r in s.items() if (m := f(r) if f is every else f(p, r)).any()} for s, f in ((a, pick), (b, pack)))
    if one.keys() != two.keys(): bad(what, 'different paths', sorted(one.keys() ^ two.keys())[:4])
    for p in one.keys() & two.keys():
        x, y, m, n = a[p], b[p], one[p], two[p]
        sets = [(d := i[k])[np.lexsort((d[:, 1], d[:, 0]))].tobytes() for i, k in ((x.ids, m), (y.ids, n))]
        if sets[0] != sets[1]: bad(what, p, 'different rows:', len(sets[0]) // 16, len(sets[1]) // 16); continue
        for c in x.cols.keys() | y.cols.keys():
            if clocks and c[0] and c[1] not in clocks: continue
            u, v = (r.said(c, k) if c in r.cols else ([], b'', hashlib.sha256(b'').hexdigest()) for r, k in ((x, m), (y, n)))
            if u[1] != v[1]: bad(what, p, c, 'has values in different rows:', len(u[1]) // 16, len(v[1]) // 16)
            elif len(u[1]) and u[2] != v[2]: bad(what, p, c, 'has different values')
            elif types and u[0] != v[0]: bad(what, p, c, 'has another type or notes', u[0], v[0])

def last_of(r, clock, start):
    """What every field last said before `start`: its value, as a sum. Not if there's a new one right at it."""
    t, on = r.clock(clock); out = {}
    for c, (_, rows, _) in r.cols.items():
        if c[0]: continue
        k = rows[on[rows] & (t[rows] <= start)]
        if not len(k) or t[k].max() == start: continue
        best = k[np.lexsort((r.ids[k, 1], r.ids[k, 0], t[k]))[-1]]; only = np.zeros(r.n, bool); only[best] = True; out[c[1]] = int(t[best]), r.said(c, only)[2]
    return out
def frames_before(r, clock, start):
    """The video frames carried from before `start`: their times and values, in order."""
    t, on = r.clock(clock); out = {}
    for c, (_, rows, vals) in r.cols.items():
        if c[1] != 'VideoStream:sample': continue
        at = np.nonzero(on[rows] & (t[rows] < start))[0]; k = rows[at]; o = np.argsort(t[k], kind='stable'); out[c[1]] = [(int(t[k[i]]), hashlib.sha256(repr(vals[int(at[i])].as_py()).encode()).hexdigest()[:12]) for i in o]
    return out

def one(exe, work, path, seed):
    global looked; name = os.path.basename(path)[:-4]; w = f'{work}/{name}'; shutil.rmtree(w, ignore_errors=True); os.makedirs(f'{w}/theirs')
    rand = np.random.default_rng(seed); aut = f'{w}/{name}.slab'; run(exe, 'import', path, aut)
    def back(f): run(exe, 'check', f); g = os.path.splitext(f)[0] + '.back.rrd'; run(exe, 'export', f, g); run(RERUN, 'rrd', 'verify', g); d = load(g); os.remove(g); return d
    old = load(path); recs = [k for k in old if not k[0]]; assert len(recs) == 1; rec = recs[0]; mine = old[rec]
    count = {}
    for p, r in mine.items():
        for c in r.cols:
            if c[0]: count[c[1]] = count.get(c[1], 0) + len(r.cols[c][1])
    clock = max(count, key=lambda c: (c not in ('log_time', 'log_tick'), count[c]))
    times = np.unique(np.concatenate([t[on] for t, on in (r.clock(clock) for r in mine.values())]))
    # A moment with a row on it, one just after a row, and one in between.
    k = np.sort(rand.integers(1, len(times) - 1, 3)); cuts = sorted({int(times[k[0]]), int(times[k[1]]) + 1, int(times[k[2]] + times[k[2] + 1]) // 2})
    said = run(exe, 'split', aut, '-o', f'{w}/ours', '--clock', clock, *[x for c in cuts for x in ('--at', c)])
    run(RERUN, 'rrd', 'split', path, '-o', f'{w}/theirs', '--timeline', clock, *[f'--time={c}' for c in cuts])
    parts = [f'{w}/ours/{f}' for f in sorted(os.listdir(f'{w}/ours'))]; ends = [int(times[0])] + cuts + [int(times[-1]) + 1]
    if len(parts) != len(ends) - 1: bad(name, 'has', len(parts), 'parts')
    theirs = {}
    for f in os.listdir(f'{w}/theirs'):
        d = load(f'{w}/theirs/{f}'); theirs[int(next(k for k in d if not k[0])[2].rsplit('-', 1)[1])] = d
    carried = film = 0
    for i, f in enumerate(parts):
        s, e = ends[i], ends[i + 1]; d = back(f); what = f'{name} part {i + 1}'
        if d.keys() != old.keys(): bad(what, 'recordings', d.keys())
        ours = d[rec]; rr = next(v for k, v in theirs[i].items() if not k[0])
        def inside(p, r): t, on = r.clock(clock); return ~on | ((t >= s) & (t < e))
        def exact(p, r): t, on = r.clock(clock); return on & (t >= s) & (t < e)
        def fresh(p, r): return ~r.early
        alike(what + ' against the original', mine, ours, inside, fresh)
        alike(what + ' against Rerun', rr, ours, exact, exact, types=False)
        for k in old:
            if k[0]: alike(what + ' layout', old[k], d[k])
        for p, r in ours.items():
            carried += int(r.early.sum()); t, on = r.clock(clock)
            if (r.early & ~(on & (t < s))).any(): bad(what, p, 'rows marked as from before that aren\'t')
            # Rerun leaves out what isn't on this clock, so the last values are only compared where it is.
            if p[1]:
                a, b, c = last_of(mine[p], clock, s), last_of(r, clock, s), last_of(rr[p], clock, s) if p in rr else {}
                if a != b: bad(what, p, 'last values before the start', {k: (a.get(k), b.get(k)) for k in a.keys() | b.keys() if a.get(k) != b.get(k)})
                if b != c: bad(what, p, 'last values before the start, against Rerun', {k: (b.get(k), c.get(k)) for k in b.keys() | c.keys() if b.get(k) != c.get(k)})
                if p in rr and (x := frames_before(r, clock, s)) != (y := frames_before(rr[p], clock, s)): bad(what, p, 'video from before the start', {k: (len(x.get(k, [])), len(y.get(k, []))) for k in x.keys() | y.keys()})
                film += sum(map(len, frames_before(r, clock, s).values()))
        for p in rr.keys() - ours.keys(): bad(what, p, 'only Rerun has it')
    # Putting the parts back together gives the recording as it was, and so does Rerun's merge of the same parts.
    run(exe, 'combine', *parts, '-o', f'{w}/whole.slab'); d = back(f'{w}/whole.slab')
    if d.keys() != old.keys(): bad(name, 'combined has recordings', d.keys())
    for k in old: alike(name + ' split and combined', old[k], d.get(k, {}))
    run(exe, 'split', aut, '-o', f'{w}/bare', '--clock', clock, '--bare', *[x for c in cuts for x in ('--at', c)]); bare = [f'{w}/bare/{f}' for f in sorted(os.listdir(f'{w}/bare'))]
    run(exe, 'combine', *bare, '-o', f'{w}/whole2.slab'); d2 = back(f'{w}/whole2.slab')
    for k in old: alike(name + ' split bare and combined', old[k], d2.get(k, {}))
    # Leaving out a path, everything under one, and a clock.
    temporal = sorted(p for p, on in mine if on and not p.startswith('/__')); p = temporal[int(rand.integers(len(temporal)))]; top = '/' + p.split('/')[1]
    run(exe, 'filter', aut, '-o', f'{w}/few.slab', '--drop', p, '--exact'); run(RERUN, 'rrd', 'filter', path, '-o', f'{w}/few.rrd', '--drop-entity', p); d, r = back(f'{w}/few.slab'), load(f'{w}/few.rrd')
    for k in old: want = {q: v for q, v in old[k].items() if q[0] != p or k[0]}; alike(f'{name} without {p}', want, d.get(k, {})); alike(f'{name} without {p}, against Rerun', r.get(k, {}), d.get(k, {})) if not k[0] else None
    run(exe, 'filter', aut, '-o', f'{w}/some.slab', '--keep', top); d = back(f'{w}/some.slab')
    under = lambda q: q == top or q.startswith(top + '/')
    alike(f'{name} only {top}', {q: v for q, v in mine.items() if under(q[0])}, {q: v for q, v in d[rec].items() if not q[0].startswith('/__')})
    if len(count) > 1:
        gone = sorted(count)[int(rand.integers(len(count)))]; rest = set(count) - {gone}
        run(exe, 'filter', aut, '-o', f'{w}/clock.slab', '--drop-clock', gone, '--still'); run(RERUN, 'rrd', 'filter', path, '-o', f'{w}/clock.rrd', '--drop-timeline', gone); d, r = back(f'{w}/clock.slab'), load(f'{w}/clock.rrd')
        if any((True, gone) in v.cols for v in d[rec].values()): bad(name, gone, 'is still there')
        alike(f'{name} without the clock {gone}, against Rerun', r[rec], d[rec])
        both = lambda x: {q: v for q, v in x.items() if q[1]}
        alike(f'{name} without the clock {gone}', {q: v for q, v in mine.items() if q[1] and any(c[0] and c[1] in rest for c in v.cols)}, both(d[rec]), clocks=rest) if all((True, c) in v.cols for v in both(mine).values() for c in rest) else None
    print(f'{name}: {len(times):,} moments on {clock}, cut at {cuts}; {len(parts)} parts with {carried:,} rows from before, {film} of them video; {looked:,} values looked at, {wrong} wrong', flush=True)
    if not wrong: shutil.rmtree(w)
    return wrong

def two(exe, work, a, b):
    """Different recordings stay separate, and come out as Rerun's merge has them."""
    w = f'{work}/two'; shutil.rmtree(w, ignore_errors=True); os.makedirs(w); auts = []
    for f in (a, b): auts.append(f'{w}/{os.path.basename(f)[:-4]}.slab'); run(exe, 'import', f, auts[-1])
    run(exe, 'combine', *auts, '-o', f'{w}/both.slab'); run(exe, 'check', f'{w}/both.slab'); run(exe, 'export', f'{w}/both.slab', f'{w}/both.rrd'); run(RERUN, 'rrd', 'merge', a, b, '-o', f'{w}/theirs.rrd')
    x, y, z = load(f'{w}/both.rrd'), load(f'{w}/theirs.rrd'), load(a) | load(b)
    if not x.keys() == y.keys() == z.keys(): bad('two together', x.keys(), y.keys(), z.keys())
    for k in z: alike('two together', z[k], x.get(k, {})); alike('two together, against Rerun', y.get(k, {}), x.get(k, {})) if not k[0] else None
    # And out again, one at a time.
    for f, aut in ((a, auts[0]), (b, auts[1])):
        z = load(f); rec = next(k for k in z if not k[0]); run(exe, 'filter', f'{w}/both.slab', '-o', f'{w}/one.slab', '--keep-recording', rec[2], '--replace'); run(exe, 'export', f'{w}/one.slab', f'{w}/one.rrd'); x = load(f'{w}/one.rrd')
        alike('one out of two', z[rec], x.get(rec, {}))
        if [k for k in x if not k[0]] != [rec]: bad('one out of two', x.keys())
    print(f'two together: {looked:,} values looked at, {wrong} wrong'); shutil.rmtree(w) if not wrong else None; return wrong

if __name__ == '__main__':
    exe, work, files = sys.argv[1], sys.argv[2], sys.argv[3:]; seed = 1
    if files[0].isdigit(): seed = int(files.pop(0))
    if files[0] == 'one': sys.exit(one(exe, work, files[1], seed) > 0)
    if files[0] == 'two': sys.exit(two(exe, work, *files[1:]) > 0)
    os.makedirs(work, exist_ok=True); small = sorted(files, key=os.path.getsize); go = [subprocess.Popen([sys.executable, __file__, exe, work, str(seed), 'one', f]) for f in files]
    if len(small) > 1: go.append(subprocess.Popen([sys.executable, __file__, exe, work, 'two', *small[:2]]))
    failed = sum(p.wait() != 0 for p in go); print(f'{failed} of {len(go)} wrong'); sys.exit(failed > 0)
