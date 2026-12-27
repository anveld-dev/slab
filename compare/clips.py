"""Checks our video handling: which frames are keyframes, how `tidy` groups them, and the clips it finds.

    clips.py make OUT.rrd SEED                  videos in all five codecs, awkwardly logged, plus broken frames
    clips.py check SLAB WORKDIR SEED FILE.rrd  (every path with video in it)

Keyframes are compared with Rerun's own detector and with the marks `rerun rrd optimize` writes. Clips are
compared with a plain search through every frame, then decoded to see that the last picture is the
same as when playing from the start."""
import warnings; warnings.simplefilter('ignore', DeprecationWarning)
import sys, os, random, subprocess, struct, re, collections, numpy as np, pyarrow as pa, rerun as rr, rerun.chunk as rc, rerun_bindings as rb, av
sys.path.insert(0, os.path.dirname(os.path.abspath(__file__))); from same import ours
NAMES = {0x61763031: 'libdav1d', 0x61766331: 'h264', 0x68657631: 'hevc', 0x76703038: 'vp8', 0x76703039: 'vp9'}; MIN = -2**63

def make(out, seed):
    random.seed(seed); rng = np.random.default_rng(seed)
    how = {'H264': ('libx264', {'preset': 'ultrafast', 'x264-params': 'scenecut=0:repeat-headers=1'}), 'H265': ('libx265', {'preset': 'ultrafast', 'x265-params': 'log-level=none:scenecut=0:repeat-headers=1'}), 'VP8': ('libvpx', {'deadline': 'realtime', 'cpu-used': '8'}), 'VP9': ('libvpx-vp9', {'deadline': 'realtime', 'cpu-used': '8'}), 'AV1': ('libsvtav1', {'preset': '12', 'svtav1-params': 'pred-struct=1:rc=0'})}
    with rr.RecordingStream('clips', recording_id='clips') as rec:
        rec.save(out)
        for codec, (enc, opts) in how.items():
            n = 150; gop = random.choice([1, 7, 30, 200]); w = av.open(os.devnull, 'w', format='null'); s = w.add_stream(enc, rate=30, options=opts); s.width, s.height, s.pix_fmt = 320, 240, 'yuv420p'; s.gop_size = gop; s.codec_context.max_b_frames = 0; got = []
            back = rng.integers(0, 255, (240, 320, 3), 'u1')
            for i in range(n):
                p = back.copy(); x = i * 2 % 280; p[50:90, x:x + 40] = (i * 5 % 256, 255 - i, 40); f = av.VideoFrame.from_ndarray(p, 'rgb24')
                got += [bytes(q) for q in s.encode(f)]
            got += [bytes(q) for q in s.encode(None)]; w.close(); got = [g for g in got if g]; n = len(got); kind = getattr(rr.VideoCodec, codec)
            marks = [rb.video_detect_gop_start(g, kind.value) for g in got]; print(codec, n, 'frames,', sum(marks), 'keyframes, gop', gop)
            for style in ('plain', 'marked', 'wrong', 'mixed', 'overlap', 'inline'):
                path = f'/{style}/{codec}'; t = np.arange(n) * 100 + (np.arange(n) % 3 == 1) * -100 * (style == 'mixed')      # mixed: some moments have two frames
                rr.log(path, rr.VideoStream(kind), static=True, recording=rec); cut = sorted({0, n, *random.sample(range(1, n), random.choice([0, 3, 40]))}); order = list(zip(cut, cut[1:]))
                if style == 'overlap':      # chunks whose times run through each other
                    for q in range(0, n, 24):
                        for part in (range(q, min(n, q + 24), 2), range(q + 1, min(n, q + 24), 2)):
                            if len(part): rr.send_columns(path, [rr.TimeColumn('n', sequence=t[list(part)])], rr.VideoStream.columns(sample=[got[i] for i in part]), recording=rec)
                    continue
                if style == 'inline':      # only keyframes come with a mark, which makes them look like a different kind of row
                    for i in range(n): rr.set_time('n', sequence=t[i], recording=rec); rr.log(path, rr.VideoStream.from_fields(sample=got[i], **({'is_keyframe': True} if marks[i] else {})), recording=rec); rec.flush() if i % 9 == 0 else None
                    continue
                for a, z in order: rr.send_columns(path, [rr.TimeColumn('n', sequence=t[a:z]), rr.TimeColumn('back', sequence=-t[a:z])] if style == 'mixed' else [rr.TimeColumn('n', sequence=t[a:z])], rr.VideoStream.columns(sample=got[a:z]), recording=rec)
                if style == 'marked': k = np.nonzero(marks)[0]
                elif style == 'wrong': k = np.array(sorted(random.sample(range(n), 6)))
                else: continue
                rr.send_columns(path, [rr.TimeColumn('n', sequence=t[k])], rr.VideoStream.columns(is_keyframe=[True] * len(k)), recording=rec)
            # Damaged frames: a few flipped bits near the start, cut short, or run together.
            bad = []
            for i in range(1500):
                g = bytearray(random.choice([x for x, m in zip(got, marks) if m] if random.random() < .7 else got)[:random.choice([12, 40, 400])])
                for _ in range(random.choice([0, 1, 1, 2, 5])): g[random.randrange(min(len(g), random.choice([4, 12, 60])))] ^= 1 << random.randrange(8)
                g = g[:random.choice([1, 5, 9, 10, 11, 20, 400])] if random.random() < .3 else g
                bad.append(bytes(g + (random.choice(got)[:50] if random.random() < .1 else b'')))
            rr.log(f'/broken/{codec}', rr.VideoStream(kind), static=True, recording=rec); rr.send_columns(f'/broken/{codec}', [rr.TimeColumn('n', sequence=np.arange(len(bad)))], rr.VideoStream.columns(sample=bad), recording=rec)

