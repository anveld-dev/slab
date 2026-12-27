//! The same recordings as Parquet: a folder with a file per table, written and read by the official library.
//!
//! Every column gets whichever encoding makes it smallest, and is only compressed if that saves 5%. Rows are in the
//! order of the clock the questions use, and only clocks keep statistics, so any moment is a look at the page index away.
use crate::others::*;
use arrow::{array::*, compute::concat, datatypes::*};
use bytes::Bytes;
use parquet::{arrow::{ArrowWriter, ProjectionMask, arrow_reader::*}, basic::*, file::{metadata::*, page_index::column_index::ColumnIndexMetaData, properties::*}, schema::types::ColumnPath};
use std::sync::Arc;

fn escape(p: &str) -> String { p.bytes().map(|b| if b.is_ascii_alphanumeric() || b"-_.".contains(&b) { (b as char).to_string() } else { format!("%{b:02X}") }).collect() }
fn unescape(p: &str) -> String {
    let (b, mut out, mut i) = (p.as_bytes(), vec![], 0);
    while i < b.len() { if b[i] == b'%' { out.push(u8::from_str_radix(&p[i + 1..i + 3], 16).unwrap()); i += 3; } else { out.push(b[i]); i += 1; } }
    String::from_utf8(out).unwrap()
}

/// Names of columns: `@clock`, then `field`, or `field#0`, `field#1` and so on if it's split up.
fn batch(t: &Table, clock: &str) -> RecordBatch {
    let mut c: Vec<(String, ArrayRef)> = vec![];
    let main = t.clocks.iter().position(|c| c.0 == clock).unwrap_or(0);
    let mut order: Vec<usize> = (0..t.clocks.len()).collect();
    if !order.is_empty() { order.swap(0, main); }
    for k in order { c.push((format!("@{}", t.clocks[k].0), Arc::new(Int64Array::from(t.clocks[k].1.clone())))); }
    for (n, a) in &t.fields { for (k, x) in a.iter().enumerate() { c.push((if a.len() == 1 { n.clone() } else { format!("{n}#{k}") }, x.clone())); } }
    let f: Vec<Field> = c.iter().map(|(n, a)| Field::new(n, a.data_type().clone(), a.null_count() > 0)).collect();
    RecordBatch::try_new(Arc::new(Schema::new(f)), c.into_iter().map(|c| c.1).collect()).unwrap()
}

fn encodings(t: &DataType) -> Vec<Option<Encoding>> {
    // `None` is a dictionary.
    let mut v = vec![Some(Encoding::PLAIN), None];
    match t {
        DataType::Boolean => return vec![Some(Encoding::PLAIN), Some(Encoding::RLE)],
        DataType::Float32 | DataType::Float64 => v.push(Some(Encoding::BYTE_STREAM_SPLIT)),
        t if t.is_integer() => v.extend([Some(Encoding::BYTE_STREAM_SPLIT), Some(Encoding::DELTA_BINARY_PACKED)]),
        DataType::Utf8 | DataType::LargeBinary => v.extend([Some(Encoding::DELTA_LENGTH_BYTE_ARRAY), Some(Encoding::DELTA_BYTE_ARRAY)]),
        _ => {}
    }
    v
}

fn put(b: &RecordBatch, p: WriterProperties, out: impl std::io::Write + Send) -> ParquetMetaData {
    let mut w = ArrowWriter::try_new_with_options(out, b.schema(), parquet::arrow::arrow_writer::ArrowWriterOptions::new().with_properties(p).with_skip_arrow_metadata(true)).unwrap();
    w.write(b).unwrap();
    w.close().unwrap()
}

