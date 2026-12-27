"""Boils down what `layout.py`, `flips.py` and `unfinished.py` found to what the page needs.  demo.py LAYOUT.json FLIPS.json UNFINISHED.json MCAP_FLIPS.txt... OUT.json"""
import sys, json, re, collections
layout, flips, unfinished, *mcap, out = sys.argv[1:]; d = json.load(open(flips)); page = dict(reads=json.load(open(layout)), flips=dict(step=d['step'], sizes=d['sizes']), plug={})
short = lambda s: re.sub(r'Failed to (load chunks from|read RRD file at) \S+ ?:? ?', '', s).strip()[:90]
tidy = lambda v: float(f'{v:.13g}') if isinstance(v, float) else (lambda t: t[:46])(str(v))
for who in ('rrd', 'slab'):
    L = [r for r in d['flips'] if r['which'] == who]; said = []; rows = []
    for r in L:
        t = f"{r['path']} {r['column']}" if r['kind'] == 'wrong' else r.get('path', '') if r['kind'] == 'missing' else short(r.get('said', '')) if who == 'rrd' else ''
        if t not in said: said.append(t)
        rows.append([r['at'], 'wrong missing error fine'.split().index(r['kind']), said.index(t)] + ([r.get('row', 0), r.get('count', 0), *([tidy(r['was']), tidy(r['now'])] if 'was' in r else [])] if r['kind'] == 'wrong' else []))
    page['flips'][who] = dict(said=said, rows=rows); kinds = collections.Counter({'VideoStream:sample': 'video', 'Scalars:scalars': 'readings', 'message_log_time': 'times', 'rerun.controls.RowId': 'row ids'}.get(r['column'], r['column']) for r in L if r['kind'] == 'wrong'); page['flips'][who]['kinds'] = kinds; print(kinds, who, len(L), collections.Counter(r['kind'] for r in L), len(said))
M = collections.defaultdict(collections.Counter)
for f in mcap:
    for l in open(f):
        _, how, *q = l.rstrip('\n').split('\t')
        for x in q: k, n = x.rsplit(' ', 1); M[how][k] += int(n)
page['flips']['mcap'] = M; print({k: dict(v) for k, v in M.items()})
for r in json.load(open(unfinished)): page['plug'].setdefault(r['kind'], []).append([r['size'], r['read']])
json.dump(page, open(out, 'w'), separators=(',', ':'))
