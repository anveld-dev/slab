//! Commands for `compare/src/shapes*.blood`, which check the Parquet and MCAP files that Slab writes. Nothing here is Slab's.
//!
//!     rerun-native shapes-check FILE.rrd FOLDER [STREAMS]
//!         Looks up every row of the recording by its row ID in the Parquet files in FOLDER, and compares every value, bit for
//!         bit. The recording's Arrow tables are taken as they're stored, without Rerun bringing them up to date. Page checksums
//!         are on. Also checks what each file says about itself: types, the lowest and highest values, how many are missing, and
//!         the order of rows. STREAMS has the same files as Arrow's C++ library read them, `NAME.arrow` for each
//!         `NAME.parquet`, and those are compared too. Prints one line of `name=number`, and then a line for everything that's wrong.
//!     rerun-native shapes-make FILE.rrd SEED
//!         Writes a random recording with every shape of table. Prints `type<TAB>columns` for each Arrow type in it.
//!     rerun-native shapes-tables FOLDER
//!         Every row of FOLDER/about/tables.parquet, as `what<TAB>path<TAB>file<TAB>rows<TAB>rows that are really in the file`.
//!     rerun-native shapes-mcap-write PLAN FILE.mcap
//!     rerun-native shapes-mcap-read FILE.mcap PLAN
//!         An MCAP from or to a plain list of what's in it, with the `mcap` crate. See `Plan`.
use arrow::{array::*, buffer::*, compute::concat_batches, datatypes::*, ipc::{reader::StreamReader, writer::StreamWriter}};
use parquet::{arrow::arrow_reader::ParquetRecordBatchReaderBuilder, basic::{ColumnOrder, LogicalType, TimeUnit as Unit}, file::{metadata::{ParquetMetaData, RowGroupMetaData}, statistics::Statistics}};
use re_log_encoding::{Decoder, Encodable as _, MessageHeader, MessageKind};
use re_protos::{common::v1alpha1::{Compression, StoreKind}, log_msg::v1alpha1::{ArrowMsg, Encoding, SetStoreInfo, log_msg::Msg}};
use std::{collections::{BTreeMap, HashMap}, io::Cursor, ops::Range, sync::Arc};

type Outcome<T> = Result<T, Box<dyn std::error::Error>>;

/// Runs the command, or says it isn't one of these.
pub fn main(a: &[String]) -> bool {
    let arg = |k: usize| a.get(k).map(|x| x.as_str()).unwrap_or_else(|| { eprintln!("{} needs more arguments", a[0]); std::process::exit(2) });
    let done = match a[0].as_str() {
        "shapes-check" => check(arg(1), arg(2), a.get(3).map(|x| x.as_str())),
        "shapes-make" => arg(2).parse().map_err(|e| format!("the seed: {e}").into()).and_then(|seed| make(arg(1), seed)),
        "shapes-tables" => tables(arg(1)),
        "shapes-mcap-write" => mcap_write(arg(1), arg(2)),
        "shapes-mcap-read" => mcap_read(arg(1), arg(2)),
        _ => return false,
    };
    if let Err(e) = done {
        eprintln!("{}: {e}", a[0]);
        std::process::exit(1);
    }
    true
}

// ---- What an .rrd really holds ----

/// The tables of recordings, not of layouts, exactly as they're stored. Rerun's own types only take the messages apart.
fn stored(path: &str) -> Outcome<Vec<RecordBatch>> {
    let mut out = vec![];
    for m in Decoder::<Msg>::decode_lazy(std::io::BufReader::new(std::fs::File::open(path)?)) {
        let Msg::ArrowMsg(m) = m? else { continue };
        if m.store_id.as_ref().is_some_and(|s| s.kind == StoreKind::Blueprint as i32) { continue }
        out.push(unpacked(&m)?);
    }
    Ok(out)
}

fn unpacked(m: &ArrowMsg) -> Outcome<RecordBatch> {
    let raw = if m.compression == Compression::Lz4 as i32 { lz4::block::decompress(&m.payload, Some(m.uncompressed_size as i32))? } else { m.payload.to_vec() };
    stream(raw)
}

/// Everything in an Arrow stream as one table.
fn stream(raw: Vec<u8>) -> Outcome<RecordBatch> {
    let r = StreamReader::try_new(Cursor::new(raw), None)?;
    let schema = r.schema();
    whole(schema, r.collect::<Result<Vec<_>, _>>()?)
}

fn whole(schema: SchemaRef, mut b: Vec<RecordBatch>) -> Outcome<RecordBatch> { if b.len() == 1 { Ok(b.remove(0)) } else { Ok(concat_batches(&schema, &b)?) } }

// ---- Comparing ----

/// Where a list's values are, for any kind of list.
fn spans(a: &dyn Array) -> Option<(ArrayRef, Box<dyn Fn(usize) -> Range<usize> + '_>)> {
    fn of<O: OffsetSizeTrait>(o: &[O]) -> Box<dyn Fn(usize) -> Range<usize> + '_> { Box::new(|i| o[i].as_usize()..o[i + 1].as_usize()) }
    Some(match a.data_type() {
        DataType::List(_) => { let l = a.as_list::<i32>(); (l.values().clone(), of(l.value_offsets())) }
        DataType::LargeList(_) => { let l = a.as_list::<i64>(); (l.values().clone(), of(l.value_offsets())) }
        DataType::Map(..) => { let m = a.as_map(); (Arc::new(m.entries().clone()), of(m.value_offsets())) }
        DataType::FixedSizeList(_, n) if *n > 0 => { let (l, n) = (a.as_fixed_size_list(), *n as usize); (l.values().clone(), Box::new(move |i| { let from = l.value_offset(i) as usize; from..from + n })) }
        _ => return None,
    })
}

fn is_text(t: &DataType) -> bool { matches!(t, DataType::Utf8 | DataType::LargeUtf8 | DataType::Utf8View) }
fn is_blob(t: &DataType) -> bool { is_text(t) || matches!(t, DataType::Binary | DataType::LargeBinary | DataType::BinaryView) }

fn blob(a: &dyn Array, i: usize) -> &[u8] {
    match a.data_type() {
        DataType::Utf8 => a.as_string::<i32>().value(i).as_bytes(),
        DataType::LargeUtf8 => a.as_string::<i64>().value(i).as_bytes(),
        DataType::Utf8View => a.as_string_view().value(i).as_bytes(),
        DataType::Binary => a.as_binary::<i32>().value(i),
        DataType::LargeBinary => a.as_binary::<i64>().value(i),
        DataType::BinaryView => a.as_binary_view().value(i),
        t => unreachable!("{t} isn't text or bytes"),
    }
}

