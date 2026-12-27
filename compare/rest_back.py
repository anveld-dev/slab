"""Do odd readings come out of both exports as they went in?

    rest_back.py SLAB WORKDIR HOW_MANY [FIRST_SEED]

Python makes up a recording with odd-shaped readings and plain messages, and writes it as an MCAP by the rules that
src/mcap.blood follows. We import that, export it as an MCAP, import that one, and export it as Parquet. Then `mcap` and pyarrow read
what came out, and it's compared with what Python knows should be there."""
import sys, os, io, json, math, random, struct, base64, subprocess, shutil, collections, numpy as np, pyarrow as pa, pyarrow.parquet as pq
from mcap.reader import NonSeekingReader
from mcap.writer import Writer, CompressionType
exe, work = os.path.abspath(sys.argv[1]), sys.argv[2]; os.makedirs(work, exist_ok=True)
CODE = dict(I64=0, F64=1, F32=2, I32=3, I16=4, I8=5, U64=6, U32=7, U16=8, U8=9, Bool=10, Text=11, Bytes=12, F16=13, List=14, Fixed=15, Struct=16, Union=17)
SAID = 1_700_000_000_000_000_500  # when the first plain message was

# ---- A channel's description, as our format writes it ----
u32 = lambda v: struct.pack('<I', v)
txt = lambda s: u32(len(s.encode())) + s.encode()
def notes(m): return u32(len(m)) + b''.join(txt(k) + txt(v) for k, v in m)
class F:
    def __init__(f, name, kind, kids=(), size=0, unit=''): f.name, f.kind, f.kids, f.size, f.unit = name, kind, list(kids), size, unit
    def packed(f): return bytes([CODE[f.kind]]) + txt(f.name) + txt(f.unit) + notes([]) + (u32(f.size) if f.kind == 'Fixed' else b'') + (struct.pack('<H', len(f.kids)) + b''.join(k.packed() for k in f.kids) if CODE[f.kind] > 13 else b'')
def described(path, fields, clocks=0): return struct.pack('<IIIB', 0, 0, clocks, 0) + txt(path) + u32(len(fields)) + b''.join(f.packed() for f in fields) + notes([('made by', 'Python')])
def recording(app, name, said): return struct.pack('<IB', 0, 0) + txt(app) + txt(name) + notes(said)

# ---- Values: what Python knows, and as JSON ----
WIDTH = dict(I64=64, I32=32, I16=16, I8=8, U64=64, U32=32, U16=16, U8=8); FLOAT = dict(F64=('<d', 'd'), F32=('<f', 'f'), F16=('<e', 'e'))
def words(r): return ''.join(r.choice('ab "\\\n\t\x00\x7f/é漢😀{}[],:') for _ in range(r.randrange(9)))
def kind(r, name, depth=0, simple=False):
    k = r.choice([k for k in CODE if CODE[k] < 14] + ([] if depth > 2 else ['List', 'Fixed', 'Struct'] + ([] if simple else ['Union'])))
    n = 1 if k in ('List', 'Fixed') else r.randrange(1, 4) if CODE[k] > 13 else 0
    return F(name, k, [kind(r, f'k{i}' if simple else r.choice(['x', 'y', 'a key']), depth + 1, simple) for i in range(n)], r.randrange(1, 4) if k == 'Fixed' else 0)
def value(r, f, maybe=True):
    k = f.kind
    if maybe and r.random() < .15: return None
    if k in WIDTH: w = WIDTH[k]; lo, hi = (-2**(w - 1), 2**(w - 1) - 1) if k[0] == 'I' else (0, 2**w - 1); return r.choice([lo, hi, 0, 1, r.randint(lo, hi)])
    if k in FLOAT: c, _ = FLOAT[k]; return struct.unpack(c, r.randbytes(struct.calcsize(c)))[0] if r.random() < .6 else r.choice([0.0, -0.0, 1.5, math.inf, -math.inf, math.nan, .25])
    if k == 'Bool': return r.random() < .5
    if k == 'Text': return words(r)
    if k == 'Bytes': return r.randbytes(r.randrange(9))
    if k == 'List': return [value(r, f.kids[0]) for _ in range(r.randrange(4))]
    if k == 'Fixed': return [value(r, f.kids[0]) for _ in range(f.size)]
    if k == 'Struct': return tuple(value(r, x) for x in f.kids)
    n = r.randrange(len(f.kids)); return {n: value(r, f.kids[n])}
