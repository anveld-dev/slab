//! Recording a flight log to MCAP and Parquet, and what's left of both after damage or a crash.
use crate::{others::*, record::{Source, parse, used}};
use arrow::{array::*, buffer::Buffer, datatypes::*};
use mcap::{WriteOptions, records::MessageHeader};
use parquet::{arrow::{ArrowWriter, arrow_writer::ArrowWriterOptions}, basic::*, file::properties::*};
use std::{fs::File, io::BufWriter, sync::Arc, time::Instant};

fn dt(kind: u8) -> DataType { [DataType::Int64, DataType::Float64, DataType::Float32, DataType::Int32, DataType::Int16, DataType::Int8, DataType::UInt64, DataType::UInt32, DataType::UInt16, DataType::UInt8, DataType::UInt8][kind as usize].clone() }
fn width(kind: u8) -> usize { match kind { 0 | 1 | 6 => 8, 2 | 3 | 7 => 4, 4 | 8 => 2, _ => 1 } }      // for every number, so it has to be quick

/// Rows go to one of these, a row or a thousand at a time, already as the bytes of their numbers.
enum Sink { Mcap(mcap::Writer<BufWriter<File>>, Vec<u16>), Parquet(Vec<ArrowWriter<File>>, Vec<Vec<Vec<u8>>>) }

/// `how`: z, l or n as in the other file names, with a t to compress on many threads. For Parquet, a d for its usual
/// dictionaries: otherwise decimals are split into bytes, which is quicker.
fn start(src: &[Source], out: &str, how: &str) -> Sink {
    if out.ends_with(".mcap") {
        let zip = match &how[..1] { "z" => Some(mcap::Compression::Zstd), "l" => Some(mcap::Compression::Lz4), _ => None };
        let mut o = WriteOptions::new().compression(zip);
        if !how.contains('t') { o = o.compression_threads(0); }
        let mut w = o.create(BufWriter::new(File::create(out).unwrap())).unwrap();
        let ids = src.iter().map(|s| { let d = s.cols[1..].iter().map(|c| format!("{}:{}", c.name, c.kind)).collect::<Vec<_>>().join(","); let i = w.add_schema(&s.path, "packed", d.as_bytes()).unwrap(); w.add_channel(i, &s.path, "packed", &Default::default()).unwrap() }).collect();
        return Sink::Mcap(w, ids);
    }
    std::fs::create_dir_all(out).unwrap();
    let files = src.iter().enumerate().map(|(k, s)| {
        let zip = if how.starts_with('z') { Compression::ZSTD(ZstdLevel::try_new(1).unwrap()) } else if how.starts_with('l') { Compression::LZ4_RAW } else { Compression::UNCOMPRESSED };
        let mut p = WriterProperties::builder().set_compression(zip).set_statistics_enabled(EnabledStatistics::None);
        if !how.contains('d') {
            p = p.set_dictionary_enabled(false);
            for (j, c) in s.cols.iter().enumerate() { let e = match c.kind { 1 | 2 => Encoding::BYTE_STREAM_SPLIT, _ => Encoding::DELTA_BINARY_PACKED }; p = p.set_column_encoding(parquet::schema::types::ColumnPath::new(vec![format!("{j}.{}", c.name)]), e); }
        }
        ArrowWriter::try_new_with_options(File::create(format!("{out}/{k:03}.parquet")).unwrap(), schema(s), ArrowWriterOptions::new().with_properties(p.build())).unwrap()
    }).collect();
    Sink::Parquet(files, src.iter().map(|s| vec![vec![]; s.cols.len()]).collect())
}
fn schema(s: &Source) -> SchemaRef { Arc::new(Schema::new(s.cols.iter().enumerate().map(|(j, c)| Field::new(format!("{j}.{}", c.name), dt(c.kind), false)).collect::<Vec<_>>())) }
fn batch(s: &Source, cols: Vec<Vec<u8>>) -> RecordBatch {
    let n = cols[0].len() / 8;
    RecordBatch::try_new(schema(s), cols.into_iter().zip(&s.cols).map(|(b, c)| make_array(ArrayData::builder(dt(c.kind)).len(n).add_buffer(Buffer::from_vec(b)).align_buffers(true).build().unwrap())).collect()).unwrap()
}

