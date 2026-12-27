"""Follows the LZ4 stream inside one .rrd chunk: which bytes of the file every byte of Arrow came from."""
import numpy as np
def walk(z, n):
    """For every unpacked byte: where it is in `z` if it's stored there as it is, or -1. And what each one cost."""
    src = np.full(n, -1, 'i8'); cost = np.zeros(n); i = o = 0
    while i < len(z):
        s = i; t = z[i]; i += 1; l = t >> 4
        if l == 15:
            while True:
                c = z[i]; i += 1; l += c
                if c != 255: break
        head = i - s; src[o:o + l] = np.arange(i, i + l); cost[o:o + l] += 1; a = o; i += l; o += l
        if i >= len(z): cost[a:o] += head / max(1, o - a); break
        s2 = i; i += 2; m = t & 15
        if m == 15:
            while True:
                c = z[i]; i += 1; m += c
                if c != 255: break
        m += 4; head += i - s2; cost[o:o + m] += head / m; o += m
    assert o == n, (o, n); return src, cost
