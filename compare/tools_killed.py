"""tools_killed.py SLAB WORKDIR [SEED] FILE.slab : stops the tools halfway, and looks at what's left.

A file is filtered over itself and killed at a random moment, 40 times. What's there afterwards has to be the old
file or the new one, whole. Then the disk runs out of room, as far as the tools can tell."""
import glob, hashlib, os, random, shutil, signal, subprocess, sys, time

X, W = sys.argv[1:3]
rest = sys.argv[3:]
random.seed(int(rest.pop(0)) if len(rest) > 1 else 1)
SRC, wrong = rest[0], 0
os.makedirs(W, exist_ok=True)
at = f'{W}/killed.slab'
digest = lambda p: hashlib.blake2b(open(p, 'rb').read()).hexdigest()
check = lambda p: subprocess.run([X, 'check', p], capture_output=True, text=True)
command = [X, 'filter', at, '-o', at, '--drop-layouts', '--replace']
unfinished = lambda: glob.glob(f'{at}.*.part')

shutil.copy(SRC, at)
old, began = digest(at), time.perf_counter()
subprocess.run(command, check=True, capture_output=True)
whole, good = time.perf_counter() - began, check(at)
assert good.returncode == 0 and 'perfect=true' in good.stdout + good.stderr and digest(at) != old
kept = new = left = 0
for _ in range(40):
    shutil.copy(SRC, at)
    p = subprocess.Popen(command, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
    time.sleep(random.random() * whole * 1.1)
    p.kill()
    p.wait()
    if digest(at) == old: kept += 1
    else:
        # A new file has an ID of its own, so it isn't the same to the byte.
        now = check(at)
        if (now.returncode, now.stdout, now.stderr) == (0, good.stdout, good.stderr): new += 1
        else: wrong += 1; print('WRONG', now.stdout, now.stderr)
    for x in unfinished(): left += 1; os.remove(x)

def no_room():
    import resource
    signal.signal(signal.SIGXFSZ, signal.SIG_IGN)
    resource.setrlimit(resource.RLIMIT_FSIZE, (os.path.getsize(SRC) // 3,) * 2)
shutil.copy(SRC, at)
r = subprocess.run(command, capture_output=True, text=True, preexec_fn=no_room)
fine = r.returncode == 1 and digest(at) == old and not unfinished()
wrong += not fine
os.remove(at)
print(f'40 kills: {kept} left the old file, {new} the new one, {left} left an unfinished file next to it. With no room: "{(r.stdout + r.stderr).strip()}", {"nothing changed" if fine else "WRONG"}. {wrong} wrong')
sys.exit(wrong > 0)