pub fn record(input: &str, out: &str, how: &str, rows_at_once: usize, repeats: usize) {
    let src = parse(&std::fs::read(input).unwrap());
    let clock = |c: usize, i: usize| i64::from_le_bytes(src[c].cols[0].data[i * 8..i * 8 + 8].try_into().unwrap());
    let mut order: Vec<(i64, u32, u32)> = src.iter().enumerate().flat_map(|(c, s)| (0..s.rows).map(move |i| (c, i))).map(|(c, i)| (clock(c, i), c as u32, i as u32)).collect();
    if rows_at_once == 1 { order.sort(); } else { order = src.iter().enumerate().flat_map(|(c, s)| (0..s.rows).step_by(rows_at_once).map(move |i| (0, c as u32, i as u32))).collect(); }
    let rows = src.iter().map(|s| s.rows).sum::<usize>() * repeats;
    let mut row: Vec<u8> = Vec::with_capacity(4096);
    let (cpu0, mem0) = used();
    let begun = Instant::now();
    let mut sink = start(&src, out, how);
    let mut calls: Vec<u32> = Vec::with_capacity(order.len() * repeats);
    for r in 0..repeats {
        let shift = r as i64 * 3_600_000_000_000;
        for (_, c, from) in &order {
            let (c, from) = (*c as usize, *from as usize);
            let s = &src[c];
            let to = (from + rows_at_once).min(s.rows);
            let t = Instant::now();
            match &mut sink {
                Sink::Mcap(w, ids) => for i in from..to {
                    row.clear();
                    for x in &s.cols[1..] { let w = width(x.kind); row.extend_from_slice(&x.data[i * w..i * w + w]); }
                    let t = (clock(c, i) + shift) as u64;
                    w.write_to_known_channel(&MessageHeader { channel_id: ids[c], sequence: i as u32, log_time: t, publish_time: t }, &row).unwrap();
                },
                Sink::Parquet(w, held) => {
                    let h = &mut held[c];
                    for i in from..to { h[0].extend_from_slice(&(clock(c, i) + shift).to_le_bytes()); }
                    for (x, h) in s.cols[1..].iter().zip(&mut h[1..]) { let w = width(x.kind); h.extend_from_slice(&x.data[from * w..to * w]); }
                    if h[0].len() >= 1000 * 8 || rows_at_once > 1 { let full = std::mem::replace(h, s.cols.iter().map(|x| Vec::with_capacity(1000 * width(x.kind))).collect()); w[c].write(&batch(s, full)).unwrap(); }
                }
            }
            calls.push(t.elapsed().as_nanos() as u32);
        }
    }
    match sink {
        Sink::Mcap(mut w, _) => { w.finish().unwrap(); }
        Sink::Parquet(w, held) => for ((mut w, h), s) in w.into_iter().zip(held).zip(&src) { if !h[0].is_empty() { w.write(&batch(s, h)).unwrap(); } w.close().unwrap(); }
    }
    let all = begun.elapsed().as_secs_f64();
    let (cpu, mem) = used();
    calls.sort();
    let size: u64 = if out.ends_with(".mcap") { std::fs::metadata(out).unwrap().len() } else { std::fs::read_dir(out).unwrap().map(|f| f.unwrap().metadata().unwrap().len()).sum() };
    println!("{how}\t{rows_at_once}\t{rows} rows\t{:.0} rows/s\t{:.0} ns of processor time a row\tpeak {mem:.0} MB, {mem0:.0} before\t{:.2} MB on disk\ta call: half under {} ns, 99% under {}, worst {}",
        rows as f64 / all, (cpu - cpu0) * 1e9 / rows as f64, size as f64 / 1e6, calls[calls.len() / 2], calls[calls.len() * 99 / 100], calls[calls.len() - 1]);
}

