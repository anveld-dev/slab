"""Does `rerun rrd verify` notice? The same damaged files that `flips.py` read. verify.py SMALL.rrd FLIPS.json WORK, with a Python that has rerun-sdk"""
import sys, os, json, re, subprocess, concurrent.futures as cf
rrd, flips, work = sys.argv[1:4]; b = open(rrd, 'rb').read(); d = json.load(open(flips)); F = [r for r in d['flips'] if r['which'] == 'rrd']
def some(part):
    names = []
    for k in part: c = bytearray(b); c[F[k]['at']] ^= 1 << F[k]['bit']; n = f'{work}/v{k}.rrd'; open(n, 'wb').write(c); names.append(n)
    p = subprocess.run([sys.executable, '-m', 'rerun', 'rrd', 'verify'] + names, capture_output=True, text=True, env={**os.environ, 'NO_COLOR': '1'}); said = p.stdout + p.stderr
    for n in names: os.remove(n)
    return [(k, f'v{k}.rrd' in said) for k in part], said[-400:]
print(some([0])[1]); print(some([1997 // 2])[1])
with cf.ThreadPoolExecutor(5) as pool: R = list(pool.map(some, [range(i, min(i + 50, len(F))) for i in range(0, len(F), 50)]))
for part, _ in R:
    for k, hit in part: F[k]['verify'] = hit
json.dump(d, open(flips, 'w')); import collections; print(collections.Counter((r['kind'], r['verify']) for r in F)); print(R[3][1])
