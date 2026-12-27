//! Commands for `compare/src/demos*.blood`. What they print has tabs between.
//!
//!     rerun-native arrow CHUNKS                 where every column of some Arrow streams is. CHUNKS has the length of each
//!                                               as eight bytes, then the stream. A line `chunk`, path, rows for each, then a
//!                                               line `column`, name, and `from:bytes` for every buffer
//!     rerun-native flips FILE.rrd FLIPS WORK    what Rerun's reader says after one bit goes bad. FLIPS has a byte and a
//!                                               bit on each line, and so has each line of the answer. Then comes `fine`,
//!                                               `error` with words, `missing` with the path that's gone and the one that's
//!                                               there instead, if any, or `wrong` with path, column, row, how many rows, and
//!                                               what the first was and is now: f and a number, or s and text
//!     rerun-native who FILE.rrd                 the app and the ID of the first recording in it
//!     rerun-native open FILE.rrd                everything in a file, by its index or else from front to back
//!     rerun-native small FILE.rrd OUT.rrd [PATH COLUMN ROWS]...    a few chunks of a recording: for each path the first one
//!                                               with that column, cut after so many rows, or whole for 0
//!     rerun-native again FILE.rrd TIMES OUT.rrd    the same recording, again and again, each time later
use re_chunk::{Chunk, ChunkId, RowId, TimeColumn, external::arrow as arrow_rs};
use re_chunk_index::ChunkProvider as _;
use re_log_encoding::{Decoder, Encoder, RrdChunkProvider, enumerate_rrd_stores, read_rrd_footer};
use re_log_msg::LogMsg;
use re_log_types::{StoreId, StoreKind};
use arrow_rs::{array::*, buffer::{Buffer, MutableBuffer}, datatypes::*, ipc::reader::StreamDecoder};
use futures::executor::block_on;
use std::{fs::File, io::{BufReader, BufWriter, Read as _, Write as _}, os::{fd::FromRawFd as _, unix::fs::FileExt as _}, sync::Arc};

/// Runs the command, or says it isn't one of these.
pub fn main(a: &[String]) -> bool {
    match a[0].as_str() {
        "arrow" => arrow(&a[1]),
        "flips" => flips(&a[1], &a[2], &a[3]),
        "who" => { let id = first_recording(&File::open(&a[1]).unwrap()).0; println!("{}\t{}", id.application_id(), id.recording_id()); }
        "open" => open(&a[1]),
        "small" => small(&a[1], &a[2], &a[3..]),
        "again" => again(&a[1], a[2].parse().unwrap(), &a[3]),
        _ => return false,
    }
    true
}

// ---- Where columns are ----

fn arrow(path: &str) {
    let b = std::fs::read(path).unwrap();
    let mut at = 0;
    while at < b.len() {
        let n = u64::from_le_bytes(b[at..at + 8].try_into().unwrap()) as usize;
        let mut room = MutableBuffer::new(n);
        room.extend_from_slice(&b[at + 8..at + 8 + n]);
        chunk(room.into());
        at += 8 + n;
    }
}

fn chunk(all: Buffer) {
    let (base, size) = (all.as_ptr() as usize, all.len());
    let batch = StreamDecoder::new().with_require_alignment(true).decode(&mut all.clone()).unwrap().expect("no rows in a chunk");
    println!("chunk\t{}\t{}", batch.schema().metadata().get("rerun:entity_path").map_or("", |p| p), batch.num_rows());
    for (f, c) in batch.schema().fields().iter().zip(batch.columns()) {
        let mut found = vec![];
        buffers(&c.to_data(), &mut found);
        print!("column\t{}", f.name());
        for (at, n) in found {
            let from = if n == 0 { 0 } else { at.checked_sub(base).filter(|x| x + n <= size).expect("a column was copied") };
            print!("\t{from}:{n}");
        }
        println!();
    }
}

/// Which values are there, then the values, then what's inside them.
fn buffers(d: &ArrayData, out: &mut Vec<(usize, usize)>) {
    if let Some(n) = d.nulls() { out.push((n.buffer().as_ptr() as usize, n.buffer().len())); }
    out.extend(d.buffers().iter().map(|b| (b.as_ptr() as usize, b.len())));
    for c in d.child_data() { buffers(c, out); }
}

// ---- One bad bit ----

