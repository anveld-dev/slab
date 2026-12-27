"""Does an import or export that doesn't get to the end leave what was there alone?

    rrd_killed.py SLAB WORKDIR GOES FILE.rrd...

Each file is imported and exported GOES times, and killed at some random moment. After that comes a disk that's
full after some random number of bytes, which has to be told. Each time, what was there before must still be
there, or all of the new one, and nothing else may be left in the folder."""
import subprocess, sys, os, random, time, signal, resource, collections
exe, work, goes = sys.argv[1], sys.argv[2], int(sys.argv[3]); random.seed(7); wrong = 0; tally = collections.Counter()
d = f'{work}/there'; os.makedirs(d, exist_ok=True); out = f'{d}/out'; BEFORE = b'what was there'

def full_after(n):
    # Without a file size limit's own signal, writing past it just fails, as it does on a full disk.
    def f(): signal.signal(signal.SIGXFSZ, signal.SIG_IGN); resource.setrlimit(resource.RLIMIT_FSIZE, (n, n))
    return f

def look(what, how, size):
    """What's in the folder now?"""
    global wrong
    now = open(out, 'rb').read()
    # Every file of ours has another ID, so two are never the same.
    r = 'as it was' if now == BEFORE else 'all there' if abs(len(now) - size) <= size / 1000 and (what == 'export' or subprocess.run([exe, 'check', out], capture_output=True).returncode == 0) else 'HARMED'
    left = [x for x in os.listdir(d) if x != 'out']
    for x in left: os.unlink(f'{d}/{x}')
    if left: r += ', and something LEFT BEHIND'
    wrong += r == 'HARMED' or bool(left); tally[what, how, r] += 1
    return r

for path in sys.argv[4:]:
    ours = f'{work}/ours'; subprocess.run([exe, 'import', path, ours], check=True, capture_output=True)
    for what, src in ('import', path), ('export', ours):
        cmd = [exe, what, src, out]; t = time.time(); subprocess.run(cmd, check=True, capture_output=True); t = time.time() - t; size = os.path.getsize(out)
        for _ in range(goes):
            open(out, 'wb').write(BEFORE); p = subprocess.Popen(cmd, stderr=subprocess.DEVNULL); time.sleep(random.random() * t * 1.05); p.send_signal(signal.SIGKILL); p.wait()
            look(what, 'killed', size)
        for _ in range(goes):
            open(out, 'wb').write(BEFORE); p = subprocess.run(cmd, capture_output=True, text=True, preexec_fn=full_after(random.randrange(size)))
            if look(what, 'no room', size) != 'as it was' or p.returncode != 1 or 'system error 27' not in p.stderr: wrong += 1; print(f'no room for the {what} of {path}: exit {p.returncode}, {p.stderr[-200:]}')
for k, n in sorted(tally.items()): print(f'{n:5}  {", ".join(k)}')
print('wrong:', wrong); sys.exit(wrong > 0)
