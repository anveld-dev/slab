"""A live program using Rerun's SDK the ordinary way: one log call per sample, saved to a file.

    small.py OUT.rrd SECONDS"""
import sys, time, math, rerun as rr
out, secs = sys.argv[1], float(sys.argv[2])
r = rr.RecordingStream('small', recording_id='small'); r.save(out)
t0 = time.time(); n = 0
while (now := time.time() - t0) < secs:
    r.set_time('t', duration=now)
    # Eight joints at 200 Hz, a pose at 50 Hz, a line of text at 5 Hz.
    for j in range(8): r.log(f'joint/{j}', rr.Scalars(round(math.sin(now * (j + 1)), 4)))
    if n % 4 == 0: r.log('base', rr.Transform3D(translation=[now, math.cos(now), 0]))
    if n % 40 == 0: r.log('log', rr.TextLog(f'step {n}', level='INFO'))
    n += 1; time.sleep(max(0, n / 200 - (time.time() - t0)))
r.flush(); r.disconnect(); print(n, 'steps')