/// Every chunk by its path and columns, the way Rerun's `RrdReader` gives them in Python: the index first, then all chunks
/// it lists. The words of an error are the same as there, without the file's name.
fn load(path: &str) -> Result<Vec<(String, Vec<String>, RecordBatch)>, String> {
    let file = File::open(path).unwrap();
    let footer = block_on(read_rrd_footer(&file)).map_err(|e| e.to_string())?.ok_or("RRD file has no footer/manifest")?;
    let mut stores: Vec<_> = footer.manifests.into_iter().collect();
    stores.sort_by(|a, b| (a.0.kind() != StoreKind::Recording, &a.0).cmp(&(b.0.kind() != StoreKind::Recording, &b.0)));
    let mut out = vec![];
    for (_, raw) in stores {
        let s = RrdChunkProvider::from_reader(file.try_clone().unwrap(), "", Arc::new(raw)).map_err(|e| format!("Invalid RRD manifest: {e}"))?;
        for c in block_on(s.load_chunks(s.manifest().col_chunk_ids())).map_err(|e| e.to_string())? {
            let b = c.to_record_batch().map_err(|e| e.to_string())?;
            for x in b.columns() { x.to_data().validate_full().map_err(|e| e.to_string())?; }
            out.push((c.entity_path().to_string(), b.schema().fields().iter().map(|f| f.name().clone()).collect(), b));
        }
    }
    out.sort_by(|a, b| (&a.0, &a.1, a.2.num_rows()).cmp(&(&b.0, &b.1, b.2.num_rows())));
    Ok(out)
}

/// A value as Python has it, whatever type the column was. Two are the same if Python would print them the same.
#[derive(Clone, Debug)]
enum Value { None, Bool(bool), Int(i128), Float(f64), Time(String), Text(String), Bytes(Vec<u8>), List(Vec<Value>), Struct(Vec<(String, Value)>) }

/// `loose` is how Arrow compares: 0 is the same as -0.
fn same(a: &Value, b: &Value, loose: bool) -> bool {
    use Value::*;
    match (a, b) {
        (None, None) => true,
        (Bool(a), Bool(b)) => a == b,
        (Int(a), Int(b)) => a == b,
        (Float(a), Float(b)) => a.to_bits() == b.to_bits() || (a.is_nan() && b.is_nan()) || (loose && a == b),
        (Time(a), Time(b)) | (Text(a), Text(b)) => a == b,
        (Bytes(a), Bytes(b)) => a == b,
        (List(a), List(b)) => a.len() == b.len() && a.iter().zip(b).all(|(a, b)| same(a, b, loose)),
        (Struct(a), Struct(b)) => a.len() == b.len() && a.iter().zip(b).all(|(a, b)| a.0 == b.0 && same(&a.1, &b.1, loose)),
        _ => false,
    }
}

fn value(a: &dyn Array, i: usize) -> Value {
    if a.is_null(i) { return Value::None; }
    macro_rules! int { ($t:ty) => { Value::Int(a.as_primitive::<$t>().value(i) as i128) } }
    let list = |x: ArrayRef| Value::List((0..x.len()).map(|k| value(&x, k)).collect());
    let raw = |d: &ArrayData, w: usize| { let from = (d.offset() + i) * w; d.buffers()[0][from..from + w].to_vec() };
    match a.data_type() {
        DataType::Boolean => Value::Bool(a.as_boolean().value(i)),
        DataType::Int8 => int!(Int8Type), DataType::Int16 => int!(Int16Type), DataType::Int32 => int!(Int32Type), DataType::Int64 => int!(Int64Type),
        DataType::UInt8 => int!(UInt8Type), DataType::UInt16 => int!(UInt16Type), DataType::UInt32 => int!(UInt32Type), DataType::UInt64 => int!(UInt64Type),
        DataType::Float16 => Value::Float(a.as_primitive::<Float16Type>().value(i).to_f64()),
        DataType::Float32 => Value::Float(a.as_primitive::<Float32Type>().value(i) as f64),
        DataType::Float64 => Value::Float(a.as_primitive::<Float64Type>().value(i)),
        DataType::Timestamp(u, tz) => { let t = i64::from_le_bytes(raw(&a.to_data(), 8).try_into().unwrap()); Value::Time(moment(t, u) + tz.as_deref().unwrap_or("")) }
        DataType::Duration(u) => Value::Time(span(i64::from_le_bytes(raw(&a.to_data(), 8).try_into().unwrap()), u)),
        DataType::Utf8 => Value::Text(a.as_string::<i32>().value(i).into()),
        DataType::LargeUtf8 => Value::Text(a.as_string::<i64>().value(i).into()),
        DataType::Binary => Value::Bytes(a.as_binary::<i32>().value(i).into()),
        DataType::LargeBinary => Value::Bytes(a.as_binary::<i64>().value(i).into()),
        DataType::FixedSizeBinary(_) => Value::Bytes(a.as_fixed_size_binary().value(i).into()),
        DataType::List(_) => list(a.as_list::<i32>().value(i)),
        DataType::LargeList(_) => list(a.as_list::<i64>().value(i)),
        DataType::FixedSizeList(..) => list(a.as_fixed_size_list().value(i)),
        DataType::Struct(f) => Value::Struct(f.iter().zip(a.as_struct().columns()).map(|(f, c)| (f.name().clone(), value(c, i))).collect()),
        _ => Value::Text(format!("{:?}", a.slice(i, 1))),      // unions, which only saved screen layouts have
    }
}

