"""What happens when one byte of a recording goes bad, or the end is missing? Same damage to an .rrd,
read back with Rerun's own reader, and to our copy of it.

    damage.py SLAB WORKDIR FILE.rrd TRIES SEED

"Unnoticed" means Rerun's reader raised no error. It may still have logged a warning."""
import sys, os, random, subprocess, hashlib, collections, rerun.chunk as rc
exe, work, path, tries, seed = sys.argv[1], sys.argv[2], sys.argv[3], int(sys.argv[4]), int(sys.argv[5]); random.seed(seed)
sys.path.insert(0, os.path.dirname(os.path.abspath(__file__))); import same
def theirs(p, lazy):
    """Every chunk's actual values, names and types included, in no particular order."""
    r = rc.RrdReader(p); out = []
    for e in list(r.recordings()) + list(r.blueprints()):
        for c in (r.store(store=e).stream() if lazy else r.stream(store=e)):
            b = c.to_record_batch(); b.validate(full=True); h = hashlib.blake2b(repr((e, c.entity_path, sorted((f.name, str(f.type)) for f in b.schema))).encode())
            for _, cols in same.theirs([((), b)]):
                for x in cols: h.update(repr(x[:4]).encode()); h.update(x[4])
            out.append(h.digest())
    return sorted(out)
raw = open(path, 'rb').read(); tmp = f'{work}/d{seed}.rrd'; mine = f'{work}/d{seed}.slab'
subprocess.run([exe, 'import', path, mine], check=True, capture_output=True); own = open(mine, 'rb').read()
subprocess.run([exe, 'dump', mine, tmp + '.dump'], check=True); right = open(tmp + '.dump', 'rb').read()
for lazy in (False, True):
    good = theirs(path, lazy); tally = collections.Counter()
    for _ in range(5): assert theirs(path, lazy) == good, 'the undamaged file must always compare equal'
    for _ in range(tries):
        b = bytearray(raw); at = random.randrange(len(b)); b[at] ^= random.randrange(1, 256); open(tmp, 'wb').write(b)
        try: got = theirs(tmp, lazy)
        except BaseException as e: tally['refused the whole file' if not isinstance(e, KeyboardInterrupt) else 1 / 0] += 1; continue
        tally['no harm done' if got == good else 'chunks missing, unnoticed' if len(got) < len(good) else 'wrong values, unnoticed'] += 1
    print(f"Rerun, {'by its index' if lazy else 'front to back'}: one bad byte, {tries} tries:", dict(tally))
tally = collections.Counter()
for _ in range(tries):
    b = bytearray(own); at = random.randrange(len(b)); b[at] ^= random.randrange(1, 256); open(tmp, 'wb').write(b)
    noticed = subprocess.run([exe, 'check', tmp], capture_output=True).returncode != 0
    r = subprocess.run([exe, 'dump', tmp, tmp + '.dump'], capture_output=True)
    same = r.returncode == 0 and open(tmp + '.dump', 'rb').read() == right
    tally['noticed by a full check' if noticed else 'NOT noticed by a full check'] += 1
    tally['reading: refused the damaged part' if r.returncode else 'reading: no harm done' if same else 'reading: rows missing'] += 1
print(f'Ours: one bad byte, {tries} tries:', dict(tally))
for f in (tmp, tmp + '.dump', mine): os.remove(f)
