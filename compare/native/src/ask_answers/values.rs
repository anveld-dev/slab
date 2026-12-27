//! `rerun-native values`: everything in an `.rrd`, one chunk after another, as `slab dump` writes it.
//!
//! A chunk is a byte that says if it's a saved screen layout, then the app, the recording and the path, how many
//! clocks it has and how many columns. Each column is a name, a unit, an archetype, a component type, and its values.
use super::{Res, plain, say};
use arrow::array::{Array, AsArray as _, RecordBatch};
use arrow::datatypes::DataType;
use re_chunk::Chunk;
use re_log_encoding::Decoder;
use re_log_msg::LogMsg;
use re_log_types::StoreId;
use std::{fs::File, io::{BufReader, BufWriter, Write}};

struct Head { layout: bool, app: String, recording: String, path: String }

struct Column { name: String, unit: &'static str, archetype: String, kind: String, values: Vec<u8> }

pub fn write(path: &str, to: &str, how: &str) -> Res<()> {
    let mut out = BufWriter::new(File::create(to).map_err(say(to))?);
    let mut n = 0;
    let mut one = |h: Head, b: RecordBatch| -> Res<()> { n += 1; out.write_all(&chunk(&h, &b)?).map_err(say(to)) };
    match how {
        "front" => front(path, &mut one)?,
        "index" => index(path, &mut one)?,
        "raw" => raw(path, &mut one)?,
        _ => return Err(format!("don't know how to read by \"{how}\"")),
    }
    out.flush().map_err(say(to))?;
    println!("{n} chunks");
    Ok(())
}

type Each<'a> = &'a mut dyn FnMut(Head, RecordBatch) -> Res<()>;

fn head(id: &StoreId, c: &Chunk) -> Head {
    Head { layout: id.is_blueprint(), app: id.application_id().to_string(), recording: id.recording_id().to_string(), path: c.entity_path().to_string() }
}

/// Rerun's decoder brings chunks from older versions up to date.
fn front(path: &str, each: Each<'_>) -> Res<()> {
    for m in Decoder::<LogMsg>::decode_lazy(BufReader::new(File::open(path).map_err(say(path))?)) {
        if let LogMsg::ArrowMsg(id, a) = m.map_err(say(path))? {
            let c = Chunk::from_arrow_msg(&a).map_err(say(path))?;
            each(head(&id, &c), c.to_record_batch().map_err(say(path))?)?;
        }
    }
    Ok(())
}

/// Finds every chunk by the index at the end of the file.
fn index(path: &str, each: Each<'_>) -> Res<()> {
    use futures::executor::block_on;
    use re_chunk_index::ChunkProvider as _;
    let open = || File::open(path).map_err(say(path));
    let footer = block_on(re_log_encoding::read_rrd_footer(&open()?)).map_err(say(path))?.ok_or(format!("{path} has no index"))?;
    // They come in another order every time.
    let mut stores: Vec<_> = footer.manifests.into_iter().collect();
    stores.sort_by(|a, b| a.0.cmp(&b.0));
    for (id, m) in stores {
        let s = re_log_encoding::RrdChunkProvider::from_reader(open()?, path, std::sync::Arc::new(m)).map_err(say(path))?;
        for c in s.manifest().col_chunk_ids() {
            for c in block_on(s.load_chunks(&[*c])).map_err(say(path))? { each(head(&id, &c), c.to_record_batch().map_err(say(path))?)?; }
        }
    }
    Ok(())
}

// ---- As stored, without Rerun's code ----

/// One field of a protobuf message: its number, and either a number or some bytes.
enum Part<'a> { Number(u64), Bytes(&'a [u8]) }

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

fn parts(b: &[u8]) -> Res<Vec<(u64, Part<'_>)>> {
    let (mut out, mut at) = (vec![], 0);
    while at < b.len() {
        let tag = varint(b, &mut at)?;
        let part = match tag & 7 {
            0 => Part::Number(varint(b, &mut at)?),
            k @ (1 | 2 | 5) => {
                let n = match k { 1 => 8, 5 => 4, _ => varint(b, &mut at)? as usize };
                let x = at.checked_add(n).and_then(|z| b.get(at..z)).ok_or("a message is cut off")?;
                at += n;
                Part::Bytes(x)
            }
            k => return Err(format!("a field of kind {k}")),
        };
        out.push((tag >> 3, part));
    }
    Ok(out)
}

/// The last one counts, as protobuf says.
fn number(p: &[(u64, Part<'_>)], k: u64) -> u64 { p.iter().rev().find_map(|(i, x)| if let (true, Part::Number(v)) = (*i == k, x) { Some(*v) } else { None }).unwrap_or(0) }

fn part<'a>(p: &[(u64, Part<'a>)], k: u64) -> Option<&'a [u8]> { p.iter().rev().find_map(|(i, x)| if let (true, Part::Bytes(v)) = (*i == k, x) { Some(*v) } else { None }) }