fn nanoseconds(t: i64, u: &TimeUnit) -> i128 { t as i128 * match u { TimeUnit::Second => 1_000_000_000, TimeUnit::Millisecond => 1_000_000, TimeUnit::Microsecond => 1_000, TimeUnit::Nanosecond => 1 } }

/// Hours, minutes, seconds, and as much of the second as it takes.
fn clock(ns: i128) -> String {
    let (s, f) = (ns / 1_000_000_000, ns % 1_000_000_000);
    let part = if f == 0 { String::new() } else if f % 1000 == 0 { format!(".{:06}", f / 1000) } else { format!(".{f:09}") };
    format!("{:02}:{:02}:{:02}{part}", s / 3600, s / 60 % 60, s % 60)
}

const DAY: i128 = 86_400_000_000_000;

fn moment(t: i64, u: &TimeUnit) -> String {
    if t == i64::MIN { return "NaT".into(); }
    let ns = nanoseconds(t, u);
    // Days since the first of March in the year 0, in cycles of 400 years, because a leap day then comes last.
    let days = ns.div_euclid(DAY) + 719_468;
    let (cycle, d) = (days.div_euclid(146_097), days.rem_euclid(146_097));
    let y = (d - d / 1460 + d / 36_524 - d / 146_096) / 365;
    let day = d - (365 * y + y / 4 - y / 100);
    let m = (5 * day + 2) / 153;
    let month = if m < 10 { m + 3 } else { m - 9 };
    format!("{:04}-{month:02}-{:02} {}", y + cycle * 400 + (month <= 2) as i128, day - (153 * m + 2) / 5 + 1, clock(ns.rem_euclid(DAY)))
}

fn span(t: i64, u: &TimeUnit) -> String {
    if t == i64::MIN { return "NaT".into(); }
    let ns = nanoseconds(t, u);
    let days = ns.div_euclid(DAY);
    format!("{days} days {}{}", if days < 0 { "+" } else { "" }, clock(ns.rem_euclid(DAY)))
}

/// A list of one is what's in it, and 16 bytes are a row's ID.
fn plain(v: Value) -> Value {
    match v {
        Value::List(mut l) if l.len() == 1 => plain(l.remove(0)),
        Value::Bytes(b) if b.len() == 16 => Value::Text(format!("id {}", b.iter().map(|x| format!("{x:02x}")).collect::<String>())),
        v => v,
    }
}

/// The way Python prints it.
fn words(v: &Value) -> String {
    let quoted = |s: &str| format!("'{}'", s.escape_debug());
    match v {
        Value::None => "None".into(),
        Value::Bool(b) => if *b { "True" } else { "False" }.into(),
        Value::Int(i) => i.to_string(),
        Value::Float(f) if f.is_nan() => "nan".into(),
        Value::Float(f) if f.is_infinite() || (*f != 0.0 && (f.abs() >= 1e16 || f.abs() < 1e-4)) => {
            let s = format!("{f:e}");
            match s.split_once('e') { Some((a, e)) => { let (sign, e) = if let Some(e) = e.strip_prefix('-') { ('-', e) } else { ('+', e) }; format!("{a}e{sign}{e:0>2}") } _ => s }
        }
        Value::Float(f) => format!("{f:?}"),
        Value::Time(t) | Value::Text(t) => t.clone(),
        Value::Bytes(b) => format!("b'{}'", b.escape_ascii()),
        Value::List(l) => format!("[{}]", l.iter().map(|x| if let Value::Text(t) = x { quoted(t) } else { words(x) }).collect::<Vec<_>>().join(", ")),
        Value::Struct(f) => format!("{{{}}}", f.iter().map(|(k, x)| format!("{}: {}", quoted(k), if let Value::Text(t) = x { quoted(t) } else { words(x) })).collect::<Vec<_>>().join(", ")),
    }
}

