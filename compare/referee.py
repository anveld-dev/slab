"""Asks Rerun's own query engine and ours the same questions and compares every answer. Rerun's engine
answers "what was it at time T". For "everything from A to B" the referee sorts Rerun's chunks itself.

    referee.py SLAB WORKDIR TIMES FILE.rrd...     (several files are parts of one recording)"""
import sys, os, struct, subprocess, time, random, numpy as np, pyarrow as pa, rerun.server as srv, rerun.chunk as rc
sys.path.insert(0, os.path.dirname(os.path.abspath(__file__))); from same import plain
exe, work, count, files = sys.argv[1], sys.argv[2], int(sys.argv[3]), sys.argv[4:]
random.seed(len(files) * 1000 + count); ents = {}; clocks = {}; ours = []; rows = {}; clockless = {}
for i, f in enumerate(files):
    r = rc.RrdReader(f); e = r.recordings()[0]; out = f'{work}/{os.path.basename(f)}.{i}.slab'; ours.append(out)
    subprocess.run([exe, 'import', f, out], check=True, capture_output=True)
    for c in r.stream(store=e):
        b = c.to_record_batch(); ix = []; ids = None; vals = []
        for k, fl in enumerate(b.schema):
            m = {a.decode(): v.decode() for a, v in (fl.metadata or {}).items()}
            if m.get('rerun:kind') == 'index':
                v = b.column(k).cast(pa.int64()).to_numpy(); clocks.setdefault(m['rerun:index_name'], (fl.type, []))[1].append(np.unique(v)); ix.append(m['rerun:index_name'])
            elif m.get('rerun:kind') == 'data': ents.setdefault((c.entity_path, m.get('rerun:component', fl.name)), None); vals.append((m.get('rerun:component', fl.name), b.column(k)))
            else: ids = [x.as_py() for x in b.column(k)]
        times = [b.column([f.name for f in b.schema].index(n)).cast(pa.int64()).to_numpy() for n in ix]
        for nm, col in vals:
            real = [i for i in range(len(col)) if col[i].is_valid] if col.null_count else range(len(col))
            if not ix: clockless.setdefault((c.entity_path, nm), []).extend((ids[i], col, i) for i in real)
            for n, t in zip(ix, times): rows.setdefault((c.entity_path, nm, n), []).extend((int(t[i]), ids[i], col, i) for i in real)
ents = [e for e in ents if not e[0].startswith('/__properties')]
bad = total = changed = 0; name = os.path.basename(files[0])
serve = files
if len(files) > 1:
    # Rerun puts the parts together itself. Ours gets them as separate files.
    serve = [f'{work}/merged.rrd']; subprocess.run([sys.executable, '-m', 'rerun', 'rrd', 'merge', *files, '-o', serve[0]], check=True, capture_output=True)
