"""Pipes, tried on the built program: every command with `-`, inputs that stop halfway, readers that go away, being
killed, full disks and screens.   python pipes.py SLAB DATA_FOLDER WORK_FOLDER"""
import os, pty, random, signal, subprocess as sp, sys, time
from concurrent.futures import ThreadPoolExecutor
exe, data, work = sys.argv[1:4]
os.makedirs(work, exist_ok=True)
tmp = os.path.join(work, "tmp"); os.makedirs(tmp, exist_ok=True)
env = dict(os.environ, TMPDIR=tmp)
wrong = []
def ok(what, good, more=""):
    if not good: wrong.append(what); print("WRONG", what, str(more)[:600])
def run(args, given=b"", **kw):
    r = sp.run([exe, *args], input=given, capture_output=True, env=env, **kw)
    return r.returncode, r.stdout, r.stderr.decode(errors="replace")
def path(name): return os.path.join(work, name)
def read(name): return open(path(name), "rb").read()
def same(a, b, *more): return sp.run([exe, "compare", a, b, *more], capture_output=True, text=True)

names = ["px4a_raw", "rerobot1", "quad_raw"]
rrd = {n: open(f"{data}/{n}.rrd", "rb").read() for n in names}
for n in names:
    ok("import a file", run(["import", f"{data}/{n}.rrd", path(n + ".slab")])[0] == 0)
    ok("tidy a file", run(["tidy", path(n + ".slab"), path(n + ".tidy.slab")])[0] == 0)
    ok("export to mcap", run(["mcap-export", path(n + ".slab"), path(n + ".mcap")])[0] == 0)
    ok("export", run(["export", path(n + ".slab"), path(n + ".out.rrd")])[0] == 0)
aut = {n: read(n + ".slab") for n in names}; tidy = {n: read(n + ".tidy.slab") for n in names}; mcap = {n: read(n + ".mcap") for n in names}

