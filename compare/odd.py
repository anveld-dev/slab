"""Hand-made `.rrd` files with things in them that are allowed but rare, or that Rerun refuses.

    odd.py SLAB WORKDIR BIG.rrd...

Each file is read by Rerun and by our importer, and either both refuse it or every value matches. What we
accept is also turned back into an `.rrd` and read again, which should change nothing.
The BIG files are joined end to end, cut short, and so on. They must come from the same version of Rerun
as its reader: it upgrades screen layouts from older ones as it reads, and those then count as wrong."""
import warnings; warnings.simplefilter('ignore')
import sys, os, struct, subprocess, itertools, numpy as np, pyarrow as pa, rerun as rr, rerun.chunk as rc
sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
from same import ours, theirs, loaded; from rrd import fields, frames, chunks; from rrd_back import whole as boiled
exe, work, big = sys.argv[1], sys.argv[2], sys.argv[3:]; os.makedirs(work, exist_ok=True); bad = 0; done = 0

def var(i): return bytes([i]) if i < 128 else bytes([128 + i % 128]) + var(i // 128)
def field(n, v): return var(n * 8) + var(v) if isinstance(v, int) else var(n * 8 + 2) + var(len(v)) + bytes(v)
def pack(m): return b''.join(field(k, v) for k, v in m.items())
def msg(k, b): return struct.pack('<QQ', k, len(b)) + b

with rr.RecordingStream('odd', recording_id='odd') as rec:
    rec.save(f'{work}/base.rrd'); rr.set_time('t', sequence=5, recording=rec); rr.log('/x', rr.AnyValues(v=[1, 2, 3]), recording=rec)
head = open(f'{work}/base.rrd', 'rb').read(12); parts = [(k, dict(fields(b))) for k, _, b in frames(f'{work}/base.rrd') if k in (1, 2)]
info = next(d for k, d in parts if k == 1); wrap = next(d for k, d in parts if k == 2); base = [c[-1] for c in chunks(f'{work}/base.rrd') if 'v' in c[-1].schema.names][0]
name = {m: next(f.name for f in base.schema if (f.metadata or {}).get(b'rerun:kind') == m) for m in (b'control', b'index', b'data')}; at = {m: base.schema.get_field_index(n) for m, n in name.items()}
fresh = itertools.count(1)

def batch(col=None, time=None, meta=None, fmeta=None, cname=None, nullable=True, same_id=False, tfield=None):
    """The base chunk with another value column, or time, and a chunk ID of its own."""
    b = base; n = len(col) if col is not None else len(time) if time is not None else 1; i = next(fresh)
    f = b.schema.field(at[b'data']); idf = b.schema.field(at[b'control']); tf = b.schema.field(at[b'index'])
    ids = pa.FixedSizeBinaryArray.from_buffers(pa.binary(16), n, [None, pa.py_buffer(b''.join(struct.pack('>QQ', 0x18F4000000000000 + i, k) for k in range(n)))])
    col = pa.array([[1, 2, 3]] * n) if col is None else col; time = pa.array([5 + k for k in range(n)], pa.int64()) if time is None else time
    m = {**b.schema.metadata}; m.update({b'rerun:id': b'chunk_%032x' % i} if not same_id else {}); m.update({k.encode(): v.encode() for k, v in (meta or {}).items()})
    return pa.RecordBatch.from_arrays([ids, time, col], schema=pa.schema([idf, (tfield or tf).with_type(time.type), pa.field(cname or f.name, col.type, nullable, {**f.metadata, **{k.encode(): v.encode() for k, v in (fmeta or {}).items()}})], {k: v for k, v in m.items() if v is not None}))

def chunk(b, packing=1, encoding=1, store=None, **opt):
    out = pa.BufferOutputStream()
    with pa.ipc.new_stream(out, b.schema, options=pa.ipc.IpcWriteOptions(**opt)) as w: w.write_batch(b)
    raw = out.getvalue().to_pybytes(); d = {**wrap, 1: store or wrap[1], 2: packing, 3: len(raw), 4: encoding, 5: raw}; return msg(2, pack({k: v for k, v in d.items() if k in (1, 2, 3, 4, 5)}))

END = msg(0, b''); FULL_END = END + struct.pack('<QQI', 0, 0, 0) + b'RRF2FOOT' + struct.pack('<I', 1)      # with a pointer to an index, as between joined files
def whole(*bodies, start=head, about=info, end=END): return start + msg(1, pack(about)) + b''.join(bodies) + end

def check(label, data, expect=None, merge=False):
    """`expect` is None when both should agree, or a word our refusal should have in it."""
    global bad, done; done += 1; f = f'{work}/{label}.rrd'; open(f, 'wb').write(data)
    r = subprocess.run([exe, 'import', f, f'{work}/o.slab'], capture_output=True, text=True); said = r.stderr.strip().replace('\n', ' | ')
    if expect:
        if r.returncode == 0 or expect not in said: bad += 1; print('  wrong:', label, 'should be refused for', expect, 'but said', said[:200])
        return said
    if r.returncode: bad += 1; print('  wrong:', label, 'refused:', said[:200]); return said
    subprocess.run([exe, 'dump', f'{work}/o.slab', f'{work}/o.bin'], check=True)
    for a in (['export', 'o.slab', 'b.rrd'], ['import', 'b.rrd', 'b.slab'], ['dump', 'b.slab', 'b.bin']): subprocess.run([exe, a[0], f'{work}/{a[1]}', f'{work}/{a[2]}'], check=True, capture_output=True)
    if open(f'{work}/o.bin', 'rb').read() != open(f'{work}/b.bin', 'rb').read(): bad += 1; print('  wrong:', label, 'changed on its way back')
    # The Arrow types too. Only what a vector with nothing in it would have held is forgotten.
    if label in kinds and label != 'empty vector' and boiled(f)[0] != boiled(f'{work}/b.rrd')[0]: bad += 1; print('  wrong:', label, 'has another type on its way back', boiled(f)[0], boiled(f'{work}/b.rrd')[0])
    seen = set(); a = []
    # Its reader for single files stops at a join. Its merge tool doesn't.
    if merge: subprocess.run([sys.executable, '-m', 'rerun', 'rrd', 'merge', f, '-o', f'{work}/m.rrd'], check=True, capture_output=True); f = f'{work}/m.rrd'
    for (h, b) in loaded(f):
        i = (h[:3], (b.schema.metadata or {}).get(b'rerun:id'))
        if i in seen or not b.num_rows: continue      # its own store drops repeats and empty chunks
        seen.add(i); half = b.num_rows // 2      # we store chunks of over a million rows as two
        a += [(x[0], sorted(x[1])) for x in theirs([(h, y) for y in ([b.slice(0, half), b.slice(half)] if b.num_rows > 1 << 20 else [b])])]
    b = [(h, sorted(c)) for h, c in ours(f'{work}/o.bin')]; one = lambda x: repr(x)
    if sorted(a, key=one) != sorted(b, key=one):
        bad += 1; print('  wrong:', label, len(a), 'chunks in theirs,', len(b), 'in ours', said[-160:])
        for x, y in zip(sorted(a, key=one), sorted(b, key=one)):
            if x != y: print('    ', x[0], y[0], [(c[:4], d[:4], c[4][:60], d[4][:60]) for c, d in zip(x[1], y[1]) if c != d][:2]); break
    return said

# ---- Kinds of values ----
L = lambda t: pa.list_(t); S32 = pa.int32()
kinds = {
    'empty struct': pa.array([[{}, None], None, [{}]], L(pa.struct([]))), 'empty vector': pa.array([[[], []], [None]], L(pa.list_(S32, 0))), 'map': pa.array([[[('q', 3), ('r', None)]], [[], None], None], L(pa.map_(pa.string(), pa.int64()))),
    'decimal': pa.array([[5, None], [7]], L(pa.decimal128(9, 2))), 'decimal256': pa.array([[5], [7, 8]], L(pa.decimal256(50, 0))), 'decimal with whole thousands': pa.array([[5000], [7000, None]], L(pa.decimal128(9, -3))), 'string view': pa.array([['xyz', None, 'long enough to be somewhere else'], [], ['another one that is quite long']], L(pa.string_view())),
    'binary view': pa.array([[b'abc', b'x' * 99]], L(pa.binary_view())), 'dictionary': pa.array([['abc', 'def', None, 'abc'], None, ['def']], L(pa.dictionary(pa.int8(), pa.string()))), 'dictionary of lists': pa.ListArray.from_arrays([0, 3], pa.DictionaryArray.from_arrays(pa.array([1, 0, 1], pa.uint16()), pa.array([[1, 2], [3]], L(S32)))),
    'interval': pa.array([[pa.MonthDayNano([1, 2, 3])]], L(pa.month_day_nano_interval())), 'bytes some null': pa.array([[[1, None, 3], None], [[4]]], L(L(pa.uint8()))), 'bytes maybe null': pa.array([[[1, 2, 3]], [[4]]], L(L(pa.uint8()))),
    'bytes with a note': pa.array([[1, None, 3]], pa.list_(pa.field('item', pa.uint8(), True, {'required': ''}))), 'bytes by another name': pa.array([[[1, 2]]], L(pa.list_(pa.field('octet', pa.uint8(), False)))), 'large list of bytes': pa.array([[[1, 2]]], L(pa.large_list(pa.uint8()))), 'nulls': pa.array([[None, None], [], None], L(pa.null())),
    'odd union': pa.ListArray.from_arrays([0, 3], pa.UnionArray.from_sparse(pa.array([2, 5, 2], pa.int8()), [pa.array([1, 2, 3], S32), pa.array(['a', 'b', 'c'])], ['num', 'txt'], [2, 5])), 'dense union': pa.ListArray.from_arrays([0, 3], pa.UnionArray.from_dense(pa.array([7, 1, 7], pa.int8()), pa.array([1, 0, 0], S32), [pa.array([1, 2], S32), pa.array(['a'])], ['num', 'txt'], [7, 1])),
}
for k, v in kinds.items(): check(k, whole(chunk(batch(v))))
twice = pa.ipc.IpcWriteOptions(emit_dictionary_deltas=True)
for t in (pa.timestamp('ns'), pa.timestamp('ns', tz='UTC'), pa.duration('ns'), pa.int64()): check(f'clock {t}'.replace('[', ' ').replace(']', ''), whole(chunk(batch(time=pa.array([5, 6, 2**63 - 1], pa.int64()).cast(t)))))
# ---- Names ----
check('column by another name', whole(chunk(batch(cname='/x:raw', fmeta={'rerun:component': 'v'})))); check('field called t', whole(chunk(batch(cname='t2', fmeta={'rerun:component': 't'}))))
check('other words', whole(chunk(batch(tfield=pa.field('t', pa.int64(), False, {'rerun:kind': 'time', 'rerun:index_name': 't'}))))); check('never null', whole(chunk(batch(nullable=False))))
check('arrival times', whole(*[chunk(batch(meta={f'rerun:latency:x': str(i)})) for i in range(50)]))
said = subprocess.run([exe, 'import', f'{work}/arrival times.rrd', f'{work}/o.slab'], capture_output=True, text=True).stderr
if '1 channels' not in said: bad += 1; print('  wrong: arrival times made', said)
# ---- Repeats, empties, order ----
b = batch(); check('twice', whole(chunk(b), chunk(b))); check('no rows', whole(chunk(batch().slice(0, 0)), chunk(batch())))
# ---- Files ----
check('no end', whole(chunk(batch()), end=b'')); check('two joined', whole(chunk(batch()), end=FULL_END) + whole(chunk(batch())), merge=True); check('two joined, first unfinished', whole(chunk(batch()), end=b'') + whole(chunk(batch())), merge=True)
for cut in (3, 15, 40, 200):
    said = check(f'cut {cut}', whole(chunk(batch()), chunk(batch()), end=b'')[:-cut])
    if "couldn't be used" not in said: bad += 1; print('  wrong: said nothing of the cut', said)
check('newer', whole(chunk(batch()), start=head[:4] + bytes([0, 99, 0, 0]) + head[8:]))
for label, start in {'old version': bytes([0, 22, 0, 0]) + head[8:], 'no version': bytes(4) + head[8:], 'other packing': head[4:8] + bytes([9]) + head[9:], 'msgpack': head[4:8] + bytes([1, 1, 0, 0]), 'spare bytes': head[4:10] + bytes([1, 0])}.items(): check(label, whole(chunk(batch()), start=head[:4] + start), '.rrd')
check('unknown packing', whole(chunk(batch(), packing=3)), 'stored in a way'); check('unknown encoding', whole(chunk(batch(), encoding=2)), 'stored in a way'); check('packed inside', whole(chunk(batch(), compression='zstd')), 'packed in a way')
dots = base.replace_schema_metadata({k.replace(b'rerun:', b'rerun.'): v for k, v in base.schema.metadata.items() if k != b'sorbet:version'}); check('old names', whole(chunk(dots)), 'migrate')
# Old files name the app once, at the start.
old = pack({1: 1, 2: b'odd'}); check('app named once', whole(chunk(batch(), store=old), about={**{k: v for k, v in info.items() if k != 2}, 2: pack({1: field(1, b'odd app'), **{k: v for k, v in fields(info[2]) if k > 2}, 2: old})}))
# "No" written out is still no.
blue = pack({1: 2, 2: b'blue', 3: field(1, b'odd')}); f = f'{work}/show.rrd'; open(f, 'wb').write(whole(msg(3, pack({1: blue, 2: 0, 3: 1})), chunk(batch(), store=blue))); subprocess.run([exe, 'import', f, f'{work}/o.slab'], check=True, capture_output=True); done += 1
if b'active=false default=true' not in open(f'{work}/o.slab', 'rb').read(): bad += 1; print('  wrong: yes and no')
# ---- Too big for one of our chunks ----
n = 1_300_000; check('many rows', whole(chunk(batch(pa.ListArray.from_arrays(np.arange(n + 1, dtype='i4'), pa.array(np.arange(n, dtype='f8')))))) )
one = pa.array([[bytes(300_000_000)]], L(pa.binary())); check('one big value', whole(chunk(batch(one))))
# ---- Real files, joined and cut ----
if len(big) > 1:
    a, b = (open(x, 'rb').read() for x in big[:2]); check('real, joined', a + b, merge=True); check('real, cut', a[:len(a) * 2 // 3])
print(f'{done} files, {bad} wrong'); sys.exit(bad > 0)
