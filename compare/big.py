"""Makes a big Rerun recording: python big.py FOLDER a|b|c. `b` has one late value changed, and every `log_time`, which is
new each time. `c` has other numbers altogether. For only one value, use late.py on `a`."""
import sys, os
import numpy as np, rerun as rr
def make(path, late, seed=7):
    rng = np.random.default_rng(seed)
    rec = rr.RecordingStream("big", recording_id="big")
    rec.save(path)
    t0 = 1_700_000_000_000_000_000
    for part in range(22):
        n = 200
        for cam in range(3):
            i = np.arange(part * n, part * n + n)
            blobs = [rng.bytes(100_000) for _ in range(n)]
            rec.send_columns(f"/cam{cam}", indexes=[rr.TimeColumn("t", timestamp=(t0 + i * 33_333_333).astype("datetime64[ns]")), rr.TimeColumn("frame", sequence=i)],
                columns=rr.EncodedImage.columns(blob=blobs, media_type=["image/jpeg"] * n))
        m = 50_000
        i = np.arange(part * m, part * m + m)
        for axis in "xyz":
            v = np.cumsum(rng.standard_normal(m))
            if late and part == 20 and axis == "y": v[m // 2] += 1.0
            rec.send_columns(f"/imu/{axis}", indexes=[rr.TimeColumn("t", timestamp=(t0 + i * 2_666_666).astype("datetime64[ns]")), rr.TimeColumn("sample", sequence=i)], columns=rr.Scalars.columns(scalars=v))
        for scan in range(12):
            pts = rng.standard_normal((40_000, 3)).astype("f4")
            rec.set_time("t", timestamp=np.datetime64(t0 + (part * 12 + scan) * 500_000_000, "ns"))
            rec.log("/lidar", rr.Points3D(pts))
    rec.flush(); rec.disconnect()
if __name__ == "__main__":
    name, late, seed = {"a": ("big", False, 7), "b": ("bigb", True, 7), "c": ("bigc", False, 8)}[sys.argv[2]]
    make(os.path.join(sys.argv[1], name + ".rrd"), late, seed)