/// How many bytes a plain value takes, if it always takes as many.
fn width(t: &DataType) -> Option<usize> { if let DataType::FixedSizeBinary(n) = t { Some(*n as usize) } else { t.primitive_width() } }

/// The type a plain column should come back as. Parquet can't say everything Arrow can.
fn should_be(t: &DataType) -> DataType {
    use DataType::*;
    match t {
        Date64 => Timestamp(TimeUnit::Millisecond, None),
        Timestamp(TimeUnit::Second, _) => Int64,
        Time32(TimeUnit::Second) => Int32,
        Interval(_) => FixedSizeBinary(width(t).unwrap() as i32),
        Decimal32(_, s) | Decimal64(_, s) | Decimal128(_, s) | Decimal256(_, s) if *s < 0 => FixedSizeBinary(width(t).unwrap() as i32),
        t => t.clone(),
    }
}

/// A dictionary's values, and which of them the ones at `i` are.
fn looked_up(a: &dyn Array, i: &[usize]) -> Option<(ArrayRef, Vec<usize>)> {
    let d = a.as_any_dictionary_opt()?;
    let k = d.normalized_keys();
    Some((d.values().clone(), i.iter().map(|i| k[*i]).collect()))
}

/// The first difference between some values of two columns, or nothing. `a` is the original. Its values are the ones at `i`, and `b` should have
/// the same ones at `j`. Everything is compared as raw bytes, so that NaN and -0.0 count too. `at` says which part of the column this is.
fn differ(a: &dyn Array, i: &[usize], b: &dyn Array, j: &[usize], at: &str) -> Option<String> {
    let (t, u) = (a.data_type(), b.data_type());
    let became = || Some(format!("{at}: {t} became {u}"));
    if i.len() != j.len() { return Some(format!("{at}: {} against {} values", i.len(), j.len())); }
    if let DataType::Union(kinds, _) = t { return kinds_differ(a.as_union(), kinds, i, b, j, at); }
    let there = |a: &dyn Array, i: &[usize]| -> Vec<bool> { let n = a.logical_nulls(); i.iter().map(|i| n.as_ref().is_none_or(|n| n.is_valid(*i))).collect() };
    let (x, y) = (there(a, i), there(b, j));
    if t.is_null() { return y.contains(&true).then(|| format!("{at}: nothing became something")); }
    if x != y { let gone = |x: &[bool]| x.iter().filter(|x| !**x).count(); return Some(format!("{at}: {} against {} missing", gone(&x), gone(&y))); }
    let kept = |i: &[usize], x: &[bool]| -> Vec<usize> { i.iter().zip(x).filter(|x| *x.1).map(|x| *x.0).collect() };
    let (i, j) = (kept(i, &x), kept(j, &y));
    if let Some((a, i)) = looked_up(a, &i) { return differ(&a, &i, b, &j, at); }
    if let Some((b, j)) = looked_up(b, &j) { return differ(a, &i, &b, &j, at); }
    let mut pairs = i.iter().copied().zip(j.iter().copied());
    match t {
        // Parquet has no such thing as a value with nothing in it. We write a yes-or-no with no answers.
        DataType::Struct(f) if f.is_empty() => return if *u == DataType::Boolean { None } else { became() },
        DataType::FixedSizeList(_, 0) => return if *u == DataType::Boolean { None } else { became() },
        DataType::Struct(f) => {
            let DataType::Struct(g) = u else { return became() };
            if f.len() != g.len() { return became(); }
            for (k, (f, g)) in f.iter().zip(g).enumerate() {
                if f.name() != g.name() { return Some(format!("{at}: {} became {}", f.name(), g.name())); }
                let d = differ(a.as_struct().column(k), &i, b.as_struct().column(k), &j, &format!("{at}/{}", f.name()));
                if d.is_some() { return d; }
            }
            return None;
        }
        DataType::Boolean => return if *u != DataType::Boolean { became() } else { pairs.any(|(i, j)| a.as_boolean().value(i) != b.as_boolean().value(j)).then(|| format!("{at}: different")) },
        _ => {}
    }
    if let Some((v, of)) = spans(a) { return lists_differ(&v, &i.iter().map(|i| of(*i)).collect::<Vec<_>>(), b, &j, at).unwrap_or_else(became); }
    if is_blob(t) { return if !is_blob(u) || is_text(t) != is_text(u) { became() } else { pairs.any(|(i, j)| blob(a, i) != blob(b, j)).then(|| format!("{at}: different text")) }; }
    let Some(w) = width(t) else { return Some(format!("{at}: this check doesn't know {t}")) };
    if should_be(t) != *u { return became(); }
    let (a, b) = (a.to_data(), b.to_data());
    fn bits(d: &ArrayData, w: usize, i: usize) -> &[u8] { &d.buffers()[0][(d.offset() + i) * w..][..w] }
    pairs.any(|(i, j)| bits(&a, w, i) != bits(&b, w, j)).then(|| format!("{at}: different {t} ({u})"))
}

/// The same for lists whose values are the ones at `x` in `v`. No answer at all means that `b` isn't something a list can become.
fn lists_differ(v: &ArrayRef, x: &[Range<usize>], b: &dyn Array, j: &[usize], at: &str) -> Option<Option<String>> {
    // Pictures and other files.
    if is_blob(b.data_type()) && !at.is_empty() && *v.data_type() == DataType::UInt8 && v.null_count() == 0 {
        let v = v.as_primitive::<UInt8Type>().values();
        return Some(x.iter().zip(j).any(|(x, j)| v[x.clone()] != *blob(b, *j)).then(|| format!("{at}: different bytes")));
    }
    let (w, of) = spans(b)?;
    let y: Vec<Range<usize>> = j.iter().map(|j| of(*j)).collect();
    if x.iter().zip(&y).any(|(x, y)| x.len() != y.len()) { return Some(Some(format!("{at}: different lengths"))); }
    Some(differ(v, &x.iter().cloned().flatten().collect::<Vec<_>>(), &w, &y.into_iter().flatten().collect::<Vec<_>>(), &format!("{at}[]")))
}

