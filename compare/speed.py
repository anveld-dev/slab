"""Times `compare` and pipes against Rerun, taking turns: python speed.py SLAB RERUN FOLDER compare|pipes ROUNDS NAMES..."""
import os, subprocess as sp, sys, time, statistics as st
exe, rerun, d, what, rounds = *sys.argv[1:5], int(sys.argv[5])
def go(cmd, codes=(0,)):
    """Seconds, and the most memory any one of the programs used, in MB."""
    t = time.perf_counter()
    p = sp.Popen(["/usr/bin/time", "-f", "%M", "bash", "-c", "set -o pipefail; " + cmd], stdout=sp.DEVNULL, stderr=sp.PIPE)
    err = p.stderr.read().decode(errors="replace"); p.wait(); t = time.perf_counter() - t
    if p.returncode not in codes: sys.exit(f"{cmd}: {p.returncode}\n{err[-800:]}")
    return t, int(err.split()[-1]) / 1024
def turns(rows):
    got = {k: [] for k, *_ in rows}
    for _ in range(rounds):
        for k, cmd, codes in rows: got[k].append(go(cmd, codes))
    return {k: (min(x[0] for x in v), st.median(x[0] for x in v), max(x[1] for x in v)) for k, v in got.items()}
def show(name, r, pairs):
    out = f"{name:9}"
    for k, (b, m, mem) in r.items(): out += f" | {k} {b * 1000:.0f}/{m * 1000:.0f} ms {mem:.0f} MB"
    for a, b in pairs: out += f" | {a}: {r[b][1] / r[a][1]:.1f}x"
    print(out, flush=True)
for n in sys.argv[6:]:
    big = n == "big"
    a, at, b = (f"{d}/{n}.slab", f"{d}/{n}.tidy.slab", f"{d}/{n}b.slab") if big else (f"{d}/a/{n}.slab", f"{d}/{n}.tidy.slab", f"{d}/b/{n}.slab")
    x, y = f"{d}/{n}.rrd", (f"{d}/{n}b.rrd" if big else f"{d}/b/{n}.rrd")
    if what == "compare":
        rows = [("rerun same", f"{rerun} rrd compare {x} {x}", (0,)), ("same", f"{exe} compare {a} {a}", (0,)), ("same, tidied", f"{exe} compare {a} {at}", (0,)),
                ("rerun late", f"{rerun} rrd compare {x} {y}", (1,)), ("late", f"{exe} compare {a} {b}", (1,))]
        rows = [r for r in rows if os.path.exists(at) or r[0] != "same, tidied"]
        show(n, turns(rows), [("same", "rerun same"), ("same, tidied", "rerun same"), ("late", "rerun late")][:3] if os.path.exists(at) else [("same", "rerun same"), ("late", "rerun late")])
    else:
        drop = "log_tick"
        rows = [("rerun filter", f"cat {x} | {rerun} rrd filter --drop-timeline {drop} | cat > /dev/null", (0,)), ("filter", f"cat {a} | {exe} filter - --drop-clock {drop} --missing-ok -o - | cat > /dev/null", (0,)),
                ("rerun merge", f"cat {x} | {rerun} rrd merge | cat > /dev/null", (0,)), ("combine", f"cat {a} | {exe} combine - -o - | cat > /dev/null", (0,))]
        show(n, turns(rows), [("filter", "rerun filter"), ("combine", "rerun merge")])
