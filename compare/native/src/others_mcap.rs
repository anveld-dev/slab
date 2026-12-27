//! The same recordings as MCAP: a channel per table, a message per row, written by the official library.
//!
//! A message holds the row's other clocks, then its fields: those of a fixed size first, so a number is always in the
//! same place, then the rest. That's as small and quick as a message can be. Reading uses the library's summary, but
//! goes straight to the messages, which is quicker than the library's own iterators.
use crate::others::*;
use arrow::{array::*, buffer::{BooleanBuffer, Buffer, NullBuffer}, datatypes::*};
use mcap::records::{ChunkIndex, MessageHeader};
use std::{cell::RefCell, collections::BTreeMap, sync::Arc};

/// How a value is laid out in a message. `gaps` puts a byte before it that says if there's one. `w` is its size, or 0.
#[derive(Clone, Debug)]
struct Kind { dt: DataType, gaps: bool, w: usize, kids: Vec<Kind> }

const SIMPLE: [DataType; 13] = [DataType::Boolean, DataType::Int8, DataType::Int16, DataType::Int32, DataType::Int64, DataType::UInt8, DataType::UInt16, DataType::UInt32, DataType::UInt64, DataType::Float16, DataType::Float32, DataType::Float64, DataType::Utf8];

fn kind(a: &dyn Array) -> Kind {
    let kids: Vec<Kind> = match a.data_type() {
        DataType::List(_) => vec![kind(a.as_any().downcast_ref::<ListArray>().unwrap().values())],
        DataType::FixedSizeList(..) => vec![kind(a.as_any().downcast_ref::<FixedSizeListArray>().unwrap().values())],
        DataType::Struct(_) => a.as_any().downcast_ref::<StructArray>().unwrap().columns().iter().map(|c| kind(c)).collect(),
        t => { assert!(SIMPLE.contains(t) || matches!(t, DataType::LargeBinary | DataType::Null), "{t}"); vec![] }
    };
    sized(if *a.data_type() == DataType::LargeBinary { DataType::Binary } else { a.data_type().clone() }, a.null_count() > 0 && *a.data_type() != DataType::Null, kids)
}
fn sized(dt: DataType, gaps: bool, kids: Vec<Kind>) -> Kind {
    let whole = kids.iter().all(|k| k.w > 0);
    let w = match &dt { _ if gaps => 0, DataType::Boolean => 1, DataType::FixedSizeList(_, n) if whole => *n as usize * kids[0].w, DataType::Struct(_) if whole => kids.iter().map(|k| k.w).sum(), t => t.primitive_width().unwrap_or(0) };
    Kind { dt, gaps, w, kids }
}

// The schema: a name and a code for each type.
fn put_text(s: &str, out: &mut Vec<u8>) { out.push(s.len() as u8); out.extend(s.as_bytes()); }
fn put_kind(k: &Kind, out: &mut Vec<u8>) {
    let code = match &k.dt { DataType::List(_) => 20, DataType::FixedSizeList(..) => 21, DataType::Struct(_) => 22, DataType::Binary => 23, DataType::Null => 24, t => SIMPLE.iter().position(|s| s == t).unwrap() as u8 };
    out.push(code | (k.gaps as u8) << 7);
    match &k.dt {
        DataType::FixedSizeList(_, n) => out.extend((*n as u16).to_le_bytes()),
        DataType::Struct(f) => { out.push(f.len() as u8); for (f, k) in f.iter().zip(&k.kids) { put_text(f.name(), out); put_kind(k, out); } return }
        _ => {}
    }
    for k in &k.kids { put_kind(k, out); }
}
fn text(b: &[u8], at: &mut usize) -> String { let n = b[*at] as usize; *at += 1 + n; String::from_utf8(b[*at - n..*at].to_vec()).unwrap() }
fn get_kind(b: &[u8], at: &mut usize) -> Kind {
    let (code, gaps) = (b[*at] & 127, b[*at] > 127);
    *at += 1;
    let item = |k: &Kind| Arc::new(Field::new("item", k.dt.clone(), true));
    match code {
        20 => { let k = get_kind(b, at); sized(DataType::List(item(&k)), gaps, vec![k]) }
        21 => { let n = u16::from_le_bytes([b[*at], b[*at + 1]]) as i32; *at += 2; let k = get_kind(b, at); sized(DataType::FixedSizeList(item(&k), n), gaps, vec![k]) }
        22 => { let n = b[*at]; *at += 1; let (f, k): (Vec<_>, Vec<_>) = (0..n).map(|_| { let t = text(b, at); let k = get_kind(b, at); (Field::new(t, k.dt.clone(), true), k) }).unzip(); sized(DataType::Struct(f.into()), gaps, k) }
        23 => sized(DataType::Binary, gaps, vec![]),
        24 => sized(DataType::Null, gaps, vec![]),
        c => sized(SIMPLE[c as usize].clone(), gaps, vec![]),
    }
}

