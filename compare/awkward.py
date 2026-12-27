"""Writes one recording over two .rrd files, with everything that makes Rerun's rules hard to follow:
rows at the same moment, times out of order, partial updates, nulls, empty lists, values with no
clock that hide others, clears with and without a clock, and data that is on only one of the timelines.

Clears that reach child paths are left out: Rerun's dataframe engine blanks the moment of the clear
but not always what follows, so it can't be the judge of those.

    awkward.py SEED OUT_A.rrd OUT_B.rrd"""
import sys, random, numpy as np, pyarrow as pa, rerun as rr
seed, outs = int(sys.argv[1]), sys.argv[2:4]; random.seed(seed); rng = np.random.default_rng(seed)
rs = [rr.RecordingStream('awkward', recording_id=f'run-{seed}') for _ in outs]
for r, o in zip(rs, outs): r.save(o)
def when(r):
    r.reset_time(); r.set_log_time_enabled(False) if hasattr(r, 'set_log_time_enabled') else None
    k = random.randrange(5)
    if k != 0: r.set_time('frame', sequence=random.randrange(-5, 40))
    if k != 1: r.set_time('clock', duration=np.timedelta64(random.randrange(0, 60) * 10**8, 'ns'))
for step in range(700):
    r = random.choice(rs); when(r); n = random.randrange(0, 4); k = random.randrange(9)
    if k == 0: r.log('arm', rr.Points3D(rng.random((n, 3)), colors=rng.integers(0, 255, (n, 3))))
    elif k == 1: r.log('arm', rr.Points3D.from_fields(radii=rng.random(n)))
    elif k == 2: r.log('arm', rr.Transform3D(translation=rng.random(3)))
    elif k == 3: r.log(f'joint/{random.randrange(3)}', rr.Scalars(rng.random(1 + n)))
    elif k == 4: r.log('note', rr.TextLog(random.choice(['', 'ok', 'über', 'x' * 40]), level=random.choice(['INFO', 'WARN'])))
    elif k == 5: r.log('note', rr.AnyValues(count=int(rng.integers(-9, 9)), flag=bool(n % 2), tag=[str(i) for i in range(n)]))
    elif k == 6: r.log(random.choice(['arm', 'arm/hand', 'note', 'joint/1', '/']), rr.Clear(recursive=False))
    elif k == 7:
        m = 1 + random.randrange(20); f = rng.integers(-5, 40, m)
        r.send_columns(f'joint/{random.randrange(3)}', indexes=[rr.TimeColumn('frame', sequence=f)], columns=rr.Scalars.columns(scalars=rng.random(m)))
    elif k == 8: r.log(random.choice(['arm/hand', 'arm/hand/finger']), rr.Scalars(rng.random(1)))
    if seed % 2 and step in (150, 330, 580): r.log(random.choice(['arm/hand', 'joint', 'note', 'joint/2']), rr.Clear(recursive=False), static=True)
    if step in (200, 450, 600):
        r.log('joint/2', rr.Scalars(float(step)), static=True); r.log('arm', rr.Points3D.from_fields(labels=[f'fixed {step}']), static=True)
    if step % 90 == 0: r.flush()
# Nulls: the same table with holes, sent as is.
for r in rs:
    n = 30; f = pa.array(rng.integers(-5, 40, n), pa.int64()); hole = lambda v: None if random.random() < .4 else v
    vals = pa.array([hole([float(x)] * random.randrange(3)) for x in rng.random(n)], pa.list_(pa.float64()))
    names = pa.array([hole([random.choice(['a', '', 'ccc'])]) for _ in range(n)], pa.list_(pa.utf8()))
    t = pa.RecordBatch.from_arrays([f, vals, names], schema=pa.schema([
        pa.field('frame', pa.int64(), metadata={b'rerun:kind': b'index', b'rerun:index_name': b'frame'}),
        pa.field('/holes:value', vals.type, metadata={b'rerun:kind': b'data', b'rerun:entity_path': b'/holes', b'rerun:component': b'value'}),
        pa.field('/holes:name', names.type, metadata={b'rerun:kind': b'data', b'rerun:entity_path': b'/holes', b'rerun:component': b'name'})]))
    rr.send_record_batch(t, recording=r) if hasattr(rr, 'send_record_batch') else rr.send_dataframe(t, recording=r)
for r in rs: r.flush(); r.disconnect()
