"""Copies an .rrd with one late value changed: python late.py IN OUT. Prints what it changed."""
import sys, struct
import pyarrow as pa
def varint(b, i):
    n = s = 0
    while True:
        n |= (b[i] & 127) << s; s += 7; i += 1
        if b[i - 1] < 128: return n, i
def put(n):
    out = bytearray()
    while n > 127: out.append(n & 127 | 128); n >>= 7
    out.append(n); return bytes(out)
def fields(b):
    i, out = 0, []
    while i < len(b):
        k, i = varint(b, i)
        if k & 7 == 0: v, i = varint(b, i)
        else: n, i = varint(b, i); v = b[i:i + n]; i += n
        out.append((k, v))
    return out
def pack(fs): return b"".join(put(k) + (put(v) if k & 7 == 0 else put(len(v)) + v) for k, v in fs)
def leaves(a, path=""):
    """Buffers with numbers in them, and where each ends."""
    t = a.type
    if pa.types.is_list(t) or pa.types.is_large_list(t) or pa.types.is_fixed_size_list(t): yield from leaves(a.values if not pa.types.is_fixed_size_list(t) else a.values, path + "[]")
    elif pa.types.is_struct(t):
        for i in range(t.num_fields): yield from leaves(a.field(i), path + "." + t.field(i).name)
    elif (pa.types.is_floating(t) or pa.types.is_integer(t)) and len(a) and a.null_count == 0: yield path, a
src = open(sys.argv[1], "rb").read()
at, msgs = 12, []
while at < len(src):
    kind, n = struct.unpack_from("<QQ", src, at); msgs.append((at, kind, n)); at += 16 + n
    if kind == 0: break
for at, kind, n in reversed(msgs):
    if kind != 2: continue
    fs = fields(src[at + 16:at + 16 + n]); d = {k >> 3: v for k, v in fs}
    payload_no = max((k for k, v in d.items() if isinstance(v, bytes)), key=lambda k: len(d[k]))
    size = max((v for v in d.values() if isinstance(v, int)), default=0)
    raw = d[payload_no]
    if raw[:4] != b"\xff\xff\xff\xff": raw = pa.Codec("lz4_raw").decompress(raw, size).to_pybytes()
    whole = pa.py_buffer(raw); batch = pa.ipc.open_stream(whole).read_next_batch()
    meta = {k.decode(): v.decode() for k, v in (batch.schema.metadata or {}).items()}
    path = meta.get("rerun:entity_path", "")
    if path.startswith("/__") or batch.num_rows < 1: continue
    todo = [(f.name, p, a) for f, c in zip(batch.schema, batch.columns) if (f.metadata or {}).get(b"rerun:kind") == b"data" for p, a in leaves(c)]
    if not todo: continue
    name, p, a = todo[0]
    buf = a.buffers()[1]; w = a.type.bit_width // 8; end = (a.offset + len(a)) * w
    spot = buf.address - whole.address; assert 0 <= spot and spot + end <= len(raw)
    b = bytearray(raw); b[spot + end - 1] ^= 0x01 if w == 1 else 0x42
    out = bytes(b)
    was_packed = d[payload_no][:4] != b"\xff\xff\xff\xff"
    new = [(k, (pa.Codec("lz4_raw").compress(out).to_pybytes() if was_packed else out) if k >> 3 == payload_no else v) for k, v in fs]
    m = pack(new)
    # The index at the end isn't right any more, and it's fine without one.
    last = msgs[-1][0]
    open(sys.argv[2], "wb").write(src[:at] + struct.pack("<QQ", kind, len(m)) + m + src[at + 16 + n:last] + bytes(16))
    print(path, name + p, "message", msgs.index((at, kind, n)) + 1, "of", len(msgs)); break
else: sys.exit("nothing to change")