/// A number that JSON can have, or up to 46 letters.
fn short(v: &Value) -> String {
    match v {
        Value::Float(f) if f.is_finite() => format!("f{f:?}"),
        v => format!("s{}", one_line(&words(v), 46)),
    }
}

fn one_line(s: &str, most: usize) -> String { s.lines().next().unwrap_or("").replace('\t', " ").chars().take(most).collect() }

/// What was wrong with a column: its rows that differ, and the first of them before and after.
struct Wrong { path: String, column: String, rows: Vec<usize>, was: Value, now: Value }

fn compare(good: &[(String, Vec<String>, RecordBatch)], got: &[(String, Vec<String>, RecordBatch)]) -> String {
    let shape = |all: &[(String, Vec<String>, RecordBatch)]| all.iter().map(|(p, n, b)| (p.clone(), n.clone(), b.num_rows())).collect::<Vec<_>>();
    let (had, has) = (shape(good), shape(got));
    if had != has { return missing(&had, &has); }
    let mut bad = vec![];
    for ((path, names, a), (_, _, b)) in good.iter().zip(got) {
        for (i, name) in names.iter().enumerate() { bad.extend(column(path, name, a.column(i), b.column(i))); }
        if a.schema().metadata() != b.schema().metadata() && bad.is_empty() { bad.push(Wrong { path: path.clone(), column: "the notes about the chunk".into(), rows: vec![0], was: Value::Text(String::new()), now: Value::Text(String::new()) }); }
    }
    let Some(w) = bad.first() else { return "fine\t".into() };
    let count: usize = bad.iter().map(|w| w.rows.len()).sum();
    // Video and pictures are thousands of bytes, so there's nothing to show. For a short list, it's the first part that changed.
    let change = match (&w.was, &w.now) {
        (Value::List(x), _) if x.len() > 1000 && matches!(x[0], Value::Int(_)) => String::new(),
        (Value::List(x), Value::List(y)) => {
            let k = (0..x.len().min(y.len())).find(|k| !same(&x[*k], &y[*k], false)).unwrap_or(x.len().min(y.len()));
            let of = |l: &[Value]| l.get(k).map_or("s[]".into(), short);
            format!("\t{}\t{}", of(x), of(y))
        }
        (x, y) => format!("\t{}\t{}", short(x), short(y)),
    };
    format!("wrong\t{}\t{}\t{}\t{count}{change}", w.path, w.column, w.rows[0])
}

/// The first path that's gone and the first new one. If no path is gone, it's the one that lost rows or a column, and
/// nothing after it.
fn missing(had: &[(String, Vec<String>, usize)], has: &[(String, Vec<String>, usize)]) -> String {
    let paths = |l: &[(String, Vec<String>, usize)]| l.iter().map(|x| x.0.clone()).collect::<Vec<_>>();
    let (was, now) = (first_without(&paths(had), &paths(has)), first_without(&paths(has), &paths(had)));
    let (was, now) = match was { Some(p) => (p, now.unwrap_or_default()), None => (first_without(had, has).map(|x| x.0).unwrap_or_default(), String::new()) };
    format!("missing\t{}\t{}", one_line(&was, 300), one_line(&now, 300))
}

/// The first of `a` that `b` doesn't have, or has fewer of.
fn first_without<T: PartialEq + Clone>(a: &[T], b: &[T]) -> Option<T> {
    let mut left = b.to_vec();
    a.iter().find(|x| match left.iter().position(|y| y == *x) { Some(i) => { left.swap_remove(i); false } None => true }).cloned()
}

fn column(path: &str, name: &str, a: &ArrayRef, b: &ArrayRef) -> Option<Wrong> {
    if a.to_data() == b.to_data() { return None; }
    // Comparing whole rows first is quick. The rest are compared value by value.
    let differ = |loose: bool| (0..a.len()).filter(|&i| a.slice(i, 1).to_data() != b.slice(i, 1).to_data() && !same(&value(a, i), &value(b, i), loose)).collect::<Vec<_>>();
    let rows = differ(false);
    if rows.is_empty() || (a.data_type() == b.data_type() && differ(true).is_empty()) { return None; }
    Some(Wrong { path: path.into(), column: name.into(), was: plain(value(a, rows[0])), now: plain(value(b, rows[0])), rows })
}