fn put(a: &dyn Array, i: usize, k: &Kind, out: &mut Vec<u8>) {
    if k.gaps { out.push(a.is_valid(i) as u8); if a.is_null(i) { return; } }
    match &k.dt {
        DataType::Null => {}
        DataType::Boolean => out.push(a.as_boolean().value(i) as u8),
        DataType::Utf8 => { let s = a.as_string::<i32>().value(i); out.extend((s.len() as u32).to_le_bytes()); out.extend(s.as_bytes()); }
        DataType::Binary => { let s = a.as_binary::<i64>().value(i); out.extend((s.len() as u32).to_le_bytes()); out.extend(s); }
        DataType::List(_) => { let l = a.as_list::<i32>(); let (x, y) = (l.value_offsets()[i] as usize, l.value_offsets()[i + 1] as usize); out.extend(((y - x) as u32).to_le_bytes()); for j in x..y { put(l.values(), j, &k.kids[0], out); } }
        DataType::FixedSizeList(_, n) => { let l = a.as_fixed_size_list(); for j in 0..*n as usize { put(l.values(), (l.offset() + i) * *n as usize + j, &k.kids[0], out); } }
        DataType::Struct(_) => for (c, k) in a.as_struct().columns().iter().zip(&k.kids) { put(c, i, k, out); },
        _ => { let d = a.to_data(); let i = d.offset() + i; out.extend(&d.buffers()[0].as_slice()[i * k.w.max(k.dt.primitive_width().unwrap())..][..k.dt.primitive_width().unwrap()]); }
    }
}

