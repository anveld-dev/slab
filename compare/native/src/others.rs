//! The same recordings as Parquet and MCAP, each set up as well as we know how.
//!
//!     others make FILE.rrd CLOCK OUT...              converts a recording. A name ending in .mcap makes an MCAP file, any
//!                                                    other a folder with one Parquet file per table. The name picks how:
//!                                                    z, l, n, z64, l64 (.mcap) or z, zs, ls, see the two writers
//!     others check FILE.rrd CLOCK SIDE QUESTIONS...  every value, moment, clip and table, against a slow plain search
//!     others cells FILE.rrd QUESTIONS...             rows and filled cells in each table, by Rerun's own engine
//!     others time SIDE PATH FIELD                    opening, one field, everything
//!     others ask SIDE QUESTIONS                      one field at a moment
//!     others clips SIDE QUESTIONS [CLOCK]            video for a moment
//!     others table SIDE QUESTIONS...                 many fields lined up by time
//!     others record LOG.bin OUT HOW ROWS REPEATS     logging, so many rows at a time
//!     others damage SIDE WORK TRIES SEED             flips a byte and reads everything back
//!     others cut SIDE WORK TRIES SEED                cuts the file short and reads what's left
//!     others types FILE.rrd CLOCK                    what's in a recording
//!
//! SIDE is a file or folder that `make` wrote. CLOCK is the one the questions use most: MCAP sorts and searches by it.
//! Neither library can line up fields by time, so `line_up` does it for both. It returns row numbers and copies nothing.
use crate::*;
use arrow::array::*;
use arrow::datatypes::DataType;
use std::collections::BTreeMap;

/// Rows of one path that have the same fields and clocks. `parts` holds a field in the simplest form that keeps every
/// value: a list that always has one number in it becomes a number, and a position becomes three columns.
pub struct Table { pub path: String, pub layout: bool, pub still: bool, pub clocks: Vec<(String, Vec<i64>)>, pub fields: Vec<(String, Vec<ArrayRef>)>, pub rows: usize }

fn bytes_of(a: &ArrayRef) -> Option<(&[u8], usize)> {
    let w = a.data_type().primitive_width()?;
    let d = a.to_data();
    let b: &[u8] = d.buffers()[0].as_slice();
    // The array keeps the buffer alive, not `d`.
    let b: &[u8] = unsafe { std::slice::from_raw_parts(b.as_ptr(), b.len()) };
    Some((&b[d.offset() * w..(d.offset() + d.len()) * w], w))
}

/// Splits rows of a fixed number of values into that many columns.
fn columns(values: &ArrayRef, each: usize, first: &[Option<u32>]) -> Vec<ArrayRef> {
    (0..each).map(|k| { let at: UInt32Array = first.iter().map(|f| f.map(|f| f + k as u32)).collect(); arrow::compute::take(values, &at, None).unwrap() }).collect()
}

pub fn simplest(l: &ListArray) -> Vec<ArrayRef> {
    let (v, o) = (l.values(), l.value_offsets());
    let len = |i: usize| (o[i + 1] - o[i]) as usize;
    let real: Vec<usize> = (0..l.len()).filter(|i| l.is_valid(*i)).collect();
    if real.is_empty() || v.null_count() > 0 { return vec![Arc::new(l.clone())]; }
    let same = real.iter().all(|i| len(*i) == len(real[0]));
    let first: Vec<Option<u32>> = (0..l.len()).map(|i| l.is_valid(i).then(|| o[i] as u32)).collect();
    if same && len(real[0]) == 1 {
        let one = arrow::compute::take(v, &first.iter().copied().collect::<UInt32Array>(), None).unwrap();
        if let Some(x) = one.as_any().downcast_ref::<ListArray>() { if x.value_type() == DataType::UInt8 && x.values().null_count() == 0 { return vec![blobs(x, 1)]; } }
        if let Some(x) = one.as_any().downcast_ref::<FixedSizeListArray>() {
            let n = x.value_length() as usize;
            if n <= 16 && x.values().data_type().is_primitive() && x.values().null_count() == 0 { return columns(x.values(), n, &(0..x.len()).map(|i| x.is_valid(i).then(|| ((x.offset() + i) * n) as u32)).collect::<Vec<_>>()); }
        }
        return vec![one];
    }
    let each = match v.data_type() { DataType::FixedSizeList(f, n) if f.data_type().is_primitive() => *n as usize, t if t.is_primitive() => 1, _ => 0 };
    if each > 0 {
        let inner: ArrayRef = if let Some(x) = v.as_any().downcast_ref::<FixedSizeListArray>() { if x.values().null_count() > 0 { return vec![Arc::new(l.clone())]; } x.values().slice(x.offset() * each, x.len() * each) } else { v.clone() };
        let n = len(real[0]) * each;
        if same && n <= 64 && n > 0 { return columns(&inner, n, &first.iter().map(|f| f.map(|f| f * each as u32)).collect::<Vec<_>>()); }
        // Points and pictures: their bytes in one go, as ROS messages do.
        if real.iter().map(|i| len(*i) * each).sum::<usize>() >= 16 * real.len() { let w = bytes_of(&inner).unwrap().1; return vec![blob(l.len(), &|i| l.is_valid(i).then(|| (o[i] as usize * each * w, o[i + 1] as usize * each * w)), bytes_of(&inner).unwrap().0)]; }
    }
    vec![Arc::new(l.clone())]
}

