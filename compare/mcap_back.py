"""Does everything that isn't a message survive a trip through MCAP?

    mcap_back.py SLAB WORKDIR FILE.rrd...

Each .rrd is imported, exported as an MCAP, imported again and exported as an .rrd. That should have the same rows as
the first one, in the same order, with every value the same to the bit. Chunks don't start and end in the same
places, so the rows of a channel are joined first. Both .rrd files are read with pyarrow, not with our code, and the
MCAP with the `mcap` library: one JSON message for every row, and its schema has a place for every key."""
import sys, os, json, subprocess, collections, struct, pyarrow as pa
sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
from same import stored, plain
from mcap.reader import NonSeekingReader
exe, work = os.path.abspath(sys.argv[1]), sys.argv[2]; os.makedirs(work, exist_ok=True); wrong = 0

def run(*a):
    x = subprocess.run([exe, *a], capture_output=True, text=True); assert x.returncode == 0, (a, x.stderr); return x.stderr
def notes(m): return tuple(sorted((k, v) for k, v in (m or {}).items() if k not in (b'rerun:id', b'rerun:is_sorted') and not k.startswith(b'rerun:latency')))
def joined(path):
    """Every channel: its columns, what's said about them, and their values, of all its chunks together."""
    parts = collections.defaultdict(list); rows = 0
    for head, b in stored(path): parts[head + (tuple((f.name, str(f.type), notes(f.metadata)) for f in b.schema), notes(b.schema.metadata))].append(b); rows += len(b)
    out = {}
    for k, l in parts.items():
        cols = []
        for i in range(l[0].num_columns):
            a = [getattr(b.column(i), 'storage', b.column(i)) for b in l]; one = []; plain(pa.concat_arrays([x.dictionary_decode() if pa.types.is_dictionary(x.type) else x for x in a]), one); cols.append(b''.join(one))
        out[k] = cols
    return out, rows

def fits(v, s, bad):
    """Whether a value is what the schema says. Only what JSON can't say may be text instead of a number."""
    t = s['type']; ok = v is None or {'object': dict, 'array': list, 'string': str, 'boolean': bool, 'integer': int, 'number': float}[t] is type(v) or t == 'number' and str(v).split(':')[0] in ('NaN', 'Infinity', '-Infinity')
    if not ok: bad.append((v, s)); return
    if t == 'object' and v is not None:
        for k, x in v.items():
            if k in s['properties']: fits(x, s['properties'][k], bad)
            else: bad.append((k, s))
    if t == 'array' and v is not None:
        for x in v: fits(x, s['items'], bad)

for path in sys.argv[3:]:
    n = f'{work}/{os.path.basename(path)}'; run('import', path, n + '.a'); said = run('mcap-export', n + '.a', n + '.mcap'); run('mcap-import', n + '.mcap', n + '.b'); run('export', n + '.b', n)
    a, rows = joined(path); b, _ = joined(n); bad = sum(a.get(k) != b.get(k) for k in a.keys() | b.keys())
    told = 0; odd = []; schemas = {}
    for s, c, m in NonSeekingReader(open(n + '.mcap', 'rb')).iter_messages(log_time_order=False):
        told += 1; assert c.message_encoding == 'json' and s.encoding == 'jsonschema'
        # Every row of a small file, and some of a big one.
        if told % max(1, rows // 5000) == 0: fits(json.loads(m.data), schemas.setdefault(s.id, json.loads(s.data)), odd)
    size = os.path.getsize(n + '.mcap'); wrong += bad + len(odd) + (told != rows)
    print(f'{os.path.basename(path)}: {rows} rows of {len(a)} channels, {sum(len(c) for k in a.values() for c in k):,} bytes of values, {bad} channels different; {told} messages in {size:,} bytes, {len(odd)} unlike their schema', *odd[:2])
    for e in ('', '.a', '.b', '.mcap'): os.remove(n + e)
print(wrong, 'wrong'); sys.exit(wrong > 0)