/// Runs something that may crash, in a copy of this program. Gives its answer, or `None` if it gave up.
fn apart(f: impl FnOnce() -> u8) -> Option<u8> {
    unsafe {
        let pid = libc::fork();
        if pid == 0 {
            libc::alarm(20);
            // A crash here is just an answer: no need for the OS to write a report about it.
            extern "C" fn gone(_: i32) { unsafe { libc::_exit(0) } }
            for s in [libc::SIGABRT, libc::SIGSEGV, libc::SIGBUS] { libc::signal(s, gone as *const () as usize); }
            let quiet = libc::open(c"/dev/null".as_ptr(), libc::O_WRONLY); libc::dup2(quiet, 2);
            let most = libc::rlimit { rlim_cur: 16 << 30, rlim_max: 16 << 30 }; libc::setrlimit(libc::RLIMIT_AS, &most);
            let none = libc::rlimit { rlim_cur: 0, rlim_max: 0 }; libc::setrlimit(libc::RLIMIT_CORE, &none);
            libc::_exit(f() as i32);
        }
        let mut s = 0;
        libc::waitpid(pid, &mut s, 0);
        (libc::WIFEXITED(s)).then(|| libc::WEXITSTATUS(s) as u8)
    }
}

struct Chance(u64);
impl Chance { fn next(&mut self, n: u64) -> u64 { self.0 ^= self.0 << 13; self.0 ^= self.0 >> 7; self.0 ^= self.0 << 17; self.0 % n } }

fn files(path: &str) -> Vec<String> { if path.ends_with(".mcap") { vec![path.into()] } else { let mut f: Vec<String> = std::fs::read_dir(path).unwrap().map(|f| f.unwrap().path().to_str().unwrap().into()).collect(); f.sort(); f } }

type Message = (u16, u64, Vec<u8>);
const WAYS: [&str; 3] = ["front to back", "front to back, told to check", "by its index"];

/// All messages, read only with the library's own calls, and whether it gave up partway.
fn messages(b: &[u8], way: usize, cut: bool) -> (Vec<Message>, bool) {
    use mcap::read::Options::*;
    let mut out = vec![];
    if way == 2 {
        let Ok(Some(s)) = mcap::Summary::read(b) else { return (out, true) };
        for c in &s.chunk_indexes { let Ok(m) = s.stream_chunk(b, c) else { return (out, true) }; for m in m { let Ok(m) = m else { return (out, true) }; out.push((m.channel.id, m.log_time, m.data.into_owned())); } }
        return (out, false);
    }
    let mut o = if cut { IgnoreEndMagic.into() } else { Default::default() };
    if way == 1 { o |= ValidateChunkCrcs; }
    let Ok(s) = mcap::MessageStream::new_with_options(b, o) else { return (out, true) };
    for m in s { match m { Ok(m) => out.push((m.channel.id, m.log_time, m.data.into_owned())), Err(_) => return (out, true) } }
    (out, false)
}