fn words(b: Option<&[u8]>) -> Res<String> { String::from_utf8(b.unwrap_or_default().to_vec()).map_err(|e| e.to_string()) }

/// Walks the frames: a kind and a length in 8 bytes each, then the message. Kind 2 is a chunk, and 0 ends it.
fn raw(path: &str, each: Each<'_>) -> Res<()> {
    let b = std::fs::read(path).map_err(say(path))?;
    if !b.starts_with(b"RRF2") { return Err(format!("{path} isn't an .rrd of version 2")); }
    let eight = |at: usize| u64::from_le_bytes(b[at..at + 8].try_into().unwrap());
    let mut at = 12;
    while at + 16 <= b.len() {
        let (kind, size) = (eight(at), eight(at + 8) as usize);
        if kind == 0 || kind > 3 { break; }
        let from = at + 16;
        let to = from.checked_add(size).filter(|z| *z <= b.len()).ok_or(format!("{path} is cut off at byte {at}"))?;
        at = to;
        if kind == 2 { let (h, t) = stored(&b[from..to]).map_err(say(path))?; each(h, t)?; }
    }
    Ok(())
}

fn stored(b: &[u8]) -> Res<(Head, RecordBatch)> {
    let m = parts(b)?;
    let id = parts(part(&m, 1).ok_or("a chunk of no recording")?)?;
    let app = match part(&id, 3) { Some(x) => words(part(&parts(x)?, 1))?, None => String::new() };
    let data = part(&m, 5).unwrap_or_default();
    let data = if number(&m, 2) == 2 { lz4::block::decompress(data, Some(number(&m, 3) as i32)).map_err(say("LZ4"))? } else { data.to_vec() };
    let r = arrow::ipc::reader::StreamReader::try_new(&data[..], None).map_err(say("Arrow"))?;
    let schema = r.schema();
    let all = r.collect::<Result<Vec<_>, _>>().map_err(say("Arrow"))?;
    let t = arrow::compute::concat_batches(&schema, &all).map_err(say("Arrow"))?;
    let path = schema.metadata().get("rerun:entity_path").ok_or("a chunk with no path")?.clone();
    Ok((Head { layout: number(&id, 1) == 2, app, recording: words(part(&id, 2))?, path }, t))
}

// ---- Writing ----

fn text(s: &str, out: &mut Vec<u8>) { out.extend_from_slice(&(s.len() as u32).to_le_bytes()); out.extend_from_slice(s.as_bytes()); }

fn chunk(h: &Head, b: &RecordBatch) -> Res<Vec<u8>> {
    let (mut clocks, mut ids, mut fields) = (vec![], vec![], vec![]);
    for (f, col) in b.schema().fields().iter().zip(b.columns()) {
        let note = |k: &str| f.metadata().get(k).cloned();
        let kind = note("rerun:kind").unwrap_or_default();
        if kind == "control" { ids.extend(row_ids(&**col)?); continue; }
        let is_clock = kind == "index";
        let unit = match f.data_type() { _ if !is_clock => "", t if t.is_integer() => "count", DataType::Duration(_) => "ns", _ => "unix ns" };
        let mut values = vec![];
        plain(&**col, &mut values).map_err(say(&format!("{} {}", h.path, f.name())))?;
        let name = note(if is_clock { "rerun:index_name" } else { "rerun:component" }).unwrap_or_else(|| f.name().clone());
        let c = Column { name, unit, archetype: note("rerun:archetype").unwrap_or_default(), kind: note("rerun:component_type").unwrap_or_default(), values };
        if is_clock { clocks.push(c) } else { fields.push(c) }
    }
    let mut out = vec![h.layout as u8];
    for s in [&h.app, &h.recording, &h.path] { text(s, &mut out); }
    out.extend_from_slice(&(clocks.len() as u32).to_le_bytes());
    out.extend_from_slice(&((clocks.len() + ids.len() + fields.len()) as u32).to_le_bytes());
    for c in clocks.iter().chain(&ids).chain(&fields) {
        for s in [&c.name, c.unit, &c.archetype, &c.kind] { text(s, &mut out); }
        out.extend_from_slice(&(c.values.len() as u64).to_le_bytes());
        out.extend_from_slice(&c.values);
    }
    Ok(out)
}

/// A row's ID is a time and a counter, stored with their highest bytes first. We keep them as two columns of numbers.
fn row_ids(col: &dyn Array) -> Res<Vec<Column>> {
    let b = col.as_fixed_size_binary_opt().filter(|b| b.value_length() == 16).ok_or(format!("row IDs of {}", col.data_type()))?;
    let half = |name: &str, from: usize| {
        let mut values = (b.len() as u64).to_le_bytes().to_vec();
        values.resize(8 + b.len(), 1);
        for i in 0..b.len() { values.extend(b.value(i)[from..from + 8].iter().rev()); }
        Column { name: name.into(), unit: "", archetype: String::new(), kind: String::new(), values }
    };
    Ok(vec![half("row time", 0), half("row count", 8)])
}
