"""Is every benchmark number on the page and in `results.json` the one in the round files? Works them all out again, without `sum.py`.

    onpage.py ROUND.json...

It opens the page in Chrome (`../check/chrome.mjs`), presses every tab and every box, and compares what's printed."""
import sys, os, json, subprocess, statistics, decimal
here = os.path.dirname(os.path.abspath(__file__)); D = {}
for f in sys.argv[1:]:
    for k, who in json.load(open(f)).items():
        if k != 'frames':
            for w, v in who.items(): D.setdefault(k, {}).setdefault(w, []).extend(v)
CODE = '''const $ = (q, e = document) => e.querySelector(q), $$ = (q, e = document) => [...e.querySelectorAll(q)], T = e => e.textContent
const charts = e => $$('.chart', e).map(c => [T($('h4', c)), ...$$('.bar', c).map(b => T($('b', b))), T($('p', c))]), out = { score: {}, bars: {}, write: charts($('#write')), text: $$('#loses .point, #write .disk').map(T), fast: T($('#write .point')), beats: {}, loses: $$('#loses tbody tr').map(r => $$('th, td', r).map(T)) }
for (const t of $$('#score .tabs button')) { t.click(); out.beats[T(t)] = T($('#score .point .now')); out.score[T(t)] = $$('#score [role=gridcell]').map(b => { b.click(); return [b.className, b.firstChild.textContent, T($('#score .say b')), $$('#score strong').map(T)] }) }
for (const t of $$('#bars .tabs button')) { t.click(); out.bars[T(t)] = charts($('#bars')) }
return out'''
got = json.loads(subprocess.run(['node', f'{here}/../check/chrome.mjs', 'run', '1440x900', CODE], capture_output=True, text=True, check=True).stdout)
NAME = dict(quad_raw='drone', px4a_raw='PX4 log', rerobot1='small arm', libero='simulated arm', nuscenes='car', abc='two arms', hiw='humanoid'); FILM = {'Big_Buck_Bunny_1080_10s_av1': 'Bunny 10 s AV1', 'Big_Buck_Bunny_1080_1s_h264_nobframes': 'Bunny 1 s H.264', 'Big_Buck_Bunny_1080_1s_h265_nobframes': 'Bunny 1 s H.265', 'Big_Buck_Bunny_1080_1s_vp8': 'Bunny 1 s VP8', 'Big_Buck_Bunny_1080_1s_vp9': 'Bunny 1 s VP9', 'Sintel_1080_10s_av1': 'Sintel 10 s AV1', 'abc': 'two arms'}
seen = bad = 0
def same(what, want, have):
    global seen, bad
    seen += 1
    if want != have: bad += 1; print('WRONG', what, 'should be', want, 'and is', have)
def to(x, d): return f"{decimal.Decimal(repr(x)).quantize(decimal.Decimal(1).scaleb(-d), decimal.ROUND_HALF_UP):,}"      # halves go up, as in a browser
def pr(x): return to(x, 2 if x < 9.995 else 1 if x < 99.95 else 0)
mb = lambda b: to(b / 1e6, 2 if b < 99.995e6 else 1)
UP = lambda k: k.endswith('rows/s')
def at(key, w, k):      # the best, middle or worst round
    v = sorted(D[key][w], reverse=UP(key)); return v[0] if k == 0 else statistics.median(v) if k == 1 else v[-1]
def best(key, them, k):
    if key.startswith('tables|'):      # three added up. An .rrd gets the better file for each of the three
        T = [f'table {i}|{key[7:]}' for i in range(3)]; them = [w for w in them if w in D[T[0]]]; rrd = [w for w in them if w.startswith('rrd')]
        return round(min([sum(at(t, w, k) for t in T) for w in them if w not in rrd] + ([sum(min(at(t, w, k) for w in rrd) for t in T)] if rrd else [])), 3)
    return (max if UP(key) else min)(at(key, w, k) for w in them if w in D[key])