/// The same for unions. We write which kind each value is, then a field for each kind, empty wherever it's another one.
fn kinds_differ(a: &UnionArray, kinds: &UnionFields, i: &[usize], b: &dyn Array, j: &[usize], at: &str) -> Option<String> {
    let DataType::Struct(g) = b.data_type() else { return Some(format!("{at}: {} became {}", a.data_type(), b.data_type())) };
    let s = b.as_struct();
    if g.len() != kinds.len() + 1 || *g[0].data_type() != DataType::UInt8 { return Some(format!("{at}: {} became {}", a.data_type(), b.data_type())); }
    let codes: Vec<i8> = kinds.iter().map(|k| k.0).collect();
    let which = s.column(0).as_primitive::<UInt8Type>();
    if i.iter().zip(j).any(|(i, j)| s.is_null(*j) || which.is_null(*j) || codes.get(which.value(*j) as usize) != Some(&a.type_id(*i))) { return Some(format!("{at}: different kinds")); }
    for (k, (code, f)) in kinds.iter().enumerate() {
        let (kid, name) = (s.column(k + 1), format!("{at}/{}", g[k + 1].name()));
        if f.name() != g[k + 1].name() { return Some(format!("{at}: {} became {}", f.name(), g[k + 1].name())); }
        let nulls = kid.logical_nulls();
        if i.iter().zip(j).any(|(i, j)| a.type_id(*i) != code && nulls.as_ref().is_none_or(|n| n.is_valid(*j))) { return Some(format!("{name}: there when it is another kind")); }
        let (x, y): (Vec<usize>, Vec<usize>) = i.iter().zip(j).filter(|(i, _)| a.type_id(**i) == code).map(|(i, j)| (a.value_offset(*i), *j)).unzip();
        let d = differ(a.child(code), &x, kid, &y, &name);
        if d.is_some() { return d; }
    }
    None
}

// ---- What a Parquet file says about itself ----

/// The columns Parquet makes of this one, each with the values that are really there, and how many places there were.
fn leaves(a: &ArrayRef, at: Vec<Option<usize>>, out: &mut Vec<(ArrayRef, Vec<usize>, usize)>) {
    let nulls = a.logical_nulls();
    let at: Vec<Option<usize>> = at.into_iter().map(|i| i.filter(|i| nulls.as_ref().is_none_or(|n| n.is_valid(*i)))).collect();
    if let DataType::Struct(f) = a.data_type() {
        for k in 0..f.len() { leaves(a.as_struct().column(k), at.clone(), out); }
    } else if let Some((v, of)) = spans(a) {
        // A list that's missing or empty still takes up one place.
        let mut inside = vec![];
        for i in at { match i.map(&of).filter(|r| !r.is_empty()) { Some(r) => inside.extend(r.map(Some)), None => inside.push(None) } }
        leaves(&v, inside, out);
    } else {
        let places = at.len();
        out.push((a.clone(), at.into_iter().flatten().collect(), places));
    }
}

/// What Parquet itself should call a type, for readers that don't look at Arrow's own notes in the file.
fn named_right(said: Option<&LogicalType>, t: &DataType) -> bool {
    let same = |u: &Unit, v: &TimeUnit| matches!((u, v), (Unit::MILLIS, TimeUnit::Millisecond) | (Unit::MICROS, TimeUnit::Microsecond) | (Unit::NANOS, TimeUnit::Nanosecond));
    match (t, said) {
        (DataType::Timestamp(u, zone), Some(LogicalType::Timestamp { is_adjusted_to_u_t_c, unit })) => *is_adjusted_to_u_t_c == zone.is_some() && same(unit, u),
        (DataType::Time32(u) | DataType::Time64(u), Some(LogicalType::Time { unit, .. })) => same(unit, u),
        (DataType::Decimal32(p, s) | DataType::Decimal64(p, s) | DataType::Decimal128(p, s) | DataType::Decimal256(p, s), Some(LogicalType::Decimal { scale, precision })) => (*scale, *precision) == (*s as i32, *p as i32),
        (DataType::Date32, Some(LogicalType::Date)) | (DataType::Float16, Some(LogicalType::Float16)) | (DataType::Null, Some(LogicalType::Unknown)) => true,
        (t, Some(LogicalType::String)) => is_text(t),
        (t, Some(LogicalType::Integer { bit_width, is_signed })) => t.is_integer() && width(t) == Some(*bit_width as usize / 8) && *is_signed == t.is_signed_integer(),
        (DataType::Timestamp(..) | DataType::Time32(_) | DataType::Time64(_) | DataType::Date32 | DataType::Float16 | DataType::Null, None) => false,
        (t, None) => !t.is_decimal() && !is_text(t) && (!t.is_integer() || matches!(t, DataType::Int32 | DataType::Int64)),
        _ => false,
    }
}

/// A value that can be told to be lower or higher than another one.
#[derive(Clone, Debug, PartialEq, PartialOrd)]
enum Worth { Whole(i128), Real(f64), Bytes(Vec<u8>) }

/// What a value is worth, or nothing for types that this doesn't know the order of.
fn worth(a: &dyn Array, i: usize) -> Option<Worth> {
    let t = a.data_type();
    if is_blob(t) { return Some(Worth::Bytes(blob(a, i).to_vec())); }
    if *t == DataType::Boolean { return Some(Worth::Whole(a.as_boolean().value(i) as i128)); }
    let d = a.to_data();
    let w = width(t)?;
    let b = &d.buffers()[0][(d.offset() + i) * w..][..w];
    if let DataType::FixedSizeBinary(_) = t { return Some(Worth::Bytes(b.to_vec())); }
    from_low(b, t)
}

/// A number with its lowest byte first.
fn from_low(b: &[u8], t: &DataType) -> Option<Worth> {
    type Half = <Float16Type as ArrowPrimitiveType>::Native;
    Some(match t {
        DataType::Float16 => Worth::Real(Half::from_le_bytes(b.try_into().ok()?).to_f64()),
        DataType::Float32 => Worth::Real(f32::from_le_bytes(b.try_into().ok()?) as f64),
        DataType::Float64 => Worth::Real(f64::from_le_bytes(b.try_into().ok()?)),
        DataType::Decimal256(..) | DataType::Interval(_) => return None,
        t => {
            let below = !t.is_unsigned_integer() && b.last()? & 128 != 0;
            let mut x = [if below { 255 } else { 0 }; 16];
            x.get_mut(..b.len())?.copy_from_slice(b);
            Worth::Whole(i128::from_le_bytes(x))
        }
    })
}

