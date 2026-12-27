import sys, numpy as np, rerun as rr, pyarrow as pa, pyarrow.parquet as pq, os, subprocess
from pyulog import ULog
name=sys.argv[1]; u=ULog(f'data/{name}.ulg')
rec=rr.RecordingStream('bench'); rec.save(f'data/{name}_raw.rrd')
tot=0; pqsz=0; pqsz2=0
os.makedirs('out',exist_ok=True)
for d in u.data_list:
    t=d.data['timestamp'].astype('int64')*1000; n=t.size
    if n==0: continue
    f={k:v for k,v in d.data.items() if k!='timestamp'}
    f={k:(v.astype('uint8') if v.dtype.kind in 'bS' else v) for k,v in f.items()}
    tot+=8*n+sum(v.nbytes for v in f.values())
    path=f'{d.name}/{d.multi_id}'
    names=list(f)
    for a in range(0,n,4096):
        s=slice(a,a+4096)
        cols=rr.AnyValues.columns(**{k.replace('[','_').replace(']',''):f[k][s] for k in names}) if names else None
        if cols: rr.send_columns(path,indexes=[rr.TimeColumn('t',duration=t[s].astype('timedelta64[ns]'))],columns=cols,recording=rec)
    tb=pa.table({'t':t,**{k:v for k,v in f.items()}})
    p='out/tmp_%s.parquet'%name
    pq.write_table(tb,p,compression='zstd',row_group_size=4096); pqsz+=os.path.getsize(p)
    enc={c.name:('BYTE_STREAM_SPLIT' if pa.types.is_floating(c.type) else 'DELTA_BINARY_PACKED' if c.type in (pa.int64(),pa.int32()) else 'PLAIN') for c in tb.schema}
    pq.write_table(tb,p,compression='zstd',row_group_size=4096,use_dictionary=False,column_encoding=enc); pqsz2+=os.path.getsize(p)
rec.flush(); rec.disconnect()
print(name,'native',tot/1e6,'ulg',os.path.getsize(f'data/{name}.ulg')/1e6,'raw rrd',os.path.getsize(f'data/{name}_raw.rrd')/1e6,'parquet default/tuned',pqsz/1e6,pqsz2/1e6)