/// A column being filled in from messages.
struct Grow { k: Kind, n: usize, ok: Vec<bool>, data: Vec<u8>, off: Vec<i32>, kids: Vec<Grow> }
fn u32_at(b: &[u8], at: &mut usize) -> usize { *at += 4; u32::from_le_bytes(b[*at - 4..*at].try_into().unwrap()) as usize }
impl Grow {
    fn new(k: &Kind, n: usize) -> Grow { Grow { k: k.clone(), n: 0, ok: vec![], data: Vec::with_capacity(n * k.w), off: if k.w == 0 { let mut v = Vec::with_capacity(n + 1); v.push(0); v } else { vec![] }, kids: k.kids.iter().map(|k| Grow::new(k, 0)).collect() } }
    fn eat(&mut self, b: &[u8], at: &mut usize) {
        self.n += 1;
        if self.k.gaps { self.ok.push(b[*at] == 1); *at += 1; if b[*at - 1] == 0 { return self.nothing(); } }
        match &self.k.dt {
            DataType::Null => {}
            DataType::Utf8 | DataType::Binary => { let n = u32_at(b, at); self.data.extend_from_slice(&b[*at..*at + n]); *at += n; self.off.push(self.data.len() as i32); }
            DataType::List(_) => { let n = u32_at(b, at); for _ in 0..n { self.kids[0].eat(b, at); } self.off.push(self.kids[0].n as i32); }
            DataType::FixedSizeList(_, n) => for _ in 0..*n { self.kids[0].eat(b, at); },
            DataType::Struct(_) => for k in &mut self.kids { k.eat(b, at); },
            t => { let w = t.primitive_width().unwrap_or(1); self.data.extend_from_slice(&b[*at..*at + w]); *at += w; }
        }
    }
    fn nothing(&mut self) {
        match &self.k.dt {
            DataType::Null => {}
            DataType::Utf8 | DataType::Binary | DataType::List(_) => { let x = *self.off.last().unwrap(); self.off.push(x); }
            DataType::FixedSizeList(_, n) => for _ in 0..*n { self.kids[0].gap(); },
            DataType::Struct(_) => for k in &mut self.kids { k.gap(); },
            t => { let w = t.primitive_width().unwrap_or(1); self.data.resize(self.data.len() + w, 0); }
        }
    }
    fn gap(&mut self) { while self.ok.len() < self.n { self.ok.push(true); } self.n += 1; self.ok.push(false); self.nothing(); }
    fn done(mut self) -> ArrayRef {
        if self.k.dt == DataType::Null { return Arc::new(NullArray::new(self.n)); }
        while !self.ok.is_empty() && self.ok.len() < self.n { self.ok.push(true); }
        let nulls = (!self.ok.is_empty()).then(|| NullBuffer::from(self.ok));
        let data = match &self.k.dt { DataType::Boolean => vec![BooleanBuffer::from_iter(self.data.iter().map(|b| *b != 0)).into_inner()], DataType::Utf8 | DataType::Binary => vec![Buffer::from_vec(self.off), Buffer::from_vec(self.data)], DataType::List(_) => vec![Buffer::from_vec(self.off)], DataType::FixedSizeList(..) | DataType::Struct(_) => vec![], _ => vec![Buffer::from_vec(self.data)] };
        let kids = self.kids.into_iter().map(|k| k.done().to_data()).collect();
        make_array(unsafe { ArrayData::builder(self.k.dt).len(self.n).nulls(nulls).buffers(data).child_data(kids).align_buffers(true).build_unchecked() })
    }
}
fn skip(k: &Kind, b: &[u8], at: &mut usize) {
    if k.w > 0 { *at += k.w; return; }
    if k.gaps { *at += 1; if b[*at - 1] == 0 { return; } }
    match &k.dt {
        DataType::Null => {}
        DataType::Utf8 | DataType::Binary => { let n = u32_at(b, at); *at += n; }
        DataType::List(_) => { let n = u32_at(b, at); for _ in 0..n { skip(&k.kids[0], b, at); } }
        DataType::FixedSizeList(_, n) => for _ in 0..*n { skip(&k.kids[0], b, at); },
        DataType::Struct(_) => for k in &k.kids { skip(k, b, at); },
        t => *at += t.primitive_width().unwrap_or(1),
    }
}