/// The same for a lowest or highest value as Parquet writes them. Small whole numbers take 4 bytes there, and decimals in bytes have their highest one first.
fn from_stats(b: &[u8], s: &Statistics, t: &DataType) -> Option<Worth> {
    if is_blob(t) || matches!(t, DataType::FixedSizeBinary(_)) { return Some(Worth::Bytes(b.to_vec())); }
    if *t == DataType::Boolean { return Some(Worth::Whole(*b.first()? as i128)); }
    if t.is_decimal() && matches!(s, Statistics::FixedLenByteArray(_) | Statistics::ByteArray(_)) { return from_low(&b.iter().rev().copied().collect::<Vec<_>>(), t); }
    from_low(b, t)
}

/// Is what the file says about its columns right? Counts what was checked: the order of rows, types, how many are missing, and the lowest and highest
/// values. `rows` is everything in the file, as it was read.
fn promises(m: &ParquetMetaData, rows: &RecordBatch, bad: &mut Vec<String>) -> usize {
    let (mut n, mut from) = (0, 0);
    for g in m.row_groups() {
        let count = g.num_rows() as usize;
        if from + count > rows.num_rows() { break; }
        n += group_promises(m, g, &rows.slice(from, count), bad);
        from += count;
    }
    if from != rows.num_rows() || m.file_metadata().num_rows() as usize != from { bad.push(format!("says {} rows, and has {}", m.file_metadata().num_rows(), rows.num_rows())); }
    n
}

fn group_promises(m: &ParquetMetaData, g: &RowGroupMetaData, rows: &RecordBatch, bad: &mut Vec<String>) -> usize {
    let mut n = 0;
    let mut all = vec![];
    for c in rows.columns() { leaves(c, (0..rows.num_rows()).map(Some).collect(), &mut all); }
    if all.len() != g.num_columns() { bad.push(format!("{} columns, and it should have {}", g.num_columns(), all.len())); return n; }
    for s in g.sorting_columns().into_iter().flatten() {
        let k = s.column_idx as usize;
        let (v, i, places) = &all[k];
        let x: Vec<Worth> = i.iter().filter_map(|i| worth(v, *i)).collect();
        let nested = g.column(k).column_path().parts().len() > 1;
        if s.descending || nested || x.len() != *places || !x.iter().all(|x| matches!(x, Worth::Whole(_))) || !x.is_sorted() { bad.push(format!("{}: not in order", g.column(k).column_path())); }
        n += 1;
    }
    for (k, (v, i, places)) in all.iter().enumerate() {
        let (c, d) = (g.column(k), m.file_metadata().schema_descr().column(k));
        let mut wrong = |why: String| bad.push(format!("{}: {why}", c.column_path()));
        if c.num_values() as usize != *places { wrong(format!("says {} places, and has {places}", c.num_values())); }
        if !named_right(d.logical_type_ref(), v.data_type()) { wrong(format!("is {}, but called {:?}", v.data_type(), d.logical_type_ref())); }
        n += 1;
        let Some(s) = c.statistics() else { continue };
        if s.null_count_opt() != Some((places - i.len()) as u64) { wrong(format!("says {:?} are missing, and it's {}", s.null_count_opt(), places - i.len())); }
        n += 1;
        let (low, high) = match (s.min_bytes_opt(), s.max_bytes_opt()) {
            (Some(a), Some(b)) => (from_stats(a, s, v.data_type()), from_stats(b, s, v.data_type())),
            (None, None) => continue,
            _ => { wrong("only has a lowest or a highest value".into()); continue }
        };
        if let Err(e) = range_right(v, i, low, high) { wrong(e); }
        if !matches!(m.file_metadata().column_order(k), ColumnOrder::TYPE_DEFINED_ORDER(_)) { wrong("doesn't say how its lowest and highest values were compared".into()); }
        n += 1;
    }
    n
}

fn range_right(v: &ArrayRef, i: &[usize], low: Option<Worth>, high: Option<Worth>) -> Result<(), String> {
    let (Some(low), Some(high)) = (low, high) else { return Err(format!("this check can't read the lowest and highest {}", v.data_type())) };
    let x: Vec<Worth> = i.iter().filter_map(|i| worth(v, *i)).collect();
    let is = |y: &Worth| x.contains(y);
    // NaN is neither lower nor higher than anything, so with one of those in there this is never right.
    if x.is_empty() || !x.iter().all(|x| *x >= low && *x <= high) || !is(&low) || !is(&high) { return Err(format!("says it goes from {low:?} to {high:?}, and it doesn't")); }
    // Zero has to be the lowest or highest of its two kinds, or a reader looking for the other one skips it.
    let wrong_zero = |x: &Worth, below: bool| matches!(x, Worth::Real(x) if *x == 0.0 && x.is_sign_negative() != below);
    if wrong_zero(&low, true) || wrong_zero(&high, false) { return Err("zero has the wrong sign as its lowest or highest value".into()); }
    Ok(())
}

// ---- Checking a recording ----

