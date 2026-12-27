"""Slab, .rrd and MCAP, asked the same things in turn. One thread each, the files already in memory.

    time.py SLAB RERUN_NATIVE MCAP_CPP RECORDINGS WORK OUT.json files|tables|video|log ROUNDS [NAME...]

RERUN_NATIVE is compare/native: Rerun's own crates and the official mcap crate, built with
`cargo build --release`. MCAP_CPP is compare/cpp/mcap.cpp, which only records. RECORDINGS has a folder for each recording, see README.md. A round asks every format once, one
after the other, so a busy moment hits them all. Every number of every round is kept; `sum.py` picks."""
import subprocess, sys, re, os, json
exe, native, cpp, home, work, out, what, rounds = *sys.argv[1:8], int(sys.argv[8]); only = sys.argv[9:]
CASES = {'quad_raw': ('bench', '6f7766020b7f4598849aa6acbd5d1ea7', '/sensor_combined/0', 'gyro_rad_0', 't'), 'px4a_raw': ('bench', '655e3a3d574044c49e3ae2fd593291c3', '/sensor_combined/0', 'gyro_rad_0', 't'),
    'rerobot1': ('rerun_example_rerobot', 'episode_1', '/gripper/grip', 'Scalars:scalars', 'robot_time'), 'libero': ('libero', 'libero_10/KITCHEN_SCENE3_turn_on_the_stove_and_put_the_moka_pot_on_it__demo_45', '/demo', 'actions', 'sim_time'),
    'nuscenes': ('rerun_example_nuscenes', '7ed9493f86b141e69141dffe442b88dd', '/world/ego_vehicle/RADAR_FRONT_RIGHT', 'Points3D:positions', 'timestamp'),
    'abc': ('abc_130k', 'set_up_the_chess_pieces_on_the_board__9e1bf3fa-e355-492a-a957-d1f3836c5fcc', '/right/arm/state/q', 'Scalars:scalars', 'message_log_time'),
    'hiw': ('hiw_500', 'Sweep-Floor__episode_2026-05-19_14-35-04__episode_0006', '/camera/head/left', 'EncodedImage:blob', 'message_log_time')}
RRD, MCAP = {'rrd as recorded': 'a.rrd', 'rrd optimized': 'b.rrd'}, {'mcap zstd': 'z.mcap', 'mcap lz4': 'l.mcap', 'mcap plain': 'n.mcap'}
T = {}; env = {**os.environ, 'MALLOC_MMAP_THRESHOLD_': '131072'} if what == 'log' else None
run = lambda *a: subprocess.run([str(x) for x in a], capture_output=True, text=True, check=True, env=env)
def put(k, who, v): T.setdefault(k, {}).setdefault(who, []).append(v)
fl = lambda s: [float(x) for x in s.split('\t')]
def warm(*p):
    for q in p: open(q, 'rb').read()