/// Runs something that may crash in a copy of this program, and gives back its one line.
fn apart(f: impl FnOnce() -> String) -> String {
    unsafe {
        let mut ends = [0; 2];
        assert_eq!(libc::pipe(ends.as_mut_ptr()), 0);
        let pid = libc::fork();
        assert!(pid >= 0);
        if pid == 0 {
            libc::alarm(60);
            let quiet = libc::open(c"/dev/null".as_ptr(), libc::O_WRONLY); libc::dup2(quiet, 2);
            let most = libc::rlimit { rlim_cur: 16 << 30, rlim_max: 16 << 30 }; libc::setrlimit(libc::RLIMIT_AS, &most);
            let none = libc::rlimit { rlim_cur: 0, rlim_max: 0 }; libc::setrlimit(libc::RLIMIT_CORE, &none);
            let to = ends[1];
            // Python gets a panic as an error too, with these words.
            std::panic::set_hook(Box::new(move |p| { let _ = File::from_raw_fd(to).write_all(format!("error\t{}", one_line(p.payload_as_str().unwrap_or("it panicked"), 300)).as_bytes()); libc::_exit(0) }));
            let _ = File::from_raw_fd(to).write_all(f().as_bytes());
            libc::_exit(0);
        }
        libc::close(ends[1]);
        let mut said = String::new();
        File::from_raw_fd(ends[0]).read_to_string(&mut said).unwrap();
        let mut s = 0;
        libc::waitpid(pid, &mut s, 0);
        if libc::WIFSIGNALED(s) { return format!("error\tThe reader crashed with signal {}", libc::WTERMSIG(s)); }
        said
    }
}

fn verdict(good: &str, bad: &str) -> String {
    let right = load(good).unwrap();
    match load(bad) { Ok(got) => compare(&right, &got), Err(e) => format!("error\t{}", one_line(&e, 300)) }
}

/// Every flip is read by a process of its own, which loads the undamaged file too. This one never runs any of Rerun's
/// code, so it has no threads that a copy of it would miss.
fn flips(path: &str, list: &str, work: &str) {
    assert_eq!(apart(|| verdict(path, path)), "fine\t", "the undamaged file doesn't read back the same");
    let bad = format!("{work}/flip{}.rrd", std::process::id());
    std::fs::copy(path, &bad).unwrap();
    // The bit is changed in place and then changed back, so that the disk gets a page for each and not the whole file.
    let f = File::options().read(true).write(true).open(&bad).unwrap();
    let turn = |at: u64, bit: u8| { let mut b = [0]; f.read_exact_at(&mut b, at).unwrap(); f.write_all_at(&[b[0] ^ 1 << bit], at).unwrap(); };
    for l in std::fs::read_to_string(list).unwrap().lines() {
        let (at, bit) = l.split_once('\t').unwrap();
        let (at_n, bit_n) = (at.parse().unwrap(), bit.parse().unwrap());
        turn(at_n, bit_n);
        println!("{at}\t{bit}\t{}", apart(|| verdict(path, &bad)));
        turn(at_n, bit_n);
    }
    assert!(std::fs::read(path).unwrap() == std::fs::read(&bad).unwrap(), "a flip wasn't turned back");
    std::fs::remove_file(&bad).unwrap();
}

// ---- An unfinished file ----

/// The first recording, and how it was found: by the index at the end, or by going from message to message.
fn first_recording(file: &File) -> (StoreId, &'static str) {
    let (mut stores, how): (Vec<StoreId>, _) = match block_on(read_rrd_footer(file)).unwrap() {
        Some(f) => (f.manifests.into_keys().collect(), "index"),
        None => (block_on(enumerate_rrd_stores(file)).unwrap(), "front to back"),
    };
    stores.sort();
    (stores.into_iter().find(|id| id.kind() == StoreKind::Recording).expect("no recording in it"), how)
}

/// Does what Rerun's `RrdReader` does in Python for "give me everything in the first recording". It looks for an index at
/// the end. If there's none, it goes from message to message to see which recordings there are, then reads all of it.
fn open(path: &str) {
    let (first, how) = first_recording(&File::open(path).unwrap());
    let mut n = 0;
    for m in Decoder::<LogMsg>::decode_lazy(BufReader::new(File::open(path).unwrap())) {
        // What's cut off at the end isn't an error, and anything else is.
        if let LogMsg::ArrowMsg(id, a) = m.unwrap() && id == first { std::hint::black_box(Chunk::from_arrow_msg(&a).unwrap()); n += 1; }
    }
    println!("{n} chunks\t{how}");
}