def detect(g, codec):
    try: return bool(rb.video_detect_gop_start(g, codec))
    except Exception: return None      # looks like the start of a video, but its settings make no sense

def detect_all(frames, codec):
    """Some damaged H.265 frames crash Rerun's detector and Python with it, so ask from another process."""
    out = []
    while len(out) < len(frames):
        r, w = os.pipe(); pid = os.fork()
        if not pid:
            os.dup2(os.open(os.devnull, os.O_WRONLY), 2)
            for g in frames[len(out):]: os.write(w, b'?NY'[[None, False, True].index(detect(g, codec) if g is not None else False)::3][:1])
            os._exit(0)
        os.close(w); got = b''
        while x := os.read(r, 1 << 16): got += x
        os.close(r); os.waitpid(pid, 0); out += [{63: None, 78: False, 89: True}[c] for c in got]
        if len(out) < len(frames): out.append(None); crashes.append(len(out) - 1)
    return out
crashes = []

def unlist(b):
    """The first value in each row of a dumped list, as (null?, bytes)."""
    n = struct.unpack_from('<Q', b)[0]; ok = np.frombuffer(b, 'u1', n, 8); k = np.frombuffer(b, '<u4', n, 8 + n); at = 8 + 5 * n; m = struct.unpack_from('<Q', b, at)[0]; return n, ok, k, m, at + 8

def frames_in(b):
    n, ok, k, m, at = unlist(b); lens = np.frombuffer(b, '<u4', m, at + m); at += 5 * m
    if len(b) - at > int(lens.sum()): at = len(b) - int(lens.sum())      # a list of numbers says how many it has, and which are real
    ends = np.concatenate([[0], np.cumsum(lens, dtype='i8')]); first = np.concatenate([[0], np.cumsum(k, dtype='i8')]); return [bytes(b[at + ends[first[i]]:at + ends[first[i] + 1]]) if k[i] else None for i in range(n)]

def bools_in(b): n, ok, k, m, at = unlist(b); v = b[at + m:]; first = np.concatenate([[0], np.cumsum(k, dtype='i8')]); return [v[first[i]] if k[i] else None for i in range(n)]
def nums(b): n = struct.unpack_from('<Q', b)[0]; return np.frombuffer(b, '<i8', n, 8 + n)

