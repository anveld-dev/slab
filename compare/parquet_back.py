"""Do our Parquet files hold exactly what the recording did? Reads them with two libraries that aren't ours.

    parquet_back.py SLAB WORKDIR FILE.rrd...

Each .rrd goes into our format and out as Parquet. Then every row of the original is looked up by its row ID, and
every value is compared, once as pyarrow (C++) reads our files and once as DataFusion (Rust) does. Page checksums are
on. What each file says about itself is checked too: types, the lowest and highest values, how many are missing, and
whether it's in order."""
import sys, os, glob, json, subprocess, collections, shutil, numpy as np, pyarrow as pa, pyarrow.parquet as pq, pyarrow.compute as pc, datafusion
from concurrent.futures import ProcessPoolExecutor
from same import stored

def bits(a):
    """Plain values as raw bytes, so that NaN and -0.0 count too."""
    w = a.type.bit_width // 8
    return np.frombuffer(a.buffers()[1], f'V{w}')[a.offset:a.offset + len(a)] if len(a) else np.zeros(0, f'V{w}')

def differ(a, b, at=''):
    """The first difference between two columns, or nothing. `a` is the original."""
    if len(a) != len(b): return f'{at}: {len(a)} against {len(b)} values'
    if pa.types.is_string_view(a.type) or pa.types.is_binary_view(a.type): a = a.cast(pa.large_binary() if pa.types.is_binary_view(a.type) else pa.large_string())
    if pa.types.is_dictionary(a.type): a = a.dictionary_decode()
    if pa.types.is_dictionary(b.type): b = b.dictionary_decode()
    t, u = a.type, b.type
    if pa.types.is_union(t):
        if not pa.types.is_struct(u): return f'{at}: {t} became {u}'
        if not len(a): return # pyarrow crashes when asked about an empty one.
        # We write which kind each value is, then a field for each kind, empty wherever it's another one.
        code, which = a.type_codes.to_numpy(), b.field(0).to_numpy(zero_copy_only=False)
        if b.field(0).null_count or not np.array_equal(np.array(t.type_codes)[which.astype('i8')], code): return f'{at}: different kinds'
        for k, c in enumerate(t.type_codes):
            i = np.nonzero(code == c)[0]; kid = b.field(k + 1); name = f'{at}/{u.field(k + 1).name}'
            if kid.is_valid().to_numpy(zero_copy_only=False)[code != c].any(): return f'{name}: there when it is another kind'
            d = differ(a.field(k).take(pa.array(a.offsets.to_numpy()[i] if t.mode == 'dense' else i, pa.int64())), kid.take(pa.array(i, pa.int64())), name)
            if d: return d
        return
    if pa.types.is_null(t): return None if b.null_count == len(b) else f'{at}: nothing became something'
    if a.null_count or b.null_count:
        x, y = a.is_valid(), b.is_valid()
        if not x.equals(y): return f'{at}: {a.null_count} against {b.null_count} missing'
        a, b = a.filter(x), b.filter(x)
    if pa.types.is_map(t): t = pa.list_(pa.struct([t.key_field, t.item_field])); a = pa.ListArray.from_arrays(a.offsets, pa.StructArray.from_arrays([a.keys, a.items], fields=[t.value_type.field(0), t.value_type.field(1)]))
    # Parquet has no such thing as a value with nothing in it. We write a yes-or-no with no answers.
    if (pa.types.is_struct(t) and not t.num_fields) or (pa.types.is_fixed_size_list(t) and not t.list_size): return None if pa.types.is_boolean(u) else f'{at}: {t} became {u}'
    is_list = lambda t: pa.types.is_list(t) or pa.types.is_large_list(t) or pa.types.is_fixed_size_list(t)
    text = lambda t: pa.types.is_string(t) or pa.types.is_binary(t) or pa.types.is_large_string(t) or pa.types.is_large_binary(t) or pa.types.is_string_view(t) or pa.types.is_binary_view(t)
    if is_list(t):
        if text(u) and at and t.value_type == pa.uint8() and not a.values.null_count: # Pictures and other files.
            return None if [bytes(x.values.to_numpy()) for x in a] == b.cast(pa.large_binary()).to_pylist() else f'{at}: different bytes'
        if not is_list(u): return f'{at}: {t} became {u}'
        x, y = pc.list_value_length(a).to_numpy(), pc.list_value_length(b).to_numpy()
        if not np.array_equal(x, y): return f'{at}: different lengths'
        return differ(a.flatten(), b.flatten(), at + '[]')
    if pa.types.is_struct(t):
        if not pa.types.is_struct(u) or t.num_fields != u.num_fields: return f'{at}: {t} became {u}'
        for k in range(t.num_fields):
            if t.field(k).name != u.field(k).name: return f'{at}: {t.field(k).name} became {u.field(k).name}'
            d = differ(a.field(k), b.field(k), f'{at}/{t.field(k).name}')
            if d: return d
        return
    if text(t):
        if not text(u): return f'{at}: {t} became {u}'
        return None if a.cast(pa.large_binary()).equals(b.cast(pa.large_binary())) else f'{at}: different text'
    if pa.types.is_boolean(t): return None if a.equals(b) else f'{at}: different'
    if should_be(t) != u: return f'{at}: {t} became {u}'
    if pa.types.is_fixed_size_binary(u) or pa.types.is_fixed_size_binary(t) or t.bit_width == u.bit_width:
        return None if np.array_equal(bits(a), bits(b)) else f'{at}: different {t} ({u})'
    return f'{at}: {t} became {u}'