/// `how`: z for Zstd or l for LZ4, then s for small pages (64 KB or 4,096 rows, not the usual 1 MB or 20,000), and an h
/// to squeeze as hard as Zstd can.
pub fn write(t: &[Table], clock: &str, out: &str, how: &str) {
    std::fs::create_dir_all(out).unwrap();
    let level = |n| Compression::ZSTD(ZstdLevel::try_new(n).unwrap());
    let (test, zip) = if how.starts_with('l') { (Compression::LZ4_RAW, Compression::LZ4_RAW) } else { (level(3), level(if how.ends_with('h') { 19 } else { 3 })) };
    for (k, t) in t.iter().enumerate() {
        let b = batch(t, clock);
        let mut p = WriterProperties::builder().set_statistics_enabled(EnabledStatistics::None).set_created_by("a".into()).set_dictionary_enabled(false).set_compression(Compression::UNCOMPRESSED).set_max_row_group_row_count(None);
        let row = b.get_array_memory_size() / t.rows.max(1);
        if how.contains('s') { p = p.set_data_page_size_limit(65536).set_data_page_row_count_limit(4096).set_write_batch_size((65536 / row.max(1)).clamp(1, 1024)); } else if row > 4096 { p = p.set_write_batch_size((1048576 / row).clamp(1, 1024)); }
        for (c, f) in b.columns().iter().zip(b.schema().fields()) {
            let one = RecordBatch::try_new(Arc::new(Schema::new(vec![f.clone()])), vec![c.clone()]).unwrap();
            let name = ColumnPath::new(vec![f.name().clone()]);
            if f.name().starts_with('@') { p = p.set_column_statistics_enabled(name.clone(), EnabledStatistics::Page); }
            let flat = !f.data_type().is_nested();
            let base = |z| WriterProperties::builder().set_statistics_enabled(EnabledStatistics::None).set_compression(z).set_write_batch_size((1048576 / row.max(1)).clamp(1, 1024));
            let size = |m: ParquetMetaData| m.row_group(0).columns().iter().map(|c| c.compressed_size()).sum::<i64>();
            // The best of every way to write it. Pictures and points are only tried as they are.
            let big = c.get_array_memory_size() / t.rows.max(1) > 1024;
            let tries: Vec<Option<Encoding>> = if t.rows < 3 || big { vec![Some(Encoding::PLAIN)] } else if flat { encodings(f.data_type()) } else { vec![Some(Encoding::PLAIN), None] };
            let mut best: Option<(f64, Option<Encoding>, bool)> = None;
            for e in tries { for squeeze in [false, true] {
                let mut q = base(if squeeze { test } else { Compression::UNCOMPRESSED });
                q = match e { None => q.set_dictionary_enabled(true), Some(e) if flat => q.set_dictionary_enabled(false).set_encoding(e), _ => q.set_dictionary_enabled(false) };
                let n = size(put(&one, q.build(), std::io::sink())) as f64 * if squeeze { 1.05 } else { 1.0 } * if e == Some(Encoding::PLAIN) { 1.0 } else { 1.01 };
                if best.is_none_or(|b| n < b.0) { best = Some((n, e, squeeze)); }
            } }
            let (_, e, squeeze) = best.unwrap();
            let paths: Vec<ColumnPath> = if flat { vec![name] } else { put(&one, base(Compression::UNCOMPRESSED).build(), std::io::sink()).row_group(0).columns().iter().map(|c| c.column_path().clone()).collect() };
            for n in paths {
                if squeeze { p = p.set_column_compression(n.clone(), zip); }
                match e { None => p = p.set_column_dictionary_enabled(n, true), Some(e) if flat => p = p.set_column_encoding(n, e), _ => {} }
            }
        }
        put(&b, p.build(), std::fs::File::create(format!("{out}/{k:03}{}{}{}.parquet", if t.still { 's' } else { 't' }, if t.layout { 'l' } else { 'r' }, escape(&t.path))).unwrap());
    }
}

struct One { name: String, path: String, layout: bool, still: bool, ready: Option<(Bytes, ArrowReaderMetadata)> }
pub struct Folder { dir: String, files: Vec<One> }

fn bytes(f: &str) -> Bytes {
    let file = std::fs::File::open(f).unwrap();
    // Reading a small file is quicker than mapping it.
    if file.metadata().unwrap().len() < 131072 { std::fs::read(f).unwrap().into() } else { Bytes::from_owner(unsafe { memmap2::Mmap::map(&file).unwrap() }) }
}
fn head(b: &Bytes, pages: bool) -> ArrowReaderMetadata { ArrowReaderMetadata::load(b, ArrowReaderOptions::new().with_skip_arrow_metadata(true).with_page_index_policy(if pages { PageIndexPolicy::Optional } else { PageIndexPolicy::Skip })).unwrap() }
fn owner(column: &str) -> &str { match column.rsplit_once('#') { Some((a, k)) if k.bytes().all(|b| b.is_ascii_digit()) => a, _ => column } }
fn columns(m: &ArrowReaderMetadata, field: &str) -> Vec<usize> { m.schema().fields().iter().enumerate().filter(|f| owner(f.1.name()) == field).map(|f| f.0).collect() }

