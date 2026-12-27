"""Makes a long MCAP out of a short one, to see how much memory something takes with a big file.

    python longer.py IN.mcap OUT.mcap GIGABYTES

It's the same messages again and again, each time a bit later, until there are that many.
"""
import sys
from mcap.reader import make_reader
from mcap.writer import CompressionType, Writer

src, dst, want = sys.argv[1], sys.argv[2], float(sys.argv[3]) * 1e9
with open(src, "rb") as f:
    all = [(s, c, m) for s, c, m in make_reader(f).iter_messages(log_time_order=False)]
lo, hi = min(m.log_time for _, _, m in all), max(m.log_time for _, _, m in all)
with open(dst, "wb") as f:
    w = Writer(f, chunk_size=4 << 20, compression=CompressionType.NONE, use_statistics=False)
    w.start()
    schemas, channels = {0: 0}, {}
    size = turn = 0
    while size < want:
        by = turn * (hi - lo + 50_000_000)
        for s, c, m in all:
            if s and s.id not in schemas: schemas[s.id] = w.register_schema(s.name, s.encoding, s.data)
            if c.id not in channels: channels[c.id] = w.register_channel(c.topic, c.message_encoding, schemas[c.schema_id], c.metadata)
            w.add_message(channels[c.id], m.log_time + by, m.data, m.publish_time + by, m.sequence)
            size += len(m.data)
        turn += 1
    w.finish()
print(turn, "times,", size, "bytes of messages")
