"""Random tables of every shape Arrow has, through our format and out as Parquet, compared value by value.

    parquet_shapes.py SLAB WORKDIR [HOW_MANY] [FIRST_SEED]

Lists in structs in vectors, nulls at any level, unions, maps, values that repeat a lot or never, NaN and -0.0.
Each one is read back by pyarrow and DataFusion, the same way parquet_back.py does it."""
import sys, os, struct, itertools, random, numpy as np, pyarrow as pa, rerun as rr
from concurrent.futures import ProcessPoolExecutor
sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
from rrd import fields, frames, chunks; from parquet_back import one

def var(i): return bytes([i]) if i < 128 else bytes([128 + i % 128]) + var(i // 128)
def field(n, v): return var(n * 8) + var(v) if isinstance(v, int) else var(n * 8 + 2) + var(len(v)) + bytes(v)
def pack(m): return b''.join(field(k, v) for k, v in m.items())
def msg(k, b): return struct.pack('<QQ', k, len(b)) + b

NUMBERS = [pa.int8(), pa.int16(), pa.int32(), pa.int64(), pa.uint8(), pa.uint16(), pa.uint32(), pa.uint64(), pa.float16(), pa.float32(), pa.float64()]
OTHERS = [pa.bool_(), pa.string(), pa.binary(), pa.large_string(), pa.large_binary(), pa.binary(5), pa.date32(), pa.date64(), pa.time32('s'), pa.time32('ms'), pa.time64('us'), pa.time64('ns'), pa.duration('ms'), pa.timestamp('s'), pa.timestamp('ms'),
          pa.timestamp('us', 'UTC'), pa.timestamp('ns', 'Europe/London'), pa.decimal128(9, 2), pa.decimal128(38, 5), pa.decimal256(60, 3), pa.decimal128(20, -4), pa.null()]

def kind(r, deep):
    x = r.random()
    if deep == 0 or x < 0.4: return r.choice(NUMBERS if r.random() < 0.6 else OTHERS)
    if x < 0.6: return (pa.list_ if r.random() < 0.8 else pa.large_list)(kind(r, deep - 1))
    if x < 0.7: return pa.list_(kind(r, deep - 1), r.choice([1, 2, 3, 7]))
    if x < 0.76: return pa.map_(r.choice([pa.string(), pa.int32()]), kind(r, deep - 1))
    if x < 0.84: return pa.dense_union([pa.field(f'k{i}', kind(r, deep - 1)) for i in range(r.randint(1, 4))])
    return pa.struct([pa.field(f'f{i}', kind(r, deep - 1)) for i in range(r.randint(1, 4))])

def values(g, t, n, holes=True):
    """`n` values of type `t`, some of them null."""
    p = g.choice([0, 0, 0.02, 0.3, 0.95, 1.0], p=[.4, .1, .15, .2, .1, .05]) if holes else 0; none = g.random(n) < p; mask = pa.array(none) if p else None
    if pa.types.is_null(t): return pa.nulls(n)
    if pa.types.is_struct(t): return pa.StructArray.from_arrays([values(g, f.type, n) for f in t], fields=list(t), mask=mask)
    if pa.types.is_union(t):
        code = g.integers(0, t.num_fields, n).astype('i1'); off = np.zeros(n, 'i4'); kids = []
        for k in range(t.num_fields): at = np.nonzero(code == k)[0]; off[at] = np.arange(len(at)); kids.append(values(g, t.field(k).type, len(at)))
        return pa.UnionArray.from_dense(pa.array(code), pa.array(off), kids, [f.name for f in t])
    if pa.types.is_fixed_size_list(t): return pa.FixedSizeListArray.from_arrays(values(g, t.value_type, n * t.list_size), type=t, mask=mask)
    if pa.types.is_list(t) or pa.types.is_large_list(t) or pa.types.is_map(t):
        size = g.integers(0, g.choice([1, 2, 4, 40]) + 1, n) * ~none if n < 5000 else g.integers(0, 3, n) * ~none; ends = np.concatenate([[0], np.cumsum(size)]); w = np.int64 if pa.types.is_large_list(t) else np.int32
        off = pa.array(ends.astype(w), mask=np.append(none, False))
        if pa.types.is_map(t): return pa.MapArray.from_arrays(off, values(g, t.key_type, ends[-1], False), values(g, t.item_type, ends[-1]))
        return (pa.LargeListArray if w is np.int64 else pa.ListArray).from_arrays(off, values(g, t.value_type, ends[-1]))
    few = g.random() < 0.4 # A handful of values, over and over.
    if pa.types.is_boolean(t): return pa.array(g.random(n) < g.choice([0, .5, .99]), t, mask=none if p else None)
    if pa.types.is_string(t) or pa.types.is_large_string(t) or pa.types.is_binary(t) or pa.types.is_large_binary(t):
        pool = [''.join(chr(c) for c in g.choice([97, 98, 0xe9, 0x4e2d, 0x1f600, 32], g.integers(0, 12))) for _ in range(3 if few else 300)]; v = [pool[i] for i in g.integers(0, len(pool), n)]
        return pa.array(v if 'string' in str(t) else [x.encode() + b'\xff' for x in v], t, mask=none if p else None)
    if pa.types.is_date64(t): return pa.array(g.integers(-9999, 9999, n) * 86400000, pa.int64(), mask=none if p else None).cast(t)
    if pa.types.is_time(t): return pa.array(g.integers(0, 86400, n), pa.int32() if t.bit_width == 32 else pa.int64(), mask=none if p else None).cast(t)
    w = t.byte_width if pa.types.is_fixed_size_binary(t) else t.bit_width // 8
    if pa.types.is_decimal(t): raw = b''.join(int(x).to_bytes(w, 'little', signed=True) for x in g.integers(-10**8, 10**8, n))
    elif pa.types.is_floating(t) and not few: raw = (np.cumsum(g.normal(size=n)) * g.choice([0, 1, 1e-3])).astype(f'f{w}'); raw = [raw, abs(raw), -abs(raw)][g.integers(3)]; raw[g.random(n) < g.choice([0, 0.02])] = np.nan; z = g.random(n); raw[z < 0.02] = -0.0; raw[z > 0.98] = 0; raw = raw.tobytes()
    elif pa.types.is_integer(t) and not few and g.random() < 0.5: raw = np.cumsum(g.integers(-3, 9, n)).astype('i8').astype(f'i{w}').tobytes() # Goes up steadily, like a count.
    elif pa.types.is_temporal(t): raw = g.integers(-10**6, 10**6, n).astype(f'i{w}').tobytes()
    else: raw = g.integers(0, 256, n * w, 'u1').tobytes() if not few else np.tile(g.integers(0, 256, (3, w), 'u1'), (n // 3 + 1, 1))[:n].tobytes()
    ok = pa.py_buffer(np.packbits(~none, bitorder='little').tobytes()) if p else None
    return pa.Array.from_buffers(t, n, [ok, pa.py_buffer(raw)])

def write(path, seed, base):
    r, g = random.Random(seed), np.random.default_rng(seed); head, info, wrap, b = base; out = [head, msg(1, pack(info))]; at = {(f.metadata or {}).get(b'rerun:kind'): f for f in b.schema}; row = 1
    for e in range(r.randint(1, 3)):
        made = [pa.field(f'c{i}', pa.list_(kind(r, r.randint(0, 3))), True, {b'rerun:kind': b'data', b'rerun:component': f'c{i}'.encode()}) for i in range(r.randint(1, 5))]
        for c in range(r.choice([1, 1, 2, 5])):
            n = r.choice([1, 3, 129, 700, 2000]) if r.random() < 0.95 else 12000
            ids = pa.array([struct.pack('>QQ', 0x18F4000000000000, row + k) for k in range(n)], pa.binary(16)); time = pa.array(np.arange(row, row + n) if r.random() < 0.5 else g.integers(0, 10**12, n), pa.int64()); row += n
            cols = [ids, time] + [values(g, f.type, n) for f in made]
            meta = {**b.schema.metadata, b'rerun:id': b'chunk_%032x' % (seed * 1000 + row), b'rerun:entity_path': f'/e {e}/é'.encode()}
            t = pa.RecordBatch.from_arrays(cols, schema=pa.schema([at[b'control'], at[b'index'].with_type(pa.int64())] + made, meta)); s = pa.BufferOutputStream()
            with pa.ipc.new_stream(s, t.schema) as w: w.write_batch(t)
            raw = s.getvalue().to_pybytes(); out.append(msg(2, pack({1: wrap[1], 2: 1, 3: len(raw), 4: 1, 5: raw})))
    open(path, 'wb').write(b''.join(out) + msg(0, b''))

def job(a):
    exe, work, seed, base = a; path = f'{work}/shape {seed}.rrd'
    try: write(path, seed, base); got = one((exe, work, path))
    except Exception as x: return seed, 0, 0, 0, 0, [f'{type(x).__name__}: {str(x)[:300]}']
    if not got[-1]:
        import shutil; os.remove(path); os.remove(path[:-4] + '.slab'); shutil.rmtree(path[:-4] + '.parquet')
    return seed, got[1], got[2], got[4], got[5], got[-1]

if __name__ == '__main__':
    exe, work = sys.argv[1:3]; many = int((sys.argv + ['200'])[3]) if len(sys.argv) > 3 else 200; first = int(sys.argv[4]) if len(sys.argv) > 4 else 0; os.makedirs(work, exist_ok=True)
    with rr.RecordingStream('shapes', recording_id='shapes') as rec: rec.save(f'{work}/base.rrd'); rr.set_time('t', sequence=5, recording=rec); rr.log('/x', rr.AnyValues(v=[1, 2, 3]), recording=rec)
    head = open(f'{work}/base.rrd', 'rb').read(12); parts = [(k, {x: bytes(y) if not isinstance(y, int) else y for x, y in fields(b)}) for k, _, b in frames(f'{work}/base.rrd') if k in (1, 2)]
    base = head, next(d for k, d in parts if k == 1), next(d for k, d in parts if k == 2), [c[-1] for c in chunks(f'{work}/base.rrd') if 'v' in c[-1].schema.names][0]
    total = np.zeros(4, 'i8'); wrong = 0
    with ProcessPoolExecutor(6) as pool:
        for seed, *n, bad in pool.map(job, [(exe, work, first + i, base) for i in range(many)]):
            total += n; wrong += bool(bad)
            if bad and wrong < 9: print(f'  wrong: shape {seed}:', *bad[:2], sep='\n     ', flush=True)
    print(f'{many} random recordings, {total[0]} Parquet files, {total[1]} rows, {total[2]} cells compared twice, {total[3]} lowest/highest/missing checked, {wrong} wrong'); sys.exit(wrong > 0)
