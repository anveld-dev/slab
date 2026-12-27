"""Minimal .rrd reader: walks the frames itself, no Rerun code."""
import struct, mmap, lz4.block, pyarrow as pa
def varint(b,i):
    r=s=0
    while True:
        c=b[i]; i+=1; r|=(c&127)<<s; s+=7
        if c<128: return r,i
def fields(b):
    i=0;n=len(b)
    while i<n:
        t,i=varint(b,i); w=t&7
        if w==0: v,i=varint(b,i)
        elif w==2: l,i=varint(b,i); v=b[i:i+l]; i+=l
        elif w==1: v=b[i:i+8]; i+=8
        elif w==5: v=b[i:i+4]; i+=4
        else: raise ValueError(w)
        yield t>>3,v
def frames(path):
    f=open(path,'rb'); m=memoryview(mmap.mmap(f.fileno(),0,access=mmap.ACCESS_READ))
    assert bytes(m[:4])==b'RRF2'; i=12
    while i+16<=len(m):
        k,l=struct.unpack_from('<QQ',m,i)
        if k>3: break
        yield k,i,m[i+16:i+16+l]; i+=16+l
        if k==0: break
def chunks(path):
    """yield (wire_size, compressed?, uncompressed_len, record_batch)"""
    for k,off,b in frames(path):
        if k!=2: continue
        d={}
        for n,v in fields(b): d[n]=v
        p=d[5]; c=d.get(2,0)
        raw=lz4.block.decompress(p,uncompressed_size=d[3]) if c==2 else bytes(p)
        r=pa.ipc.open_stream(raw)
        for rb in r: yield 16+len(b),c,len(raw),rb