fn blob(n: usize, at: &dyn Fn(usize) -> Option<(usize, usize)>, b: &[u8]) -> ArrayRef { Arc::new((0..n).map(|i| at(i).map(|(x, y)| &b[x..y])).collect::<LargeBinaryArray>()) }
fn blobs(l: &ListArray, w: usize) -> ArrayRef { let o = l.value_offsets(); blob(l.len(), &|i| l.is_valid(i).then(|| (o[i] as usize * w, o[i + 1] as usize * w)), bytes_of(l.values()).unwrap().0) }

/// Everything in an `.rrd`, one table for every path and set of fields, in the order of `clock`.
pub fn tables(path: &str, clock: &str) -> Vec<Table> {
    let mut groups: BTreeMap<(bool, String, bool, Vec<String>, Vec<String>), Vec<Arc<Chunk>>> = BTreeMap::new();
    for (id, s) in open(path) {
        for c in block_on(s.load_chunks(s.manifest().col_chunk_ids())).unwrap() {
            let mut clocks: Vec<String> = c.timelines().keys().map(|t| t.as_str().to_owned()).collect(); clocks.sort();
            let mut fields: Vec<String> = c.components().values().map(|x| x.descriptor.component.as_str().to_owned()).collect(); fields.sort();
            groups.entry((!id.is_recording(), c.entity_path().to_string(), c.is_static(), clocks, fields)).or_default().push(c);
        }
    }
    // A few chunks hold no fields and no times at all: nothing to keep.
    groups.into_iter().filter(|(k, _)| k.3.len() + k.4.len() > 0).map(|((layout, path, still, clocks, fields), chunks)| {
        let times: Vec<Vec<i64>> = clocks.iter().map(|t| chunks.iter().flat_map(|c| c.timelines()[&TimelineName::try_new(t.as_str()).unwrap()].times_raw().to_vec()).collect()).collect();
        let rows: usize = chunks.iter().map(|c| c.num_rows()).sum();
        let ids: Vec<_> = chunks.iter().flat_map(|c| c.row_ids().collect::<Vec<_>>()).collect();
        let main = clocks.iter().position(|t| t == clock).unwrap_or(0);
        let mut order: Vec<u32> = (0..rows as u32).collect();
        order.sort_by_key(|i| (times.get(main).map_or(0, |t| t[*i as usize]), ids[*i as usize]));
        let at = UInt32Array::from(order.clone());
        let cols = fields.iter().map(|f| {
            let all: Vec<ArrayRef> = chunks.iter().map(|c| Arc::new(c.components().values().find(|x| x.descriptor.component.as_str() == f).unwrap().list_array.clone()) as ArrayRef).collect();
            let one = arrow::compute::take(&arrow::compute::concat(&all.iter().map(|x| x.as_ref()).collect::<Vec<_>>()).unwrap(), &at, None).unwrap();
            (f.clone(), simplest(one.as_any().downcast_ref::<ListArray>().unwrap()))
        }).collect();
        Table { path, layout, still, clocks: clocks.into_iter().zip(times).map(|(n, t)| (n, order.iter().map(|i| t[*i as usize]).collect())).collect(), fields: cols, rows }
    }).collect()
}

