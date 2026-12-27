"""Our files against .rrd: size, one field, everything, tables and video, with Rerun's own Rust crates on the other side.

    race.py SLAB RERUN_NATIVE WORKDIR FILE.rrd PATH COMPONENT CLOCK [prepare]

Build RERUN_NATIVE with `cargo build --release` in native/. Every file is read once first, so the OS has it in
memory. Each time includes opening the file (except video jumps, where it's already open) and is the middle of 7
goes, or fewer for slow tables. Both sides use one thread. Rerun gets its best time over the original file and the
one from `rerun rrd optimize`, and over reading by index or front to back. For tables, Rerun stays running between goes and ours
is started fresh each time, which costs us a little. `prepare` only makes the files, so that can be done at the
same time for several recordings. Nothing else should run while timing."""
import sys, os, random, subprocess, numpy as np, pyarrow as pa, rerun.chunk as rc
exe, native, work, path, ent, comp, clock = sys.argv[1:8]; name = os.path.basename(path)[:-4]; at = lambda s: f'{work}/{name}{s}'
run = lambda *a: subprocess.run([str(x) for x in a], check=True, capture_output=True, text=True)
ours, tidy, best = at('.slab'), at('.tidy.slab'), at('.best.rrd'); rec = rc.RrdReader(path).recordings()[0]; tops = ('every moment', 'gaps filled', '1,000 moments')

def questions():
    random.seed(7); ents, clocks, video = {}, {}, {}
    for c in rc.RrdReader(path).store(store=rec).stream():
        b = c.to_record_batch(); times = {}
        for i, f in enumerate(b.schema):
            m = {k.decode(): v.decode() for k, v in (f.metadata or {}).items()}
            if m.get('rerun:kind') == 'index': times[m['rerun:index_name']] = b.column(i).cast(pa.int64()).to_numpy()
            elif m.get('rerun:kind') == 'data': ents.setdefault(c.entity_path, set()).add(m.get('rerun:component', f.name))
        for k, v in times.items():
            clocks.setdefault(k, []).append(v)
            if 'VideoStream:sample' in ents.get(c.entity_path, ()): video.setdefault((c.entity_path, k), []).append(v)
    main = max(clocks, key=lambda k: sum(map(len, clocks[k]))); v = np.unique(np.concatenate(clocks[main])); paths = sorted(p for p in ents if not p.startswith('/__'))
    moments = sorted({int(x) for x in np.linspace(v[0], v[-1], 1000).astype('i8')}); every = f'{-2**63}\t{2**63 - 1}'
    for k, (n, fill, when) in enumerate(((5, 'gaps', every), (5, 'fill', every), (12, 'fill', 'at\t' + '\t'.join(map(str, moments))))):
        some = random.sample(paths, min(n, len(paths)))
        open(at(f'.table{k}.txt'), 'w').write(f'{rec.application_id}\t{rec.recording_id}\t{main}\t{fill}\tall\n{when}\n\n' + ''.join(f'{p}\t{c}\n' for p in some for c in sorted(ents[p])))
    jumps = [f'{rec.application_id}\t{rec.recording_id}\t{p}\t{k}\t{int(random.choice(t))}' for (p, k), t in ((x, np.concatenate(y)) for x, y in sorted(video.items())) for _ in range(300 // len(video) + 1)]
    random.shuffle(jumps); open(at('.jumps.txt'), 'w').write('\n'.join(jumps))

if not all(os.path.exists(x) for x in (best, at('.jumps.txt'))): run(sys.executable, '-m', 'rerun', 'rrd', 'optimize', path, '-o', best); questions()
if sys.argv[-1] == 'prepare' or not os.path.exists(tidy): run(exe, 'import', path, ours); run(exe, 'tidy', ours, tidy)
if sys.argv[-1] == 'prepare': sys.exit()
for x in (path, best, ours, tidy): open(x, 'rb').read()
lines = lambda out: [[float(x) for x in l.split('\t')] for l in out.splitlines()]; row = lambda what, r, o, unit: print(f'{name:10} {what:22}{r:>10.2f}{o:>10.2f} {unit:3} {"ours by" if o < r else "RERUN by"} {max(r, o) / min(r, o):.1f}x')
mb = [os.path.getsize(x) / 1e6 for x in (path, best, ours)]; row('size', min(mb[:2]), mb[2], 'MB')
a, b = (lines(run(native, 'time', x, ent, comp).stdout)[0] for x in (path, best)); o = [int(x) for x in run(exe, 'time', ours, rec.application_id, rec.recording_id, ent, comp, clock).stdout.split('kept')[0].split()]
assert a[4] == b[4] == o[3], (a, b, o); row('one field', min(a[1], b[1]), (o[0] + o[1]) / 1e3, 'ms'); row('everything', min(a[2], b[2]), o[2] / 1e3, 'ms')
asked = [at(f'.table{k}.txt') for k in range(3)]; a, b = (lines(run(native, 'table', x, *asked).stdout) for x in (path, best))
for k, q in enumerate(asked):
    got = [run(exe, 'table', q, at('.out'), ours).stderr.replace(',', '').split() for _ in range(7)]; t = sorted(int(g[g.index('us') - 1]) + int(g[g.index('open') + 1]) for g in got)[3] / 1e3
    assert a[k][1] == b[k][1] == int(got[0][0]), (a[k], b[k], got[0]); row(f'table, {tops[k]}', min(a[k][0], b[k][0]), t, 'ms')
if os.path.getsize(at('.jumps.txt')):
    for _ in range(2): r = lines(run(native, 'clips', best, at('.jumps.txt')).stdout)[0]; o = run(exe, 'clips', at('.jumps.txt'), at('.out'), tidy).stderr.replace(',', '').split()      # the first go warms up
    assert r[3] == int(o[o.index('frames') - 1]), (r, o); us = [int(o[i - 1]) for i, w in enumerate(o) if w == 'us']; row('video jump, half', r[0], us[0], 'us'); row('video jump, 99%', r[1], us[1], 'us')