def each(n):
    f, t = path(n + ".slab"), path(n + ".tidy.slab")
    clock = "log_time" if n == "rerobot1" else "t"
    def put(name, b): open(path(name), "wb").write(b); return path(name)
    # The same from a pipe as from a file. New files get a random ID, so it's compared by what's in it.
    for given, how in ((aut[n], "live"), (tidy[n], "tidy")):
        w = f"{n} {how}"
        c, out, said = run(["filter", "-", "--drop-clock", "log_tick", "--missing-ok", "-o", "-"], given)
        ok(w + " filter", c == 0 and said.startswith("Wrote standard output: ") and out[:8] == b"\x89SLAB\r\n\x1a", said)
        p = put(f"{n}.{how}.f", out); r = same(p, f, "--ignore-clock", "log_tick"); ok(w + " filter is right", r.returncode == 0, r.stdout)
        c, _, said = run(["check", p]); ok(w + " filter is whole", c == 0, said)
        c, out, said = run(["combine", "-", t, "-o", "-"], given)
        ok(w + " combine", c == 0, said); r = same(put(f"{n}.{how}.c", out), f); ok(w + " combine is right", r.returncode == 0, r.stdout)
        c, out, said = run(["compare", "-", f], given); ok(w + " compare", c == 0 and out.startswith(b"The same: "), said)
        c, out, said = run(["compare", t, "-"], given); ok(w + " compare the other way", c == 0, said)
        c, out, said = run(["compare", f, "-", "--show", "1"], tidy[names[names.index(n) - 1]]); ok(w + " compare with another", c == 1 and b"B is standard input" in out, out)
        d = path(f"{n}.{how}.parts"); c, out, said = run(["split", "-", "-o", d, "--parts", "3", "--clock", clock, "--replace"], given)
        ok(w + " split", c == 0 and sorted(os.listdir(d)) == ["recording_1.slab", "recording_2.slab", "recording_3.slab"], said)
        c, out, said = run(["combine", *[f"{d}/recording_{i}.slab" for i in (1, 2, 3)], "-o", "-"]); r = same(put(f"{n}.{how}.b", out), f); ok(w + " back together", c == 0 and r.returncode == 0, r.stdout)
        c, out, said = run(["export", "-", "-"], given); ok(w + " export", c == 0 and out[:4] == b"RRF2", said)
        ok(w + " export is right", run(["import", put(f"{n}.{how}.e", out), path(f"{n}.{how}.e2")])[0] == 0 and same(path(f"{n}.{how}.e2"), f).returncode == 0)
        c, out, said = run(["mcap-export", "-", "-"], given); ok(w + " mcap-export", c == 0 and out == mcap[n], said)
        c, out, said = run(["tidy", "-", "-"], given); r = same(put(f"{n}.{how}.t", out), f); ok(w + " tidy", c == 0 and r.returncode == 0, said)
        c, out, said = run(["check", "-"], given); ok(w + " check", c == 0 and "perfect=true" in said, said)
        c, out, said = run(["info", "-"], given); ok(w + " info", c == 0 and "rows in" in said, said)
        # Cutting takes scratch space, and a file on standard input is used as it is.
        c, out, said = run(["split", "-", "-o", d + "2", "--parts", "2", "--clock", clock, "--replace"], given); ok(w + " split again", c == 0, said)
        with open(f if how == "live" else t, "rb") as fd:
            r = sp.run([exe, "filter", "-", "--to", "+1s", "--clock", clock, "-o", "-"], stdin=fd, capture_output=True, env=dict(env, TMPDIR=tmp))
            ok(w + " from < FILE, a stretch of time", r.returncode == 0, r.stderr)
            c, out, said = run(["filter", "-", "--to", "+1s", "--clock", clock, "-o", "-"], given)
            r = sp.run([exe, "compare", put(f"{n}.{how}.s1", r.stdout), put(f"{n}.{how}.s2", out)], capture_output=True, text=True); ok(w + " and from a pipe", c == 0 and r.returncode == 0, r.stdout + said)
        # Half read already: what's left isn't a recording.
        with open(f, "rb") as fd: fd.seek(5); r = sp.run([exe, "check", "-"], stdin=fd, capture_output=True, env=env); ok(w + " from the middle of a file", r.returncode != 0, r.stderr)
    c, out, said = run(["import", "-", "-"], rrd[n]); r = same(put(n + ".i", out), f); ok(n + " import", c == 0 and r.returncode == 0, said)
    c, out, said = run(["mcap-import", "-", "-"], mcap[n]); ok(n + " mcap-import", c == 0, said)
    run(["mcap-import", path(n + ".mcap"), path(n + ".m1")]); r = same(put(n + ".m2", out), path(n + ".m1"), "--ignore-name"); ok(n + " mcap-import is right", r.returncode == 0, r.stdout)

def cut(seed):
    """Input that stops halfway: never a result, always an error."""
    g = random.Random(seed); n = g.choice(names)
    kind, given, cmds = g.choice([("live", aut[n], 0), ("tidy", tidy[n], 0), ("rrd", rrd[n], ["import"]), ("rrd", open(path(n + ".out.rrd"), "rb").read(), ["import"]), ("mcap", mcap[n], ["mcap-import"])])
    at = g.choice([g.randrange(1, len(given)), len(given) - g.randrange(1, 200), g.randrange(1, 200)])
    a = [cmds[0], "-", "-"] if cmds else g.choice([["filter", "-", "--drop", "/x", "--missing-ok", "-o", "-"], ["combine", "-", "-o", "-"], ["export", "-", "-"], ["mcap-export", "-", "-"], ["tidy", "-", "-"], ["compare", "-", path(n + ".slab")]])
    c, out, said = run(a, given[:at])
    ok(f"cut {kind} {n} at {at} of {len(given)}: {a}", c != 0 and c < 128 and said.strip() and (not out or (a[0] == "compare" and c == 2)), (c, len(out), said))