/// Many fields lined up by time. `at` is `None` for a row at every moment that anything was logged.
pub struct Ask { pub paths: Vec<String>, pub clock: String, pub fill: bool, pub at: Option<Vec<i64>> }
/// One table's part of an answer: which of its rows is in each row of the answer (`NONE` for a gap), and its fields.
pub struct Piece { pub path: String, pub rows: Vec<u32>, pub fields: Vec<(String, Vec<ArrayRef>)> }
pub struct Answer { pub times: Vec<i64>, pub pieces: Vec<Piece> }
pub const NONE: u32 = u32::MAX;

/// The rows of an answer, and for each table which of its rows goes where. A table without times never changes.
pub fn line_up(tables: &[(Option<&[i64]>, usize)], q: &Ask) -> (Vec<i64>, Vec<Vec<u32>>) {
    let times: Vec<i64> = match &q.at {
        Some(t) => { let mut t = t.clone(); t.sort_unstable(); t.dedup(); t }
        None => { let mut t: Vec<i64> = tables.iter().filter_map(|x| x.0).flatten().copied().collect(); t.sort(); t.dedup(); t }     // the stable sort is quick on runs that are already sorted
    };
    let maps = tables.iter().map(|(t, n)| {
        let Some(t) = t else { return vec![if *n == 0 { NONE } else { *n as u32 - 1 }; times.len()] };
        let mut next = 0;
        times.iter().map(|at| { while next < t.len() && t[next] <= *at { next += 1; } if next > 0 && (q.fill || t[next - 1] == *at) { next as u32 - 1 } else { NONE } }).collect()
    }).collect();
    (times, maps)
}

/// The rows that an answer uses, if that's few enough to be worth picking them out, and `map` changed to match.
pub fn needed(map: &mut [u32], rows: usize) -> Option<Vec<u32>> {
    let mut used: Vec<u32> = map.iter().copied().filter(|r| *r != NONE).collect();
    used.dedup();
    if used.len() * 2 > rows { return None; }
    let (mut k, mut last) = (0u32, NONE);
    for r in map { if *r == NONE { continue; } if last != NONE && *r != last { k += 1; } last = *r; *r = k; }
    Some(used)
}

/// What both of them have to be able to do. `prepare` is what a viewer does once, when it opens a recording.
pub trait Side {
    fn prepare(&mut self);
    fn field(&self, path: &str, field: &str) -> Vec<ArrayRef>;
    fn everything(&self) -> usize;
    fn moment(&self, path: &str, field: &str, clock: &str, at: i64) -> Option<(i64, Vec<ArrayRef>)>;
    fn clip(&self, path: &str, clock: &str, at: i64) -> Vec<ArrayRef>;
    fn table(&self, q: &Ask) -> Answer;
    fn all(&self) -> Vec<Table>;
}

pub fn side(path: &str) -> Box<dyn Side> { if path.ends_with(".mcap") { Box::new(others_mcap::File::open(path)) } else { Box::new(others_parquet::Folder::open(path)) } }

fn ask_of(f: &str) -> Ask {
    let (paths, _) = question(f);
    let text = std::fs::read_to_string(f).unwrap();
    let l: Vec<&str> = text.lines().collect();
    let (head, when): (Vec<&str>, Vec<&str>) = (l[0].split('\t').collect(), l[1].split('\t').collect());
    assert!(when[0] == "at" || (when[0].parse::<i64>().unwrap() < -(1 << 62) && when[1].parse::<i64>().unwrap() > 1 << 62), "ranges aren't done");
    Ask { paths: paths.iter().map(|p| p.to_string()).collect(), clock: head[2].into(), fill: head[3] == "fill", at: (when[0] == "at").then(|| when[1..].iter().map(|t| t.parse().unwrap()).collect()) }
}

