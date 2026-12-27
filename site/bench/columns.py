"""What a few real columns cost in each file, and some of their values, for the page to pack before your eyes.

    columns.py SMALL.rrd SMALL.slab OUT.json      (needs lz4, zstandard, xxhash, crc32c, pyarrow, numpy)

A column's cost in the .rrd is every byte of the chunk's LZ4 stream that made one of its bytes (`walk.py`). In the .slab
it's the column's body and its entry in the block's directory, checksums included."""
import sys, json, struct, base64, numpy as np, pyarrow as pa, rrd, walk, slabfile as s
theirs, ours, out = sys.argv[1:4]; b = open(theirs, 'rb').read(); ms, _ = rrd.messages(b); chunks = {}
for m in ms:
    if m['kind'] != 2: continue
    raw = rrd.unpack(b, m); z = b[m['pay'][0]:m['pay'][1]]; base = pa.py_buffer(raw); r = pa.ipc.open_stream(pa.BufferReader(base)).read_next_batch(); p = r.schema.metadata.get(b'rerun:entity_path', b'').decode()
    cost = walk.walk(z, len(raw))[1] if m['comp'] == 2 else np.ones(len(raw)); cols = {}
    for f, c in zip(r.schema, r.columns): q = [(x.address - base.address, x.size) for x in c.buffers() if x is not None]; cols[f.name] = dict(arrow=sum(n for _, n in q), file=float(sum(cost[a:a + n].sum() for a, n in q)), values=raw[q[-1][0]:q[-1][0] + q[-1][1]], cost=cost[q[-1][0]:q[-1][0] + q[-1][1]])
    chunks.setdefault(p, []).append(dict(rows=r.num_rows, size=m['pay'][1] - m['pay'][0], full=len(raw), lz4=m['comp'] == 2, cols=cols))
f = open(ours, 'rb').read(); fr, L = s.front(f); bs = s.blocks(L, fr); ss = s.described(L, bs, fr); blocks = {}
for m in bs:
    if m['kind'] == 'data': d = s.data(L, m, ss[struct.unpack_from('<I', L, m['at'] + 40)[0]]); d['size'] = m['end'] - m['at']; d['m'] = m; blocks.setdefault(d['path'], []).append(d)
for p in ('/right/arm/state/q', '/top-camera'):
    for c in chunks[p]:
        print(p, c['rows'], 'rows', c['full'], '->', c['size'], 'lz4' if c['lz4'] else 'as it is')
        for n, x in c['cols'].items(): print('   rrd ', n, x['arrow'], '->', round(x['file']))
    for d in blocks[p]:
        print(p, d['rows'], 'rows', d['size'], 'directory', d['m']['dir'])
        for r in d['runs']: print('   slab', r['name'], r['kind'], r['how'], r['n'], 'x', r['w'], '->', r['size'], 'entry', r.get('stop', 0) and r['stop'] - r['at'], 'sums', len(r.get('sums', ())), {k: r[k] for k in ('a', 'b') if k in r}, 'keeps', L[r['from'] + r['size'] - 1] if 'SPLIT' in r['how'] else '')

# 512 bytes of each, as they lie in memory, and how much of every byte ended up in each file
def find(name, path, col, ours_, at):
    c = max(chunks[path], key=lambda c: c['rows'])['cols'][col]; d = max(blocks[path], key=lambda d: d['rows'])
    mine = [r for r in d['runs'] if r['name'] in ours_ or any(r['name'].startswith(o + '.') for o in ours_)]
    return dict(at=at, arrow=c['arrow'], rrd=round(c['file']), slab=sum(r['size'] + (r['stop'] - r['at'] if 'stop' in r else 0) for r in mine), how=[f"{r['name']} {r['how']}" for r in mine]), c, mine
def cut(x, values, theirs, mine):
    at = x['at']; x['bytes'] = base64.b64encode(bytes(values[at:at + 512])).decode()
    for k, v in (('inrrd', theirs), ('inslab', mine)):
        if v is not None: x[k] = [min(8, round(float(q) * 8)) for q in v[at:at + 512]]; print('  ', k, 'these 512 bytes', round(float(np.sum(v[at:at + 512]))), 'as many of the whole column would be', round(x['rrd' if k == 'inrrd' else 'slab'] / x['arrow'] * 512))
    return x
page = {}
x, c, mine = find('clock', '/right/arm/state/q', 'message_log_time', ['message_log_time'], 1200 * 8); t = np.frombuffer(c['values'], '<i8'); r = mine[0]; assert r['how'] == 'CLOCK'
z = L[r['from']:r['from'] + r['size']]; first, many = x['at'] // 8, 64; g = first // 128; assert (first + many - 1) // 128 == g      # 128 values share a line, and these are all on the same one
start, step, scale, wide = struct.unpack_from('<qqIB', z, 21 * g); body = 21 * -(-r['n'] // 128) + sum(16 * z[21 * k + 20] for k in range(g)); bits = int.from_bytes(z[body:body + 16 * wide], 'little')
codes = [bits >> k * wide & (1 << wide) - 1 for k in range(first - 128 * g, first - 128 * g + many)]; assert [start + (first - 128 * g + k) * step + v * scale for k, v in enumerate(codes)] == t[first:first + many].tolist(), 'unpacked differently'
x.update(wide=wide, codes=codes, step=step, scale=scale); page['clock'] = cut(x, c['values'], c['cost'], None)
x, c, _ = find('ids', '/right/arm/state/q', 'rerun.controls.RowId', ['row time', 'row count'], 1200 * 16); page['ids'] = cut(x, c['values'], c['cost'], np.zeros(len(c['values'])))
x, c, mine = find('joint', '/right/arm/state/q', 'Scalars:scalars', ['Scalars:scalars'], 0); r = mine[-1]; body = L[r['from']:r['from'] + r['size'] - 1]; planes, cost = np.frombuffer(s.lz4.block.decompress(body, uncompressed_size=r['n'] * 8), 'u1'), walk.walk(body, r['n'] * 8)[1]
assert planes.reshape(8, -1).T.tobytes() == bytes(c['values']), 'regrouped differently'; cost = cost.reshape(8, -1).T.ravel()
def far(a): return abs(c['cost'][a:a + 512].mean() - c['cost'].mean()) + abs(cost[a:a + 512].mean() - cost.mean())
x['at'] = min(range(0, len(cost) - 512, 48), key=far); page['joint'] = cut(x, c['values'], c['cost'], cost)      # where the arm moves as much as it does on average
x, c, _ = find('camera', '/top-camera', 'VideoStream:sample', ['VideoStream:sample'], 200000); one = np.ones(len(c['values'])); page['camera'] = cut(x, c['values'], one, one)
for k, v in page.items(): print(k, v['at'], v['arrow'], v['rrd'], v['slab'], v['how'], v.get('wide'), v.get('step'), v.get('scale'))
json.dump(page, open(out, 'w'), separators=(',', ':'))