/// `how` is in the file's name: z for Zstd, l for LZ4, n for neither, then the chunk size in KB if not the usual 1 MB,
/// and an h to squeeze as hard as Zstd can.
pub fn write(t: &[Table], clock: &str, out: &str, how: &str) {
    let zip = match &how[..1] { "z" => Some(mcap::Compression::Zstd), "l" => Some(mcap::Compression::Lz4), _ => None };
    let kb: u64 = how[1..].trim_end_matches('h').parse().unwrap_or(1024);
    let o = mcap::WriteOptions::new().compression(zip).chunk_size(Some(kb * 1024)).compression_level(if how.ends_with('h') { 19 } else { 0 });
    let mut w = o.create(std::io::BufWriter::new(std::fs::File::create(out).unwrap())).unwrap();
    let mut order: Vec<(i64, u32, u32)> = vec![];
    let made: Vec<(u16, usize, Vec<(usize, usize, Kind)>)> = t.iter().enumerate().map(|(n, x)| {
        let main = x.clocks.iter().position(|c| c.0 == clock).unwrap_or(0);
        let mut parts: Vec<(usize, usize, Kind)> = x.fields.iter().enumerate().flat_map(|(f, y)| y.1.iter().enumerate().map(move |(k, a)| (f, k, kind(a)))).collect();
        parts.sort_by_key(|p| p.2.w == 0);
        let mut s = vec![x.layout as u8 | (x.still as u8) << 1, x.clocks.len() as u8];
        if !x.still { put_text(&x.clocks[main].0, &mut s); for (k, c) in x.clocks.iter().enumerate() { if k != main { put_text(&c.0, &mut s); } } }
        s.extend((parts.len() as u16).to_le_bytes());
        for (f, k, d) in &parts { put_text(&x.fields[*f].0, &mut s); s.push(*k as u8); put_kind(d, &mut s); }
        let schema = w.add_schema("row", "packed", &s).unwrap();
        let id = w.add_channel(schema, &x.path, "packed", &if x.layout { BTreeMap::from([("layout".into(), "1".into())]) } else { BTreeMap::new() }).unwrap();
        order.extend((0..x.rows).map(|i| (if x.still { 0 } else { x.clocks[main].1[i] }, n as u32, i as u32)));
        (id, main, parts)
    }).collect();
    order.sort();
    let mut row = vec![];
    for (time, n, i) in order {
        let (x, (id, main, parts)) = (&t[n as usize], &made[n as usize]);
        row.clear();
        for (k, c) in x.clocks.iter().enumerate() { if k != *main { row.extend(c.1[i as usize].to_le_bytes()); } }
        for (f, k, d) in parts { put(&x.fields[*f].1[*k], i as usize, d, &mut row); }
        w.write_to_known_channel(&MessageHeader { channel_id: *id, sequence: i, log_time: time as u64, publish_time: time as u64 }, &row).unwrap();
    }
    w.finish().unwrap();
}

struct Chan { id: u16, path: String, layout: bool, still: bool, clock: String, others: Vec<String>, parts: Vec<(String, usize, Kind)>, chunks: Vec<u32> }
pub struct File { map: memmap2::Mmap, sum: mcap::Summary, chans: Vec<Chan>, buf: RefCell<Vec<u8>>, tools: RefCell<Tools> }
struct Tools { bulk: zstd::bulk::Decompressor<'static>, bit: zstd::stream::raw::Decoder<'static>, lz4: lz4::liblz4::LZ4FDecompressionContext }

const HEAD: usize = 9 + 22;      // before a message's own bytes: opcode, length, channel, number and two times

impl File {
    pub fn open(path: &str) -> File {
        let map = unsafe { memmap2::Mmap::map(&std::fs::File::open(path).unwrap()).unwrap() };
        let sum = mcap::Summary::read(&map).unwrap().unwrap();
        let mut chans: Vec<Chan> = sum.channels.values().map(|c| {
            let b = &*c.schema.as_ref().unwrap().data;
            let mut at = 2;
            let mut clocks: Vec<String> = (0..b[1]).map(|_| text(b, &mut at)).collect();
            let clock = if clocks.is_empty() { String::new() } else { clocks.remove(0) };
            let n = u16::from_le_bytes([b[at], b[at + 1]]);
            at += 2;
            let parts = (0..n).map(|_| { let t = text(b, &mut at); at += 1; let k = b[at - 1] as usize; (t, k, get_kind(b, &mut at)) }).collect();
            Chan { id: c.id, path: c.topic.clone(), layout: b[0] & 1 == 1, still: b[0] & 2 == 2, clock, others: clocks, parts, chunks: vec![] }
        }).collect();
        chans.sort_by_key(|c| c.id);
        let mut lz = lz4::liblz4::LZ4FDecompressionContext(std::ptr::null_mut());
        unsafe { lz4::liblz4::LZ4F_createDecompressionContext(&mut lz, lz4::liblz4::LZ4F_VERSION); }
        File { map, sum, chans, buf: RefCell::default(), tools: RefCell::new(Tools { bulk: zstd::bulk::Decompressor::new().unwrap(), bit: zstd::stream::raw::Decoder::new().unwrap(), lz4: lz }) }
    }

