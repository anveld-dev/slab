"""Where everything is in both files, a letter for each dot, with the reads that `reads.py` saw on top.

    layout.py RECORDINGS READS.json OUT.json

c is a camera's pictures or video, l lidar and radar, n numbers, i the index and descriptions, o anything else. Both files
of a question are drawn at the same number of bytes a dot. A dot gets the letter that most of its bytes have."""
import sys, os, json, struct, numpy as np, pyarrow as pa, rrd, slabfile as s
home, reads, out = sys.argv[1:4]; R = json.load(open(reads)); KIND = 'nclio'
FOLDER = dict(frame='abc', joint='abc', sweep='nuscenes', gyro='quad_raw', photo='hiw')
def kind(path, size, rows):
    p = path.lower()
    if p.startswith(('/__', '/view', '/container', '/blueprint', '/viewport')) or p == '': return 'o'
    if size < 20000: return 'n'
    if 'lidar' in p or 'radar' in p: return 'l'
    if 'cam' in p: return 'c'
    return 'n'
def of_rrd(b):
    got = []; ms, end = rrd.messages(b)
    for m in ms:
        k = 'i'
        if m['kind'] == 2: r = pa.ipc.open_stream(rrd.unpack(b, m)); p = r.schema.metadata.get(b'rerun:entity_path', b'').decode(); k = kind(p, m['end'] - m['at'], 0)
        got.append((m['at'], m['end'], k))
    return got
def of_slab(f):
    fr, L = s.front(f); logical = [(m['at'], m['end'], kind(fr['schemas'][struct.unpack_from('<I', L, m['at'] + 40)[0]]['path'], m['end'] - m['at'], 0)) for m in s.blocks(L, fr)]
    got = [(0, fr['index'], 'i'), (fr['spare'], fr['size'], 'i')] + [(at, at + l, 'n') for at, l, *_ in fr['packs']]; j = 0
    for p, l, lo in sorted(fr['bodies'], key=lambda x: x[2]):
        while logical[j][1] <= lo: j += 1
        i = j
        while i < len(logical) and logical[i][0] < lo + l: a, z, k = logical[i]; got.append((p + max(a, lo) - lo, p + min(z, lo + l) - lo, k)); i += 1
    return got
def dots(size, spans, per):
    n = -(-size // per); w = np.zeros((n, len(KIND)))
    for a, z, k in spans:
        for d in range(a // per, (z - 1) // per + 1): w[d, KIND.index(k)] += min(z, (d + 1) * per) - max(a, d * per)
    return ''.join(KIND[k] for k in w.argmax(1))
def runs(t):
    o = []
    for c in t:
        if o and o[-1][0] == c: o[-1][1] += 1
        else: o.append([c, 1])
    return ''.join(f'{c}{n}' for c, n in o)
res = {}; seen = {}
for q, folder in FOLDER.items():
    best = min((w for w in R[q] if w != 'slab'), key=lambda w: R[q][w]['bytes']); per = -(-R[q][best]['size'] // 3600); e = dict(per=per)
    for who, name, fn in (('rrd', 'a.rrd' if 'recorded' in best else 'b.rrd', of_rrd), ('slab', 's.slab', of_slab)):
        key = (folder, name)
        if key not in seen: b = open(f'{home}/{folder}/{name}', 'rb').read(); seen[key] = (len(b), fn(b))
        size, spans = seen[key]; x = R[q][best if who == 'rrd' else 'slab']; assert size == x['size'], (q, who, size, x['size'])
        # An .rrd takes three reads to open. Slab's index is at the front, and mostly comes with the first read.
        n = 3 if who == 'rrd' else sum(at < s.catalog(open(f'{home}/{folder}/{name}', 'rb').read())['index'] for at, _ in x['reads']); opening, rest = x['reads'][:n], x['reads'][n:]
        e[who] = dict(size=size, dots=runs(dots(size, spans, per)), open=opening, answer=rest, opened=sum(l for _, l in opening), answered=sum(l for _, l in rest), kinds={k: sum(z - a for a, z, kk in spans if kk == k) for k in KIND})
    res[q] = e; print(q, best, per, {w: (e[w]['size'], e[w]['opened'], e[w]['answered'], len(e[w]['dots']), e[w]['kinds']) for w in ('rrd', 'slab')})
json.dump(res, open(out, 'w'), separators=(',', ':')); print(os.path.getsize(out))