/// The slow and simple way to answer, to check the others against. `t` is sorted by its first question's clock.
struct Plain(Vec<Table>);
impl Plain {
    fn find(&self, path: &str, field: &str) -> Option<(&Table, &Vec<ArrayRef>)> { self.0.iter().filter(|t| !t.layout && t.path == path).find_map(|t| t.fields.iter().find(|f| f.0 == field).map(|f| (t, &f.1))) }
    fn latest(t: &Table, clock: &str, at: i64) -> Option<(i64, usize)> {
        if t.still { return Some((0, t.rows - 1)); }
        let c = &t.clocks.iter().find(|c| c.0 == clock)?.1;
        (0..t.rows).filter(|i| c[*i] <= at).max_by_key(|i| (c[*i], *i)).map(|i| (c[i], i))
    }
    fn moment(&self, path: &str, field: &str, clock: &str, at: i64) -> Option<(i64, Vec<ArrayRef>)> {
        let (t, a) = self.find(path, field)?;
        let (time, i) = Self::latest(t, clock, at)?;
        Some((time, a.iter().map(|x| x.slice(i, 1)).collect()))
    }
    fn clip(&self, path: &str, clock: &str, at: i64) -> Vec<ArrayRef> {
        let (Some((m, _)), Some((f, a))) = (self.find(path, MARK), self.find(path, FRAME)) else { return vec![] };
        let Some((from, _)) = Self::latest(m, clock, at) else { return vec![] };
        let c = &f.clocks.iter().find(|c| c.0 == clock).unwrap().1;
        let mut rows: Vec<u32> = (0..f.rows as u32).filter(|i| (from..=at).contains(&c[*i as usize])).collect();
        rows.sort_by_key(|i| c[*i as usize]);
        a.iter().map(|x| arrow::compute::take(x, &UInt32Array::from(rows.clone()), None).unwrap()).collect()
    }
    fn table(&self, q: &Ask) -> Answer {
        let t: Vec<&Table> = self.0.iter().filter(|t| !t.layout && q.paths.contains(&t.path) && (t.still || t.clocks.iter().any(|c| c.0 == q.clock))).collect();
        let times: BTreeSet<i64> = match &q.at { Some(v) => v.iter().copied().collect(), None => t.iter().filter(|t| !t.still).flat_map(|t| t.clocks.iter().find(|c| c.0 == q.clock).unwrap().1.iter().copied()).collect() };
        let times: Vec<i64> = times.into_iter().collect();
        let pieces = t.iter().map(|t| Piece { path: t.path.clone(), rows: times.iter().map(|at| Self::latest_fast(t, &q.clock, *at).filter(|x| t.still || q.fill || x.0 == *at).map_or(NONE, |x| x.1 as u32)).collect(), fields: t.fields.clone() }).collect();
        Answer { times, pieces }
    }
    fn latest_fast(t: &Table, clock: &str, at: i64) -> Option<(i64, usize)> {
        if t.still { return Some((0, t.rows - 1)); }
        let c = &t.clocks.iter().find(|c| c.0 == clock)?.1;
        let k = c.partition_point(|x| *x <= at);
        (k > 0).then(|| (c[k - 1], k - 1))
    }
}

/// The same values, whichever way each side likes to hold them.
fn same(a: &ArrayRef, b: &ArrayRef) -> bool {
    if a.len() != b.len() || a.null_count() != b.null_count() { return false; }
    let b = if a.data_type() == b.data_type() { b.clone() } else { arrow::compute::cast(b, a.data_type()).unwrap() };
    a.to_data() == b.to_data() || format!("{a:?}") == format!("{b:?}") && a.len() <= 10      // NaN isn't equal to itself
        || bytes_of(a).is_some_and(|x| Some(x) == bytes_of(&b))
}
pub fn all_same(a: &[ArrayRef], b: &[ArrayRef]) -> bool { a.len() == b.len() && a.iter().zip(b).all(|(a, b)| same(a, b)) }