/// Changes one byte at a time in a copy of the file or folder and reads everything back.
pub fn damage(path: &str, work: &str, tries: usize, seed: u64) {
    let all = files(path);
    let sizes: Vec<u64> = all.iter().map(|f| std::fs::metadata(f).unwrap().len()).collect();
    let copy = |f: &str| format!("{work}/{}", std::path::Path::new(f).file_name().unwrap().to_str().unwrap());
    std::fs::create_dir_all(work).unwrap();
    for f in &all { std::fs::copy(f, copy(f)).unwrap(); }
    let mut x = Chance(seed * 7919 + 1);
    // Refused, no harm, wrong values, rows missing.
    let mut tally = [[0; 4]; 3];
    let mut flip = |then: &mut dyn FnMut(&[u8])| {
        let mut at = x.next(sizes.iter().sum());
        let k = sizes.iter().position(|s| { if at < *s { true } else { at -= s; false } }).unwrap();
        let was = std::fs::read(&all[k]).unwrap();
        let mut b = was.clone();
        b[at as usize] ^= 1 + x.next(255) as u8;
        if !path.ends_with(".mcap") { std::fs::write(copy(&all[k]), &b).unwrap(); }
        then(&b);
        if !path.ends_with(".mcap") { std::fs::write(copy(&all[k]), &was).unwrap(); }
    };
    if path.ends_with(".mcap") {
        let b = std::fs::read(path).unwrap();
        let good: Vec<Vec<Message>> = (0..3).map(|w| messages(&b, w, false).0).collect();
        assert!(!good[0].is_empty() && good[0] == good[1] && good[1] == good[2] && (0..3).all(|w| messages(&b, w, false).0 == good[w]));
        for _ in 0..tries { flip(&mut |b| for w in 0..3 {
            let r = apart(|| { let (got, failed) = messages(b, w, false); if failed { 0 } else if got == good[w] { 1 } else if got.len() < good[w].len() { 3 } else { 2 } });
            tally[w][r.unwrap_or(0) as usize] += 1;
        }); }
    } else {
        let good = side(work).all();
        assert!(alike(&good, &side(work).all()));
        for _ in 0..tries { flip(&mut |_| {
            let r = apart(|| { let got = side(work).all(); let rows = |t: &[Table]| t.iter().map(|t| t.rows).sum::<usize>(); if rows(&got) < rows(&good) { 3 } else if alike(&good, &got) { 1 } else { 2 } });
            tally[2][r.unwrap_or(0) as usize] += 1;
        }); }
    }
    for (t, how) in tally.iter().zip(WAYS) { if t.iter().sum::<i32>() > 0 { println!("{path}\t{how}\trefused {}\tno harm {}\twrong values {}\trows missing {}", t[0], t[1], t[2], t[3]); } }
}

fn alike(a: &[Table], b: &[Table]) -> bool { a.len() == b.len() && a.iter().zip(b).all(|(a, b)| a.path == b.path && a.clocks == b.clocks && a.fields.len() == b.fields.len() && a.fields.iter().zip(&b.fields).all(|(x, y)| x.0 == y.0 && all_same(&x.1, &y.1))) }

/// Cuts the end off at random places, as a crash would, and counts what the library can still read.
pub fn cut(path: &str, work: &str, tries: usize, seed: u64) {
    let mut x = Chance(seed * 104729 + 1);
    let all = files(path);
    std::fs::create_dir_all(work).unwrap();
    let (mut kept, mut before, mut opened, mut worst) = (0, 0, 0, 0);
    for _ in 0..tries {
        if path.ends_with(".mcap") {
            let b = std::fs::read(path).unwrap();
            // Everything in a chunk that was finished before the cut ought to come back.
            let n = 100 + x.next(b.len() as u64 - 100) as usize;
            let sum = mcap::Summary::read(&b).unwrap().unwrap();
            let mut whole = vec![]; for c in &sum.chunk_indexes { if c.chunk_start_offset + c.chunk_length <= n as u64 { whole.push(c.message_index_offsets.keys().map(|k| messages_in(&b, c, *k)).sum::<usize>()); } }
            let whole: usize = whole.iter().sum();
            let got = messages(&b[..n], 0, true).0.len();
            assert!(got >= whole, "{got} of {whole}");
            kept += got; before += whole; opened += 1; worst = worst.max(got - whole);
        } else {
            // A crash leaves every file unfinished at once.
            for f in &all { let b = std::fs::read(f).unwrap(); let n = x.next(b.len() as u64) as usize; std::fs::write(format!("{work}/c.parquet"), &b[..n]).unwrap(); before += 1; if parquet::arrow::arrow_reader::ArrowReaderMetadata::load(&File::open(format!("{work}/c.parquet")).unwrap(), Default::default()).is_ok() { opened += 1; } }
        }
    }
    println!("{path}\t{tries} cuts\topened {opened}\tread {kept}\tin finished parts {before}\tmost beyond that {worst}");
}
fn messages_in(b: &[u8], c: &mcap::records::ChunkIndex, id: u16) -> usize { let at = c.message_index_offsets[&id] as usize; u32::from_le_bytes(b[at + 11..at + 15].try_into().unwrap()) as usize / 16 }