/// A Parquet file as one library read it, and which row has which row ID.
struct Read { who: &'static str, rows: RecordBatch, ids: HashMap<(u64, u64), usize> }

impl Read {
    fn new(who: &'static str, rows: RecordBatch) -> Outcome<Read> {
        for c in rows.columns() { c.to_data().validate_full()?; }
        let number = |name: &str| -> Option<Vec<u64>> { let c = rows.column_by_name(name)?; (0..c.len()).map(|i| match worth(c, i) { Some(Worth::Whole(x)) if c.is_valid(i) => Some(x as u64), _ => None }).collect() };
        let mut ids = HashMap::new();
        if let (Some(t), Some(c)) = (number("row time"), number("row count")) { for (i, id) in t.into_iter().zip(c).enumerate() { ids.entry(id).or_insert(i); } }
        Ok(Read { who, rows, ids })
    }
}

/// Reads everything in a file, page checksums included.
fn parquet(b: bytes::Bytes) -> Outcome<(Arc<ParquetMetaData>, RecordBatch)> {
    let r = ParquetRecordBatchReaderBuilder::try_new(b)?;
    let (m, schema) = (r.metadata().clone(), r.schema().clone());
    let rows = r.with_batch_size(65536).build()?.collect::<Result<Vec<_>, _>>()?;
    Ok((m, whole(schema, rows)?))
}

fn parquets(folder: &str) -> Outcome<Vec<String>> {
    let mut f: Vec<String> = std::fs::read_dir(folder)?.map(|f| Ok(f?.file_name().into_string().map_err(|n| format!("{n:?} isn't text"))?)).collect::<Outcome<_>>()?;
    f.retain(|n| n.ends_with(".parquet"));
    f.sort();
    Ok(f)
}

/// What we call a column: what Rerun's notes say, or else its Arrow name.
fn called(f: &Field) -> &str {
    let note = |k: &str| f.metadata().get(k).map(|x| x.as_str());
    let index = matches!(note("rerun:kind"), Some("index" | "time"));
    note(if index { "rerun:index_name" } else { "rerun:component" }).filter(|n| !n.is_empty()).unwrap_or(f.name())
}

const ROW_ID: &str = "rerun.controls.RowId";

/// Row IDs, whose highest byte comes first.
fn row_ids(b: &RecordBatch) -> Option<Vec<(u64, u64)>> {
    let c = b.column_by_name(ROW_ID)?.as_fixed_size_binary_opt()?;
    let half = |b: &[u8]| Some(u64::from_be_bytes(b.try_into().ok()?));
    (0..c.len()).map(|i| Some((half(c.value(i).get(..8)?)?, half(c.value(i).get(8..)?)?))).collect()
}

/// Compares a stored table with the file that has its columns and rows. Gives back how many values there were, or nothing if there is no such file.
fn table_right(b: &RecordBatch, entity: &str, want: &[(u64, u64)], files: &[Vec<Read>], bad: &mut Vec<String>) -> Option<usize> {
    let schema = b.schema();
    let fields: Vec<(usize, &str)> = schema.fields().iter().enumerate().filter(|f| f.1.name() != ROW_ID).map(|(k, f)| (k, called(f))).collect();
    let rows = |r: &Read| -> Option<Vec<usize>> { want.iter().map(|id| r.ids.get(id).copied()).collect() };
    let file = files.iter().find(|f| fields.iter().all(|(_, n)| f[0].rows.column_by_name(n).is_some()) && rows(&f[0]).is_some())?;
    let all: Vec<usize> = (0..want.len()).collect();
    for r in file {
        let Some(at) = rows(r) else { bad.push(format!("{entity}: rows not found ({})", r.who)); continue };
        for (k, name) in &fields {
            let Some(c) = r.rows.column_by_name(name) else { bad.push(format!("{entity} {name}: gone ({})", r.who)); continue };
            if let Some(d) = differ(b.column(*k), &all, c, &at, "") { bad.push(format!("{entity} {name}{d} ({})", r.who)); }
        }
    }
    Some(fields.len() * want.len())
}

fn check(rrd: &str, folder: &str, streams: Option<&str>) -> Outcome<()> {
    let names = parquets(folder)?;
    let mut tables: HashMap<String, Vec<Vec<Read>>> = HashMap::new();
    let (mut bad, mut said, mut rows, mut size) = (vec![], 0, 0, 0);
    for n in &names {
        let raw: bytes::Bytes = std::fs::read(format!("{folder}/{n}"))?.into();
        size += raw.len();
        let (m, t) = parquet(raw).map_err(|e| format!("{n}: {e}"))?;
        let mut wrong = vec![];
        said += promises(&m, &t, &mut wrong);
        bad.extend(wrong.into_iter().map(|w| format!("{n} {w}")));
        rows += t.num_rows();
        let path = m.file_metadata().key_value_metadata().into_iter().flatten().find(|x| x.key == "slab:path").and_then(|x| x.value.clone()).ok_or_else(|| format!("{n} doesn't say what path it is"))?;
        let mut read = vec![Read::new("Rust", t).map_err(|e| format!("{n}: {e}"))?];
        if let Some(s) = streams {
            let other = stream(std::fs::read(format!("{s}/{}.arrow", n.trim_end_matches(".parquet")))?)?;
            if other.num_rows() != read[0].rows.num_rows() { bad.push(format!("{n}: {} rows in Rust, and {} in C++", read[0].rows.num_rows(), other.num_rows())); }
            read.push(Read::new("C++", other)?);
        }
        tables.entry(path).or_default().push(read);
    }
    let (mut found, mut cells) = (0, 0);
    for b in stored(rrd)? {
        if b.num_rows() == 0 { continue; }
        let entity = b.schema_ref().metadata().get("rerun:entity_path").cloned().ok_or("a table without a path")?;
        let Some(want) = row_ids(&b) else { bad.push(format!("{entity}: no row IDs")); continue };
        match table_right(&b, &entity, &want, tables.get(&entity).map_or(&[], |x| x), &mut bad) {
            Some(n) => { found += want.len(); cells += n; }
            None => bad.push(format!("{entity}: rows not found")),
        }
    }
    println!("files={} rows={rows} found={found} cells={cells} said={said} size={size} was={} wrong={}", names.len(), std::fs::metadata(rrd)?.len(), bad.len());
    for b in bad { println!("{}", b.replace('\n', " ")); }
    Ok(())
}

fn tables(folder: &str) -> Outcome<()> {
    let open = |f: &str| -> Outcome<RecordBatch> { let (_, t) = parquet(std::fs::read(format!("{folder}/{f}"))?.into()).map_err(|e| format!("{f}: {e}"))?; for c in t.columns() { c.to_data().validate_full()?; } Ok(t) };
    let t = open("about/tables.parquet")?;
    for i in 0..t.num_rows() {
        let cell = |name: &str| -> Outcome<String> { Ok(arrow::util::display::array_value_to_string(t.column_by_name(name).ok_or_else(|| format!("tables.parquet has no column {name}"))?, i)?) };
        let file = cell("file")?;
        println!("{}\t{}\t{file}\t{}\t{}", cell("what")?, cell("path")?, cell("rows")?, open(&file)?.num_rows());
    }
    Ok(())
}

// ---- Random tables ----

/// Random numbers (SplitMix64). The same seed always gives the same ones.
struct Dice(u64);

impl Dice {
    fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    }
    /// From 0 up to 1.
    fn part(&mut self) -> f64 { (self.next() >> 11) as f64 / (1u64 << 53) as f64 }
    fn chance(&mut self, p: f64) -> bool { self.part() < p }
    /// From `a` up to but not including `b`.
    fn between(&mut self, a: i64, b: i64) -> i64 { a + (self.next() % (b - a) as u64) as i64 }
    fn pick<T: Clone>(&mut self, x: &[T]) -> T { x[self.between(0, x.len() as i64) as usize].clone() }
    /// Spread like most measurements are, around 0.
    fn normal(&mut self) -> f64 { (-2.0 * (1.0 - self.part()).ln()).sqrt() * (std::f64::consts::TAU * self.part()).cos() }
    fn bytes(&mut self, n: usize) -> Vec<u8> { let mut b: Vec<u8> = (0..n.div_ceil(8)).flat_map(|_| self.next().to_le_bytes()).collect(); b.truncate(n); b }
}

