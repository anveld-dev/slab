"""MCAP files into our format and back: is every message, definition, attachment and note still the same?

    messages.py SLAB WORKDIR DAMAGED FILE.mcap...

DAMAGED is how many broken copies of each file to try as well, or 0. A broken copy may lose messages, but must
never make one up. That can only hold if the MCAP has check values, and many don't, so wrong messages are counted
apart for those."""
import sys, os, random, hashlib, subprocess, collections
from concurrent.futures import ThreadPoolExecutor
from mcap.reader import NonSeekingReader
from mcap.stream_reader import StreamReader
from mcap.records import Attachment, Chunk, Metadata
exe, work, tries = os.path.abspath(sys.argv[1]), sys.argv[2], int(sys.argv[3]); run = lambda *a: subprocess.run([exe, *a], capture_output=True, text=True)

def messages(p):
    out = collections.defaultdict(list)
    for s, c, m in NonSeekingReader(open(p, 'rb')).iter_messages(log_time_order=False):
        out[c.topic, c.message_encoding, tuple(sorted(c.metadata.items())), s and (s.name, s.encoding, hashlib.sha256(s.data).digest())].append((m.sequence, m.log_time, m.publish_time, hashlib.sha256(m.data).digest()))
    return out

def rest(p):
    out, checked = [], None
    for x in StreamReader(open(p, 'rb'), emit_chunks=True).records:
        if isinstance(x, Attachment): out.append(('attachment', x.log_time, x.create_time, x.name, x.media_type, x.data))
        if isinstance(x, Metadata): out.append(('metadata', x.name, tuple(sorted(x.metadata.items()))))
        if isinstance(x, Chunk): checked = checked is not False and x.uncompressed_crc != 0
    return sorted(out, key=repr), checked

def broken(path, raw, want, i):
    r = random.Random(i); b = bytearray(raw); how = ('one bit', 'cut short', '20 bytes', 'a gap')[i % 4]; at = f'{work}/broken{i}'
    if how == 'one bit': b[r.randrange(len(b))] ^= 1 << r.randrange(8)
    elif how == 'cut short': b = b[:r.randrange(len(b))]
    elif how == '20 bytes':
        for _ in range(20): b[r.randrange(len(b))] = r.randrange(256)
    else: a = r.randrange(len(b)); del b[a:a + r.randrange(1, 2000)]
    open(at + '.mcap', 'wb').write(b); x = run('mcap-import', at + '.mcap', at + '.slab')
    if x.returncode: said = 'refused' if x.returncode > 0 else 'CRASHED'
    else:
        assert run('mcap-export', at + '.slab', at + '.back.mcap').returncode == 0
        got = {(k[0], m) for k, v in messages(at + '.back.mcap').items() for m in v}; said = 'WRONG messages' if got - want else 'some missing' if len(got) < len(want) else 'all there'
    for e in ('.mcap', '.slab', '.back.mcap'):
        if os.path.exists(at + e): os.remove(at + e)
    return how, said

for path in sys.argv[4:]:
    mine, back = f'{work}/m.slab', f'{work}/m.back.mcap'; x = run('mcap-import', path, mine); assert x.returncode == 0, x.stderr
    assert run('mcap-export', mine, back).returncode == 0; a, b = messages(path), messages(back); (ra, checked), (rb, _) = rest(path), rest(back)
    bad = sum(a.get(k) != b.get(k) for k in a.keys() | b.keys())
    print(f'{os.path.basename(path)}: {sum(map(len, a.values()))} messages, {bad} of {len(a)} channels different, {len(ra)} attachments and notes {"the same" if ra == rb else "DIFFERENT"}, {os.path.getsize(path)} -> {os.path.getsize(mine)} bytes')
    if tries:
        raw = open(path, 'rb').read(); want = {(k[0], m) for k, v in a.items() for m in v}
        with ThreadPoolExecutor(8) as e: c = collections.Counter(e.map(lambda i: broken(path, raw, want, i), range(tries)))
        print('  every chunk has a check value' if checked else '  some chunks have NO check value' if checked is False else '  no chunks, so only the whole file can have a check value', *(f'\n  {h}: {s}, {n}' for (h, s), n in sorted(c.items())), sep='')
