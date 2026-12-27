//! `trips-chunks`: every chunk of an `.rrd`, and its indexes.
use super::{Out, sum};
use crate::ask_answers::{Res, plain, say};
use arrow::array::{Array, AsArray as _, RecordBatch};
use arrow::datatypes::{DataType, Field, Schema, UnionMode};
use re_log_encoding::Decoder;
use re_log_msg::LogMsg;
use std::{collections::HashMap, fs::File, io::BufReader, sync::Mutex, sync::atomic::{AtomicUsize, Ordering}};

/// A row's own ID, or a clock, or a value.
const CONTROL: &str = "control";
const INDEX: &str = "index";
/// We store longer chunks as two.
const MOST_ROWS: usize = 1 << 20;
const THREADS: usize = 4;

pub struct Chunk { store: Vec<u8>, layout: bool, app: String, recording: String, still: u64, pub table: RecordBatch }

pub fn write(path: &str, to: &str, how: &str) -> Res<()> {
    let by_row = match how { "rows" => true, "whole" | "reader" => false, _ => return Err(format!("don't know how to read by \"{how}\"")) };
    let (made, indexes) = if how == "reader" {
        let l = as_read(path)?;
        (side_by_side(l.len(), |i| chunk(&l[i], by_row))?, vec![])
    } else {
        let file = std::fs::read(path).map_err(say(path))?;
        let l = frames(&file).map_err(say(path))?;
        (side_by_side(l.len(), |i| chunk(&stored(l[i])?, by_row))?, indexes(&file).map_err(say(path))?)
    };
    println!("{} chunks", made.len());
    std::fs::write(to, [made.concat(), indexes].concat()).map_err(say(to))
}

/// Does `n` things on a few threads, and gives back what came out in order.
fn side_by_side(n: usize, f: impl Fn(usize) -> Res<Vec<u8>> + Sync) -> Res<Vec<Vec<u8>>> {
    let next = AtomicUsize::new(0);
    let done: Vec<Mutex<Res<Vec<u8>>>> = (0..n).map(|_| Mutex::new(Ok(vec![]))).collect();
    std::thread::scope(|s| {
        for _ in 0..THREADS.min(n) {
            s.spawn(|| loop {
                let i = next.fetch_add(1, Ordering::Relaxed);
                if i >= n { break; }
                *done[i].lock().unwrap() = f(i);
            });
        }
    });
    done.into_iter().map(|x| x.into_inner().unwrap()).collect()
}

// ---- Reading what's stored, without Rerun's code ----

fn varint(b: &[u8], at: &mut usize) -> Res<u64> {
    let mut v = 0u64;
    for shift in (0..64).step_by(7) {
        let x = *b.get(*at).ok_or("a number is cut off")?;
        *at += 1;
        v |= u64::from(x & 127) << shift;
        if x < 128 { return Ok(v); }
    }
    Err("a number that never ends".into())
}

/// The fields of a protobuf message: their numbers, and a whole number or some bytes for each.
struct Message<'a>(Vec<(u64, u64, &'a [u8])>);

impl<'a> Message<'a> {
    fn of(b: &'a [u8]) -> Res<Self> {
        let (mut out, mut at) = (vec![], 0);
        while at < b.len() {
            let tag = varint(b, &mut at)?;
            let n = match tag & 7 {
                0 => { out.push((tag >> 3, varint(b, &mut at)?, &b[..0])); continue; }
                1 => 8,
                2 => varint(b, &mut at)? as usize,
                5 => 4,
                k => return Err(format!("a field of kind {k}")),
            };
            let end = at.checked_add(n).filter(|z| *z <= b.len()).ok_or("a message is cut off")?;
            out.push((tag >> 3, 0, &b[at..end]));
            at = end;
        }
        Ok(Self(out))
    }

    /// The last one counts, as protobuf says.
    fn number(&self, k: u64) -> u64 { self.0.iter().rev().find(|x| x.0 == k).map_or(0, |x| x.1) }
    fn bytes(&self, k: u64) -> &'a [u8] { self.0.iter().rev().find(|x| x.0 == k).map_or(&[], |x| x.2) }
    fn words(&self, k: u64) -> Res<String> { String::from_utf8(self.bytes(k).to_vec()).map_err(|e| e.to_string()) }
}

