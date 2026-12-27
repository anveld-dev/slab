"""Recording a flight log to a file, in turns with Rerun's own Rust and C++ libraries:
python record.py SLAB RERUN_NATIVE RERUN_CPP FOLDER REPEATS ROUNDS LOG.bin... [-- label=OTHER_SLAB...]
LOG.bin comes from export.py, RERUN_CPP is built from cpp/. The log is written REPEATS times over, an hour apart, or a third or a
tenth of that for Rerun's slow ways. Rerun can log a row as a list of numbers or with a field for each, and the first is quicker.
Ours also puts everything safely on the disk every 100 ms, and those times include that. Rerun leaves it to the OS."""
import os, random, re, statistics as st, subprocess as sp, sys
a = sys.argv[1:]
others = dict(x.split('=', 1) for x in a[a.index('--') + 1:]) if '--' in a else {}
exe, rust, cpp, folder, repeats, rounds, *logs = a[:a.index('--')] if '--' in a else a
for log in logs:
    ways = {}
    less = {'list': max(1, int(repeats) // 3), 'fields': max(1, int(repeats) // 10), 'columns': int(repeats)}
    for what, how in ('row, as a list', 'list'), ('row, by field', 'fields'), ('batches', 'columns'):
        ways[f'Rerun Rust, {what}'] = [rust, 'record', log, f'{folder}/rust.{how}.rrd', how, str(less[how]), '0']
        ways[f'Rerun C++, {what}'] = [cpp, log, f'{folder}/cpp.{how}.rrd', how, str(less[how])]
    for label, x in {'Slab': exe, **others}.items():
        for what in 'row', 'batch': ways[f'{label}, {what}'] = [x, 'log', log, f'{folder}/{label}.{what}.slab', what, repeats]
    got = {k: [] for k in ways}
    # The Rust one uses mimalloc, which asks Linux for huge pages. Finding them can take longer than all the rest when
    # memory is in pieces: up to 8 times slower here. It made no difference to reading or packing.
    env = {**os.environ, 'MIMALLOC_ALLOW_THP': '0'}
    for _ in range(int(rounds)):
        for k in random.sample(list(ways), len(ways)):
            p = sp.run(ways[k], capture_output=True, text=True, env=env); said = p.stdout + p.stderr
            if p.returncode: sys.exit(f'{k}: {said[-800:]}')
            speed = re.search(r'rows_s=(\d+)', said) or re.search(r'\t(\d+) rows/s', said)
            work = re.search(r'cpu_ns_row=(\d+)', said) or re.search(r'\t(\d+) ns of processor', said)
            rows = int(re.search(r'\brows=(\d+)', said)[1]) if ways[k][1] == 'log' else int(re.search(r'\t(\d+) rows\t', said)[1])
            out = next(x for x in ways[k] if x.endswith(('.rrd', '.slab')))
            got[k].append((int(speed[1]) / 1e6, int(work[1]), os.path.getsize(out) / rows))
    print(os.path.basename(log))
    for k, v in got.items():
        print(f'  {k:28} {st.median(x[0] for x in v):6.2f}M rows/s, best {max(x[0] for x in v):6.2f}M, {st.median(x[1] for x in v):6.0f} ns of processor time a row, {v[0][2]:5.1f} bytes a row', flush=True)