at = lambda n, f: f'{home}/{n}/{f}'; bin_ = f'{work}/o{os.getpid()}'
for r in range(rounds):
    if what in ('files', 'tables'):
        for n in only or CASES:
            app, rec, path, field, clock = CASES[n]; mine = at(n, 's.slab')
            if r == 0: warm(mine, *(at(n, f) for f in {**RRD, **MCAP}.values()))
            if what == 'files':
                if r == 0:
                    for k, f in {**RRD, 'slab': 's.slab', 'slab as recorded': 'i.slab', **MCAP}.items(): put(f'size|{n}', k, os.path.getsize(at(n, f)))
                counts = set()
                for k, f in RRD.items():
                    q = fl(run(native, 'time', at(n, f), path, field).stdout); put(f'one field|{n}', k, q[1]); put(f'everything|{n}', k, q[2])
                    q = fl(run(native, 'ask', at(n, f), at(n, 'mo.txt')).stdout.splitlines()[0]); put(f'value half|{n}', k, q[0]); put(f'value 99|{n}', k, q[1]); counts.add(int(q[3]))
                w = [int(x) for x in re.findall(r'\d+', run(exe, 'time', mine, app, rec, path, field, clock).stdout)]; put(f'one field|{n}', 'slab', (w[0] + w[1]) / 1e3); put(f'everything|{n}', 'slab', w[2] / 1e3)
                g = re.search(r'(\d+) answered.*nanosecond (\d+) (\d+)', run(exe, 'ask', at(n, 'mo.txt'), bin_, mine).stderr); put(f'value half|{n}', 'slab', int(g[2]) / 1e3); put(f'value 99|{n}', 'slab', int(g[3]) / 1e3); counts.add(int(g[1]))
                for k, f in MCAP.items():
                    q = fl(run(native, 'others', 'time', at(n, f), path, field).stdout); put(f'one field|{n}', k, q[1]); put(f'everything|{n}', k, q[2])
                    q = fl(run(native, 'others', 'ask', at(n, f), at(n, 'mo.txt')).stdout); put(f'value half|{n}', k, q[0]); put(f'value 99|{n}', k, q[1]); counts.add(int(q[3]))
                assert len(counts) == 1, (n, counts)
            else:
                qs = [at(n, f't{i}.txt') for i in range(3)]; rows = set()
                for k, f in {**RRD, 'slab': 's.slab', **MCAP}.items():
                    L = run(*((native, 'table') if k in RRD else (exe, 'tables') if k == 'slab' else (native, 'others', 'table')), at(n, f), *qs).stdout.splitlines(); rows.add(tuple(l.split('\t')[1] for l in L))
                    for i, l in enumerate(L): put(f'table {i}|{n}', k, float(l.split('\t')[0]) / (1e3 if k == 'slab' else 1))
                assert len(rows) == 1, (n, rows)
            print(r, n, flush=True)
    elif what == 'video':
        for w in only or sorted(os.listdir(f'{home}/v')):
            q, v = at(f'v/{w}', 'q.txt'), lambda f: at(f'v/{w}', f)
            if r == 0: warm(v('b.rrd'), v('s.slab'), *(v(f) for f in MCAP.values()))
            x = fl(run(native, 'clips', v('b.rrd'), q).stdout.splitlines()[0]); put(f'jump half|{w}', 'rrd optimized', x[0]); put(f'jump 99|{w}', 'rrd optimized', x[1]); frames = {'rrd': int(x[3])}
            g = re.search(r'(\d+) frames.*nanosecond (\d+) (\d+)', run(exe, 'clips', q, bin_, v('s.slab')).stderr); put(f'jump half|{w}', 'slab', int(g[2]) / 1e3); put(f'jump 99|{w}', 'slab', int(g[3]) / 1e3); frames['slab'] = int(g[1])
            for k, f in MCAP.items():
                x = fl(run(native, 'others', 'clips', v(f), q).stdout); put(f'jump half|{w}', k, x[0]); put(f'jump 99|{w}', k, x[1]); frames[k] = int(x[3])
                if w == 'abc': x = fl(run(native, 'others', 'clips', v(f), q, 'message_log_time').stdout); put(f'own clock half|{w}', k, x[0]); put(f'own clock 99|{w}', k, x[1])
            T.setdefault('frames', {})[w] = frames; print(r, w, flush=True)
    else:
        L = f'{home}/quad.bin'
        for h in ('fields', 'list', 'columns'):
            s = run(native, 'record', L, f'{work}/rec.rrd', h, 5, 0).stdout.splitlines()[-1]; m = re.search(r'(\d+) rows/s\t(\d+) ns.*?peak (\d+) MB.*?([\d.]+) MB on disk.*?half under (\d+) ns, 99% under (\d+)', s); k = 'batch' if h == 'columns' else 'row'
            for x, v in zip(('rows/s', 'cpu ns', 'memory', 'file', 'call half', 'call 99'), m.groups()): put(f'{k} {x}', 'rrd ' + h, float(v))
        for m_ in ('row', 'batch'):
            for b in ('', 'buffered'):
                s = run(exe, 'log', L, f'{work}/rec.slab', m_, 5, 1, 1000, *([b] if b else [])); g = dict(re.findall(r'(\w+)=(\d+)', s.stdout + s.stderr)); k = 'slab' + (' to the OS' if b else ' forced to disk')
                for x, v in (('rows/s', float(g['rows_s'])), ('cpu ns', float(g['cpu_ns_row'])), ('memory', float(g['rss']) / 1e6), ('file', float(g['bytes']) / 1e6), ('call half', float(g['p50'])), ('call 99', float(g['p99']))): put(f'{m_} {x}', k, v)
            for h, k in (('z', 'mcap zstd'), ('zt', 'mcap zstd, many threads'), ('l', 'mcap lz4'), ('n', 'mcap plain')):
                for lib, how in (('Rust', (native, 'others', 'record')), ('C++', (cpp,))):
                    if h == 'zt' and lib == 'C++': continue      # it only has the one
                    m = re.search(r'(\d+) rows/s\t(\d+) ns.*?peak (\d+) MB.*?([\d.]+) MB on disk.*?half under (\d+) ns, 99% under (\d+)', run(*how, L, f'{work}/rec_{h}.mcap', h, 1 if m_ == 'row' else 1000, 5).stdout)
                    for x, v in zip(('rows/s', 'cpu ns', 'memory', 'file', 'call half', 'call 99'), m.groups()): put(f'{m_} {x}', f'{k}, {lib}', float(v))
        print(r, flush=True)
    json.dump(T, open(out, 'w'), indent=1)