def read(exe, f, work):
    """Every video in one of our files: chunks of (clock -> times, row IDs, frames), and marks per clock."""
    subprocess.run([exe, 'dump', f, f'{work}/d.bin'], check=True); chunks, marks = collections.defaultdict(list), collections.defaultdict(list)
    for (lay, app, name, path, c), cols in ours(f'{work}/d.bin'):
        d = {x[0]: x[4] for x in cols}; clocks = {x[0]: nums(x[4]) for x in cols[:c]}
        ids = list(zip(np.frombuffer(d['row time'], '<u8', offset=8 + len(d['row time'][8:]) // 9).tolist(), np.frombuffer(d['row count'], '<u8', offset=8 + len(d['row count'][8:]) // 9).tolist()))
        if 'VideoStream:sample' in d and c: chunks[path].append((clocks, ids, frames_in(d['VideoStream:sample'])))
        if 'VideoStream:is_keyframe' in d and c:
            for i, v in enumerate(bools_in(d['VideoStream:is_keyframe'])):
                if v is not None: marks[path].append(({k: int(t[i]) for k, t in clocks.items()}, ids[i], v))
    return chunks, marks

def pictures(codec, frames):
    # One of Rerun's own test videos has a frame the decoder refuses, even played from the start.
    c = av.CodecContext.create(NAMES[codec], 'r'); c.thread_count = 1; out = []
    for i, g in enumerate(frames): 
        try: out += c.decode(av.Packet(g))
        except av.error.InvalidDataError: pass
    out += c.decode(None); return out

def check(exe, work, seed, f):
    random.seed(seed); os.makedirs(work, exist_ok=True); name = os.path.basename(f); bad = 0; run = lambda *a: subprocess.run([exe, *a], check=True, capture_output=True, text=True).stderr
    def wrong(*a): nonlocal bad; bad += 1; print('  ', name, *a) if bad < 25 else None
    raw, neat, again, opt, optd = (f'{work}/{x}' for x in ('raw.slab', 'neat.slab', 'again.slab', 'opt.rrd', 'optd.slab'))
    run('import', f, raw); note = run('tidy', raw, neat, 'remark'); warn = run('tidy', raw, again); print(name, '|', note.strip(), '|', warn.strip().split('\n')[0] if 'wrong' in warn else 'marks fine')
    left = run('tidy', neat, again); 'wrong' in left and wrong('marks still wrong after remark:', left)
    has_opt = subprocess.run([sys.executable, '-m', 'rerun', 'rrd', 'optimize', f, '-o', opt], capture_output=True, text=True); has_opt = has_opt.returncode == 0 or print('   rerun optimize said:', has_opt.stderr.strip()[-300:])
    r = rc.RrdReader(f); e = r.recordings()[0]; codecs = {}
    for c in r.stream(store=e):
        b = c.to_record_batch()
        if 'VideoStream:codec' in b.schema.names: codecs.setdefault(c.entity_path, next((x[0] for x in b.column('VideoStream:codec').to_pylist() if x), None))
    before, _ = read(exe, raw, work); after, marks = read(exe, neat, work); theirs = {}
    if has_opt: run('import', opt, optd); theirs_c, theirs = read(exe, optd, work)
    keys = 0; total = 0; ask = []; want = []
    for path, chunks in before.items():
        codec = codecs[path]; flat = lambda cs: sorted((i, {k: int(t[j]) for k, t in c.items()}, g) for c, ids, gs in cs for j, (i, g) in enumerate(zip(ids, gs)))
        rows = flat(chunks); total += len(rows)
        if flat(after[path]) != rows: wrong(path, 'tidy changed the frames')
        real = detect_all([g for _, _, g in rows], codec); keys += sum(map(bool, real))
        mine = sorted((i, tuple(t.items())) for t, i, v in marks[path]); should = [(i, tuple(t.items())) for (i, t, _), k in zip(rows, real) if k]
        unsure = {i for (i, _, _), k in zip(rows, real) if k is None}; mine = [x for x in mine if x[0] not in unsure]
        if mine != should: d = sorted(set(mine) ^ set(should)); wrong(path, f'marks: ours {len(mine)}, Rerun\'s detector {len(should)}', len(unsure), [(('ours' if x in mine else 'theirs'), next(g for i, _, g in rows if i == x[0])[:40].hex()) for x in d[:2]])
        clock = min(rows[0][1]); real = [k is None and i in {x for _, x, _ in marks[path]} or bool(k) for (i, _, _), k in zip(rows, real)]
        if theirs.get(path) and not unsure and not path.startswith('/wrong'):
            a, b = sorted({t[clock] for t, _, _ in marks[path]}), sorted({t[clock] for t, _, _ in theirs[path]})
            if a != b: wrong(path, 'marks differ from rerun optimize:', len(a), len(b))
        # Every chunk but the first starts with a keyframe, in the order of the first clock.
        ks = {i for (i, _, _), k in zip(rows, real) if k}
        for j, (t, ids, gs) in enumerate(sorted(after[path], key=lambda c: (int(next(iter(c[0].values()))[0]), c[1][0]))):
            if j and ids[0] not in ks and ks: wrong(path, 'chunk', j, 'does not start with a keyframe')
        if path.startswith('/broken'): continue
        for clock in rows[0][1]:
            line = sorted((t[clock], i, g, k) for (i, t, g), k in zip(rows, real)); ts = [x[0] for x in line]
            for _ in range(25 if len(before) > 1 else 60):
                t = random.choice(ts) + random.choice([0, 0, 1, -1, 50]) if random.random() < .95 else random.choice([ts[0] - 1, ts[-1] + 10**6, 2**63 - 1, MIN]); end = max((x for x in ts if x <= t), default=None); upto = [x for x in line if end is not None and x[0] <= end]
                k = max((j for j, x in enumerate(upto) if x[3]), default=None); ask.append(f'{e.application_id}\t{e.recording_id}\t{path}\t{clock}\t{t}'); want.append((path, clock, t, codec, None if k is None else [(x[0], x[2]) for x in upto[k:]], [x[2] for x in upto]))
    open(f'{work}/q.txt', 'w').write('\n'.join(ask)); decoded = 0
    for label, a in (('as imported', raw), ('tidied', neat), ('optimized by Rerun', optd if has_opt else None)):
        if not a: continue
        said = run('clips', f'{work}/q.txt', f'{work}/c.bin', a); b = memoryview(open(f'{work}/c.bin', 'rb').read()); at = 0; longer = 0
        for q, (path, clock, t, codec, exp, everything) in enumerate(want):
            n = struct.unpack_from('<Q', b, at)[0]; one = bytes(b[at + 8:at + 8 + n]); at += 8 + n
            if (n > 0) != (exp is not None): wrong(label, path, clock, t, 'ours', n > 0, 'expected', exp is not None); continue
            if not n: continue
            c = struct.unpack_from('<Q', one)[0]; m = struct.unpack_from('<Q', one, 8)[0]; got = list(zip(nums(one[8:8 + 8 + 9 * m]).tolist(), frames_in(one[8 + 8 + 9 * m:])))
            if c != codec: wrong(label, path, 'codec', c)
            # Marks that miss a keyframe only make a clip longer.
            if got != exp:
                if label != 'tidied' and '/wrong' in path and got[-len(exp):] == exp and detect(got[0][1], codec): longer += 1
                else: wrong(label, path, clock, t, 'clip differs: ours', len(got), 'expected', len(exp)); continue
            if clock == 'back' or decoded > 60 or label != 'tidied' or random.random() < .7: continue
            x, y = pictures(codec, [g for _, g in got]), pictures(codec, everything); decoded += 1
            if not x or not y or (x[-1].to_ndarray() != y[-1].to_ndarray()).any(): wrong(label, path, clock, t, 'last picture differs', len(x), len(y), len(got), len(everything))
        print(f'   {label}: {said.strip()}' + (f', {longer} longer than needed because of wrong marks' if longer else ''))
    print(f'{name}: {total} frames, {keys} keyframes, {len(want)} clips, {decoded} decoded, {bad} wrong' + (f', and {len(crashes)} frames that crash Rerun' if crashes else '')); return bad

if __name__ == '__main__': sys.exit(make(sys.argv[2], int(sys.argv[3])) if sys.argv[1] == 'make' else check(sys.argv[2], sys.argv[3], int(sys.argv[4]), sys.argv[5]) > 0)
