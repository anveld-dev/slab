"""Takes a .slab apart: the finished layout, its catalog and indexes, every block, every column. Checks every checksum itself."""
import struct, zstandard, lz4.block, xxhash, crc32c
KIND = 'i64 f64 f32 i32 i16 i8 u64 u32 u16 u8 bool text bytes f16 list fixed struct union'.split(); WIDTH = [8,8,4,4,2,1,8,4,2,1,1,0,0,2,0,0,0,0]
TAG = 'CONST LINEAR DELTA_PACK DECIMAL SPLIT DELTA_SPLIT RAW BACK CLOCK'.split(); BLOCK = {1:'data',2:'index',3:'end',4:'schema',5:'list',6:'recording'}
PIECE = 16384
def crc(b): return crc32c.crc32c(b)
def unz(b, n=1 << 30): return zstandard.ZstdDecompressor().decompress(b, max_output_size=n)
def digest(b): return xxhash.xxh3_64_intdigest(b) if len(b) > 240 else xxhash.xxh64_intdigest(b, 0)
class Cursor:
    """Goes through a catalog or an index, a number at a time."""
    def __init__(c, b): c.b = b; c.i = 0
    def skip(c, n): c.i += n; assert c.i <= len(c.b); return c.b[c.i - n:c.i]
    def u8(c): return c.skip(1)[0]
    def u32(c): return struct.unpack('<I', c.skip(4))[0]
    def var(c):
        v = k = 0
        while True:
            x = c.u8(); v |= (x & 127) << k; k += 7
            if x < 128: return v
    def many(c, n): return [c.var() for _ in range(n)]
