"""Is an earlier export ever harmed by one that's killed halfway, or that runs out of room?

    killed.py SLAB WORKDIR FILE OTHER_FILE TIMES

FILE is exported first, as an MCAP and as Parquet. Then OTHER_FILE is exported to the same place again and again, and
killed at a random moment. What's there has to be one or the other, whole. Then it's tried with too little room."""
import sys, os, random, subprocess, hashlib, shutil, time, collections, signal
exe, work, a, b, times = os.path.abspath(sys.argv[1]), sys.argv[2], sys.argv[3], sys.argv[4], int(sys.argv[5]); os.makedirs(work, exist_ok=True); r = random.Random(1); wrong = 0

def sums(p):
    if os.path.isfile(p): return hashlib.sha256(open(p, 'rb').read()).hexdigest()
    return sorted((os.path.relpath(os.path.join(d, f), p), hashlib.sha256(open(os.path.join(d, f), 'rb').read()).hexdigest()) for d, _, l in os.walk(p) for f in l)
def gone(p): shutil.rmtree(p) if os.path.isdir(p) else os.path.exists(p) and os.remove(p)

for how, name in (('mcap-export', 'x.mcap'), ('parquet', 'x')):
    at = f'{work}/{name}'; whole = {}
    for f, k in ((b, 'new'), (a, 'old')): t = time.time(); assert subprocess.run([exe, how, f, at], capture_output=True).returncode == 0; took = time.time() - t; whole[k] = sums(at); long = max(took, locals().get('long', 0))
    n = collections.Counter(); parts = 0
    for _ in range(times):
        p = subprocess.Popen([exe, how, b, at], stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL); time.sleep(r.random() * long * 1.1); p.send_signal(signal.SIGKILL); p.wait(); now = sums(at); k = next((k for k, v in whole.items() if v == now), 'BROKEN'); n[k] += 1; wrong += k == 'BROKEN'
        for x in os.listdir(work):
            if x != name: parts += 1; assert x.startswith(name + '.') and '.part' in x; gone(f'{work}/{x}')
        if k != 'old': gone(at); subprocess.run([exe, how, a, at], capture_output=True)
    # A file can't be bigger than this, so writing fails partway.
    x = subprocess.run(['bash', '-c', f'trap "" XFSZ; ulimit -f 2000; "$@"', '-', exe, how, b, at], capture_output=True, text=True); fine = x.returncode != 0 and sums(at) == whole['old'] and os.listdir(work) == [name]; wrong += not fine
    print(f'{how}: killed {times} times, {dict(n)}, {parts} left something with another name; with no room: {"said so, and the old one is still there" if fine else "WRONG"} ({x.stderr.strip()[:80]})'); gone(at)
print(wrong, 'wrong'); sys.exit(wrong > 0)