const NUMBERS: [DataType; 11] = [DataType::Int8, DataType::Int16, DataType::Int32, DataType::Int64, DataType::UInt8, DataType::UInt16, DataType::UInt32, DataType::UInt64, DataType::Float16, DataType::Float32, DataType::Float64];

fn others() -> Vec<DataType> {
    use {DataType::*, TimeUnit::*};
    vec![Boolean, Utf8, Binary, LargeUtf8, LargeBinary, FixedSizeBinary(5), Date32, Date64, Time32(Second), Time32(Millisecond), Time64(Microsecond), Time64(Nanosecond), Duration(Millisecond), Timestamp(Second, None),
        Timestamp(Millisecond, None), Timestamp(Microsecond, Some("UTC".into())), Timestamp(Nanosecond, Some("Europe/London".into())), Decimal128(9, 2), Decimal128(38, 5), Decimal256(60, 3), Decimal128(20, -4), Null]
}

fn item(t: DataType) -> FieldRef { Arc::new(Field::new_list_field(t, true)) }

/// A random type, with others inside it up to `deep` deep.
fn kind(d: &mut Dice, deep: usize) -> DataType {
    let x = d.part();
    if deep == 0 || x < 0.4 { return if d.chance(0.6) { d.pick(&NUMBERS) } else { d.pick(&others()) }; }
    if x < 0.6 { let k = item(kind(d, deep - 1)); return if d.chance(0.8) { DataType::List(k) } else { DataType::LargeList(k) }; }
    if x < 0.7 { let k = item(kind(d, deep - 1)); return DataType::FixedSizeList(k, d.pick(&[1, 2, 3, 7])); }
    if x < 0.76 {
        let key = d.pick(&[DataType::Utf8, DataType::Int32]);
        let both = Fields::from(vec![Field::new("key", key, false), Field::new("value", kind(d, deep - 1), true)]);
        return DataType::Map(Arc::new(Field::new("entries", DataType::Struct(both), false)), false);
    }
    let name = if x < 0.84 { 'k' } else { 'f' };
    let kids: Vec<Field> = (0..d.between(1, 5)).map(|i| Field::new(format!("{name}{i}"), kind(d, deep - 1), true)).collect();
    if x < 0.84 { DataType::Union(UnionFields::from_fields(kids), UnionMode::Dense) } else { DataType::Struct(kids.into()) }
}

/// `n` values of a type. Some are missing, unless `holes` says none can be.
fn values(d: &mut Dice, t: &DataType, n: usize, holes: bool) -> ArrayRef {
    let p = match d.part() { x if !holes || x < 0.5 => 0.0, x if x < 0.65 => 0.02, x if x < 0.85 => 0.3, x if x < 0.95 => 0.95, _ => 1.0 };
    let gone: Vec<bool> = (0..n).map(|_| d.chance(p)).collect();
    let nulls = (p > 0.0).then(|| NullBuffer::from_iter(gone.iter().map(|x| !x)));
    match t {
        DataType::Null => Arc::new(NullArray::new(n)),
        DataType::Struct(f) => { let kids = f.iter().map(|f| values(d, f.data_type(), n, true)).collect(); Arc::new(StructArray::new(f.clone(), kids, nulls)) }
        DataType::Union(f, _) => union(d, f, n),
        DataType::FixedSizeList(f, w) => { let v = values(d, f.data_type(), n * *w as usize, true); Arc::new(FixedSizeListArray::new(f.clone(), *w, v, nulls)) }
        DataType::List(f) => { let e = ends(d, &gone); let v = values(d, f.data_type(), e[n], true); Arc::new(ListArray::new(f.clone(), offsets(&e), v, nulls)) }
        DataType::LargeList(f) => { let e = ends(d, &gone); let v = values(d, f.data_type(), e[n], true); Arc::new(LargeListArray::new(f.clone(), offsets(&e), v, nulls)) }
        DataType::Map(f, _) => {
            let DataType::Struct(both) = f.data_type() else { unreachable!() };
            let e = ends(d, &gone);
            let kids = vec![values(d, both[0].data_type(), e[n], false), values(d, both[1].data_type(), e[n], true)];
            Arc::new(MapArray::new(f.clone(), offsets(&e), StructArray::new(both.clone(), kids, None), nulls, false))
        }
        DataType::Boolean => { let p = d.pick(&[0.0, 0.5, 0.99]); Arc::new(BooleanArray::new((0..n).map(|_| d.chance(p)).collect(), nulls)) }
        t if is_blob(t) => blobs(d, t, &gone),
        t => { let raw = plain(d, t, n); make_array(ArrayData::builder(t.clone()).len(n).add_buffer(Buffer::from_vec(raw)).nulls(nulls).align_buffers(true).build().unwrap()) }
    }
}

/// Where each list ends, after a 0. Missing ones are empty.
fn ends(d: &mut Dice, gone: &[bool]) -> Vec<usize> {
    let most = if gone.len() < 5000 { d.pick(&[1, 2, 4, 40]) } else { 2 };
    let mut at = 0;
    std::iter::once(0).chain(gone.iter().map(|gone| { let n = d.between(0, most + 1) as usize; if !gone { at += n; } at })).collect()
}

fn offsets<O: OffsetSizeTrait>(e: &[usize]) -> OffsetBuffer<O> { OffsetBuffer::new(e.iter().map(|x| O::from_usize(*x).unwrap()).collect()) }

fn union(d: &mut Dice, f: &UnionFields, n: usize) -> ArrayRef {
    let codes: Vec<i8> = (0..n).map(|_| d.between(0, f.len() as i64) as i8).collect();
    let mut have = vec![0; f.len()];
    let at: Vec<i32> = codes.iter().map(|c| { have[*c as usize] += 1; have[*c as usize] - 1 }).collect();
    let kids = f.iter().map(|(c, f)| values(d, f.data_type(), have[c as usize] as usize, true)).collect();
    Arc::new(UnionArray::try_new(f.clone(), codes.into(), Some(at.into()), kids).unwrap())
}

/// A handful of values over and over, for 4 in 10 columns.
fn few(d: &mut Dice) -> bool { d.chance(0.4) }

