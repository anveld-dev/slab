"""How fast recordings are packed, on one thread, from memory to memory, in turns with Rerun's own Rust code:
python encode.py SLAB RERUN_NATIVE FOLDER ROUNDS NAMES... [-- label=OTHER_SLAB...]
FOLDER has NAME.rrd and NAME.slab for each. "live" is how recordings are packed while they're made, and "small" is how
imports and `tidy` do it. Prints the best and the middle go in milliseconds, and the size it came to. MB/s is of unpacked values."""
import random, statistics as st, subprocess as sp, sys
a = sys.argv[1:]
others = dict(x.split('=', 1) for x in a[a.index('--') + 1:]) if '--' in a else {}
exe, rerun, folder, rounds, *names = a[:a.index('--')] if '--' in a else a
ways = {'rerun': (rerun, 'rrd', '')}
for label, x in {'': exe, **others}.items():
    for name, depth in ('live', '1'), ('small', '64'): ways[f'{label} {name}'.strip()] = (x, 'slab', depth)
print(f'{"":9} {"MB in":>6}' + ''.join(f' | {w:^31}' for w in ways))
for n in names:
    took, size, raw = {w: [] for w in ways}, {}, 0
    for _ in range(int(rounds)):
        for w in random.sample(list(ways), len(ways)):
            x, kind, depth = ways[w]
            out = sp.run([x, 'encode', f'{folder}/{n}.{kind}', '3' if depth == '64' else '8'] + ([depth] if depth else []), capture_output=True, text=True, check=True).stdout.split()
            if kind == 'slab': raw = int(out.pop(0))
            size[w] = int(out[0]) / 1e6
            took[w] += [float(t) for t in out[2:]]      # the first go is for warming up
    print(f'{n:9} {raw / 1e6:6.1f}' + ''.join(f' | {min(took[w]):6.1f} {st.median(took[w]):6.1f} {raw / 1e3 / min(took[w]):4.0f}MB/s {size[w]:7.2f}MB' for w in ways), flush=True)