    fn packed(&self, c: &ChunkIndex) -> &[u8] { let from = c.compressed_data_offset().unwrap() as usize; &self.map[from..from + c.compressed_size as usize] }

    /// A chunk's records, with their checksum looked at as the library does.
    fn unpack<'a>(&'a self, c: &ChunkIndex, buf: &'a mut Vec<u8>) -> &'a [u8] {
        let size = c.uncompressed_size as usize;
        let out: &[u8] = match &*c.compression {
            "" => self.packed(c),
            "zstd" => { if buf.len() < size { buf.resize(size, 0); } assert_eq!(self.tools.borrow_mut().bulk.decompress_to_buffer(self.packed(c), &mut buf[..size]).unwrap(), size); &buf[..size] }
            _ => { self.more(c, buf, &mut (0, 0), size); &buf[..size] }
        };
        let at = c.chunk_start_offset as usize + 9 + 24;
        let crc = u32::from_le_bytes(self.map[at..at + 4].try_into().unwrap());
        assert!(crc == 0 || crc32fast::hash(out) == crc, "damaged");
        out
    }

    /// Unpacks a chunk up to `n`, carrying on from `done`: how much has been read and written. The checksum covers the
    /// whole chunk, so a part of it can't be checked, and the library doesn't either.
    fn more(&self, c: &ChunkIndex, buf: &mut Vec<u8>, done: &mut (usize, usize), n: usize) {
        use lz4::liblz4::*;
        use zstd::stream::raw::{InBuffer, Operation, OutBuffer};
        let (src, size) = (self.packed(c), c.uncompressed_size as usize);
        if buf.len() < size { buf.resize(size, 0); }
        let mut tools = self.tools.borrow_mut();
        if c.compression == "zstd" {
            if *done == (0, 0) { tools.bit.reinit().unwrap(); }
            while done.1 < n { let (mut i, mut o) = (InBuffer::around(&src[done.0..]), OutBuffer::around(&mut buf[done.1..n])); tools.bit.run(&mut i, &mut o).unwrap(); let (i, o) = (i.pos(), o.pos()); assert!(i + o > 0); done.0 += i; done.1 += o; }
        } else {
            if *done == (0, 0) { unsafe { LZ4F_resetDecompressionContext(LZ4FDecompressionContext(tools.lz4.0)) } }
            while done.1 < n {
                let (mut o, mut i) = (n - done.1, src.len() - done.0);
                check_error(unsafe { LZ4F_decompress(LZ4FDecompressionContext(tools.lz4.0), buf[done.1..].as_mut_ptr(), &mut o, src[done.0..].as_ptr(), &mut i, std::ptr::null()) }).unwrap();
                assert!(i + o > 0); done.0 += i; done.1 += o;
            }
        }
    }

    /// Where a channel's messages are in a chunk: a time and a place for each, 16 bytes together.
    fn index(&self, chunk: usize, id: u16) -> &[[u8; 16]] {
        let Some(at) = self.sum.chunk_indexes[chunk].message_index_offsets.get(&id) else { return &[] };
        let b = &self.map[*at as usize..];
        assert!(b[0] == 7 && b[9..11] == id.to_le_bytes());
        let n = u32::from_le_bytes(b[11..15].try_into().unwrap()) as usize;
        b[15..15 + n].as_chunks().0
    }