fn blobs(d: &mut Dice, t: &DataType, gone: &[bool]) -> ArrayRef {
    let pool: Vec<String> = (0..if few(d) { 3 } else { 300 }).map(|_| (0..d.between(0, 12)).map(|_| d.pick(&['a', 'b', 'é', '中', '😀', ' '])).collect()).collect();
    let v: Vec<Option<String>> = gone.iter().map(|gone| { let x = d.pick(&pool); (!gone).then_some(x) }).collect();
    // Bytes get one at the end that text can't have.
    let raw = || v.iter().map(|v| v.as_ref().map(|v| [v.as_bytes(), &[255]].concat()));
    match t {
        DataType::Utf8 => Arc::new(StringArray::from_iter(v)),
        DataType::LargeUtf8 => Arc::new(LargeStringArray::from_iter(v)),
        DataType::Binary => Arc::new(BinaryArray::from_iter(raw())),
        _ => Arc::new(LargeBinaryArray::from_iter(raw())),
    }
}

/// The bytes of `n` values that all take as many.
fn plain(d: &mut Dice, t: &DataType, n: usize) -> Vec<u8> {
    let w = width(t).unwrap();
    let cut = |x: i64| -> Vec<u8> { let mut b = if x < 0 { [255; 32] } else { [0; 32] }; b[..8].copy_from_slice(&x.to_le_bytes()); b[..w].to_vec() };
    let few = few(d);
    match t {
        DataType::Date64 => (0..n).flat_map(|_| cut(d.between(-9999, 9999) * 86_400_000)).collect(),
        DataType::Time32(_) | DataType::Time64(_) => (0..n).flat_map(|_| cut(d.between(0, 86400))).collect(),
        t if t.is_decimal() => (0..n).flat_map(|_| cut(d.between(-100_000_000, 100_000_000))).collect(),
        t if t.is_temporal() => (0..n).flat_map(|_| cut(d.between(-1_000_000, 1_000_000))).collect(),
        t if t.is_floating() && !few => measured(d, t, n),
        // Goes up steadily, like a count.
        t if t.is_integer() && !few && d.chance(0.5) => { let mut x = 0; (0..n).flat_map(|_| { x += d.between(-3, 9); cut(x) }).collect() }
        _ if few => { let pool = d.bytes(3 * w); (0..n).flat_map(|i| pool[i % 3 * w..][..w].to_vec()).collect() }
        _ => d.bytes(n * w),
    }
}

/// Numbers that wander up and down, with some NaN and both zeros among them.
fn measured(d: &mut Dice, t: &DataType, n: usize) -> Vec<u8> {
    let (scale, sign, nan) = (d.pick(&[0.0, 1.0, 1e-3]), d.between(0, 3), d.pick(&[0.0, 0.02]));
    let mut x = 0.0;
    (0..n).flat_map(|_| {
        x += d.normal();
        let mut y = match sign { 0 => x * scale, 1 => (x * scale).abs(), _ => -(x * scale).abs() };
        if d.chance(nan) { y = f64::NAN; }
        match d.part() { z if z < 0.02 => y = -0.0, z if z > 0.98 => y = 0.0, _ => {} }
        match t { DataType::Float16 => <Float16Type as ArrowPrimitiveType>::Native::from_f64(y).to_le_bytes().to_vec(), DataType::Float32 => (y as f32).to_le_bytes().to_vec(), _ => y.to_le_bytes().to_vec() }
    }).collect()
}

/// Counts every type in a column's type.
fn count(t: &DataType, out: &mut BTreeMap<String, usize>) {
    let (name, kids): (String, Vec<&DataType>) = match t {
        DataType::List(f) => ("list".into(), vec![f.data_type()]),
        DataType::LargeList(f) => ("large list".into(), vec![f.data_type()]),
        DataType::FixedSizeList(f, n) => (format!("vector of {n}"), vec![f.data_type()]),
        DataType::Map(f, _) => { let DataType::Struct(f) = f.data_type() else { unreachable!() }; (format!("map from {}", f[0].data_type()), vec![f[1].data_type()]) }
        DataType::Union(f, _) => ("union".into(), f.iter().map(|f| f.1.data_type()).collect()),
        DataType::Struct(f) => ("struct".into(), f.iter().map(|f| f.data_type()).collect()),
        t => (t.to_string(), vec![]),
    };
    *out.entry(name).or_default() += 1;
    for k in kids { count(k, out); }
}

/// What Rerun's own library writes for a recording with one number in it: the start of the file, what it says about the recording, and a table.
/// The random ones take over their notes from these.
fn base() -> Outcome<(Vec<u8>, SetStoreInfo, ArrowMsg)> {
    let (rec, kept) = re_sdk::RecordingStreamBuilder::new("shapes").recording_id("shapes").memory()?;
    rec.set_time_sequence("t", 5);
    rec.log("/x", &re_sdk_types::archetypes::Scalars::new([1.0]))?;
    let raw = kept.drain_as_bytes()?;
    let (mut info, mut table) = (None, None);
    for m in Decoder::<Msg>::decode_lazy(Cursor::new(&raw)) {
        match m? { Msg::SetStoreInfo(x) => { info.get_or_insert(x); } Msg::ArrowMsg(x) if unpacked(&x)?.schema_ref().metadata().get("rerun:entity_path").is_some_and(|p| p == "/x") => table = Some(x), _ => {} }
    }
    Ok((raw[..12].to_vec(), info.ok_or("no recording in Rerun's own file")?, table.ok_or("no table in Rerun's own file")?))
}

