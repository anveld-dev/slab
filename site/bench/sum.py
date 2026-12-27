"""Puts the rounds of `time.py` together, and says who won what.

    sum.py ROUND.json... OUT.json

Every number keeps its best, middle and worst round. The page shows the best one of each format, because this computer
was busy, and other programs can only ever make something slower. A win has to hold up: it's a draw if two times are
within 10% of each other, or if the middle rounds have another winner than the best ones. Sizes are exact, so they only
draw when they're equal.

OUT.json has the recordings, `numbers[measure][recording][format]` as [best, middle, worst] (sizes as one number of
bytes), and `against[measure][recording][opponent]` as [verdict, how many times, Slab, the other, which one it was,
and for a draw the reason]. Times are in ms, or in µs for `value`, `jump` and `own clock`. It also prints every draw."""
import sys, json, statistics
*rounds, out = sys.argv[1:]
WHAT = {
    'quad_raw': dict(name='drone', about='Two minutes of quadcopter flight data from 51 sensors and programs. Numbers only.', field='one gyroscope axis'),
    'px4a_raw': dict(name='PX4 log', about='A sample log from PX4, software that flies drones. Numbers only.', field='one gyroscope axis'),
    'rerobot1': dict(name='small arm', about='A small arm from Rerun’s examples. Joint angles and positions, no images.', field='gripper readings'),
    'libero': dict(name='simulated arm', about='A simulated arm turns on a stove and sets a pot on it. Two cameras capture small, uncompressed images.', field='every arm command'),
    'nuscenes': dict(name='car', about='A car in traffic with six JPEG cameras, five radars and one lidar.', field='points from one radar'),
    'abc': dict(name='two arms', about='Three cameras film two arms setting up chess pieces. H.264 video fills almost the entire file.', field='one arm’s joint angles'),
    'hiw': dict(name='humanoid', about='A humanoid sweeps the floor. Most of the file is JPEGs from its head and wrist cameras.', field='every photo from one camera'),
}
FILMS = {'abc': 'two arms', 'Sintel_1080_10s_av1': 'Sintel 10 s AV1', 'Big_Buck_Bunny_1080_10s_av1': 'Bunny 10 s AV1', 'Big_Buck_Bunny_1080_1s_h264_nobframes': 'Bunny 1 s H.264', 'Big_Buck_Bunny_1080_1s_h265_nobframes': 'Bunny 1 s H.265', 'Big_Buck_Bunny_1080_1s_vp8': 'Bunny 1 s VP8', 'Big_Buck_Bunny_1080_1s_vp9': 'Bunny 1 s VP9'}
RRD = ('rrd as recorded', 'rrd optimized', 'rrd fields', 'rrd list', 'rrd columns'); BOTH = lambda w: (w, f'{w}, C++', f'{w}, Rust')      # recording was timed with both of MCAP's libraries, and it gets the better one
THEM = {'rrd': RRD, 'mcap': BOTH('mcap zstd'), 'plain': BOTH('mcap plain'), 'lz4': BOTH('mcap lz4')}
more = lambda m: m.endswith('rows/s')      # everything else is better when it's less

seen = {}
for r in rounds:
    for k, who in json.load(open(r)).items():
        if k == 'frames': continue
        m, _, n = k.partition('|')
        if m[:3] in ('row', 'bat'): m, n = k, 'log'
        for w, v in who.items(): seen.setdefault(m, {}).setdefault(n, {}).setdefault(w, []).extend(v)
numbers = {}
for m, by in seen.items():
    for n, who in by.items():
        for w, v in who.items():
            if m == 'size': assert len(set(v)) == 1, (n, w, v); x = v[0]
            else: v.sort(reverse=more(m)); x = [v[0], statistics.median(v), v[-1]]
            numbers.setdefault(m, {}).setdefault(n, {})[w] = x
T = [numbers[f'table {i}'] for i in range(3)]
numbers['tables'] = {n: {w: [round(sum(t[n][w][k] for t in T), 3) for k in range(3)] for w in T[0][n]} for n in T[0]}

def against(m, who, them):
    """Slab and the best of `them`. Best rounds first, then whether the middle rounds agree."""
    ours = who.get('slab') or who.get('slab to the OS'); there = [w for w in them if w in who]
    if not ours or not there: return None
    up = more(m); pick = max if up else min
    if m == 'size':
        w = min(there, key=who.get); a, b = ours, who[w]; how, why = ('win' if a < b else 'lose' if a > b else 'same'), None
    else:
        w = pick(there, key=lambda w: who[w][0]); a, b = ours[0], who[w][0]; c, d = ours[1], pick(who[w][1] for w in there)
        ahead = a > b if up else a < b; close = max(a, b) / min(a, b) < 1.1; turns = (c > d if up else c < d) != ahead
        how, why = ('same', 'close' if close else 'turns') if close or turns else ('win' if ahead else 'lose', None)
    return [how, round(max(a, b) / min(a, b), 6), a, b, w] + ([why] if why else [])
def best_tables(m, n, who, them):
    """The three tables, each from whichever .rrd was quicker at it, added up."""
    there = [w for w in them if w in who]; k = lambda i: sum(min(t[n][w][i] for w in there) for t in T); w = min(there, key=lambda w: who[w][0])
    return {**{x: who[x] for x in who if x == 'slab'}, w: [round(k(0), 3), round(k(1), 3)]}, (w,)
score = {}
for m, by in numbers.items():
    if m.startswith('own clock'): continue
    for n, who in by.items():
        for o, them in THEM.items():
            # By its own clock is the only way MCAP can search, so that's what it gets
            w = {**who, **numbers.get(m.replace('jump', 'own clock'), {}).get(n, {})} if m.startswith('jump') else who
            if m == 'tables' and o == 'rrd': w, them = best_tables(m, n, who, them)
            got = against(m, w, them)
            if got: score.setdefault(m, {}).setdefault(n, {})[o] = got
count = {len(v) for m, by in seen.items() for who in by.values() for v in who.values()}
json.dump(dict(rounds=[min(count), max(count)], recordings=WHAT, films=FILMS, numbers=numbers, against=score), open(out, 'w'), ensure_ascii=False, separators=(',', ':'))
print('rounds', sorted(count))
for m, by in score.items():
    for n, who in by.items():
        for o, x in who.items():
            if x[0] == 'same': c = numbers[m][n]; print(f'draw, {x[5]:5}  {m:18}{n:38}{o:6}{x[2]:>12g}{x[3]:>12g}  {x[4]}')
for o in THEM: print(o, {h: sum(1 for m in ('size', 'one field', 'everything', 'value half', 'tables') for n in WHAT if score[m][n][o][0] == h) for h in ('win', 'same', 'lose')})