    /// Fills in fields from messages, given as chunk and place, a list for each channel. Every chunk is unpacked once.
    fn gather(&self, want: &[(&Chan, Vec<usize>, Vec<(u32, u32)>)]) -> Vec<(Vec<Vec<i64>>, Vec<ArrayRef>)> {
        let mut out: Vec<(Vec<Vec<i64>>, Vec<Grow>)> = want.iter().map(|(c, f, at)| (vec![vec![]; c.others.len()], f.iter().map(|f| Grow::new(&c.parts[*f].2, at.len())).collect())).collect();
        let mut next = vec![0usize; want.len()];
        let mut buf = self.buf.borrow_mut();
        let mut rows: Vec<&[u8]> = vec![];
        let mut chunks: Vec<u32> = want.iter().flat_map(|w| w.2.iter().map(|x| x.0)).collect();
        chunks.sort(); chunks.dedup();
        for chunk in chunks {
            let b = self.unpack(&self.sum.chunk_indexes[chunk as usize], &mut buf);
            rows.clear();
            // SAFETY: `rows` is cleared before `b` goes.
            let b: &[u8] = unsafe { std::slice::from_raw_parts(b.as_ptr(), b.len()) };
            for (k, (c, fields, at)) in want.iter().enumerate() {
                rows.clear();
                while next[k] < at.len() && at[next[k]].0 == chunk { rows.push(message(b, at[next[k]].1 as usize)); next[k] += 1; }
                if rows.is_empty() { continue; }
                for (j, o) in out[k].0.iter_mut().enumerate() { o.extend(rows.iter().map(|r| i64::from_le_bytes(r[j * 8..j * 8 + 8].try_into().unwrap()))); }
                let mut slow = vec![];
                let mut place = c.others.len() * 8;
                let mut first = None;
                for (f, p) in c.parts.iter().enumerate() {
                    if p.2.w == 0 && first.is_none() { first = Some((f, place)); }
                    if first.is_none() {
                        for (n, w) in fields.iter().enumerate() { if *w == f {
                            let g = &mut out[k].1[n];
                            if p.2.kids.is_empty() { match p.2.w { 1 => pick::<1>(g, &rows, place), 2 => pick::<2>(g, &rows, place), 4 => pick::<4>(g, &rows, place), _ => pick::<8>(g, &rows, place) } } else { for r in &rows { g.eat(r, &mut place.clone()); } }
                        } }
                        place += p.2.w;
                    } else { for (n, w) in fields.iter().enumerate() { if *w == f { slow.push((f, n)); } } }
                }
                let Some((f0, place)) = first else { continue };
                if slow.is_empty() { continue; }
                for r in &rows {
                    let (mut at, mut f) = (place, f0);
                    for (want, n) in &slow { while f < *want { skip(&c.parts[f].2, r, &mut at); f += 1; } out[k].1[*n].eat(r, &mut at); f += 1; }
                }
            }
        }
        out.into_iter().map(|(c, g)| (c, g.into_iter().map(Grow::done).collect())).collect()
    }

    fn places(&self, c: &Chan) -> (Vec<i64>, Vec<(u32, u32)>) {
        let n: usize = (0..self.sum.chunk_indexes.len()).map(|k| self.index(k, c.id).len()).sum();
        let (mut t, mut p) = (Vec::with_capacity(n), Vec::with_capacity(n));
        for k in 0..self.sum.chunk_indexes.len() { for e in self.index(k, c.id) { t.push(time(e)); p.push((k as u32, place(e))); } }
        (t, p)
    }

    fn find(&self, path: &str, field: &str) -> Option<(&Chan, Vec<usize>)> {
        self.chans.iter().filter(|c| !c.layout && c.path == path).find_map(|c| { let f: Vec<usize> = parts(c, field); (!f.is_empty()).then_some((c, f)) })
    }

    /// The last message at or before a moment: its chunk, its number there, its place and its time. Only by `log_time`.
    fn last(&self, c: &Chan, at: i64) -> Option<(usize, usize, i64)> {
        let mut k = c.chunks.partition_point(|k| self.sum.chunk_indexes[*k as usize].message_start_time as i64 <= at);
        while k > 0 {
            k -= 1;
            let ix = self.index(c.chunks[k] as usize, c.id);
            let n = ix.partition_point(|e| time(e) <= at);
            if n > 0 { return Some((c.chunks[k] as usize, n - 1, time(&ix[n - 1]))); }
        }
        None
    }