fn check(rrd: &str, clock: &str, path: &str, asks: &[String]) {
    let t = tables(rrd, clock);
    let mut s = side(path);
    let mut got = s.all();
    assert_eq!(t.len(), got.len());
    let (mut values, mut bad) = (0, 0);
    for (a, b) in t.iter().zip(&mut got) {
        assert_eq!((&a.path, a.layout, a.still, a.rows, a.fields.len()), (&b.path, b.layout, b.still, b.rows, b.fields.len()));
        b.clocks.sort_by(|x, y| x.0.cmp(&y.0)); b.fields.sort_by(|x, y| x.0.cmp(&y.0));
        if a.clocks != b.clocks { bad += 1; println!("clocks of {}", a.path); }
        for (x, y) in a.fields.iter().zip(&b.fields) { values += x.1.len() * a.rows; if x.0 != y.0 || !all_same(&x.1, &y.1) { bad += 1; println!("{} {} {}", a.path, x.0, x.1[0].data_type()); } }
    }
    s.prepare();
    let plain = Plain(t);
    let (mut fields, mut moments, mut clips, mut cells, mut ts) = (0, 0, 0, 0u64, 0);
    for t in plain.0.iter().filter(|t| !t.layout) { for f in &t.fields { fields += 1; if !all_same(&f.1, &s.field(&t.path, &f.0)) { bad += 1; println!("field {} {}", t.path, f.0); } } }
    for f in asks {
        let text = std::fs::read_to_string(f).unwrap();
        let first: Vec<&str> = text.lines().next().unwrap().split('\t').collect();
        if text.lines().nth(1).is_some_and(|l| l.starts_with("at\t") || l.starts_with('-')) {
            let q = ask_of(f);
            let (a, b) = (plain.table(&q), s.table(&q));
            assert_eq!(a.times, b.times); assert_eq!(a.pieces.len(), b.pieces.len());
            let mut full = 0u64;
            for (x, y) in a.pieces.iter().zip(&b.pieces) {
                full += x.rows.iter().filter(|r| **r != NONE).count() as u64 * x.fields.len() as u64;
                // Which row of theirs stands for which of ours. The same pair again needs no second look.
                let pairs: BTreeSet<(u32, u32)> = x.rows.iter().copied().zip(y.rows.iter().copied()).collect();
                if x.path != y.path || pairs.iter().any(|p| (p.0 == NONE) != (p.1 == NONE)) { bad += 1; println!("table {f} {}: gaps", x.path); continue; }
                let (i, j): (Vec<u32>, Vec<u32>) = pairs.into_iter().filter(|p| p.0 != NONE).unzip();
                let (i, j) = (UInt32Array::from(i), UInt32Array::from(j));
                for (n, v) in &x.fields {
                    let w = &y.fields.iter().find(|z| z.0 == *n).unwrap().1;
                    let of = |v: &[ArrayRef], i: &UInt32Array| -> Vec<ArrayRef> { v.iter().map(|v| arrow::compute::take(v, i, None).unwrap()).collect() };
                    if !all_same(&of(v, &i), &of(w, &j)) { bad += 1; println!("table {f} {} {n}", x.path); }
                }
            }
            println!("table\t{}\t{full}", a.times.len());
            ts += 1; cells += full;
        } else if first.len() == 6 {
            for l in text.lines() { let q: Vec<&str> = l.split('\t').collect(); let at = q[5].parse().unwrap(); let (a, b) = (plain.moment(q[2], q[3], q[4], at), s.moment(q[2], q[3], q[4], at)); moments += a.is_some() as usize; if !(a.is_none() && b.is_none()) && !a.zip(b).is_some_and(|(a, b)| a.0 == b.0 && all_same(&a.1, &b.1)) { bad += 1; println!("moment {l}"); } }
        } else {
            for l in text.lines().take(200) { let q: Vec<&str> = l.split('\t').collect(); let at = q[4].parse().unwrap(); let (a, b) = (plain.clip(q[2], q[3], at), s.clip(q[2], q[3], at)); clips += a.first().map_or(0, |x| x.len()); if !all_same(&a, &b) { bad += 1; println!("clip {l}"); } }
        }
    }
    println!("{path}: {values} values, {fields} fields, {moments} moments answered, {clips} frames, {ts} tables with {cells} cells, {bad} WRONG");
}

/// How many cells of Rerun's own answer have something in them.
fn cells(path: &str, f: &str) -> (usize, usize) {
    let (_, q) = question(f);
    let whole = store_all(path);
    let engine = QueryEngine::from_store(whole);
    let h = engine.query(q);
    let kinds: Vec<bool> = h.selected_contents().iter().map(|c| matches!(c.1, re_chunk_store::ColumnDescriptor::Component(_))).collect();
    let (mut rows, mut full) = (0, 0);
    for b in h.into_batch_iter() { rows += b.num_rows(); for (c, k) in b.columns().iter().zip(&kinds) { if *k { full += c.len() - c.null_count(); } } }
    (rows, full)
}

