# mutants.py FOLDER WORKERS [compare|pipe] [WHICH...] : breaks the code of `compare` and of pipes one change at a time, each in
# a copy of the source in FOLDER. Do the tests notice? What they miss in the pipes goes through pipes.py as well.
import os, sys, shutil, subprocess, queue, threading
HERE = os.path.dirname(os.path.abspath(__file__))
SRC = os.path.dirname(HERE)
W, WORKERS, ONLY = sys.argv[1], int(sys.argv[2]), sys.argv[3] if len(sys.argv) > 3 else ''
FIRST = 5 if ONLY == 'pipe' else 0
C, R, P = 'compare.blood', 'compare_rows.blood', 'pipe.blood'
M = [
    # What counts as the same.
    ('compare', 'NaNs differ by their bits', C, 'if nan != 0 { for v in mut out { if is_nan(v, w) { v = nan } } }', ''),
    ('compare', 'NaNs in lists differ by their bits', C, 'if kid.kind.nan() == 0 || !any_nan(d, w) {', 'if true {'),
    ('compare', 'a missing value in a list counts as what is under it', C, 'if v[r] == 0 { out[r - a] = NOTHING }', 'if v[r] == 0 { out[r - a] = out[r - a] }'),
    ('compare', 'lists of numbers with nulls hash as if they had none', C, 'if v[j] == 0 { flat = false }', ''),
    ('compare', 'the length of long texts is all that counts', C, 'if n > 16 { return sum(b) }', 'if n > 16 { return sum(b[0..16]) ^ n }'),
    ('compare', 'fields of a struct can swap values', C, 'out[r] = knead(out[r], some[r])', 'out[r] = out[r] + some[r]'),
    ('compare', 'types are not compared', C, 'if f.kinds[0] != f.kinds[1] {', 'if false && f.kinds[0] != f.kinds[1] {'),
    ('compare', 'two kinds under one name mix', R, 'if w != BLANK { w = knead(w, c.tag) }', ''),
    ('compare', 'keyframe marks are a difference', C, 'if f.name == KEYFRAME {', 'if false {'),
    ('compare', 'a missing field is not reported', C, 'else { v.add(.Missing, "The field ${f.name} on $who is only in ${letter(side)}") }', ''),
    ('compare', 'a missing path is not reported', C, 'v.add(.Missing, "$who is only in ${letter(side)}, with', 'if false { return }; let _ = ("$who is only in ${letter(side)}, with'),
    ('compare', 'units are not compared', C, 'if f.unit != "" { s.tell(who, "unit$at", topic, side, f.unit) }', ''),
    ('compare', 'names are not reported', C, 'if x.name != y.name { v.add(', 'if false { v.add('),
    ('compare', 'empty rows are not counted', R, 'else if !full && !terms.no_empty {', 'else if false && !full && !terms.no_empty {'),
    ('compare', 'repeated rows with one ID count twice', R, 'w.whole == x.whole && w.id == x.id { continue }', 'w.whole == x.whole && w.id == x.id && x.id == 0 { continue }'),
    ('compare', 'the other half of a repeated row is not looked for', C, 'if again.len() > 0 {', 'if false && again.len() > 0 {'),
    ('compare', 'row IDs are not compared when asked', R, 'let x: u64 = tick(ROW, out.ids[r]); out.whole[r] += x;', 'let x: u64 = tick(ROW, 1); out.whole[r] += x;'),
    # Finding what's off.
    ('compare', 'blocks that look alike are not read', R, 'let same: bool = x.dir[4..x.dir.len()] == y.dir[4..y.dir.len()] && x.small == y.small', 'let same: bool = true'),
    ('compare', 'long runs of twins are not checked', R, 'if same { p.runs_are_right(j, x, mut kit)?; q.runs_are_right(k, y, mut kit)? }', ''),
    ('compare', 'only one of the twins is checked', R, 'p.runs_are_right(j, x, mut kit)?; q.runs_are_right(k, y, mut kit)?', 'p.runs_are_right(j, x, mut kit)?'),
    ('compare', 'gaps between runs are not checked', R, 'if x.0 < seen || x.0 - seen >= LINE || !zeros(kit.raw.view(g, seen, x.0 - seen)) { fail Damaged { at: seen } }; ', ''),
    ('compare', 'short runs are not checked', R, 'if !c.big && !kit.raw.good(g, c, 0, c.size.to_u64()) { return false }', ''),
    ('compare', 'names in a live file are not checked', C, 'if p.o.schemas != names.schemas || p.told != names.recordings { fail', 'if false { fail'),
    ('compare', 'the index block is not checked', C, 'if h.kind == INDEX && std.hash.crc32c(', 'if false && h.kind == INDEX && std.hash.crc32c('),
    ('compare', 'windows lose what is at their end', R, '(t < a.to || a.to == std.i64.MAX)', '(t + 1 < a.to || a.to == std.i64.MAX)'),
    ('compare', 'blocks across a cut are only in one window', R, 'x.1 >= from && (x.0 < to || to == std.i64.MAX)', 'x.0 >= from && (x.0 < to || to == std.i64.MAX)'),
    ('compare', 'a clock that is off is still trusted', C, 'let moved: Vec<bool> = [sums[i][0][c] != sums[i][1][c] for', 'let moved: Vec<bool> = [false && sums[i][0][c] != sums[i][1][c] for'),
    ('compare', 'moved values are not matched', C, 'for h in mut out { h.match_moved() }', ''),
    ('compare', 'a changed value is two rows', R, 'if x.slot == y.slot && x.loose == y.loose { out.push((x, y))', 'if false && x.slot == y.slot && x.loose == y.loose { out.push((x, y))'),
    # Order.
    ('compare', 'order is never looked at', C, 'if s.in_order(parts, i, all) ||', 'if true || s.in_order(parts, i, all) ||'),
    ('compare', 'twins in another order pass', C, 'if same && twins[0] == twins[1] { return true }', 'if same { return true }'),
    ('compare', 'overlapping blocks are passed over', C, 'if !x.3 || (j > 0 && x.0 <= most) || (j + 1 < all.len() && all[j + 1].0 <= x.1) { out.push(x.2) }', 'if !x.3 { out.push(x.2) }'),
    ('compare', 'only the block after counts as overlapping', C, '(j > 0 && x.0 <= most) || ', ''),
    ('compare', 'ties go by where they are, not by ID', R, 'else if x.hi != y.hi { x.hi.cmp(y.hi) } else if x.lo != y.lo { x.lo.cmp(y.lo) }', ''),
    ('compare', 'clears above are left out of the order', C, 'if clears && t.role == READINGS { s.wipers(i) } else { [] }', '[]'),
    ('compare', 'order counts even when told not to', R, 'if terms.no_order { now[q].h + c }', 'if false && terms.no_order { now[q].h + c }'),
    ('compare', 'what differs has exit code 0', 'bench_compare.blood', 'else if v.same() { 0 } else { 1 }', 'else { 0 }'),
    ('compare', 'a torn end is no reason to doubt', 'bench_compare.blood', 'if v.in_doubt() || (torn && (v.same() || !sure)) { 2 }', 'if v.in_doubt() { 2 }'),
    # Pipes.
    ('pipe', 'any input counts as whole', P, 'if size == 0 { fail', 'if size > 0 { return true }; if size == 0 { fail'),
    ('pipe', 'the spare may be missing', P, 'p.front.stop + (spare_len(read_span(fd, size - SPARE_END, SPARE_END)?) ?? 0) == size', 'true'),
    ('pipe', 'an unfinished recording passes', P, 'if !p.o.clean || p.o.lost_blocks > 0 { return false }', ''),
    ('pipe', 'half an .rrd passes', P, '        at += 16 + n\n    }\n    over\n', '        at += 16 + n\n    }\n    true\n'),
    ('pipe', 'half an MCAP passes', P, 'return size >= 16 && read_span(fd, size - 8, 8)? == start[0..8]', 'return true'),
    ('pipe', 'the program dies without a word when its reader does', P, 'let _ = Mem.on_signal(std.os.SIGPIPE, std.os.SIG_IGN)', ''),
    ('pipe', 'a recording may go to a terminal', P, 'if Mem.is_terminal(1) == 1 { fail', 'if false { fail'),
    ('pipe', 'waits for input from a terminal', P, 'if Mem.is_terminal(0) == 1 { fail', 'if false { fail'),
    ('pipe', 'a file that was read from already is used as it is', P, 'if at != .Some(0) || size == 0 { return false }', 'if size == 0 { return false }'),
    ('pipe', 'the copy of what comes in keeps its name', P, '(try std.os.open(dir, std.os.O_RDWR | std.os.o_directory() | 0x40_0000, 384))', '(try std.os.open(std.path.join(dir, "left"), std.os.O_RDWR | std.os.O_CREAT, 384))'),
    ('pipe', 'the copy goes to /tmp whatever TMPDIR says', 'bench_pipe.blood', 'slab.take_in(std.sys.temp_dir())?', 'slab.take_in("/tmp")?'),
    ('pipe', 'messages go in between the data', 'bench_pipe.blood', 'if slab.is_out(to) { std.sys.Stdio.eprintln(s) } else {', 'if false { std.sys.Stdio.eprintln(s) } else {'),
    ('pipe', 'half a recording is let in', 'bench_pipe.blood', '&& !any && !slab.all_came()? {', '&& false && !any && !slab.all_came()? {'),
    ('pipe', 'the front is not checked before it goes out', 'copy.blood', 'd.came_out(s.with_hole(name, size)?, ready, s.bulk, size)?', ''),
    ('pipe', 'the spare is not sent', 'copy.blood', '    std.os.write_all(fd, s.spare)?\n    if out { return size }', '    if out { return size }\n    std.os.write_all(fd, s.spare)?'),
    ('pipe', 'a full disk has no good message', 'bench_pipe.blood', 'if code != std.os.ENOSPC { for x in a { if slab.is_web(x) { return slab.far_trouble(code) } }; return .None }', 'return .None'),
]
M = [m for m in M if ONLY in m[0] and (len(sys.argv) < 5 or m[1] in sys.argv[4:])]
NAMES = [(l.split('"')[1], l) for l in open(SRC + '/src/compare_tests.blood') if l.startswith('test "')]
RANDOM = ['slab.' + n for n, l in NAMES if '_on_any(' in l or 'messages and' in l]
LONG = ['slab.' + n for n, l in NAMES if ' long_' in l]
QUICK = ['slab.' + n for n, l in NAMES if 'slab.' + n not in RANDOM + LONG]
Q = queue.Queue(); [Q.put(m) for m in M]
os.makedirs(W + '/tmp', exist_ok=True)
res, env = [], dict(os.environ, TMPDIR=W + '/tmp', BLOOD_TEST_TIMEOUT_MS='60000', PYTHONDONTWRITEBYTECODE='1')
# Each worker has some cores to itself, or they'd be in each other's way.
CORES = [['taskset', '-c', f'{(i + FIRST) * 4}-{(i + FIRST) * 4 + 3}'] for i in range(WORKERS)]
def run(a, d): return subprocess.run(['timeout', '110'] + a, cwd=d, capture_output=True, text=True, errors='replace', env=env)
def work(i):
    d = f'{W}/{ONLY}{i}'
    shutil.rmtree(d, ignore_errors=True)
    shutil.copytree(SRC, d, ignore=shutil.ignore_patterns('compare', 'site', '.git', '__pycache__'))
    while True:
        try: t, name, f, a, b = Q.get_nowait()
        except queue.Empty: return
        p = f'{d}/src/{f}'; s = open(p).read(); how = 'tests'
        if s.count(a) != 1: res.append('BAD'); print('BAD', name, s.count(a), flush=True); continue
        open(p, 'w').write(s.replace(a, b))
        # The quick ones first, and only if they see nothing, the slow ones.
        for some in ([QUICK, LONG, RANDOM] if t == 'compare' else [['src/' + t + '_tests.blood']]):
            x = run(CORES[i] + ['blood', 'test'] + some, d); o = x.stdout + x.stderr
            if x.returncode != 0: break
        r = 'BUILD?' if 'refused=0' not in o else 'missed' if x.returncode == 0 else 'caught'
        if t == 'pipe' and r == 'missed':
            how = 'pipes.py'; e = d + '/m.bin'; x = run(['blood', 'build', 'slab.tool.main', '-o', e], d)
            if x.returncode == 0:
                x = run(CORES[i] + [sys.executable, HERE + '/pipes.py', e, os.environ['PIPE_DATA'], d + '/w'], d)
                r = 'missed' if x.returncode == 0 and '\n0 wrong' in '\n' + x.stdout else 'caught'
            else: r = 'BUILD?'
            o = x.stdout + x.stderr
        if r != 'caught': open(f'{W}/{name.replace(" ", "_").replace("/", "")}.log', 'w').write(o)
        else: how += ': ' + next((l for l in o.splitlines() if 'FAIL' in l.upper() or 'wrong' in l), '')[:90]
        res.append(r); print(f'{r:7} {name} ({how})', flush=True)
        open(p, 'w').write(s)
T = [threading.Thread(target=work, args=(i,)) for i in range(WORKERS)]; [t.start() for t in T]; [t.join() for t in T]
print({k: res.count(k) for k in set(res)}, 'of', len(M))
sys.exit(res.count('caught') != len(M))