/// The bodies of all chunks: frames of kind 2. A frame is a kind and a length in 8 bytes each, then the body.
pub fn frames(b: &[u8]) -> Res<Vec<&[u8]>> {
    if !b.starts_with(b"RRF2") { return Err("not an .rrd of version 2".into()); }
    let eight = |at: usize| u64::from_le_bytes(b[at..at + 8].try_into().unwrap());
    let (mut out, mut at) = (vec![], 12);
    while at + 16 <= b.len() {
        let (kind, size) = (eight(at), eight(at + 8) as usize);
        if kind == 0 || kind > 3 { break; }
        let end = size.checked_add(at + 16).filter(|z| *z <= b.len()).ok_or(format!("cut off at byte {at}"))?;
        if kind == 2 { out.push(&b[at + 16..end]); }
        at = end;
    }
    Ok(out)
}

fn table(b: &[u8]) -> Res<RecordBatch> {
    let r = arrow::ipc::reader::StreamReader::try_new(b, None).map_err(say("Arrow"))?;
    let schema = r.schema();
    let all = r.collect::<Result<Vec<_>, _>>().map_err(say("Arrow"))?;
    arrow::compute::concat_batches(&schema, &all).map_err(say("Arrow"))
}

fn unpacked(b: &[u8], packing: u64, size: u64) -> Res<Vec<u8>> {
    if packing == 2 { lz4::block::decompress(b, Some(size as i32)).map_err(say("LZ4")) } else { Ok(b.to_vec()) }
}

pub fn stored(b: &[u8]) -> Res<Chunk> {
    let m = Message::of(b)?;
    let id = Message::of(m.bytes(1))?;
    let table = table(&unpacked(m.bytes(5), m.number(2), m.number(3))?)?;
    Ok(Chunk { store: m.bytes(1).to_vec(), layout: id.number(1) == 2, app: Message::of(id.bytes(3))?.words(1)?, recording: id.words(2)?, still: m.number(7), table })
}

/// The indexes at the end of a file: for each recording the fingerprint of its columns, those columns, and a table.
fn indexes(b: &[u8]) -> Res<Vec<u8>> {
    let mut out = Out::default();
    let n = b.len();
    if n < 32 || &b[n - 12..n - 4] != b"RRF2FOOT" { return Ok(out.0); }
    let eight = |at: usize| u64::from_le_bytes(b[at..at + 8].try_into().unwrap()) as usize;
    let (at, size) = (eight(n - 32), eight(n - 24));
    let end = at.checked_add(size).filter(|z| *z <= n).ok_or("the index is somewhere else")?;
    for (_, _, m) in Message::of(&b[at..end])?.0 {
        let m = Message::of(m)?;
        let part = Message::of(m.bytes(4))?;
        let columns = arrow::ipc::reader::StreamReader::try_new(Message::of(m.bytes(2))?.bytes(1), None).map_err(say("Arrow"))?.schema();
        out.byte(2);
        out.bytes(m.bytes(1));
        out.bytes(m.bytes(3));
        out.count(columns.fields().len());
        for f in columns.fields() { field(f, &mut out); }
        let t = table(&unpacked(part.bytes(2), part.number(3), part.number(4))?)?;
        out.long(t.num_rows() as u64);
        columns_of(&t, false, &mut out)?;
    }
    Ok(out.0)
}

// ---- As Rerun reads it ----

fn as_read(path: &str) -> Res<Vec<Chunk>> {
    let mut out = vec![];
    for m in Decoder::<LogMsg>::decode_lazy(BufReader::new(File::open(path).map_err(say(path))?)) {
        let LogMsg::ArrowMsg(id, a) = m.map_err(say(path))? else { continue };
        let b: RecordBatch = re_chunk::Chunk::from_arrow_msg(&a).and_then(|c| c.to_record_batch()).map_err(say(path))?.into();
        let half = b.num_rows() / 2;
        let parts = if b.num_rows() > MOST_ROWS { vec![b.slice(0, half), b.slice(half, b.num_rows() - half)] } else { vec![b] };
        out.extend(parts.into_iter().map(|table| Chunk { store: vec![], layout: id.is_blueprint(), app: id.application_id().to_string(), recording: id.recording_id().to_string(), still: 0, table }));
    }
    Ok(out)
}

// ---- Writing it down ----

