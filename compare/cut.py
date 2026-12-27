"""How much of a recording survives if the program dies partway through? Cuts the file at random places.

    cut.py SLAB WORKDIR FILE.rrd TRIES"""
import sys, os, random, subprocess, re, collections, rerun.chunk as rc
sys.path.insert(0, os.path.dirname(os.path.abspath(__file__))); from rrd import frames
exe, work, path, tries = sys.argv[1], sys.argv[2], sys.argv[3], int(sys.argv[4]); random.seed(5); raw = open(path, 'rb').read(); tally = collections.Counter()
ends = [o + 16 + len(b) for k, o, b in frames(path) if k == 2]; mine = f'{work}/c.slab'; subprocess.run([exe, 'import', path, mine], check=True, capture_output=True); own = open(mine, 'rb').read()
for _ in range(tries):
    cut = random.randrange(ends[0], len(raw)); open(f'{work}/c.rrd', 'wb').write(raw[:cut]); whole = sum(e <= cut for e in ends)
    try: r = rc.RrdReader(f'{work}/c.rrd'); got = sum(len(r.stream(store=e).to_chunks()) for e in list(r.recordings()) + list(r.blueprints())); tally['Rerun: every finished chunk' if got == whole else 'Rerun: some'] += 1
    except Exception as e: tally[f'Rerun: {type(e).__name__}'] += 1
    cut = random.randrange(100, len(own)); open(f'{work}/c2.slab', 'wb').write(own[:cut])
    r = subprocess.run([exe, 'check', f'{work}/c2.slab'], capture_output=True, text=True).stderr; m = dict(re.findall(r'(\w+)=(\w+)', r)); tally['ours: opened, nothing in it damaged' if m['bad_blocks'] == m['bad_columns'] == '0' else 'ours: ' + r] += 1
print(os.path.basename(path), dict(tally))