with srv.Server(datasets={'x': serve}) as s:
    d = s.client().get_dataset('x'); seg = e.recording_id
    for clock, (ty, vs) in clocks.items():
        v = np.unique(np.concatenate(vs)); lo, hi = int(v[0]), int(v[-1])
        # Exact row times, one either side of them, times in between, and both ends.
        ts = {lo - 1, lo, hi, hi + 1} | {int(random.choice(v)) + random.choice([0, 0, -1, 1]) for _ in range(count)} | {random.randint(lo, hi) for _ in range(count)}
        ts = np.array(sorted(ts), 'i8'); arr = pa.array(ts, pa.int64()).cast(ty)
        def ask_rerun(): return d.reader(index=clock, fill_latest_at=True, using_index_values={seg: arr}, include_semantically_empty_columns=True).to_arrow_table().sort_by(clock)
        t0 = time.perf_counter()
        df = ask_rerun()
        took = time.perf_counter() - t0; have = set(df.schema.names)
        want = [(p, c) for p, c in ents if f'{p}:{c}' in have]
        with open(f'{work}/q.txt', 'w') as q:
            for p, c in want:
                for t in ts: q.write(f'{e.application_id}\t{seg}\t{p}\t{c}\t{clock}\t{t}\n')
        r = subprocess.run([exe, 'ask', f'{work}/q.txt', f'{work}/a.bin', *ours], check=True, capture_output=True, text=True)
        a = memoryview(open(f'{work}/a.bin', 'rb').read()); at = 0; here = 0
        assert len(df) == len(ts), (len(df), len(ts))
        for p, c in want:
            col = df.column(f'{p}:{c}').combine_chunks()
            col = col.chunk(0) if isinstance(col, pa.ChunkedArray) else col
            for i in range(len(ts)):
                found, still, when, n = struct.unpack_from('<BBqQ', a, at); at += 18; got = bytes(a[at:at + n]); at += n; total += 1
                one = col.slice(i, 1)
                if one.null_count: ok = not found; exp = None
                else: o = []; plain(pa.concat_arrays([one]), o); exp = b''.join(o); ok = found and exp == got
                if not ok:
                    # Now and then Rerun's answer changes when it's asked again, though ours never has.
                    now = []
                    for _ in range(3):
                        y = ask_rerun().column(f'{p}:{c}').combine_chunks(); y = (y.chunk(0) if isinstance(y, pa.ChunkedArray) else y).slice(i, 1); o = []
                        if not y.null_count: plain(pa.concat_arrays([y]), o)
                        now.append(None if y.null_count else b''.join(o))
                    if all(x == (got if found else None) for x in now):
                        changed += 1; print('  RERUN CHANGED ITS ANSWER:', p, c, clock, int(ts[i]), 'gave', exp and (len(exp), exp[:32]), 'then three times our', found and (n, got[:32])); continue
                    bad += 1; here += 1
                    if here < 4: print('  differs:', p, c, clock, int(ts[i]), 'ours', (found, still, when, got[:60]), 'theirs', exp and exp[:60])
        assert at == len(a)
        spans = sorted({(a, a + random.choice([0, 1, 1 + (hi - lo) // 9, hi - lo + 2])) for a in [lo - 1] + random.sample(list(map(int, ts)), min(6, len(ts)))})
        with open(f'{work}/q.txt', 'w') as q:
            for p, c in want:
                for x, y in spans: q.write(f'{e.application_id}\t{seg}\t{p}\t{c}\t{clock}\t{x}\t{y}\n')
        r2 = subprocess.run([exe, 'ask', f'{work}/q.txt', f'{work}/a.bin', *ours], check=True, capture_output=True, text=True)
        a = memoryview(open(f'{work}/a.bin', 'rb').read()); at = 0; wrong = 0; got_rows = 0
        for p, c in want:
            fixed = clockless.get((p, c)); has = sorted(rows.get((p, c, clock), []), key=lambda v: v[:2])
            for x, y in spans:
                found, st, _, n = struct.unpack_from('<BBqQ', a, at); at += 18; got = bytes(a[at:at + n]); at += n; total += 1; out = []
                if fixed: _, col, i = max(fixed, key=lambda v: v[0]); plain(pa.concat_arrays([col.slice(i, 1)]), out); ok = found and st and got == b''.join(out)
                elif not has: ok = not found
                else:
                    hit = [v for v in has if x <= v[0] < y]; got_rows += len(hit); t = pa.array([v[0] for v in hit], pa.int64()); plain(t, out)
                    plain(pa.concat_arrays([v[2].slice(v[3], 1) for v in hit] or [has[0][2].slice(0, 0)]), out); ok = found and not st and got == b''.join(out)
                wrong += not ok
                if not ok and wrong < 4: print('  range differs:', p, c, clock, x, y, 'ours', found, st, len(got), 'theirs', len(b''.join(out)))
        assert at == len(a); bad += wrong; here += wrong
        print(f'{name} by {clock}, ranges: {len(want) * len(spans)} asked, {got_rows} rows, {wrong} differ. {r2.stderr.strip()}')
        print(f'{name} by {clock}: {len(want)} fields at {len(ts)} times, {here} differ. Rerun, all at once: {took * 1e3:.0f} ms. Ours, one by one: {r.stderr.strip()}')
print(f'{name}: {total} answers compared, {bad} differ{f", and Rerun changed its answer {changed} times" if changed else ""}'); sys.exit(bad > 0)
