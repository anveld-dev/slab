"""Does our copy of an .rrd hold exactly what's in it? Compares every value.

    same.py FILE.rrd DUMP [raw]      (DUMP comes from `slab dump`)

Normally it asks Rerun's own reader, which brings chunks from older versions up to date as it reads.
With `raw` it unpacks the file's Arrow tables itself, to see what was really stored."""
import sys, struct, collections, numpy as np, pyarrow as pa, rerun.chunk as rc
u32 = lambda v: np.asarray(v, dtype='<u4').tobytes()
txt = lambda s: u32([len(s.encode())]) + s.encode()

def plain(a, out):
    """One Arrow column in the same plain form as `slab dump`, written from scratch."""
    t, n = a.type, len(a)
    # Types we keep as something simpler, with a note of what they were.
    if pa.types.is_dictionary(t): return plain(a.dictionary_decode(), out)
    if pa.types.is_map(t): return plain(pa.Array.from_buffers(pa.list_(pa.struct([t.key_field, t.item_field])), n, a.buffers()[:2], null_count=-1, offset=a.offset, children=[pa.StructArray.from_arrays([a.keys, a.items], fields=[t.key_field, t.item_field])]), out)
    if pa.types.is_decimal(t) or pa.types.is_interval(t): return plain(a.view(pa.binary(t.bit_width // 8)), out)
    if t in (pa.string_view(), pa.binary_view()): return plain(a.cast(pa.large_string() if t == pa.string_view() else pa.large_binary()), out)
    ok = np.ones(n, bool) if a.null_count == 0 else a.is_valid().to_numpy(zero_copy_only=False)
    if pa.types.is_union(t):
        tags = a.type_codes.to_numpy(); out += [struct.pack('<Q', n), b'\1' * n]
        pos = {c: k for k, c in enumerate(t.type_codes)}; k = np.array([pos[x] for x in tags], 'u1') if n else np.zeros(0, 'u1'); out.append(k.tobytes())
        for j in range(t.num_fields):
            idx = np.nonzero(k == j)[0]
            if t.mode == 'dense': idx = a.offsets.to_numpy()[idx]
            plain(a.field(j).take(pa.array(idx, pa.int64())), out)
        return
    if (pa.types.is_struct(t) and not t.num_fields) or (pa.types.is_fixed_size_list(t) and not t.list_size): out += [struct.pack('<Q', n), ok.astype('u1').tobytes(), bytes(n)]; return
    if pa.types.is_null(t): out += [struct.pack('<Q', n), bytes(2 * n)]; return
    out += [struct.pack('<Q', n), ok.astype('u1').tobytes()]
    if pa.types.is_list(t) or pa.types.is_large_list(t):
        off = a.offsets.to_numpy().astype('i8'); lens = np.where(ok, np.diff(off), 0); out.append(u32(lens))
        kid = a.values
        kid = kid.slice(off[0], off[-1] - off[0]) if ok.all() else pa.concat_arrays([kid.slice(off[i], lens[i]) for i in range(n)] or [kid.slice(0, 0)])
        if pa.types.is_list(t) and t.value_type == pa.uint8() and t.value_field.name == 'item' and not t.value_field.metadata and not a.values.null_count: out.append(kid.to_numpy(zero_copy_only=False).astype('u1').tobytes())
        else: plain(kid, out)
    elif pa.types.is_fixed_size_list(t): plain(a.values.slice(a.offset * t.list_size, n * t.list_size), out)
    elif pa.types.is_struct(t):
        for j in range(t.num_fields): plain(a.field(j), out)
    elif pa.types.is_string(t) or pa.types.is_binary(t) or pa.types.is_large_string(t) or pa.types.is_large_binary(t):
        b = a.cast(pa.large_binary()); off = np.frombuffer(b.buffers()[1], '<i8')[b.offset:b.offset + n + 1] if n else np.zeros(1, 'i8')
        lens = np.where(ok, np.diff(off), 0); out.append(u32(lens)); raw = memoryview(b.buffers()[2]) if b.buffers()[2] else b''
        out.append(bytes(raw[off[0]:off[-1]]) if ok.all() else b''.join(bytes(raw[off[i]:off[i] + lens[i]]) for i in range(n)))
    elif pa.types.is_fixed_size_binary(t):
        w = t.byte_width; raw = bytes(memoryview(a.buffers()[1])[a.offset * w:(a.offset + n) * w]); out += [struct.pack('<Q', n * w), b'\1' * (n * w), raw]
    elif pa.types.is_boolean(t): out.append(np.asarray(a.fill_null(False).to_numpy(zero_copy_only=False), 'u1').tobytes())
    else:
        w = t.bit_width // 8; v = np.frombuffer(a.buffers()[1], f'V{w}')[a.offset:a.offset + n].copy() if n else np.zeros(0, f'V{w}')
        if not ok.all(): v[~ok] = np.zeros(1, f'V{w}')[0]
        out.append(v.tobytes())

def stored(path):
    from rrd import frames, fields, lz4
    for k, _, b in frames(path):
        if k != 2: continue
        d = dict(fields(b)); st = dict(fields(d[1])); app = bytes(dict(fields(st[3]))[1]).decode() if 3 in st else ''
        raw = lz4.block.decompress(d[5], uncompressed_size=d[3]) if d.get(2, 0) == 2 else bytes(d[5]); t = pa.ipc.open_stream(raw).read_all().combine_chunks()
        yield (st[1] == 2, app, bytes(st[2]).decode(), t.schema.metadata[b'rerun:entity_path'].decode()), t.to_batches()[0]

def loaded(path):
    r = rc.RrdReader(path)
    for e in list(r.recordings()) + list(r.blueprints()):
        for c in r.stream(store=e): yield (e.kind == 'blueprint', e.application_id, e.recording_id, c.entity_path), c.to_record_batch()

def theirs(batches):
    for head, b in batches:
            clocks, ids, vals = [], [], []
            for i, f in enumerate(b.schema):
                m = {k.decode(): v.decode() for k, v in (f.metadata or {}).items()}; col = b.column(i); kind = m.get('rerun:kind')
                if kind == 'control':
                    raw = np.frombuffer(col.storage.buffers()[1] if hasattr(col, 'storage') else col.buffers()[1], '>u8').reshape(-1, 2)[col.offset:col.offset + len(col)]
                    for k, nm in enumerate(('row time', 'row count')): ids.append((nm, '', '', '', struct.pack('<Q', len(col)) + b'\1' * len(col) + raw[:, k].astype('<u8').tobytes()))
                    continue
                out = []; plain(col, out); unit = ''
                if kind == 'index': unit = 'count' if pa.types.is_integer(f.type) else 'ns' if pa.types.is_duration(f.type) else 'unix ns'
                (clocks if kind == 'index' else vals).append((m.get('rerun:index_name' if kind == 'index' else 'rerun:component', f.name), unit, m.get('rerun:archetype', ''), m.get('rerun:component_type', ''), b''.join(out)))
            yield head + (len(clocks),), clocks + ids + vals

def ours(path):
    b = memoryview(open(path, 'rb').read()); at = 0
    def u(): nonlocal at; v = struct.unpack_from('<I', b, at)[0]; at += 4; return v
    def s(): nonlocal at; n = u(); v = bytes(b[at:at + n]).decode(); at += n; return v
    while at < len(b):
        lay = b[at] == 1; at += 1; head = (lay, s(), s(), s(), u()); cols = []
        for _ in range(u()):
            names = (s(), s(), s(), s()); n = struct.unpack_from('<Q', b, at)[0]; at += 8; cols.append(names + (bytes(b[at:at + n]),)); at += n
        yield head, cols

if __name__ == '__main__':
    key = lambda x: (x[0], next(c[4] for c in x[1] if c[0] == 'row time'), next(c[4] for c in x[1] if c[0] == 'row count'), sorted(c[0] for c in x[1]))
    # Lists, not single chunks: if one is there twice, it had better be there twice in both.
    a, b = collections.defaultdict(list), collections.defaultdict(list)
    for x in theirs((stored if 'raw' in sys.argv else loaded)(sys.argv[1])): a[repr(key(x))].append(x)
    for x in ours(sys.argv[2]): b[repr(key(x))].append(x)
    bad = 0; vals = 0; total = sum(map(len, a.values()))
    for k in a.keys() | b.keys():
        if len(a[k]) != len(b[k]): bad += 1; print(len(a[k]), "times in Rerun's,", len(b[k]), 'in ours:', k[:150]); continue
        for p, q in zip(a[k], b[k]):
          x, y = sorted(p[1]), sorted(q[1]); vals += sum(len(c[4]) for c in x)
          for c, d in zip(x, y):
            if c != d: bad += 1; print('differs:', p[0][3], c[:4], d[:4], len(c[4]), len(d[4]))
          bad += len(x) != len(y)
    print(sys.argv[1].split('/')[-1], 'as stored:' if 'raw' in sys.argv else 'as Rerun reads it:', f'{total} chunks, {vals:,} bytes of values compared, {bad} differences'); sys.exit(bad > 0)
