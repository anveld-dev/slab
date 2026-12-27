"""Flight log -> flat binary for the Blood programs, with names and original number types.
"LOG2", u32 channels, then per channel: u32 cols, u32 rows, text path, (u8 kind, text name) per column, column bytes.
Text is a u16 length and UTF-8. Usage: export.py NAME, reading data/NAME.ulg"""
import sys,struct,numpy as np
from pyulog import ULog
K={'int64':0,'float64':1,'float32':2,'int32':3,'int16':4,'int8':5,'uint64':6,'uint32':7,'uint16':8,'uint8':9,'bool':10}
text=lambda s:struct.pack('<H',len(s.encode()))+s.encode()
u=ULog(f'data/{sys.argv[1]}.ulg'); out=[]; tot=0
for d in u.data_list:
    t=np.ascontiguousarray(d.data['timestamp']).astype('i8')*1000
    if not len(t): continue
    cs=[('time',t)]+[(k,np.ascontiguousarray(v)) for k,v in d.data.items() if k!='timestamp']
    out.append(struct.pack('<II',len(cs),len(t))+text(f'{d.name}/{d.multi_id}')+b''.join(bytes([K[v.dtype.name]])+text(k) for k,v in cs)+b''.join(v.tobytes() for _,v in cs)); tot+=sum(v.size for _,v in cs)
open(f'out/{sys.argv[1]}.bin','wb').write(b'LOG2'+struct.pack('<I',len(out))+b''.join(out)); print(tot,'values')
