"""Asks Rerun's query engine and ours for the same random tables and compares every cell.

    tables.py SLAB WORKDIR HOW_MANY SEED FILE.rrd...     (several files are parts of one recording)

Each table picks some paths, a clock, a range or a list of moments, and at random fills gaps or keeps
only the rows where one field has something. When nothing in the table still shows a value on the clock
asked for, Rerun returns empty times or no rows at all, even for a list of moments, so those are skipped
(once it's clear that ours shows nothing either)."""
import sys, os, random, subprocess, time, re, collections, numpy as np, pyarrow as pa, datafusion as dfn, rerun.server as srv, rerun.chunk as rc
sys.path.insert(0, os.path.dirname(os.path.abspath(__file__))); from same import plain
exe, work, count, seed, files = sys.argv[1], sys.argv[2], int(sys.argv[3]), int(sys.argv[4]), sys.argv[5:]
random.seed(seed); ents = {}; clocks = {}; ours = []; uses = {}; fixed = set(); odd = lost = 0
for i, f in enumerate(files):
    r = rc.RrdReader(f); e = r.recordings()[0]; out = f'{work}/t{i}.slab'; ours.append(out)
    subprocess.run([exe, 'import', f, out], check=True, capture_output=True)
    for c in r.stream(store=e):
        b = c.to_record_batch(); uses.setdefault(c.entity_path, set()).update(m[b'rerun:index_name'].decode() for m in ((fl.metadata or {}) for fl in b.schema) if m.get(b'rerun:kind') == b'index')
        for k, fl in enumerate(b.schema):
            m = {a.decode(): v.decode() for a, v in (fl.metadata or {}).items()}
            if m.get('rerun:kind') == 'index': clocks.setdefault(m['rerun:index_name'], (fl.type, []))[1].append(np.unique(b.column(k).cast(pa.int64()).to_numpy()))
            elif m.get('rerun:kind') == 'data':
                if not uses[c.entity_path] or b.num_columns and not any((x.metadata or {}).get(b'rerun:kind') == b'index' for x in b.schema): fixed.add((c.entity_path, m.get('rerun:component', fl.name)))
                ents.setdefault(c.entity_path, set()).add(m.get('rerun:component', fl.name))