def leaves(seed):
    """Whoever reads the result goes away, and what it got doesn't pass for a whole one."""
    g = random.Random(seed); n = g.choice(names)
    a, given = g.choice([(["filter", "-", "--drop", "/x", "--missing-ok", "-o", "-"], tidy[n]), (["combine", "-", "-o", "-"], aut[n]), (["export", "-", "-"], aut[n]), (["mcap-export", "-", "-"], tidy[n]), (["import", "-", "-"], rrd[n]), (["mcap-import", "-", "-"], mcap[n]), (["tidy", "-", "-"], aut[n])])
    p = sp.Popen([exe, *a], stdin=sp.PIPE, stdout=sp.PIPE, stderr=sp.PIPE, env=env)
    whole = len(run(a, given)[1]); want = g.randrange(0, max(1, whole // 2 - 1_100_000)) if whole > 2_300_000 else 0
    import threading
    def feed():
        try: p.stdin.write(given); p.stdin.close()
        except BrokenPipeError: pass
    t = threading.Thread(target=feed); t.start()
    got = p.stdout.read(want) if want else b""
    p.stdout.close(); said = p.stderr.read().decode(); t.join(); c = p.wait()
    # A small one fits in the pipe, and then nobody can know that it wasn't read.
    if whole > 1_100_000 or want == 0: ok(f"reader gone {a[0]} {n} after {want} of {whole}", c == 1 and "stopped before the end" in said, (c, said))

def killed(seed):
    g = random.Random(seed); d = path(f"kill{seed}"); os.makedirs(d, exist_ok=True)
    p = sp.Popen([exe, "import", "-", "-"], stdin=sp.PIPE, stdout=sp.DEVNULL, stderr=sp.DEVNULL, env=dict(env, TMPDIR=d))
    p.stdin.write(rrd["px4a_raw"][:g.randrange(1, 2_000_000)]); p.stdin.flush(); time.sleep(g.random() * 0.02)
    p.send_signal(g.choice([signal.SIGKILL, signal.SIGTERM, signal.SIGINT])); p.wait(); p.stdin.close() if not p.stdin.closed else None
    ok(f"killed {seed}", os.listdir(d) == [], os.listdir(d)); os.rmdir(d)

def shell(line): return sp.run(["bash", "-c", line], capture_output=True, env=dict(env, A=exe, W=work), timeout=60)
def odd():
    f = path("px4a_raw.tidy.slab")
    for a, want in ((["filter", f, "--drop", "/x", "--missing-ok", "-o", "-"], "won't go to the screen"), (["export", f, "-"], "won't go to the screen"), (["filter", "-", "--drop", "/x", "-o", path("no")], "Nothing is being sent here"), (["import", "-", path("no")], "Nothing is being sent here")):
        a1, b1 = pty.openpty(); r = sp.run([exe, *a], stdin=b1, stdout=b1, stderr=sp.PIPE, env=env); os.close(b1); os.close(a1)
        ok(f"screen {a}", r.returncode in (1, 2) and want in r.stderr.decode(), r.stderr)
    for a in (["filter", "-", "--drop", "/x", "-o", "-"], ["compare", "-", f], ["import", "-", "-"], ["mcap-import", "-", "-"], ["export", "-", "-"], ["tidy", "-", "-"]):
        c, out, said = run(a, b""); ok(f"nothing {a}", c != 0 and not out and "Nothing came in" in said, said)
        c, out, said = run(a, b"hello\n" * 50); ok(f"junk {a}", c != 0 and not out and said, said)
    for a, given, want in ((["filter", "-", "--drop", "/x", "-o", "-"], rrd["px4a_raw"], "slab import - -"), (["compare", f, "-"], mcap["px4a_raw"], "slab mcap-import - -"), (["combine", "-", "-", "-o", "-"], tidy["px4a_raw"], "only be used once"), (["compare", "-", "-"], tidy["px4a_raw"], "only be used once"), (["split", f, "-o", "-", "--parts", "2"], b"", "need a folder")):
        c, out, said = run(a, given); ok(f"wrong {a}", c in (1, 2) and not out and want in said, said)
    # Damage in the middle is found before anything goes out, or while it does. Either way it isn't a success.
    for seed in range(60):
        g = random.Random(seed); b = bytearray(tidy["quad_raw"]); b[g.randrange(len(b))] ^= 1 << g.randrange(8)
        c, out, said = run(["filter", "-", "--drop", "/x", "--missing-ok", "-o", "-"], bytes(b))
        if c == 0: open(path("d1"), "wb").write(out); ok(f"damage {seed}", same(path("d1"), path("quad_raw.tidy.slab")).returncode == 0, said)
        elif out: open(path("d1"), "wb").write(out); ok(f"damage {seed} looks whole", run(["check", path("d1")])[0] != 0, said)
    # A full disk, for what comes in, for what's put aside, and for what goes out. The last has room for what comes in, and little else.
    little = os.path.getsize(path("quad_raw.tidy.slab")) + 12_000
    for a, given, size, want in (("import - -", f"{data}/px4a_raw.rrd", 1_000_000, "didn't fit in /mnt"), ("filter - --drop /x --missing-ok -o -", f"{work}/quad_raw.tidy.slab", 1_000_000, "didn't fit in /mnt"),
            ("filter - --to +2s --clock t -o -", f"{work}/quad_raw.tidy.slab", little, "The disk is full. If that's the one with /mnt")):
        r = sp.run(["bwrap", "--dev-bind", "/", "/", "--size", str(size), "--tmpfs", "/mnt", "--setenv", "TMPDIR", "/mnt", "bash", "-c", f"cat {given} | {exe} {a}"], capture_output=True)
        ok("full TMPDIR " + a, r.returncode == 1 and not r.stdout and want in r.stderr.decode() and b"TMPDIR" in r.stderr, r)
    r = shell("$A filter $W/quad_raw.tidy.slab --drop /x --missing-ok -o - > /dev/full"); ok("full output", r.returncode == 1 and b"The disk is full" in r.stderr, r)
    r = shell("TMPDIR=/nowhere $A filter - --drop /x --missing-ok -o - < <(cat $W/quad_raw.tidy.slab)"); ok("no TMPDIR", r.returncode == 1 and b"can't be in /nowhere" in r.stderr, r)
    r = shell("set -o pipefail; $A filter $W/quad_raw.tidy.slab --drop /x --missing-ok -o - | $A nothing; exit ${PIPESTATUS[0]}"); ok("next one fails", r.returncode == 1, r)
    r = shell("set -o pipefail; (head -c 300000 $W/quad_raw.tidy.slab; exit 1) | $A filter - --drop /x --missing-ok -o - | $A compare - $W/quad_raw.tidy.slab"); ok("the one before fails", r.returncode == 2 and not r.stdout, r)
    # After something else that was written to the same file, and over what's there.
    r = shell("(printf 12345; $A filter $W/quad_raw.tidy.slab --drop /x --missing-ok -o -) > $W/after; tail -c +6 $W/after > $W/after2; $A compare $W/after2 $W/quad_raw.tidy.slab"); ok("after something else", r.returncode == 0, r)
    # `-` as a real file's name.
    r = shell("cd $W && mkdir -p dash && cd dash && cp ../quad_raw.tidy.slab ./- && $A filter ./- --drop /x --missing-ok -o .//- --replace && $A compare ./- ../quad_raw.tidy.slab"); ok("a file called -", r.returncode == 0, r)

t = time.time()
with ThreadPoolExecutor(8) as pool:
    jobs = [pool.submit(each, n) for n in names] + [pool.submit(odd)] + [pool.submit(cut, s) for s in range(300)] + [pool.submit(leaves, s) for s in range(60)] + [pool.submit(killed, s) for s in range(60)]
    for j in jobs: j.result()
ok("nothing is left behind", os.listdir(tmp) == [], os.listdir(tmp))
print(f"{len(wrong)} wrong, {time.time() - t:.0f} s")
sys.exit(1 if wrong else 0)