fn make(path: &str, seed: u64) -> Outcome<()> {
    let (mut out, info, like) = base()?;
    let model = unpacked(&like)?.schema();
    let field = |f: &dyn Fn(&Field) -> bool| model.fields().iter().find(|x| f(x)).cloned().ok_or("Rerun's own table lacks a column");
    let id = field(&|f| f.name() == ROW_ID)?;
    let clock = field(&|f| f.name() == "t")?;
    let mut d = Dice(seed);
    let mut types = BTreeMap::new();
    let mut row = 1u64;
    Msg::SetStoreInfo(info).to_rrd_bytes(&mut out)?;
    for e in 0..d.between(1, 4) {
        let mut fields = vec![id.clone(), clock.clone()];
        for i in 0..d.between(1, 6) {
            let deep = d.between(0, 4) as usize;
            let t = DataType::List(item(kind(&mut d, deep)));
            count(&t, &mut types);
            let notes = [("rerun:kind", "data".to_owned()), ("rerun:component", format!("c{i}"))].map(|(k, v)| (k.to_owned(), v));
            fields.push(Arc::new(Field::new(format!("c{i}"), t, true).with_metadata(notes.into())));
        }
        for _ in 0..d.pick(&[1, 1, 2, 5]) {
            let n = if d.chance(0.95) { d.pick(&[1, 3, 129, 700, 2000]) } else { 12000 };
            let ids = FixedSizeBinaryArray::try_from_iter((row..row + n).map(|r| [0x18F4_0000_0000_0000u64.to_be_bytes(), r.to_be_bytes()].concat()))?;
            let times: Vec<i64> = if d.chance(0.5) { (row..row + n).map(|r| r as i64).collect() } else { (0..n).map(|_| d.between(0, 1_000_000_000_000)).collect() };
            row += n;
            let mut columns: Vec<ArrayRef> = vec![Arc::new(ids), Arc::new(Int64Array::from(times))];
            for f in &fields[2..] { columns.push(values(&mut d, f.data_type(), n as usize, true)); }
            let mut notes = model.metadata().clone();
            notes.insert("rerun:id".into(), format!("chunk_{:032x}", seed as u128 * 1000 + row as u128));
            notes.insert("rerun:entity_path".into(), format!("/e {e}/é"));
            let t = RecordBatch::try_new(Arc::new(Schema::new_with_metadata(fields.clone(), notes)), columns)?;
            let mut raw = vec![];
            let mut w = StreamWriter::try_new(&mut raw, &t.schema())?;
            w.write(&t)?;
            w.finish()?;
            drop(w);
            Msg::ArrowMsg(ArrowMsg { store_id: like.store_id.clone(), chunk_id: None, compression: Compression::None as i32, uncompressed_size: raw.len() as u64, encoding: Encoding::ArrowIpc as i32, payload: raw.into(), is_static: None }).to_rrd_bytes(&mut out)?;
        }
    }
    MessageHeader { kind: MessageKind::End, len: 0 }.to_rrd_bytes(&mut out)?;
    std::fs::write(path, out)?;
    for (t, n) in types { println!("{t}\t{n}"); }
    Ok(())
}

// ---- MCAP ----

/// A plain list of what's in an MCAP. Each thing starts with a letter. Numbers have their lowest byte first, and text and bytes their length before
/// them, in 4 bytes.
///
///     O  how it's packed (text: "zstd", "lz4" or ""), bytes in a chunk (8 bytes)            only for writing, and first
///     C  topic, encoding, the schema's name, encoding and data, how many notes (4 bytes), then the name and text of each
///     M  which channel (2 bytes, counted from 0 as they come), log time, publish time (8 bytes each), data
struct Plan<'a> { b: &'a [u8] }

impl<'a> Plan<'a> {
    fn take(&mut self, n: usize) -> Outcome<&'a [u8]> { let (x, rest) = self.b.split_at_checked(n).ok_or("the plan is cut short")?; self.b = rest; Ok(x) }
    fn number(&mut self, n: usize) -> Outcome<u64> { let mut x = [0; 8]; x[..n].copy_from_slice(self.take(n)?); Ok(u64::from_le_bytes(x)) }
    fn blob(&mut self) -> Outcome<&'a [u8]> { let n = self.number(4)? as usize; self.take(n) }
    fn text(&mut self) -> Outcome<String> { Ok(std::str::from_utf8(self.blob()?)?.to_owned()) }
}

fn mcap_write(plan: &str, to: &str) -> Outcome<()> {
    let raw = std::fs::read(plan)?;
    let mut p = Plan { b: &raw };
    if p.take(1)? != b"O" { return Err("the plan doesn't start with how to pack it".into()); }
    let how = match p.text()?.as_str() { "zstd" => Some(mcap::Compression::Zstd), "lz4" => Some(mcap::Compression::Lz4), _ => None };
    let mut w = mcap::WriteOptions::new().compression(how).chunk_size(Some(p.number(8)?)).create(std::io::BufWriter::new(std::fs::File::create(to)?))?;
    let mut channels = vec![];
    while !p.b.is_empty() {
        if p.take(1)? == b"C" {
            let (topic, encoding, name, schema_encoding, schema) = (p.text()?, p.text()?, p.text()?, p.text()?, p.blob()?);
            let notes = (0..p.number(4)?).map(|_| Ok((p.text()?, p.text()?))).collect::<Outcome<BTreeMap<_, _>>>()?;
            // Number 0 means there is none.
            let schema = if name.is_empty() { 0 } else { w.add_schema(&name, &schema_encoding, schema)? };
            channels.push(w.add_channel(schema, &topic, &encoding, &notes)?);
        } else {
            let (channel, log_time, publish_time, data) = (p.number(2)? as usize, p.number(8)?, p.number(8)?, p.blob()?);
            let channel_id = *channels.get(channel).ok_or("a message for a channel that isn't there")?;
            w.write_to_known_channel(&mcap::records::MessageHeader { channel_id, sequence: 0, log_time, publish_time }, data)?;
        }
    }
    w.finish()?;
    Ok(())
}

/// Goes through the file from the start, so it needs no index. Checksums are checked.
fn mcap_read(from: &str, plan: &str) -> Outcome<()> {
    let raw = std::fs::read(from)?;
    let mut out = vec![];
    fn blob(out: &mut Vec<u8>, b: &[u8]) { out.extend((b.len() as u32).to_le_bytes()); out.extend(b); }
    let mut seen: Vec<u16> = vec![];
    for m in mcap::MessageStream::new(&raw)? {
        let m = m?;
        let k = seen.iter().position(|c| *c == m.channel.id).unwrap_or_else(|| {
            seen.push(m.channel.id);
            out.push(b'C');
            blob(&mut out, m.channel.topic.as_bytes());
            blob(&mut out, m.channel.message_encoding.as_bytes());
            let s = m.channel.schema.as_ref();
            blob(&mut out, s.map_or("", |s| &s.name).as_bytes());
            blob(&mut out, s.map_or("", |s| &s.encoding).as_bytes());
            blob(&mut out, s.map_or(&[], |s| &s.data));
            out.extend((m.channel.metadata.len() as u32).to_le_bytes());
            for (k, v) in &m.channel.metadata { blob(&mut out, k.as_bytes()); blob(&mut out, v.as_bytes()); }
            seen.len() - 1
        });
        out.push(b'M');
        out.extend((k as u16).to_le_bytes());
        out.extend(m.log_time.to_le_bytes());
        out.extend(m.publish_time.to_le_bytes());
        blob(&mut out, &m.data);
    }
    std::fs::write(plan, out)?;
    Ok(())
}