/// Writes a recording several times over, as a longer drive would have been. Every clock goes on from where it was, and
/// chunks and rows get new IDs. Those without a time, and saved screen layouts, are only written once.
fn again(path: &str, times: i64, out: &str) {
    let all: Vec<LogMsg> = Decoder::<LogMsg>::decode_lazy(BufReader::new(File::open(path).unwrap())).map(|m| m.unwrap()).collect();
    let chunks: Vec<(StoreId, Chunk)> = all.iter().filter_map(|m| if let LogMsg::ArrowMsg(id, a) = m { Some((id.clone(), Chunk::from_arrow_msg(a).unwrap())) } else { None }).collect();
    let moves = |id: &StoreId, c: &Chunk| id.kind() == StoreKind::Recording && !c.is_static();
    // How long each clock runs, and a bit.
    let mut long: std::collections::BTreeMap<String, (i64, i64)> = Default::default();
    for (_, c) in chunks.iter().filter(|(id, c)| moves(id, c)) {
        for (name, t) in c.timelines() {
            let e = long.entry(name.to_string()).or_insert((i64::MAX, i64::MIN));
            for x in t.times_raw() { *e = (e.0.min(*x), e.1.max(*x)); }
        }
    }
    let mut e = encoder(out);
    for m in &all { if !matches!(m, LogMsg::ArrowMsg(..)) { e.append(m).unwrap(); } }
    for k in 0..times {
        for (id, c) in &chunks {
            if !moves(id, c) { if k == 0 { e.append(&LogMsg::ArrowMsg(id.clone(), c.to_arrow_msg().unwrap())).unwrap(); } continue; }
            let later = c.timelines().iter().map(|(name, t)| {
                let (lo, hi) = long[name.as_str()];
                let by = (hi - lo + (hi - lo) / 100 + 1) * k;
                (*name, TimeColumn::new(None, *t.timeline(), t.times_raw().iter().map(|x| x + by).collect::<Vec<_>>().into()))
            }).collect();
            let new = Chunk::new(ChunkId::new(), c.entity_path().clone(), None, c.clone_as(ChunkId::new(), RowId::new()).row_ids_array().clone(), later, c.components().clone()).unwrap();
            e.append(&LogMsg::ArrowMsg(id.clone(), new.to_arrow_msg().unwrap())).unwrap();
        }
    }
    close(e);
}

/// Writes a compressed .rrd with an index at its end, once it's closed.
fn encoder(out: &str) -> Encoder<BufWriter<File>> {
    Encoder::new_eager(re_build_info::CrateVersion::LOCAL, re_log_encoding::EncodingOptions::PROTOBUF_COMPRESSED, BufWriter::new(File::create(out).unwrap())).unwrap()
}

fn close(mut e: Encoder<BufWriter<File>>) {
    e.finish().unwrap();
    e.into_inner().unwrap().flush().unwrap();
}

/// Copies a few chunks of the first recording into a file of its own, in the order they are asked for.
fn small(path: &str, out: &str, picks: &[String]) {
    let first = first_recording(&File::open(path).unwrap()).0;
    let all: Vec<LogMsg> = Decoder::<LogMsg>::decode_lazy(BufReader::new(File::open(path).unwrap())).map(|m| m.unwrap()).filter(|m| *m.store_id() == first).collect();
    let mut e = encoder(out);
    for m in &all { if matches!(m, LogMsg::SetStoreInfo(..)) { e.append(m).unwrap(); } }
    let chunks: Vec<Chunk> = all.iter().filter_map(|m| if let LogMsg::ArrowMsg(_, a) = m { Some(Chunk::from_arrow_msg(a).unwrap()) } else { None }).collect();
    assert!(picks.len() % 3 == 0, "a path, a column and how many rows, for each");
    for p in picks.chunks(3) {
        let c = chunks.iter().find(|c| c.entity_path().to_string() == p[0] && c.components().keys().any(|k| k.as_str() == p[1])).unwrap_or_else(|| panic!("{path} has no {} with {}", p[0], p[1]));
        let rows: usize = p[2].parse().unwrap();
        let c = if rows == 0 || rows >= c.num_rows() { c.clone() } else { c.row_sliced_deep(re_span::Span { start: 0, len: rows }) };
        e.append(&LogMsg::ArrowMsg(first.clone(), c.to_arrow_msg().unwrap())).unwrap();
    }
    close(e);
}