RRD = ['rrd as recorded', 'rrd optimized', 'rrd fields', 'rrd list', 'rrd columns']; SIDE = {'.rrd': RRD, **{k: [w, f'{w}, C++', f'{w}, Rust'] for k, w in (('MCAP', 'mcap zstd'), ('MCAP, uncompressed', 'mcap plain'), ('LZ4', 'mcap lz4'))}}
def pair(key, side, k):
    ours = best(key, ['slab', 'slab to the OS'], k)
    if key.startswith('jump') and key.endswith('|abc') and side != '.rrd': return ours, best(key.replace('jump', 'own clock'), SIDE[side], k)
    return ours, best(key, SIDE[side], k)
def verdict(key, side):
    a, b = pair(key, side, 0); c, d = pair(key, side, 1); r = max(a, b) / min(a, b)
    if key.startswith('size'): return ('win1' if a < b else 'lose' if a > b else 'same'), r
    wins = (lambda x, y: x > y) if UP(key) else (lambda x, y: x < y)
    return ('same' if r < 1.1 or wins(a, b) != wins(c, d) else 'win1' if wins(a, b) else 'lose'), r
def show(key, x):
    m = key.split('|')[0]
    if m == 'size': return mb(x)
    if UP(m): return f'{x / 1e6:.2f}'
    if m.endswith('memory'): return to(x, 0)
    return pr(x / 1e3 if m.endswith(('cpu ns', 'call half', 'call 99')) else x)
unit = lambda m: ' MB' if m == 'size' or m.endswith(('memory', 'file')) else 'M' if UP(m) else ' µs' if m.startswith(('value', 'jump')) else ' ms'
FOUR = ['slab', '.rrd', 'MCAP', 'MCAP, uncompressed']; four = lambda key: [show(key, pair(key, '.rrd', 0)[0])] + [show(key, pair(key, s, 0)[1]) for s in FOUR[1:]]
ROWS = ['size', 'one field', 'everything', 'value half', 'tables']
for side, cells in got['score'].items():
    for (m, n), c in zip([(m, n) for m in ROWS for n in NAME], cells, strict=True):
        key = f'{m}|{n}'; how, r = verdict(key, side); x = 'draw' if how == 'same' else (f'{r:.2f}' if r < 1.095 else to(round(r, 6), 1) if r < 9.95 else f'{r:,.0f}') + 'x'
        same((side, key), [how, x, [v + unit(m) for v in four(key)]], [c[0], c[1], c[3]])
        if how != 'same': same((side, key, 'said'), True, x in c[2] and NAME[n] in c[2])
for side, said in got['beats'].items(): same((side, 'beats'), f"Slab beats {'uncompressed MCAP' if ',' in side else side} in {sum(verdict(f'{m}|{n}', side)[0] == 'win1' for m in ROWS for n in NAME)} of {len(ROWS) * len(NAME)} tests.", said)
ORDER = ['size', 'one field', 'everything', 'tables', 'value half', 'value 99', 'jump half', 'jump 99']
for n, name in NAME.items():
    for m, c in zip(ORDER[:8 if n == 'abc' else 6], got['bars'][name], strict=True):
        same((name, m), [v + unit(m) for v in four(f'{m}|{n}')], c[1:5])
safe = 'slab forced to disk'; plain = 'MCAP, uncompressed'; rate = lambda w, k, how='row': show(f'{how} rows/s', at(f'{how} rows/s', w, k)) + 'M'
for (k, how), c in zip([(k, h) for k in ('rows/s', 'memory') for h in ('row', 'batch')], got['write'], strict=True):
    want = [v + unit(k) for v in four(f'{how} {k}')]
    if k == 'rows/s': want.insert(1, rate(safe, 0, how))
    same(c[0], want, c[1:-1])