def keys(fields):
    out = []
    for f in fields:
        n, i = f.name, 2
        while n in out: n = f'{f.name} ({i})'; i += 1
        out.append(n)
    return out
def told(f, v):
    """As JSON."""
    if v is None: return None
    if f.kind in FLOAT:
        if math.isfinite(v): return v if f.kind == 'F64' else float(str(np.float32(v))) if f.kind == 'F32' else v
        if math.isinf(v): return 'Infinity' if v > 0 else '-Infinity'
        b = struct.pack('>' + FLOAT[f.kind][1], v).hex(); return 'NaN' if b.lstrip('7').strip('0') in ('ff8', 'fc', 'e') and b[0] == '7' else 'NaN:' + b
    if f.kind == 'Bytes': return base64.b64encode(v).decode()
    if f.kind in ('List', 'Fixed'): return [told(f.kids[0], x) for x in v]
    if f.kind == 'Struct': return row(f.kids, v)
    if f.kind == 'Union': (n, x), = v.items(); return {keys(f.kids)[n]: told(f.kids[n], x)}
    return v
def row(fields, v): return {k: told(f, x) for k, f, x in zip(keys(fields), fields, v) if x is not None}
def exact(v): return json.dumps(v, sort_keys=True)

class Channel:
    def __init__(c, path, fields, rows, clocks=0): c.path, c.fields, c.rows, c.clocks = path, fields, rows, clocks

def made_up(r):
    unit = r.choice(['unix ns', 'ns', 'count']); t0 = 1_700_000_000_000_000_000 if unit == 'unix ns' else 0
    n = r.randrange(1, 300); times = sorted(t0 + r.randrange(10_000) * 1000 for _ in range(n)); out = []
    odd = [kind(r, r.choice(['v', 'w', 't'])) for _ in range(r.randrange(1, 5))]
    out.append(Channel('/arm', [F('t', 'I64', unit=unit)] + odd, [(t, *[value(r, f) for f in odd]) for t in times], clocks=1))
    if r.random() < .5: out.append(Channel('/fixed', [F('v', 'Text')], [('always',)]))
    if r.random() < .3: out.append(Channel('/nothing', [F('t', 'I64', unit=unit), F('v', 'F64')], [], clocks=1))
    return out, unit

def write(path, about, channels, r):
    """The channels take turns, a few rows at a time, in chunks or not."""
    with open(path, 'wb') as f:
        w = Writer(f, compression=r.choice([CompressionType.ZSTD, CompressionType.LZ4, CompressionType.NONE]), chunk_size=r.choice([200, 5000, 10**6])); w.start(); left = []
        if r.random() < .7: plain = w.register_channel('/said', 'text', 0, {'k': 'v'}); left.append((plain, [(SAID + i, b'hello %d' % i) for i in range(20)]))
        for c in channels:
            s = w.register_schema('slab.X', 'jsonschema', b'{"type":"object"}'); i = w.register_channel(c.path, 'json', s, {'slab:schema': base64.b64encode(described(c.path, c.fields, c.clocks)).decode(), 'slab:about': base64.b64encode(recording(*about)).decode()})
            left.append((i, [(7, json.dumps(row(c.fields, x), ensure_ascii=r.random() < .5).encode()) for x in c.rows]))
        while left:
            i, l = r.choice(left); n = r.randrange(1, 40)
            for t, d in l[:n]: w.add_message(i, t, d, t)
            del l[:n]
            if not l: left.remove((i, l))
        w.finish()