fn chunk(c: &Chunk, by_row: bool) -> Res<Vec<u8>> {
    let mut out = Out::default();
    let notes = c.table.schema_ref().metadata();
    out.byte(1);
    out.bytes(&c.store);
    out.byte(c.layout as u8);
    for s in [&c.app, &c.recording, notes.get("rerun:entity_path").ok_or("a chunk with no path")?] { out.text(s); }
    out.long(c.still);
    out.long(c.table.num_rows() as u64);
    out.notes(notes.iter());
    columns_of(&c.table, by_row, &mut out)?;
    Ok(out.0)
}

/// Every column: its field, a byte per row that says if there's a value, sums, and for clocks and rows' IDs the bytes too.
fn columns_of(t: &RecordBatch, by_row: bool, out: &mut Out) -> Res<()> {
    let schema: &Schema = t.schema_ref();
    out.count(t.num_columns());
    let mut buffer = vec![];
    for (f, col) in schema.fields().iter().zip(t.columns()) {
        field(f, out);
        let bad = say(f.name());
        let there = col.logical_nulls();
        out.0.extend((0..col.len()).map(|i| there.as_ref().is_none_or(|n| n.is_valid(i)) as u8));
        if by_row {
            sums(&**col, &mut buffer, out).map_err(bad)?;
        } else {
            buffer.clear();
            plain(&**col, &mut buffer).map_err(bad)?;
            out.sum(&buffer);
        }
        match f.metadata().get("rerun:kind").map(String::as_str) {
            Some(CONTROL) => {
                let ids = col.as_fixed_size_binary_opt().filter(|b| b.value_length() == 16).ok_or(format!("row IDs of {}", col.data_type()))?;
                out.byte(16);
                for i in 0..ids.len() { out.0.extend_from_slice(ids.value(i)); }
            }
            Some(INDEX) => {
                let times = arrow::compute::cast(col, &DataType::Int64).map_err(say(f.name()))?;
                let times = times.as_primitive::<arrow::datatypes::Int64Type>();
                out.byte(8);
                for i in 0..times.len() { out.long(if times.is_null(i) { 0 } else { times.value(i) as u64 }); }
            }
            _ => out.byte(0),
        }
    }
    Ok(())
}

/// A sum of every value on its own.
fn sums(col: &dyn Array, buffer: &mut Vec<u8>, out: &mut Out) -> Res<()> {
    // Unpacks views and repeated values once and not for every row.
    let simple = match col.data_type() { DataType::Dictionary(_, t) => Some(arrow::compute::cast(col, t).map_err(|e| e.to_string())?), _ => None };
    let col = simple.as_deref().unwrap_or(col);
    for i in 0..col.len() {
        buffer.clear();
        plain(&*col.slice(i, 1), buffer)?;
        out.0.extend_from_slice(&sum(buffer));
    }
    Ok(())
}

/// A field all the way down: its name, its type, the type that counts its repeated values if it has them, whether it
/// can be null, its notes, and the fields inside it. A type with fields inside is only said without them.
fn field(f: &Field, out: &mut Out) {
    let (t, by) = match f.data_type() { DataType::Dictionary(k, v) => (&**v, k.to_string()), t => (t, String::new()) };
    let (name, kids) = kind(t);
    out.text(f.name());
    out.text(&name);
    out.text(&by);
    out.byte(f.is_nullable() as u8);
    let notes: &HashMap<String, String> = f.metadata();
    out.notes(notes.iter());
    out.count(kids.len());
    for k in kids { field(k, out); }
}

fn kind(t: &DataType) -> (String, Vec<&Field>) {
    match t {
        DataType::List(f) => ("list".into(), vec![f]),
        DataType::LargeList(f) => ("large list".into(), vec![f]),
        DataType::ListView(f) => ("list view".into(), vec![f]),
        DataType::LargeListView(f) => ("large list view".into(), vec![f]),
        DataType::FixedSizeList(f, n) => (format!("list of {n}"), vec![f]),
        DataType::Map(f, sorted) => (if *sorted { "sorted map" } else { "map" }.into(), vec![f]),
        DataType::Struct(l) => ("struct".into(), l.iter().map(|f| &**f).collect()),
        DataType::Union(l, mode) => {
            let codes: Vec<i8> = l.iter().map(|x| x.0).collect();
            (format!("{} union {codes:?}", match mode { UnionMode::Dense => "dense", UnionMode::Sparse => "sparse" }), l.iter().map(|x| &**x.1).collect())
        }
        t => (t.to_string(), vec![]),
    }
}
