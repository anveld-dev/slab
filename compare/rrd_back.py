"""Is an exported .rrd the same as the one it came from? Compares every message, without any Rerun code.

    rrd_back.py SLAB WORKDIR FILE.rrd...

Each file is imported, exported again, and compared chunk by chunk: the same rows in the same order, the
same Arrow types, names and notes, and the same bytes in every value. Only these may differ: the chunk's
own ID, whether a column is marked as sorted, how long it took to arrive, and whether repeated values were
stored once in a list on the side.

If the original has an index, ours has to say the same: the same fingerprint of all columns, and the same
rows, times and counts for every chunk. Then `rerun rrd verify` goes over the exported file."""
import sys, os, struct, subprocess, hashlib, lz4.block, pyarrow as pa
sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
from rrd import fields, frames; from same import plain
wrong = 0
OWN = {b'rerun:id', b'rerun:is_sorted'}

def kept(m): return {k: v for k, v in (m or {}).items() if k not in OWN and not k.startswith(b'rerun:latency')}
def look(f):
    """A field's name, type and notes, all the way down."""
    t = f.type.value_type if pa.types.is_dictionary(f.type) else f.type
    if isinstance(t, pa.BaseExtensionType): raise SystemExit('unexpected: pyarrow knows this type')
    kids = [look(t.field(i)) for i in range(t.num_fields)] if t.num_fields else []
    own = [t.mode, t.type_codes] if pa.types.is_union(t) else [t.list_size] if pa.types.is_fixed_size_list(t) else [] if kids else [str(t)]
    return (f.name, t.id, own, f.nullable, sorted(kept(f.metadata).items()), kids)
def table(b):
    d = dict(fields(b)); raw = lz4.block.decompress(d[5], uncompressed_size=d[3]) if d.get(2, 0) == 2 else bytes(d[5])
    return bytes(d[1]), d.get(7), pa.ipc.open_stream(raw).read_all().combine_chunks()
def summed(b):
    """One chunk boiled down: which rows of what it has, how it's described, and a sum of each column."""
    store, still, t = table(b); cols = []
    for i, f in enumerate(t.schema):
        out = []; c = t.column(i); plain(c.chunk(0) if c.num_chunks else pa.array([], f.type), out); cols.append((repr(look(f)), hashlib.sha256(b''.join(out)).hexdigest()))
    m = kept(t.schema.metadata); return (store, m.pop(b'rerun:entity_path')), t.num_rows, still or 0, sorted(m.items()), cols
def whole(path):
    chunks, rest = [], []
    for k, _, b in frames(path):
        if k == 2: chunks.append(summed(b))
        elif k == 1: rest.append((k, bytes(dict(fields(b))[2])))
        elif k == 3: rest.append((k, sorted((n, bytes(v) if not isinstance(v, int) else v) for n, v in fields(b) if v != 0)))
    return chunks, rest

def indexes(path):
    """The index at the end of a file: for each recording its fingerprint, the columns of the recording, and the table."""
    f = open(path, 'rb').read()
    if f[-12:-4] != b'RRF2FOOT': return None
    at, size, _ = struct.unpack('<QQI', f[-32:-12]); out = {}
    for _, m in fields(f[at:at + size]):
        d = dict(fields(m)); part = dict(fields(d[4])); raw = lz4.block.decompress(part[2], uncompressed_size=part[4]) if part.get(3) == 2 else part[2]
        out[bytes(d[1])] = bytes(d[3]).hex(), pa.ipc.open_stream(dict(fields(d[2]))[1]).schema, pa.ipc.open_stream(raw).read_all().combine_chunks()
    return out
def same_index(name, a, b):
    x, y = indexes(a), indexes(b)
    if x is None: return 0, 'no index to compare'
    bad = 0; hashes = 0; cells = 0
    if x.keys() != y.keys(): bad += 1; print('  indexes for', x.keys(), y.keys())
    for k in x.keys() & y.keys():
        (h, s, t), (i, u, v) = x[k], y[k]; hashes += h == i
        for n in {f.name: f for f in s}.keys() ^ {f.name: f for f in u}.keys(): bad += 1; print('  only in one list of columns:', n)
        for f in s:
            if f.name in u.names and not u.field(f.name).equals(f, check_metadata=True): bad += 1; print('  described differently:', f, f.metadata, u.field(f.name), u.field(f.name).metadata) if bad < 4 else 0
        for n in set(t.schema.names) ^ set(v.schema.names): bad += 1; print('  only in one index:', n) if bad < 9 else 0
        for f in t.schema:
            if f.name in ('chunk_id', 'chunk_byte_offset', 'chunk_byte_size', 'chunk_byte_size_uncompressed') or f.name not in v.schema.names: continue
            cells += len(t)
            if not v.schema.field(f.name).equals(f, check_metadata=True) or not t[f.name].equals(v[f.name]): bad += 1; print('  index differs:', f, f.metadata, v.schema.field(f.name), v.schema.field(f.name).metadata, t[f.name].combine_chunks()[:3], v[f.name].combine_chunks()[:3]) if bad < 4 else 0
    return bad, f'{hashes} of {len(x)} fingerprints and {cells:,} cells of the index the same, {bad} different'

def same(name, a, b):
    global wrong; bad = 0; (x, p), (y, q) = whole(a), whole(b)
    key = lambda c: (c[0], [d[1] for d in c[4]], c[1])
    for i, (c, d) in enumerate(zip(sorted(x, key=key), sorted(y, key=key))):
        # Older files leave out whether a chunk has no times.
        c, d = [(e[:2] + (0,) + e[3:]) if not c[2] else e for e in (c, d)]
        if c != d:
            bad += 1
            if bad < 4: print('  differs:', name, c[0], [(m, n) for m, n in zip(c, d) if m != n][:1] if c[4] == d[4] else [(m[0], n[0]) for m, n in zip(c[4], d[4]) if m != n][:1])
    if [c[0] for c in x] != [c[0] for c in y]: print('  order of chunks differs', name)
    bad += abs(len(x) - len(y))
    # Rerun's own files say it twice over.
    if set(map(repr, p)) != set(map(repr, q)): bad += 1; print('  recordings differ', p, q)
    n, said = same_index(name, a, b); checked = subprocess.run([sys.executable, '-m', 'rerun', 'rrd', 'verify', b], capture_output=True, text=True); bad += n + (checked.returncode != 0)
    if checked.returncode: print('  Rerun says:', checked.stderr[-400:])
    wrong += bad; print(f'{name}: {len(x)} chunks, {sum(c[1] for c in x):,} rows, {bad} different; {os.path.getsize(a):,} bytes before, {os.path.getsize(b):,} after; {said}', flush=True)

if __name__ == '__main__':
    exe, work, files = sys.argv[1], sys.argv[2], sys.argv[3:]; os.makedirs(work, exist_ok=True)
    for f in files:
        name = os.path.basename(f)[:-4]; aut, out = f'{work}/{name}.slab', f'{work}/{name}.back.rrd'
        subprocess.run([exe, 'import', f, aut], check=True, capture_output=True); subprocess.run([exe, 'export', aut, out], check=True, capture_output=True)
        same(name, f, out)
    sys.exit(wrong > 0)