def run(*a):
    x = subprocess.run([exe, *a], capture_output=True, text=True); assert x.returncode == 0, (a, x.stderr); return x.stderr
def read(path):
    out = collections.defaultdict(list); told = {}
    for s, c, m in NonSeekingReader(open(path, 'rb')).iter_messages(log_time_order=False): out[c.topic].append((m.log_time, m.data)); told[c.topic] = c, s
    return out, told

def check(seed):
    r = random.Random(seed); bad = []; at = f'{work}/{seed}'; say = lambda *x: bad.append(' '.join(str(y)[:150] for y in x))
    channels, unit = made_up(r); about = ('app', f'rec {seed}', [('note', 'x')])
    write(at + '.1', about, channels, r); run('mcap-import', at + '.1', at + '.a'); run('mcap-export', at + '.a', at + '.2'); run('mcap-import', at + '.2', at + '.b'); run('mcap-export', at + '.b', at + '.3'); run('parquet', at + '.b', at + '.pq')
    # The MCAP.
    if open(at + '.2', 'rb').read() != open(at + '.3', 'rb').read(): say('a second trip changes it')
    (first, _), (got, info) = read(at + '.1'), read(at + '.2')
    if first['/said'] != got['/said']: say('messages differ')
    # Times are dates if anything has one, or else count from the start. What has neither gets the earliest there is.
    dates = [t for t, _ in first['/said']] + [x[0] for c in channels if c.clocks and unit == 'unix ns' for x in c.rows]; on = 'unix ns' if dates or unit == 'count' else 'ns'
    start = min(dates or [x[0] for c in channels if c.clocks and unit == 'ns' for x in c.rows], default=0)
    for c in channels:
        want = [exact(row(c.fields, x)) for x in c.rows]; have = [exact(json.loads(d)) for _, d in got[c.path]]
        if want != have: say(c.path, len(want), len(have), next(((a, b) for a, b in zip(want, have) if a != b), ''))
        if not c.rows: continue
        m = info[c.path][0].metadata
        if (m['slab:app'], m['slab:recording'], m['made by'], m['note']) != (about[0], about[1], 'Python', 'x'): say('notes', m)
        if base64.b64decode(m['slab:schema']) != described(c.path, c.fields, c.clocks) or base64.b64decode(m['slab:about']) != recording(*about): say('description', c.path)
        # Where on the timeline a player shows it.
        when = [x[0] if c.clocks and unit == on else start for x in c.rows]
        if when != [t for t, _ in got[c.path]]: say('times', c.path, when[:3], got[c.path][0][0])
    # Parquet.
    files = {os.path.relpath(os.path.join(d, x), at + '.pq')[:-8] for d, _, l in os.walk(at + '.pq') for x in l}; named = {(x['what'], x['path']): x for x in pq.read_table(at + '.pq/about/tables.parquet').to_pylist()}
    if {x['file'][:-8] for x in named.values()} | {'about/tables'} != files: say('not all files are listed', files, named)
    table = lambda what, path: pq.read_table(f'{at}.pq/{named[what, path]["file"]}')
    for c in channels:
        t = table('readings', c.path)
        if t.num_rows != len(c.rows) or named['readings', c.path]['rows'] != len(c.rows): say('rows', c.path)
    for e in ('.1', '.2', '.3', '.a', '.b'): os.remove(at + e)
    shutil.rmtree(at + '.pq'); return bad, sum(len(c.rows) for c in channels)

wrong = rows = 0
for s in range(int(sys.argv[4]) if len(sys.argv) > 4 else 0, (int(sys.argv[4]) if len(sys.argv) > 4 else 0) + int(sys.argv[3])):
    b, n = check(s); rows += n; wrong += len(b)
    for x in b[:4]: print(s, x)
print(f'{sys.argv[3]} files, {rows} rows: {wrong} wrong'); sys.exit(wrong > 0)
