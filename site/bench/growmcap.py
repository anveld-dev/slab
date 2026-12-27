"""growmcap.py DRIVE.mcap OUT.mcap REPEATS: MCAP's own Python library logs the same drive again and again, with its usual settings."""
import sys, mcap.reader, mcap.writer
msgs = []; w = mcap.writer.Writer(open(sys.argv[2], 'wb')); w.start(); ch = {}
for s, c, m in mcap.reader.make_reader(open(sys.argv[1], 'rb')).iter_messages():
    if c.id not in ch: ch[c.id] = w.register_channel(c.topic, c.message_encoding, w.register_schema(s.name, s.encoding, s.data) if s else 0, c.metadata)
    msgs.append((ch[c.id], m))
for k in range(int(sys.argv[3])):
    for c, m in msgs: w.add_message(c, m.log_time + k * 6_000_000_000, m.data, m.publish_time + k * 6_000_000_000, m.sequence)
w.finish()