paths = sorted(p for p in ents if not p.startswith('/__')); name = os.path.basename(files[0]); serve = files
clocks = {k: (t, np.unique(np.concatenate(v))) for k, (t, v) in clocks.items()}
if len(files) > 1: serve = [f'{work}/merged.rrd']; subprocess.run([sys.executable, '-m', 'rerun', 'rrd', 'merge', *files, '-o', serve[0]], check=True, capture_output=True)
bad = cells = rows = changed = 0; mine = theirs_t = 0.0; kinds = collections.Counter()
def q(s): return '"' + s.replace('"', '""') + '"'
with srv.Server(datasets={'x': serve}) as s:
    d = s.client().get_dataset('x'); seg = e.recording_id
    for n in range(count):
        some = random.sample(paths, min(len(paths), random.choice([1, 2, 5, 12]))); clock = random.choice(sorted(clocks)); ty, v = clocks[clock]
        fill = random.random() < .5; how = random.choice(['all', 'all', 'range', 'range', 'at']); keep = random.choice(['all', 'all', 'given', 'shown'])
        a, z = sorted(int(x) for x in random.choices(v, k=2)); a += random.choice([0, 0, 1]); z = max(z + random.choice([0, 1, 1]), a + 1)
        if how == 'range' and len(v) > 5000: z = min(z, int(v[min(len(v) - 1, np.searchsorted(v, a) + 5000)]))
        at = sorted({int(random.choice(v)) + random.choice([0, 0, -1, 1]) for _ in range(random.choice([1, 9, 200]))} | {int(v[0]) - 1, int(v[-1]) + 1})
        view = d.filter_contents(some); args = dict(index=clock, fill_latest_at=fill, include_semantically_empty_columns=True, include_tombstone_columns=True)
        if how == 'at': args['using_index_values'] = {seg: pa.array(at, pa.int64()).cast(ty)}
        df = view.reader(**args); cols = [(p, c) for p in some for c in sorted(ents[p]) if f'{p}:{c}' in df.schema().names]
        if not cols: continue
        k = random.randrange(len(cols))
        if how == 'range': df = df.filter((dfn.col(q(clock)) >= dfn.lit(pa.scalar(a, pa.int64()).cast(ty))) & (dfn.col(q(clock)) < dfn.lit(pa.scalar(z, pa.int64()).cast(ty))))
        if keep == 'given' and how != 'at': df = df.filter(dfn.col(q(f'{cols[k][0]}:{cols[k][1]}')).is_not_null())
        t0 = time.perf_counter(); t = df.to_arrow_table(); theirs_t += time.perf_counter() - t0; t = t.sort_by(clock) if len(t) else t
        def once_more(p, c, src, col):
            """Rerun's answer to the same question, asked again. Now and then it changes, though ours never has."""
            y = df.to_arrow_table().sort_by(clock); y = y.filter(pa.array(np.isin(y[clock].cast(pa.int64()).fill_null(-2**63).to_numpy(), times))); o = []
            if len(y) != m: return None
            plain(pa.concat_arrays(y[f'{p}:{c}'].chunks).take(pa.array(src, pa.int64())), o); return b''.join(o)
        if how == 'at' and (not any(clock in on for p, on in uses.items() if p in some) or len(t) and t[clock].null_count): odd += 1; continue
        # The server turns "is not null" into "was given a value here". For "shows a value", filter the finished table instead.
        if keep == 'shown' and len(t): t = t.filter(t[f'{cols[k][0]}:{cols[k][1]}'].is_valid())
        # With a list of moments the server ignores that filter, so ask it for those moments separately.
        if keep == 'given' and how == 'at' and len(t):
            args.pop('using_index_values'); given = view.reader(**args).filter(dfn.col(q(f'{cols[k][0]}:{cols[k][1]}')).is_not_null()).to_arrow_table()[clock].cast(pa.int64()).to_numpy()
            t = t.filter(pa.array(np.isin(t[clock].cast(pa.int64()).fill_null(-2**63).to_numpy(), given)))
        others = [c for c in clocks if c != clock and c in t.schema.names]
        when = f'{a}\t{z}' if how == 'range' else 'at\t' + '\t'.join(map(str, at)) if how == 'at' else f'{-2**63}\t{2**63 - 1}'
        with open(f'{work}/tq.txt', 'w') as o: o.write(f'{e.application_id}\t{seg}\t{clock}\t{"fill" if fill else "gaps"}\t{keep}{"" if keep == "all" else f" {k}"}\n{when}\n' + '\t'.join(others) + '\n' + ''.join(f'{p}\t{c}\n' for p, c in cols))
        r = subprocess.run([exe, 'table', f'{work}/tq.txt', f'{work}/ta.bin', *ours], capture_output=True, text=True); assert r.returncode == 0, r.stderr
        mine += int(re.search(r'(\d+) us, open', r.stderr)[1]) / 1e6
        got = memoryview(open(f'{work}/ta.bin', 'rb').read()); m = int.from_bytes(got[:8], 'little'); times = np.frombuffer(got[8:8 + 8 * m], 'i8'); pos = 8 + 8 * m
        want = t[clock].cast(pa.int64()).to_numpy() if len(t) else np.array([], 'i8'); label = f'{name} #{n} {clock} {how} fill={fill} keep={keep} {cols[k] if keep != "all" else ""}'
        kinds[f'{how}{"+fill" if fill else ""}{"+" + keep if keep != "all" else ""}'] += 1
        # Asked for moments where none of these fields has a value, the server returns no rows, until any path with one is added.
        if how == 'at' and not len(want) and times.tolist() == at:
            args['using_index_values'] = {seg: pa.array(at, pa.int64()).cast(ty)}; more = d.filter_contents(paths).reader(**args).to_arrow_table(); shows = 0; p8 = pos + sum(8 + 9 * m for _ in others)
            for _ in cols: shows += int((np.frombuffer(got[p8:p8 + 4 * m], 'u4') != 0xFFFFFFFF).sum()); p8 += 4 * m + 8 + int.from_bytes(got[p8 + 4 * m:p8 + 4 * m + 8], 'little')
            if keep == 'all' and p8 == len(got) and not shows and sorted(more[clock].cast(pa.int64()).to_pylist()) == at and all(more[f'{p}:{c}'].null_count == m for p, c in cols): odd += 1; continue
        if len(want) != m or (want != times).any():
            bad += 1; x = sorted(set(want.tolist()) ^ set(times.tolist()))[:4]; print('  rows differ:', label, 'ours', m, 'theirs', len(want), 'such as', [(y, 'ours' if y in set(times.tolist()) else 'theirs') for y in x], some[:3]); continue
        rows += m
        for c in others:
            n8 = int.from_bytes(got[pos:pos + 8], 'little'); ok = np.frombuffer(got[pos + 8:pos + 8 + n8], 'u1') > 0; val = np.frombuffer(got[pos + 8 + n8:pos + 8 + 9 * n8], 'i8'); pos += 8 + 9 * n8
            w = t[c].cast(pa.int64()).combine_chunks() if m else pa.array([], pa.int64()); wv = np.asarray(w.is_valid()) if m else np.array([], bool); wn = np.asarray(w.fill_null(0)) if m else np.array([], 'i8'); cells += m
            if (wv != ok).any() or (wn[wv] != val[ok]).any(): bad += 1; i = int(np.nonzero((wv != ok) | (wv & ok & (wn != val)))[0][0]); print('  other clock differs:', label, c, 'row', i, 'time', int(times[i]), 'ours', ok[i] and int(val[i]), 'theirs', wv[i] and int(wn[i]))
        for p, c in cols:
            pick = np.frombuffer(got[pos:pos + 4 * m], 'u4'); pos += 4 * m; size = int.from_bytes(got[pos:pos + 8], 'little'); vals = bytes(got[pos + 8:pos + 8 + size]); pos += 8 + size; cells += m
            if not m: continue
            col = pa.concat_arrays(t[f'{p}:{c}'].chunks); real = np.asarray(col.is_valid()); shown = pick != 0xFFFFFFFF
            # Without filling, the server sometimes leaves out values that have no clock, and shows them again once an unrelated path is added.
            if (p, c) in fixed and not fill and shown.all() and not real.all():
                lost += 1; col = col.filter(pa.array(real)); o = []
                if len(col): plain(col.slice(0, 1), o)
                if o and b''.join(o) != vals: bad += 1; print('  fixed value differs:', label, p, c)
                continue
            if (shown != real).any(): bad += 1; i = int(np.nonzero(shown != real)[0][0]); print('  gap differs:', label, p, c, 'row', i, 'time', int(times[i]), 'ours', bool(shown[i]), 'theirs', bool(real[i])); continue
            # Ours stores each value once: compare it with the first row it shows on, then the repeats with that row.
            idx = np.nonzero(real)[0]; u, at0 = np.unique(pick[shown], return_index=True); src = idx[at0]; o = []
            assert (u == np.arange(len(u))).all() and int.from_bytes(vals[:8], 'little') == len(u), 'values nobody uses'
            plain(col.take(pa.array(src, pa.int64())), o)
            if b''.join(o) != vals:
                if all(once_more(p, c, src, col) == vals for _ in range(3)):
                    was = b''.join(o); x = next((i for i, (y, z) in enumerate(zip(was, vals)) if y != z), min(len(was), len(vals))); changed += 1
                    print('  RERUN CHANGED ITS ANSWER:', label, p, c, f'gave {len(was)} bytes, then three times our {len(vals)}, first different at {x}:', was[x:x + 16].hex(), 'then', vals[x:x + 16].hex()); continue
                bad += 1; print('  values differ:', label, p, c); continue
            again = np.setdiff1d(idx, src); back = src[pick[again]]
            if len(again) and not col.take(pa.array(again)).equals(col.take(pa.array(back))) and [str(x) for x in col.take(pa.array(again))] != [str(x) for x in col.take(pa.array(back))]: bad += 1; print('  repeats differ:', label, p, c)
        assert pos == len(got)
print(f'{name}: {count} tables, {rows} rows, {cells} cells, {bad} differ, {odd} tables skipped,{f' Rerun changed its answer {changed} times,' if changed else ''} {lost} fields with no clock left out by Rerun. Rerun {theirs_t:.2f} s, ours {mine:.2f} s. {dict(kinds)}'); sys.exit(bad > 0)