/// Some columns, or some rows of them, as one array each.
fn read(b: &Bytes, m: &ArrowReaderMetadata, cols: &[usize], pick: Option<RowSelection>) -> Vec<ArrayRef> {
    if cols.is_empty() { return vec![]; }
    let rows = pick.as_ref().map_or(m.metadata().file_metadata().num_rows() as usize, |p| p.row_count());
    let mut r = ParquetRecordBatchReaderBuilder::new_with_metadata(b.clone(), m.clone()).with_projection(ProjectionMask::roots(m.parquet_schema(), cols.iter().copied())).with_batch_size(rows.max(1));
    if let Some(p) = pick { r = r.with_row_selection(p); }
    let mut got: Vec<RecordBatch> = r.build().unwrap().map(|b| b.unwrap()).collect();
    if got.len() == 1 { return got.remove(0).columns().to_vec(); }
    if got.is_empty() { return cols.iter().map(|c| new_empty_array(m.schema().field(*c).data_type())).collect(); }
    (0..got[0].num_columns()).map(|k| concat(&got.iter().map(|b| b.column(k).as_ref()).collect::<Vec<_>>()).unwrap()).collect()
}
fn some(from: usize, n: usize, all: usize) -> Option<RowSelection> { Some(RowSelection::from_consecutive_ranges(std::iter::once(from..from + n), all)) }
fn ints(a: &ArrayRef) -> &[i64] { a.as_primitive::<Int64Type>().values() }

/// The rows with a time from `from` to `to`, for a clock that never goes back. Reads at most two pages.
fn span(b: &Bytes, m: &ArrowReaderMetadata, clock: usize, from: Option<i64>, to: i64) -> (usize, usize) {
    let all = m.metadata().file_metadata().num_rows() as usize;
    let (Some(ColumnIndexMetaData::INT64(ix)), pages) = (m.metadata().column_index().map(|x| &x[0][clock]), m.metadata().offset_index().unwrap()[0][clock].page_locations()) else { panic!("no page index") };
    // How many rows are before the first that `after` says is too late.
    let count = |after: &dyn Fn(i64) -> bool| -> usize {
        let k = ix.min_values().partition_point(|x| !after(*x));
        if k == 0 { return 0; }
        let (a, z) = (pages[k - 1].first_row_index as usize, pages.get(k).map_or(all, |p| p.first_row_index as usize));
        if !after(ix.max_values()[k - 1]) { return z; }
        a + ints(&read(b, m, &[clock], some(a, z - a, all))[0]).partition_point(|x| !after(*x))
    };
    (from.map_or(0, |f| count(&|x| x >= f)), count(&|x| x > to))
}

impl Folder {
    pub fn open(dir: &str) -> Folder {
        let mut files: Vec<One> = std::fs::read_dir(dir).unwrap().map(|f| f.unwrap().file_name().into_string().unwrap()).filter(|n| n.ends_with(".parquet")).map(|n| One { path: unescape(&n[5..n.len() - 8]), still: n.as_bytes()[3] == b's', layout: n.as_bytes()[4] == b'l', name: n, ready: None }).collect();
        files.sort_by(|a, b| a.name.cmp(&b.name));
        Folder { dir: dir.into(), files }
    }
    fn get(&self, f: &One, pages: bool) -> (Bytes, ArrowReaderMetadata) { f.ready.clone().unwrap_or_else(|| { let b = bytes(&format!("{}/{}", self.dir, f.name)); let m = head(&b, pages); (b, m) }) }
    fn find(&self, path: &str, field: &str, pages: bool) -> Option<(&One, Bytes, ArrowReaderMetadata, Vec<usize>)> {
        self.files.iter().filter(|f| !f.layout && f.path == path).find_map(|f| { let (b, m) = self.get(f, pages); let c = columns(&m, field); (!c.is_empty()).then_some((f, b, m, c)) })
    }
}
fn clock_of(m: &ArrowReaderMetadata, clock: &str) -> Option<usize> { m.schema().fields().iter().position(|f| f.name().strip_prefix('@') == Some(clock)) }

impl Side for Folder {
    fn prepare(&mut self) { for k in 0..self.files.len() { self.files[k].ready = Some(self.get(&self.files[k], true)); } }

    fn field(&self, path: &str, field: &str) -> Vec<ArrayRef> { let Some((_, b, m, c)) = self.find(path, field, false) else { return vec![] }; read(&b, &m, &c, None) }

    fn everything(&self) -> usize {
        let mut n = 0;
        for f in &self.files { let (b, m) = self.get(f, false); let c: Vec<usize> = (0..m.schema().fields().len()).collect(); let a = std::hint::black_box(read(&b, &m, &c, None)); n += a.first().map_or(0, |x| x.len()); }
        n
    }