    /// One message, unpacking its chunk only as far as needed.
    fn one<'a>(&'a self, chunk: usize, place: usize, buf: &'a mut Vec<u8>) -> &'a [u8] {
        let c = &self.sum.chunk_indexes[chunk];
        if c.compression.is_empty() { return message(self.packed(c), place); }
        let mut done = (0, 0);
        self.more(c, buf, &mut done, place + 9);
        let len = u64::from_le_bytes(buf[place + 1..place + 9].try_into().unwrap()) as usize;
        self.more(c, buf, &mut done, place + 9 + len);
        message(buf, place)
    }
}

fn parts(c: &Chan, field: &str) -> Vec<usize> { let mut f: Vec<usize> = (0..c.parts.len()).filter(|i| c.parts[*i].0 == field).collect(); f.sort_by_key(|i| c.parts[*i].1); f }
fn time(e: &[u8; 16]) -> i64 { i64::from_le_bytes(e[..8].try_into().unwrap()) }
fn place(e: &[u8; 16]) -> u32 { u32::from_le_bytes(e[8..12].try_into().unwrap()) }
fn message(b: &[u8], at: usize) -> &[u8] { let n = u64::from_le_bytes(b[at + 1..at + 9].try_into().unwrap()) as usize; &b[at + HEAD..at + 9 + n] }
fn pick<const W: usize>(g: &mut Grow, rows: &[&[u8]], at: usize) { g.n += rows.len(); g.data.extend(rows.iter().flat_map(|r| <[u8; W]>::try_from(&r[at..at + W]).unwrap())); }

impl File {
    pub fn prepare(&mut self) { for c in &mut self.chans { c.chunks = (0..self.sum.chunk_indexes.len()).filter(|k| self.sum.chunk_indexes[*k].message_index_offsets.contains_key(&c.id)).map(|k| k as u32).collect(); } }

    pub fn field(&self, path: &str, field: &str) -> Vec<ArrayRef> {
        let Some((c, f)) = self.find(path, field) else { return vec![] };
        self.gather(&[(c, f, self.places(c).1)]).remove(0).1
    }

    pub fn everything(&self) -> usize {
        let mut buf = self.buf.borrow_mut();
        let mut n = 0;
        for c in &self.sum.chunk_indexes {
            let b = self.unpack(c, &mut buf);
            let mut at = 0;
            while at < b.len() { let len = u64::from_le_bytes(b[at + 1..at + 9].try_into().unwrap()) as usize; if b[at] == 5 { std::hint::black_box(message(b, at)); n += 1; } at += 9 + len; }
        }
        n
    }

    pub fn moment(&self, path: &str, field: &str, clock: &str, at: i64) -> Option<(i64, Vec<ArrayRef>)> {
        let (c, f) = self.find(path, field)?;
        assert!(c.still || c.clock == clock);
        let (chunk, n, t) = self.last(c, if c.still { i64::MAX } else { at })?;
        let mut buf = self.buf.borrow_mut();
        let b = self.one(chunk, place(&self.index(chunk, c.id)[n]) as usize, &mut buf);
        let mut out: Vec<Option<ArrayRef>> = vec![None; f.len()];
        let (mut at, mut left) = (c.others.len() * 8, f.len());
        for (k, p) in c.parts.iter().enumerate() {
            if left == 0 { break; }
            if let Some(j) = f.iter().position(|x| *x == k) { let mut g = Grow::new(&p.2, 1); g.eat(b, &mut at); out[j] = Some(g.done()); left -= 1; } else { skip(&p.2, b, &mut at); }
        }
        Some((t, out.into_iter().map(|x| x.unwrap()).collect()))
    }