def should_be(t):
    """The type a plain column should come back as. Parquet can't say everything Arrow can."""
    if pa.types.is_date64(t): return pa.timestamp('ms')
    if pa.types.is_timestamp(t) and t.unit == 's': return pa.int64()
    if pa.types.is_time(t) and t.unit == 's': return pa.int32()
    if pa.types.is_interval(t) or (pa.types.is_decimal(t) and t.scale < 0): return pa.binary(t.bit_width // 8)
    return t

def ids(time, count): return np.rec.fromarrays([time.to_numpy().astype('u8'), count.to_numpy().astype('u8')], names='t,c')

def named(t):
    """What Parquet itself should call a type, for readers that don't look at Arrow's own notes in the file."""
    unit = {'ms': 'milliseconds', 'us': 'microseconds', 'ns': 'nanoseconds'}
    if pa.types.is_integer(t) and t not in (pa.int32(), pa.int64()): return dict(Type='Int', bitWidth=t.bit_width, isSigned=pa.types.is_signed_integer(t))
    if pa.types.is_timestamp(t): return dict(Type='Timestamp', isAdjustedToUTC=t.tz is not None, timeUnit=unit[t.unit])
    if pa.types.is_time(t): return dict(Type='Time', timeUnit=unit[t.unit])
    if pa.types.is_decimal(t): return dict(Type='Decimal', precision=t.precision, scale=t.scale)
    return dict(Type='Date' if pa.types.is_date32(t) else 'String' if pa.types.is_string(t) or pa.types.is_large_string(t) else 'Float16' if pa.types.is_float16(t) else 'Null' if pa.types.is_null(t) else 'None')

def leaves(a):
    """The columns Parquet makes of this one, without the places where nothing is, and how many places there were."""
    if pa.types.is_struct(a.type):
        for k in a.flatten(): yield from leaves(k)
    elif pa.types.is_list(a.type) or pa.types.is_large_list(a.type) or pa.types.is_fixed_size_list(a.type):
        # A list that's missing or empty still takes up one place.
        empty = len(a) - int(pc.sum(pc.greater(pc.fill_null(pc.list_value_length(a), 0), 0)).as_py() or 0)
        for v, n in leaves(a.flatten()): yield v, n + empty
    else: yield a.drop_null(), len(a)

def promises(path, t):
    """Is what the file says about its columns right? The lowest, highest, how many are missing, and the order of rows. Counts the ones checked."""
    m = pq.ParquetFile(path).metadata; n = at = 0
    for g in range(m.num_row_groups):
        r = m.row_group(g); rows = t.slice(at, r.num_rows).combine_chunks(); at += r.num_rows; i = 0
        for x in r.sorting_columns:
            v = rows.column(x.column_index); v = v.combine_chunks() if isinstance(v, pa.ChunkedArray) else v; assert '.' not in m.schema.column(x.column_index).path and not x.descending
            assert v.null_count == 0 and (np.diff(v.cast(pa.int64()).to_numpy(zero_copy_only=False)) >= 0).all(), (path, x, 'not in order'); n += 1
        for column in rows.columns:
            column = column.combine_chunks(); column = column.chunk(0) if isinstance(column, pa.ChunkedArray) else column
            for v, places in leaves(column):
                c = r.column(i); s = c.statistics; name = c.path_in_schema; i += 1; assert c.num_values == places, (path, name, c.num_values, places)
                said = json.loads(m.schema.column(i - 1).logical_type.to_json()); assert all(said.get(k) == x for k, x in named(v.type).items()), (path, name, said, str(v.type)); n += 1
                if s is None: continue
                assert s.has_null_count and s.null_count == places - len(v), (path, name, 'missing', s.null_count, places - len(v)); n += 1
                if not s.has_min_max: continue
                if pa.types.is_temporal(v.type): v = v.cast(pa.int32() if v.type.bit_width == 32 else pa.int64()); low, high = s.min_raw, s.max_raw
                else: low, high = s.min, s.max
                v = v.to_numpy(zero_copy_only=False); assert (low, high) == (v.min(), v.max()), (path, name, low, high, v.min(), v.max()); n += 1
                # Zero has to be the lowest or highest of its two kinds, or a reader looking for the other one skips it.
                if v.dtype.kind == 'f': assert (low != 0 or np.signbit(low)) and (high != 0 or not np.signbit(high)), (path, name, 'zero')
        assert i == r.num_columns, (path, i, r.num_columns)
    assert at == t.num_rows, path
    return n

def one(job):
    exe, work, path = job; n = os.path.basename(path)[:-4]; aut, out = f'{work}/{n}.slab', f'{work}/{n}.parquet'; bad = []
    if not os.path.exists(aut): subprocess.run([exe, 'import', path, aut], check=True, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
    if os.path.isdir(out):
        for f in glob.glob(f'{glob.escape(out)}/*.parquet'): os.remove(f)
    subprocess.run([exe, 'parquet', aut, out], check=True, stderr=subprocess.DEVNULL)
    files = sorted(glob.glob(f'{glob.escape(out)}/*.parquet')); ctx = datafusion.SessionContext(datafusion.SessionConfig().set('datafusion.execution.parquet.schema_force_view_types', 'false')); tables = collections.defaultdict(list); said = 0; rows = 0
    for f in files:
        t = pq.read_table(f, page_checksum_verification=True).combine_chunks(); t.validate(full=True); said += promises(f, t); rows += t.num_rows
        d = ctx.read_parquet(f).collect(); d = pa.Table.from_batches(d).combine_chunks() if d else t.slice(0, 0)
        # DataFusion reads the parts of a file side by side, so put its rows back in order by row ID.
        at = [np.lexsort((x['row count'].to_numpy(), x['row time'].to_numpy())) for x in (t, d)] if 'row time' in t.column_names else None
        if at: t, d = t.take(at[0]).combine_chunks(), d.take(at[1]).combine_chunks()
        tables[pq.ParquetFile(f).metadata.metadata[b'slab:path'].decode()].append((f, t, d, ids(t['row time'], t['row count']) if at else None))
    values = found = 0
    for (layout, app, rec, entity), b in stored(path):
        if layout or not b.num_rows: continue
        key = np.frombuffer(b.column(b.schema.get_field_index('rerun.controls.RowId')).buffers()[1], '>u8').reshape(-1, 2) if 'rerun.controls.RowId' in b.schema.names else None
        if key is None: bad.append(f'{entity}: no row IDs'); continue
        raw = b.column(b.schema.get_field_index('rerun.controls.RowId')); key = key[raw.offset:raw.offset + len(raw)]
        want = np.rec.fromarrays([key[:, 0].astype('u8'), key[:, 1].astype('u8')], names='t,c'); hit = False
        # What we call a column: what Rerun's notes say, or else its Arrow name.
        said_name = lambda f: (lambda m: (m.get(b'rerun:index_name') if m.get(b'rerun:kind') in (b'index', b'time') else m.get(b'rerun:component')) or f.name.encode())(f.metadata or {}).decode()
        names = {said_name(x) for x in b.schema if x.name != 'rerun.controls.RowId'}
        for f, t, d, have in tables[entity]:
            if not names <= set(t.column_names): continue
            i = np.searchsorted(have, want); 
            if (i >= len(have)).any() or not (have[i] == want).all(): continue
            hit = True; found += len(want)
            for k, field in enumerate(b.schema):
                if field.name == 'rerun.controls.RowId': continue
                name = said_name(field)
                for who, x in (('pyarrow', t), ('DataFusion', d)):
                    if name not in x.column_names: bad.append(f'{entity} {name}: gone ({who})'); continue
                    c = x[name].combine_chunks(); c = c.chunk(0) if isinstance(c, pa.ChunkedArray) else c
                    e = differ(b.column(k), c.take(pa.array(i)))
                    if e: bad.append(f'{entity} {name}: {e} ({who})')
                values += len(want)
            break
        if not hit: bad.append(f'{entity}: rows not found')
    size = sum(os.path.getsize(f) for f in files)
    return n, len(files), rows, found, values, said, size, os.path.getsize(path), bad

if __name__ == '__main__':
    exe, work, *files = sys.argv[1:]; os.makedirs(work, exist_ok=True); wrong = 0
    with ProcessPoolExecutor(2) as pool:
        for n, count, rows, found, values, said, size, was, bad in pool.map(one, [(exe, work, f) for f in files]):
            wrong += len(bad); print(f'{n}: {count} files, {rows} rows ({found} in the original), {values} cells compared twice, {said} lowest/highest/missing checked, {size / 1e6:.2f} MB (.rrd {was / 1e6:.2f}), {len(bad)} wrong', flush=True)
            for b in bad[:8]: print('   ', b)
    sys.exit(wrong > 0)