    fn moment(&self, path: &str, field: &str, clock: &str, at: i64) -> Option<(i64, Vec<ArrayRef>)> {
        let (f, b, m, c) = self.find(path, field, true)?;
        let all = m.metadata().file_metadata().num_rows() as usize;
        if f.still { return Some((0, read(&b, &m, &c, some(all - 1, 1, all)))); }
        let k = clock_of(&m, clock)?;
        let n = span(&b, &m, k, None, at).1;
        if n == 0 { return None; }
        let mut cols = c.clone(); cols.push(k); cols.sort();
        let mut a = read(&b, &m, &cols, some(n - 1, 1, all));
        let t = a.remove(cols.iter().position(|x| *x == k).unwrap());
        Some((ints(&t)[0], a))
    }

    fn clip(&self, path: &str, clock: &str, at: i64) -> Vec<ArrayRef> {
        let Some((_, t0)) = self.moment(path, crate::MARK, clock, at).map(|x| ((), x.0)) else { return vec![] };
        let Some((_, b, m, c)) = self.find(path, crate::FRAME, true) else { return vec![] };
        let (x, y) = span(&b, &m, clock_of(&m, clock).unwrap(), Some(t0), at);
        read(&b, &m, &c, some(x, y - x, m.metadata().file_metadata().num_rows() as usize))
    }

    fn table(&self, q: &Ask) -> Answer {
        let f: Vec<(&One, Bytes, ArrowReaderMetadata, Option<usize>)> = self.files.iter().filter(|f| !f.layout && q.paths.contains(&f.path)).filter_map(|f| { let (b, m) = self.get(f, q.at.is_some()); let k = clock_of(&m, &q.clock); (f.still || k.is_some()).then_some((f, b, m, k)) }).collect();
        let clocks: Vec<Option<ArrayRef>> = f.iter().map(|(f, b, m, k)| (!f.still).then(|| read(b, m, &[k.unwrap()], None).remove(0))).collect();
        let (times, mut maps) = line_up(&f.iter().zip(&clocks).map(|((_, _, m, _), c)| (c.as_ref().map(ints), m.metadata().file_metadata().num_rows() as usize)).collect::<Vec<_>>(), q);
        let pieces = f.iter().zip(&mut maps).map(|((f, b, m, _), rows)| {
            let all = m.metadata().file_metadata().num_rows() as usize;
            let cols: Vec<usize> = (0..m.schema().fields().len()).filter(|c| !m.schema().field(*c).name().starts_with('@')).collect();
            // Only worth it for a file with page indexes.
            let pick = if q.at.is_some() && all > 64 { needed(rows, all).map(|r| {
                let mut v: Vec<std::ops::Range<usize>> = vec![];
                for r in r { let r = r as usize; match v.last_mut() { Some(l) if l.end == r => l.end += 1, _ => v.push(r..r + 1) } }
                RowSelection::from_consecutive_ranges(v.into_iter(), all)
            }) } else { None };
            Piece { path: f.path.clone(), rows: std::mem::take(rows), fields: fields(m, &cols, read(b, m, &cols, pick)) }
        }).collect();
        Answer { times, pieces }
    }

    fn all(&self) -> Vec<Table> {
        self.files.iter().map(|f| {
            let (b, m) = self.get(f, false);
            let c: Vec<usize> = (0..m.schema().fields().len()).collect();
            let a = read(&b, &m, &c, None);
            let (k, v): (Vec<usize>, Vec<usize>) = c.iter().partition(|c| m.schema().field(**c).name().starts_with('@'));
            Table { path: f.path.clone(), layout: f.layout, still: f.still, clocks: k.iter().map(|k| (m.schema().field(*k).name()[1..].to_owned(), ints(&a[*k]).to_vec())).collect(), fields: fields(&m, &v, v.iter().map(|k| a[*k].clone()).collect()), rows: m.metadata().file_metadata().num_rows() as usize }
        }).collect()
    }
}

fn fields(m: &ArrowReaderMetadata, cols: &[usize], a: Vec<ArrayRef>) -> Vec<(String, Vec<ArrayRef>)> {
    let mut out: Vec<(String, Vec<ArrayRef>)> = vec![];
    for (c, a) in cols.iter().zip(a) { let n = owner(m.schema().field(*c).name()); match out.last_mut() { Some(o) if o.0 == n => o.1.push(a), _ => out.push((n.to_owned(), vec![a])) } }
    out
}