pub fn main(a: &[String]) {
    match a[0].as_str() {
        "make" => { let t = tables(&a[1], &a[2]); for out in &a[3..] { let how = std::path::Path::new(out).file_stem().unwrap().to_str().unwrap().to_owned(); if out.ends_with(".mcap") { others_mcap::write(&t, &a[2], out, &how) } else { others_parquet::write(&t, &a[2], out, &how) } } }
        "check" => check(&a[1], &a[2], &a[3], &a[4..]),
        "record" => crate::others_live::record(&a[1], &a[2], &a[3], a[4].parse().unwrap(), a[5].parse().unwrap()),
        "damage" => crate::others_live::damage(&a[1], &a[2], a[3].parse().unwrap(), a[4].parse().unwrap()),
        "cut" => crate::others_live::cut(&a[1], &a[2], a[3].parse().unwrap(), a[4].parse().unwrap()),
        "cells" => for f in &a[2..] { let (r, c) = cells(&a[1], f); println!("table\t{r}\t{c}"); },
        "time" => {
            let (o, _) = mid(|| side(&a[1]));
            let (f, rows) = mid(|| side(&a[1]).field(&a[2], &a[3]).first().map_or(0, |x| x.len()));
            let (e, n) = mid(|| side(&a[1]).everything());
            println!("{o:.3}\t{f:.3}\t{e:.3}\t{rows}\t{n}");
        }
        "ask" => {
            let mut s = side(&a[1]); s.prepare();
            let text = std::fs::read_to_string(&a[2]).unwrap();
            let (mut v, mut n) = (vec![], 0);
            for l in text.lines() { let q: Vec<&str> = l.split('\t').collect(); let at = q[5].parse().unwrap(); let t = Instant::now(); n += std::hint::black_box(s.moment(q[2], q[3], q[4], at)).is_some() as usize; v.push(t.elapsed().as_secs_f64() * 1e6); }
            spread(v, n);
        }
        "clips" => {
            let mut s = side(&a[1]); s.prepare();
            let text = std::fs::read_to_string(&a[2]).unwrap();
            let only = a.get(3);
            let (mut v, mut n) = (vec![], 0);
            for l in text.lines() { let q: Vec<&str> = l.split('\t').collect(); if only.is_some_and(|c| q[3] != c) { continue; } let at = q[4].parse().unwrap(); let t = Instant::now(); n += std::hint::black_box(s.clip(q[2], q[3], at)).first().map_or(0, |x| x.len()); v.push(t.elapsed().as_secs_f64() * 1e6); }
            spread(v, n);
        }
        "table" => for f in &a[2..] { let q = ask_of(f); let (t, n) = mid(|| std::hint::black_box(side(&a[1]).table(&q)).times.len()); println!("{t:.3}\t{n}"); },
        "types" => {
            let mut n: BTreeMap<String, (usize, usize, usize)> = BTreeMap::new();
            let t = tables(&a[1], &a[2]);
            println!("{} tables, {} rows, {} columns", t.len(), t.iter().map(|x| x.rows).sum::<usize>(), t.iter().map(|x| x.fields.iter().map(|f| f.1.len()).sum::<usize>()).sum::<usize>());
            for x in &t { for f in &x.fields { let e = n.entry(format!("{} x{}{}", f.1[0].data_type(), f.1.len(), if x.layout { " layout" } else { "" })).or_default(); e.0 += 1; e.1 += f.1[0].null_count().min(1); e.2 += x.rows; } }
            let mut at: BTreeMap<(&str, &str), Vec<(bool, usize)>> = BTreeMap::new();
            for x in t.iter().filter(|x| !x.layout) { for f in &x.fields { at.entry((&x.path, &f.0)).or_default().push((x.still, x.rows)); } }
            for (k, v) in at.iter().filter(|x| x.1.len() > 1) { println!("  in several tables: {k:?} {v:?}"); }
            println!("  longest path {}", t.iter().map(|x| x.path.len()).max().unwrap());
            for (k, v) in n { println!("  {:4} fields, {:3} with gaps, {:7} rows  {}", v.0, v.1, v.2, &k[..k.len().min(150)]); }
        }
        other => panic!("don't know {other}"),
    }
}
