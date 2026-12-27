"""Takes an .rrd apart: every message, where it is, and what's in it."""
import struct, lz4.block, pyarrow as pa, collections
def varint(b, i):
    v = s = 0
    while True:
        c = b[i]; i += 1; v |= (c & 127) << s; s += 7
        if c < 128: return v, i
def fields(b, lo, hi):
    i = lo; out = []
    while i < hi:
        k, i = varint(b, i); n, w = k >> 3, k & 7
        if w == 0: v, i = varint(b, i); out.append((n, v, None))
        elif w == 1: out.append((n, b[i:i+8], (i, i+8))); i += 8
        elif w == 2: l, i = varint(b, i); out.append((n, None, (i, i+l))); i += l
        elif w == 5: out.append((n, b[i:i+4], (i, i+4))); i += 4
    return out
def messages(b):
    i = 12; out = []
    while i + 16 <= len(b):
        kind, size = struct.unpack_from('<QQ', b, i); m = dict(at=i, kind=kind, size=size, body=i+16, end=i+16+size)
        if kind == 2:
            d = {n: (v, r) for n, v, r in fields(b, i+16, i+16+size)}
            m.update(comp=d[2][0], full=d[3][0], pay=d[5][1])
        out.append(m); i += 16 + size
        if kind == 0: break
    return out, i
def unpack(b, m):
    a, z = m['pay']; raw = b[a:z]
    return lz4.block.decompress(raw, uncompressed_size=m['full']) if m['comp'] == 2 else raw
def batch(raw): r = pa.ipc.open_stream(raw); return r.read_next_batch()
if __name__ == '__main__':
    import sys
    b = open(sys.argv[1], 'rb').read(); ms, end = messages(b)
    print(len(b), 'bytes', len(ms), 'messages', collections.Counter(m['kind'] for m in ms), 'after the last', len(b) - end)
    rows = collections.defaultdict(lambda: [0, 0, 0, 0])
    for m in ms:
        if m['kind'] != 2: print(m); continue
        raw = unpack(b, m); r = batch(raw); p = r.schema.metadata.get(b'rerun:entity_path', b'?').decode(); q = rows[p]; q[0] += 1; q[1] += r.num_rows; q[2] += m['size'] + 16; q[3] += m['full']; m['path'] = p; m['rows'] = r.num_rows
    for p, q in sorted(rows.items(), key=lambda x: -x[1][2])[:14]: print(p, q)
    m = max((m for m in ms if m.get('path') == '/sensor_combined/0'), key=lambda m: m['size']); print(m); r = batch(unpack(b, m)); print(r.schema.to_string(show_field_metadata=False, show_schema_metadata=True)[:3000])
    print(len(b), b[end:].hex())