def zag(z): return (z >> 1) ^ -(z & 1)
def signed(x): return (x + (1 << 63)) % (1 << 64) - (1 << 63)
def catalog(f):
    """What a finished file starts with: every channel, where its index is, and the packs."""
    assert crc(f[:28]) == struct.unpack_from('<I', f, 28)[0]; c, long, full = struct.unpack_from('<III', f, 32); end = 44 + long; assert crc(f[:28] + f[36:end]) == c
    b = Cursor(unz(f[44:end])); assert len(b.b) == full; recs = [b.skip(b.var()) for _ in range(b.var())]; ch = []
    for _ in range(b.var()):
        x = dict(path=b.skip(b.var()).decode(), recording=b.var(), role=b.u8(), ends=b.u8()); x.update(zip(('counts', 'blocks', 'rows', 'first', 'span', 'len'), b.many(6))); ch.append(x)
    at, frames, k = end, [], 0
    for _ in range(b.var()): n, l = b.many(2); frames.append(dict(at=at, len=l, crc=b.u32(), channels=range(k, k + n))); at += l; k += n
    assert k == len(ch); soft = b.var(); index = at; packs = []
    for _ in range((soft + 65535) // 65536): x, c = b.u32(), b.u32(); packs.append((at, x & 0x7fffffff, bool(x >> 31), c)); at += x & 0x7fffffff
    bulk = b.var(); assert b.i == full; return dict(catalog=end, index=index, end=at, stop=at + bulk, soft=soft, packs=packs, frames=frames, channels=ch, recordings=len(recs))
def channel(raw, told):
    """One channel's index: its fields, its blocks, and where the pieces of those are."""
    b = Cursor(raw); s = schema(b.skip(b.var())); n = told['blocks']; seq, rows, dirs, body, small, gap, first, span = (b.many(n) for _ in range(8)); q = at = t = 0; bs = []
    for i in range(n): q += seq[i]; at += gap[i]; t = signed(t + zag(first[i])); bs.append(dict(at=at, seq=q, dir=dirs[i], body=body[i], end=at + 40 + dirs[i] + body[i], rows=rows[i], first=t)); at = bs[-1]['end']; t += span[i]
    codes = b.skip(n * len(s['fields'])); wide = [WIDTH[KIND.index(plots(x))] for x in s['fields']]
    for i, c in enumerate(codes):
        if c & 128 and (i % len(wide) or not s['clocks']): b.skip(2 * wide[i % len(wide)])
    m = b.var(); lo, l, to = (b.many(m) for _ in range(3)); a = p = 0; pieces = []
    for i in range(m): a += lo[i]; p += zag(to[i]); pieces.append((a, a + l[i], p)); a += l[i]; p += l[i]
    assert b.i == len(raw) and s['path'] == told['path'] and sum(rows) == told['rows']; return s, bs, pieces
def front(f):
    """The finished layout: catalog, indexes, packs, columns, spare. Gives back where every part went, and the blocks
    where they were before, with nothing in between. A file that was never finished comes back as it is."""
    if not struct.unpack_from('<I', f, 12)[0] & 1: return None, f
    c = catalog(f); mem = bytearray(); schemas = {}; found = []; pieces = []
    for i, (at, l, packed, want) in enumerate(c['packs']): raw = f[at:at + l]; assert crc(raw) == want; mem += lz4.block.decompress(raw, uncompressed_size=min(65536, c['soft'] - i * 65536)) if packed else raw
    for x in c['frames']:
        z = f[x['at']:x['at'] + x['len']]; assert crc(z) == x['crc']; raw = unz(z); i = 0
        for k in x['channels']: l = c['channels'][k]['len']; s, bs, ps = channel(raw[i:i + l], c['channels'][k]); i += l; assert s['channel'] == k; schemas[k] = s; found += bs; pieces += ps
        assert i == len(raw)
    found.sort(key=lambda m: m['at']); pieces.sort(); out = bytearray(found[-1]['end'] if found else 32); out[:32] = f[:32]; body = []
    for lo, hi, a in pieces:
        if a < c['soft']: out[lo:hi] = mem[a:a + hi - lo]
        else: p = a - c['soft'] + c['end']; out[lo:hi] = f[p:p + hi - lo]; body.append((p, hi - lo, lo))
    n, want, magic = struct.unpack_from('<III', f, len(f) - 12); assert magic == 0x52415053 and crc(f[-12 - n:-8]) == want and f[-12 - n:-12] == f[:c['index']] and c['stop'] + n + 12 == len(f)
    assert sum(l for _, l, _ in body) == c['stop'] - c['end'] and sum(hi - lo for lo, hi, _ in pieces) == sum(m['end'] - m['at'] for m in found), 'something is missing'
    return dict(c, bodies=body, spare=c['stop'], size=len(f), schemas=schemas, found=found), bytes(out)
def block(b, i, fid):
    magic, kind, _, _, id_, pos, seq, dl, bl, c = struct.unpack_from('<IBBHQQIIII', b, i); assert magic == 0xA7B10C5F and id_ == fid and pos == i and c == crc(b[i:i + 36]), i
    d = b[i + 40:i + 40 + dl]; assert crc(d[:-4]) == struct.unpack_from('<I', d, dl - 4)[0]
    return dict(at=i, kind=BLOCK[kind], seq=seq, dir=dl, body=bl, end=i + 40 + dl + bl)
def blocks(b, fr=None):
    """Every block. In a finished file the index says where they are, and in any other one comes after the other."""
    assert crc(b[:28]) == struct.unpack_from('<I', b, 28)[0]; fid, = struct.unpack_from('<Q', b, 16); i = 32; out = []
    if fr:
        for m in fr['found']: x = block(b, m['at'], fid); assert all(x[k] == m[k] for k in x if k != 'kind'); out.append(x)
        return out
    while i + 40 <= len(b): out.append(block(b, i, fid)); i = out[-1]['end']
    return out
def described(b, bs, fr=None):
    """Every channel's fields, by its number."""
    return fr['schemas'] if fr else {s['channel']: s for s in (schema(b[m['at'] + 40:m['end']]) for m in bs if m['kind'] == 'schema')}
def text(b, i): n, = struct.unpack_from('<I', b, i); return b[i + 4:i + 4 + n].decode(), i + 4 + n
def notes(b, i):
    n, = struct.unpack_from('<I', b, i); i += 4; o = []
    for _ in range(n): k, i = text(b, i); v, i = text(b, i); o.append((k, v))
    return o, i
def field(b, i):
    k = b[i]; name, i = text(b, i + 1); unit, i = text(b, i); nt, i = notes(b, i); f = dict(kind=KIND[k], name=name, unit=unit, notes=nt, kids=[])
    if KIND[k] == 'fixed': f['size'], = struct.unpack_from('<I', b, i); i += 4
    if k >= 14:
        n, = struct.unpack_from('<H', b, i); i += 2
        for _ in range(n): x, i = field(b, i); f['kids'].append(x)
    return f, i
def plots(f): return plots(f['kids'][0]) if f['kind'] in ('list', 'fixed') else f['kind']
def schema(b):
    ch, rec, clocks, ids = struct.unpack_from('<IIIB', b, 0); path, i = text(b, 13); n, = struct.unpack_from('<I', b, i); i += 4; fs = []
    for _ in range(n): f, i = field(b, i); fs.append(f)
    return dict(channel=ch, path=path, clocks=clocks, ids=ids, fields=fs)
def data(b, m, s):
    """A data block's directory, entry by entry."""
    i = m['at'] + 40; ch, rows, first, last, still, cols, small = struct.unpack_from('<IIqqBHI', b, i); i += 31; body = m['at'] + 40 + m['dir']; sp = body; bp = None; runs = []
    def run(f, expect, top, name, main):
        nonlocal i, sp, bp
        at = i; k, tag, fl = b[i:i + 3]; i += 3; n = expect
        if fl & 8: n, = struct.unpack_from('<I', b, i); i += 4
        if KIND[k] == 'fixed': i += 4
        if KIND[k] in ('struct', 'union'): i += 2
        w = {'list': 4, 'text': 4, 'bytes': 4, 'fixed': 1, 'struct': 1, 'union': 1}.get(KIND[k], WIDTH[k]); a = st = None; size = 0; wid = w
        r = dict(at=at, kind=KIND[k], tag=tag, how=TAG[tag & 63] + ('+LZ4' if tag & 64 else '') + ('+ZSTD' if tag & 128 else ''), flags=fl, n=n, w=w, name=name, top=top)
        if tag == 0: r['a'] = int.from_bytes(b[i:i + wid], 'little'); i += wid
        if tag == 1: r['a'], r['b'] = struct.unpack_from('<qq', b, i); i += 16
        if tag > 1 or fl & 2:
            size, = struct.unpack_from('<I', b, i); i += 4; q = (size + PIECE - 1) // PIECE; r['sums'] = struct.unpack_from(f'<{q}Q', b, i); r['sums_at'] = i; i += 8 * q
        if fl & 32:
            if bp is None: bp = (body + small + 63) // 64 * 64
            else: bp = (bp + 63) // 64 * 64
            r['from'] = bp; bp += size
        else: r['from'] = sp; sp += size
        r['size'] = size
        for j, x in enumerate(r.get('sums', ())): assert digest(b[r['from'] + j * PIECE:min(r['from'] + size, r['from'] + (j + 1) * PIECE)]) == x, (name, j)
        runs.append(r); return r
    def column(f, expect, top, name, main):
        nonlocal i
        r = run(f, expect, top, name, main); n = r['n']
        if f['kind'] in ('text', 'bytes'): run(dict(kind='u8'), n, False, name + '.bytes', False)
        for x in f['kids']: column(x, n * f['size'] if f['kind'] == 'fixed' else n, False, name + '.' + x['name'], False)
        if top and r['flags'] & 1 and not main:
            w = WIDTH[KIND.index(plots(f))]
            if f['kind'] in ('list', 'fixed', 'struct', 'union') or r['tag'] > 1: r['range_at'] = i; r['lo'], r['hi'] = b[i:i + w].hex(), b[i + w:i + 2 * w].hex(); i += 2 * w
        r['stop'] = i
    for j, f in enumerate(s['fields']): column(f, rows, True, f['name'], j == 0 and s['clocks'] > 0)
    assert i == body - 4, (i, body - 4); return dict(rows=rows, first=first, last=last, small=small, runs=runs, path=s['path'], channel=ch)
def index(b, m):
    i = m['at'] + 40; prev, cov, seq, n, raw, c = struct.unpack_from('<QQQIII', b, i); z = b[m['at'] + 40 + m['dir']:m['end']]; assert crc(z) == c; return dict(prev=prev, covered=cov, seq=seq, n=n, raw=unz(z), rawlen=raw)
if __name__ == '__main__':
    import sys, collections
    f = open(sys.argv[1], 'rb').read(); fr, b = front(f); bs = blocks(b, fr); ss = described(b, bs, fr); print(len(f), 'finished' if fr else 'recorded', {k: v for k, v in (fr or {}).items() if isinstance(v, int)}, len(bs), 'blocks', collections.Counter(m['kind'] for m in bs)); hows = collections.Counter(); size = collections.Counter(); out = collections.Counter()
    for m in bs:
        if m['kind'] == 'data':
            d = data(b, m, ss[struct.unpack_from('<I', b, m['at'] + 40)[0]])
            for r in d['runs']: hows[r['how']] += 1; size[r['how']] += r['size']; out[r['how']] += r['n'] * r['w']
            if '-v' in sys.argv:
                print(m['at'], d['path'], d['rows'], 'rows, directory', m['dir'], 'body', m['body'], 'small', d['small'])
                for r in d['runs']: print('   ', r['name'], r['kind'], r['how'], r['n'], '->', r['size'], 'dir', r['stop'] - r['at'] if 'stop' in r else '', 'from', r['from'], 'big' if r['flags'] & 32 else '', r.get('a'), r.get('b'), r.get('lo'), r.get('hi'))
        if m['kind'] == 'index': x = index(b, m); print('index', m['at'], m['end'] - m['at'], 'prev', x['prev'], 'n', x['n'])
    for k in hows: print(k, hows[k], 'runs', out[k], '->', size[k])