    pub fn clip(&self, path: &str, clock: &str, at: i64) -> Vec<ArrayRef> {
        let (Some((m, _)), Some((c, f))) = (self.find(path, crate::MARK), self.find(path, crate::FRAME)) else { return vec![] };
        let mut want = vec![];
        if m.clock == clock && c.clock == clock {
            let Some((_, _, from)) = self.last(m, at) else { return vec![] };
            for k in &c.chunks {
                let x = &self.sum.chunk_indexes[*k as usize];
                if x.message_start_time as i64 > at { break; }
                if (x.message_end_time as i64) < from { continue; }
                for e in self.index(*k as usize, c.id) { if (from..=at).contains(&time(e)) { want.push((*k, place(e))); } }
            }
        } else {
            // Only `log_time` is in the index, so any other clock means reading that clock out of every message.
            let read = |c: &Chan| -> Option<(Vec<i64>, Vec<(u32, u32)>)> { let j = c.others.iter().position(|x| x == clock)?; let p = self.places(c).1; Some((self.gather(&[(c, vec![], p.clone())]).remove(0).0.swap_remove(j), p)) };
            let (Some((mt, _)), Some((ct, p))) = (read(m), read(c)) else { return vec![] };
            let Some(from) = mt.iter().copied().filter(|t| *t <= at).max() else { return vec![] };
            let mut rows: Vec<usize> = (0..ct.len()).filter(|i| (from..=at).contains(&ct[*i])).collect();
            rows.sort_by_key(|i| ct[*i]);
            assert!(rows.is_sorted());
            want.extend(rows.iter().map(|i| p[*i]));
        }
        self.gather(&[(c, f, want)]).remove(0).1
    }

    pub fn table(&self, q: &Ask) -> Answer {
        let c: Vec<&Chan> = self.chans.iter().filter(|c| !c.layout && q.paths.contains(&c.path) && (c.still || c.clock == q.clock || c.others.contains(&q.clock))).collect();
        assert!(c.iter().all(|c| c.still || c.clock == q.clock));
        let at: Vec<(Vec<i64>, Vec<(u32, u32)>)> = c.iter().map(|c| self.places(c)).collect();
        let (times, mut maps) = line_up(&c.iter().zip(&at).map(|(c, a)| ((!c.still).then_some(&a.0[..]), a.1.len())).collect::<Vec<_>>(), q);
        let want: Vec<(&Chan, Vec<usize>, Vec<(u32, u32)>)> = c.iter().zip(at).zip(&mut maps).map(|((c, a), m)| { let p = match needed(m, a.1.len()) { Some(rows) => rows.iter().map(|r| a.1[*r as usize]).collect(), None => a.1 }; (*c, (0..c.parts.len()).collect(), p) }).collect();
        let got = self.gather(&want);
        Answer { times, pieces: c.iter().zip(maps).zip(got).map(|((c, rows), g)| Piece { path: c.path.clone(), rows, fields: fields(c, g.1) }).collect() }
    }

    pub fn all(&self) -> Vec<Table> {
        self.chans.iter().map(|c| {
            let (t, p) = self.places(c);
            let rows = p.len();
            let (others, a) = self.gather(&[(c, (0..c.parts.len()).collect(), p)]).remove(0);
            Table { path: c.path.clone(), layout: c.layout, still: c.still, clocks: if c.still { vec![] } else { std::iter::once((c.clock.clone(), t)).chain(c.others.iter().cloned().zip(others)).collect() }, fields: fields(c, a), rows }
        }).collect()
    }
}

fn fields(c: &Chan, a: Vec<ArrayRef>) -> Vec<(String, Vec<ArrayRef>)> {
    let mut out: Vec<(String, Vec<ArrayRef>)> = vec![];
    for ((n, _, _), a) in c.parts.iter().zip(a) { match out.iter_mut().rev().find(|o| o.0 == *n) { Some(o) => o.1.push(a), None => out.push((n.clone(), vec![a])) } }
    out
}