said = ' '.join(got['text']); one = lambda key, w: D[key][w][0]; grown = [one(f'size|{n}', 'mcap plain') / one(f'size|{n}', 'slab') for n in NAME]
for x in (f"batches got {rate(safe, 1, 'batch')} instead of {rate('slab to the OS', 1, 'batch')} in the middle round, and {rate(safe, 2, 'batch')} in the worst", f'{min(grown):.1f} to {max(grown):.1f} times the size'): same(x, True, x in said)
b = max((best('batch rows/s', SIDE[s], 0), s) for s in SIDE); r = verdict('batch rows/s', b[1])[1]; near = max((best('row rows/s', SIDE[s], 0), s) for s in SIDE)[1]
same('recording, the point', f"In batches, Slab records {to(round(r, 6), 1)}x faster than the next best. One row at a time, it’s {'a draw with' if verdict('row rows/s', near)[0] == 'same' else '?'} {'uncompressed MCAP' if near == plain else near}.", got['fast'])
# The table of losses: every main test that Slab loses against anything has to be there, and nothing else
by = lambda r: (f'{r:.2f}' if r < 1.095 else to(round(r, 6), 1) if r < 9.95 else f'{r:,.0f}') + 'x'; want = []
for m, what in (('value half', 'Reading one value'), ('everything', 'Reading everything'), ('one field', 'Reading one field'), ('tables', 'Three tables'), ('jump half', 'Video jumps'), ('size', 'File size')):
    on = FILM if m == 'jump half' else NAME
    for side in ('.rrd', 'MCAP', plain):
        l = [r for how, r in (verdict(f'{m}|{n}', side) for n in on) if how == 'lose']
        if l: want.append([what, side, f"Up to {by(max(l))}, on {'all' if len(l) == len(on) else f'{len(l)} of'} {len(on)} {'videos' if on is FILM else 'recordings'}"])
least = {h: [show('row memory', x) for x in pair(f'{h} memory', 'MCAP', 0)] for h in ('row', 'batch')}; same('memory', ['lose'] * 2, [verdict(f'{h} memory', 'MCAP')[0] for h in least])
want.append(['Memory while recording', 'MCAP', f"{least['row'][1]} MB against {least['row'][0]}, or {least['batch'][1]} MB against {least['batch'][0]} in batches"])
how = verdict('row rows/s', plain)[0]; a, b = (show('row rows/s', x) + 'M' for x in pair('row rows/s', plain, 0))
if how != 'win1': want.append(['Recording single rows', plain, 'A draw to disk. MCAP wins when writing to memory' if how == 'same' else f'{b} rows a second against {a}'])
for h in ('row', 'batch'): same(f'{h}, not a win against', [plain] if h == 'row' and how != 'win1' else [], [x for x in ('.rrd', 'MCAP', plain) if verdict(f'{h} rows/s', x)[0] != 'win1'])
same('what Slab loses at', want, got['loses'])
# The page only shows some of results.json. The rest of it: every round of every number, and who won
FILE = json.load(open(f'{here}/../data/results.json')); found = set()
for m, each in FILE['numbers'].items():
    for n, who in each.items():
        key = m if n == 'log' else f'{m}|{n}'; found.add(key)
        for w, v in who.items():
            want = [best(key, [w], k) if m == 'tables' else at(key, w, k) for k in range(3)]; have = v if isinstance(v, list) else [v] * 3
            same((key, w, want, have), True, all(abs(a - b) <= max(.002, abs(a) * 1e-6) for a, b in zip(want, have, strict=True)))
        if m != 'tables': same((key, 'who was measured'), set(D[key]), set(who))
same('missing from results.json', set(), set(D) - found); same('at least seven rounds', True, FILE['rounds'][0] >= 7)
for m, each in FILE['against'].items():
    for n, sides in each.items():
        for side, v in sides.items(): same((m, n, side), verdict(m if n == 'log' else f'{m}|{n}', {'rrd': '.rrd', 'mcap': 'MCAP', 'plain': plain, 'lz4': 'LZ4'}[side])[0].rstrip('1'), v[0])
print(f'{seen} checks, {bad} wrong')
sys.exit(bad > 0)
