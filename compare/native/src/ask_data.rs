//! Commands for `compare/src/data*.blood`: makes the files that everything else is measured and checked with.
//!
//!     rerun-native data flight LOG.bin OUT.rrd ID        a flight log, logged with Rerun's own library, 4,096 rows at a time.
//!                                                        LOG.bin is from `bench data`, see `record.rs`. Prints the values
//!     rerun-native data film VIDEO.mp4 OUT.rrd ID        a video as a stream of frames. Prints the frames and keyframes
//!     rerun-native data what FILE.rrd                    what can be asked of a recording, one thing a line, with tabs:
//!                                                          recording APP ID
//!                                                          clock     NAME FIRST LAST
//!                                                          field     PATH FIELD CLOCK...    (no clocks if it never changes)
//!                                                          empty     PATH FIELD             (there's never a value in it)
//!                                                          video     PATH CLOCK TIME...     (every frame, in order)
//!     rerun-native data big FOLDER a|b|c                 1.7 GB of made-up cameras, motion and lidar. `b` has one late
//!                                                        value changed, and every `log_time`, which is new each time.
//!                                                        `c` has other numbers altogether
//!     rerun-native data small OUT.rrd SECONDS            a live program that logs one sample per call. Prints the steps
//!     rerun-native data late IN.rrd OUT.rrd              a copy with one late value changed. Prints which
//!     rerun-native data longer IN.mcap OUT.mcap GB       the same messages again and again, each time a bit later
//!     rerun-native data grow IN.mcap OUT.mcap REPEATS    the same, in order of time and compressed as MCAP usually is
use crate::*;
use arrow::array::{Array, ArrayRef, AsArray, ListArray};
use arrow::datatypes::DataType;
use re_chunk::TimeColumn;
use re_log_types::TimeCell;
use re_sdk::{RecordingStream, RecordingStreamBuilder};
use re_sdk_types::{archetypes, components::VideoCodec};
use re_types_core::{ComponentDescriptor, SerializedComponentColumn};
use std::collections::{BTreeMap, HashMap};
use std::io::BufWriter;

/// Runs the command, or says it isn't one of these.
pub fn main(a: &[String]) -> bool {
    if a[0] != "data" { return false; }
    let a: Vec<&str> = a[1..].iter().map(|x| x.as_str()).collect();
    match a[..] {
        ["flight", log, out, id] => flight(log, out, id),
        ["film", mp4, out, id] => film(mp4, out, id),
        ["what", rrd] => what(rrd),
        ["big", folder, which] => big(folder, which),
        ["small", out, seconds] => small(out, seconds.parse().unwrap()),
        ["late", from, out] => late(from, out),
        ["longer", from, out, gb] => longer(from, out, gb.parse().unwrap()),
        ["grow", from, out, repeats] => grow(from, out, repeats.parse().unwrap()),
        _ => panic!("don't know data {a:?}, see the top of ask_data.rs"),
    }
    true
}

/// Rerun wants names that last as long as the program.
fn lasting(s: &str) -> &'static str { s.to_owned().leak() }

fn start(app: &str, id: &str, out: &str) -> RecordingStream { RecordingStreamBuilder::new(lasting(app)).recording_id(lasting(id)).save(out).unwrap() }

fn finish(rec: RecordingStream) { rec.flush_blocking().unwrap(); rec.disconnect(); }

// ---- Flight logs ----

const ROWS: usize = 4096;

/// Rerun wants a field to have one type everywhere, so its Python library turns every field into the type it first saw
/// under that name. The recordings on the page were made with it, and this does the same.
fn flight(log: &str, out: &str, id: &str) {
    let rec = start("bench", id, out);
    let mut values = 0;
    let mut types: HashMap<String, DataType> = HashMap::new();
    for s in record::parse(&std::fs::read(log).unwrap()) {
        let clock: Vec<i64> = s.cols[0].data.chunks_exact(8).map(|b| i64::from_le_bytes(b.try_into().unwrap())).collect();
        if s.cols.len() == 1 { continue; }
        let names: Vec<String> = s.cols[1..].iter().map(|c| c.name.replace('[', "_").replace(']', "")).collect();
        for (c, name) in s.cols[1..].iter().zip(&names) { types.entry(name.clone()).or_insert_with(|| TYPES[c.kind as usize].clone()); }
        for from in (0..s.rows).step_by(ROWS) {
            let to = (from + ROWS).min(s.rows);
            let columns = s.cols[1..].iter().zip(&names).map(|(c, name)| one_each(name, arrow::compute::cast(&values_of(c, from, to), &types[name]).unwrap()));
            rec.send_columns(s.path.as_str(), [TimeColumn::new_duration_nanos("t", clock[from..to].iter().copied())], columns).unwrap();
        }
        values += s.rows * (s.cols.len() - 1);
    }
    finish(rec);
    println!("{values}");
}

/// The types in a `LOG.bin`, by number. Yes and no are kept as small numbers.
const TYPES: [DataType; 11] = [DataType::Int64, DataType::Float64, DataType::Float32, DataType::Int32, DataType::Int16, DataType::Int8, DataType::UInt64, DataType::UInt32, DataType::UInt16, DataType::UInt8, DataType::UInt8];

fn values_of(c: &record::Column, from: usize, to: usize) -> ArrayRef {
    let kind = &TYPES[c.kind as usize];
    let w = kind.primitive_width().unwrap();
    let bytes = arrow::buffer::Buffer::from(&c.data[from * w..to * w]);
    arrow::array::make_array(arrow::array::ArrayData::builder(kind.clone()).len(to - from).add_buffer(bytes).build().unwrap())
}

/// A field with one value in every row.
fn one_each(name: &str, v: ArrayRef) -> SerializedComponentColumn {
    assert_eq!(v.null_count(), 0, "a value of {name} doesn't fit the type that name had first");
    let item = Arc::new(arrow::datatypes::Field::new_list_field(v.data_type().clone(), true));
    let ends = arrow::buffer::OffsetBuffer::from_repeated_length(1, v.len());
    SerializedComponentColumn { list_array: ListArray::new(item, ends, v, None), descriptor: ComponentDescriptor::partial(lasting(name)) }
}

// ---- Videos ----

/// Rerun wants what's inside the MP4 without its wrapping: for H.264 and H.265 with start codes, and with the settings
/// from the MP4's header in front of every keyframe.
fn film(mp4: &str, out: &str, id: &str) {
    let (file, bytes) = re_mp4::Mp4::read_file(mp4).unwrap();
    let track = file.tracks().values().find(|t| t.kind == Some(re_mp4::TrackKind::Video)).expect("no video in it");
    let setup = track.raw_codec_config(&file).expect("no settings in it");
    let name = track.codec_string(&file).unwrap();
    let (codec, wrap) = match name.split('.').next().unwrap() {
        "avc1" => (VideoCodec::H264, Some(h264_setup(&setup))),
        "hvc1" | "hev1" => (VideoCodec::H265, Some(h265_setup(&setup))),
        "av01" => (VideoCodec::AV1, None),
        "vp08" | "vp8" => (VideoCodec::VP8, None),
        "vp09" | "vp9" => (VideoCodec::VP9, None),
        other => panic!("don't know {other}"),
    };
    let frames: Vec<Vec<u8>> = track.samples.iter().map(|s| {
        let b = &bytes[s.byte_range()];
        match &wrap { Some((size, setup)) => with_start_codes(b, *size, if s.is_sync { setup } else { &[] }), None => b.to_vec() }
    }).collect();
    let times: Vec<i64> = track.samples.iter().map(|s| (s.composition_timestamp as i128 * 1_000_000_000 / s.timescale as i128) as i64).collect();
    assert!(times.windows(2).all(|t| t[0] < t[1]), "its frames aren't stored in the order they're shown");
    let rec = start("film", id, out);
    rec.log_static("/video", &archetypes::VideoStream::new(codec)).unwrap();
    let count = frames.len();
    let frames = archetypes::VideoStream::update_fields().with_many_sample(frames);
    rec.send_columns("/video", [TimeColumn::new_duration_nanos("time", times)], frames.columns_of_unit_batches().unwrap()).unwrap();
    finish(rec);
    println!("{count}\t{}", track.samples.iter().filter(|s| s.is_sync).count());
}

const START: [u8; 4] = [0, 0, 0, 1];

/// How many bytes a length takes, and the settings with start codes.
fn h264_setup(b: &[u8]) -> (usize, Vec<u8>) {
    let (mut at, mut out) = (6, vec![]);
    for _ in 0..b[5] & 31 { settings(b, &mut at, &mut out); }
    at += 1;
    for _ in 0..b[at - 1] { settings(b, &mut at, &mut out); }
    ((b[4] & 3) as usize + 1, out)
}

fn h265_setup(b: &[u8]) -> (usize, Vec<u8>) {
    let (mut at, mut out) = (23, vec![]);
    for _ in 0..b[22] {
        let n = u16::from_be_bytes([b[at + 1], b[at + 2]]);
        at += 3;
        for _ in 0..n { settings(b, &mut at, &mut out); }
    }
    ((b[21] & 3) as usize + 1, out)
}

fn settings(b: &[u8], at: &mut usize, out: &mut Vec<u8>) {
    let n = u16::from_be_bytes([b[*at], b[*at + 1]]) as usize;
    out.extend(START);
    out.extend(&b[*at + 2..*at + 2 + n]);
    *at += 2 + n;
}

fn with_start_codes(b: &[u8], size: usize, setup: &[u8]) -> Vec<u8> {
    let (mut at, mut out) = (0, setup.to_vec());
    while at < b.len() {
        let n = b[at..at + size].iter().fold(0, |n, x| n << 8 | *x as usize);
        out.extend(START);
        out.extend(&b[at + size..at + size + n]);
        at += size + n;
    }
    out
}

// ---- What's in a recording ----

fn what(path: &str) {
    let all: Vec<(StoreId, Source)> = open(path).into_iter().filter(|(id, _)| id.is_recording()).collect();
    assert_eq!(all.len(), 1, "{path} has {} recordings", all.len());
    let (id, s) = &all[0];
    println!("recording\t{}\t{}", id.application_id(), id.recording_id());
    let mut clocks: BTreeMap<String, (i64, i64, usize)> = BTreeMap::new();
    let mut fields: BTreeMap<(String, String), (bool, BTreeMap<String, i64>)> = BTreeMap::new();
    let mut videos: BTreeMap<(String, String), Vec<i64>> = BTreeMap::new();
    for chunk in block_on(s.load_chunks(s.manifest().col_chunk_ids())).unwrap() {
        let path = chunk.entity_path().to_string();
        for (name, t) in chunk.timelines().iter().filter(|(_, t)| !t.times_raw().is_empty()) {
            let (first, last) = (t.time_range().min().as_i64(), t.time_range().max().as_i64());
            let e = clocks.entry(name.to_string()).or_insert((first, last, 0));
            *e = (e.0.min(first), e.1.max(last), e.2 + t.times_raw().len());
        }
        for c in chunk.components().values() {
            let field = c.descriptor.component.to_string();
            let known = fields.entry((path.clone(), field.clone())).or_default();
            if c.list_array.null_count() == c.list_array.len() { continue; }
            known.0 = true;
            for (name, t) in chunk.timelines() {
                let first = t.times_raw().iter().enumerate().filter(|(i, _)| c.list_array.is_valid(*i)).map(|(_, t)| *t).min();
                if let Some(first) = first { known.1.entry(name.to_string()).and_modify(|x| *x = first.min(*x)).or_insert(first); }
            }
            if field != FRAME { continue; }
            for (name, t) in chunk.timelines() { videos.entry((path.clone(), name.to_string())).or_default().extend(t.times_raw()); }
        }
    }
    for (name, (first, last, rows)) in clocks { println!("clock\t{name}\t{first}\t{last}\t{rows}"); }
    for ((path, field), (some, clocks)) in fields { println!("{}\t{path}\t{field}{}", if some { "field" } else { "empty" }, clocks.iter().map(|(c, first)| format!("\t{c}\t{first}")).collect::<String>()); }
    for ((path, clock), mut t) in videos { t.sort(); println!("video\t{path}\t{clock}{}", t.iter().map(|t| format!("\t{t}")).collect::<String>()); }
}

// ---- Made-up recordings ----

/// Xorshift, for numbers that are the same every time.
struct Random(u64);
impl Random {
    fn next(&mut self) -> u64 { self.0 ^= self.0 << 13; self.0 ^= self.0 >> 7; self.0 ^= self.0 << 17; self.0.wrapping_mul(0x2545_F491_4F6C_DD1D) }
    fn bytes(&mut self, n: usize) -> Vec<u8> { let mut out = Vec::with_capacity(n + 8); while out.len() < n { out.extend(self.next().to_le_bytes()); } out.truncate(n); out }
    /// Between 0 and 1, but never 0.
    fn part(&mut self) -> f64 { ((self.next() >> 11) + 1) as f64 / (1u64 << 53) as f64 }
    /// Around 0, as noise usually is.
    fn noise(&mut self) -> f64 { (-2.0 * self.part().ln()).sqrt() * (std::f64::consts::TAU * self.part()).cos() }
}

fn big(folder: &str, which: &str) {
    const START_NS: i64 = 1_700_000_000_000_000_000;
    let (name, late, seed) = match which { "a" => ("big", false, 7), "b" => ("bigb", true, 7), "c" => ("bigc", false, 8), _ => panic!("a, b or c, not {which}") };
    let mut random = Random(seed);
    let rec = start("big", "big", &format!("{folder}/{name}.rrd"));
    let clocks = |step: i64, count: &'static str, from: i64, n: i64| [TimeColumn::new_timestamp_nanos_since_epoch("t", (from..from + n).map(|i| START_NS + i * step)), TimeColumn::new_sequence(count, from..from + n)];
    for part in 0..22 {
        for cam in 0..3 {
            let photos = archetypes::EncodedImage::update_fields().with_many_blob((0..200).map(|_| random.bytes(100_000))).with_many_media_type(vec!["image/jpeg"; 200]);
            rec.send_columns(format!("/cam{cam}"), clocks(33_333_333, "frame", part * 200, 200), photos.columns_of_unit_batches().unwrap()).unwrap();
        }
        for axis in ["x", "y", "z"] {
            let mut sum = 0.0;
            let mut v: Vec<f64> = (0..50_000).map(|_| { sum += random.noise(); sum }).collect();
            if late && part == 20 && axis == "y" { v[25_000] += 1.0; }
            rec.send_columns(format!("/imu/{axis}"), clocks(2_666_666, "sample", part * 50_000, 50_000), archetypes::Scalars::new(v).columns_of_unit_batches().unwrap()).unwrap();
        }
        for scan in 0..12 {
            let points: Vec<[f32; 3]> = (0..40_000).map(|_| std::array::from_fn(|_| random.noise() as f32)).collect();
            rec.set_time("t", TimeCell::from_timestamp_nanos_since_epoch(START_NS + (part * 12 + scan) * 500_000_000));
            rec.log("/lidar", &archetypes::Points3D::new(points)).unwrap();
        }
    }
    finish(rec);
}

/// Eight joints at 200 Hz, a pose at 50 Hz, and a line of text at 5 Hz.
fn small(out: &str, seconds: f64) {
    let rec = start("small", "small", out);
    let begun = Instant::now();
    let mut n = 0u32;
    loop {
        let now = begun.elapsed().as_secs_f64();
        if now >= seconds { break; }
        rec.set_time("t", TimeCell::from_duration_nanos((now * 1e9).round() as i64));
        for j in 0..8 { rec.log(format!("joint/{j}"), &archetypes::Scalars::single(((now * (j + 1) as f64).sin() * 1e4).round() / 1e4)).unwrap(); }
        if n % 4 == 0 { rec.log("base", &archetypes::Transform3D::from_translation([now as f32, now.cos() as f32, 0.0])).unwrap(); }
        if n % 40 == 0 { rec.log("log", &archetypes::TextLog::new(format!("step {n}")).with_level("INFO")).unwrap(); }
        n += 1;
        if let Some(rest) = std::time::Duration::from_secs_f64(n as f64 / 200.0).checked_sub(begun.elapsed()) { std::thread::sleep(rest); }
    }
    finish(rec);
    println!("{n} steps");
}

// ---- One late value changed ----

fn varint(b: &[u8], at: &mut usize) -> u64 {
    let (mut n, mut shift) = (0, 0);
    loop { let x = b[*at]; *at += 1; n |= ((x & 127) as u64) << shift; shift += 7; if x < 128 { return n; } }
}

fn put_varint(mut n: u64, out: &mut Vec<u8>) { while n > 127 { out.push(n as u8 & 127 | 128); n >>= 7; } out.push(n as u8); }

/// A Protobuf field. The two kinds are the only ones an `.rrd` uses here.
enum Field<'a> { Number(u64), Bytes(&'a [u8]) }

fn fields(b: &[u8]) -> Vec<(u64, Field<'_>)> {
    let (mut at, mut out) = (0, vec![]);
    while at < b.len() {
        let key = varint(b, &mut at);
        let n = varint(b, &mut at);
        out.push((key, match key & 7 { 0 => Field::Number(n), 2 => { at += n as usize; Field::Bytes(&b[at - n as usize..at]) } k => panic!("a field of kind {k}") }));
    }
    out
}

/// Whole and floating-point numbers in a column that has no gaps, and what they're called.
fn numbers(a: &ArrayRef, path: String) -> Option<(String, ArrayRef)> {
    use DataType::*;
    match a.data_type() {
        List(_) => numbers(a.as_list::<i32>().values(), path + "[]"),
        LargeList(_) => numbers(a.as_list::<i64>().values(), path + "[]"),
        FixedSizeList(..) => numbers(a.as_fixed_size_list().values(), path + "[]"),
        Struct(kids) => kids.iter().zip(a.as_struct().columns()).find_map(|(k, c)| numbers(c, format!("{path}.{}", k.name()))),
        Int8 | Int16 | Int32 | Int64 | UInt8 | UInt16 | UInt32 | UInt64 | Float16 | Float32 | Float64 if !a.is_empty() && a.null_count() == 0 => Some((path, a.clone())),
        _ => None,
    }
}

/// Changes the last number of the first field that has any, in an Arrow stream. Gives back its path and name.
fn change(stream: &mut [u8]) -> Option<String> {
    let whole = arrow::buffer::Buffer::from(&*stream);      // in memory that Arrow won't have to copy to line it up
    let mut rest = whole.clone();
    let mut decoder = arrow::ipc::reader::StreamDecoder::new();
    let batch = loop { if let Some(b) = decoder.decode(&mut rest).unwrap() { break b; } if rest.is_empty() { return None; } };
    let path = batch.schema().metadata().get("rerun:entity_path").cloned().unwrap_or_default();
    if path.starts_with("/__") || batch.num_rows() < 1 { return None; }
    let schema = batch.schema();
    let data = schema.fields().iter().zip(batch.columns()).filter(|(f, _)| f.metadata().get("rerun:kind").is_some_and(|k| k == "data"));
    let (name, a) = data.into_iter().find_map(|(f, c)| numbers(c, f.name().clone()))?;
    let (d, w) = (a.to_data(), a.data_type().primitive_width().unwrap());
    let end = d.buffers()[0].as_ptr() as usize + (d.offset() + d.len()) * w - whole.as_ptr() as usize;
    assert!(end <= stream.len(), "Arrow made a copy, so there's nothing to change");
    stream[end - 1] ^= if w == 1 { 0x01 } else { 0x42 };
    Some(format!("{path} {name}"))
}

/// Everything but the one message stays as it was. The index at the end isn't right any more, so it's left out.
fn late(from: &str, out: &str) {
    const ARROW: u64 = 2;
    let src = std::fs::read(from).unwrap();
    let u64_at = |at: usize| u64::from_le_bytes(src[at..at + 8].try_into().unwrap());
    let (mut at, mut messages) = (12, vec![]);
    while at < src.len() {
        let (kind, n) = (u64_at(at), u64_at(at + 8) as usize);
        messages.push((at, kind, n));
        at += 16 + n;
        if kind == 0 { break; }
    }
    let end = messages[messages.len() - 1].0;
    for (i, (at, _, n)) in messages.iter().enumerate().rev().filter(|(_, m)| m.1 == ARROW) {
        let all = fields(&src[at + 16..at + 16 + n]);
        let payload = all.iter().filter_map(|(_, f)| if let Field::Bytes(b) = f { Some(*b) } else { None }).rev().max_by_key(|b| b.len()).unwrap();
        let size = all.iter().filter_map(|(_, f)| if let Field::Number(n) = f { Some(*n) } else { None }).max().unwrap_or(0);
        let packed = payload[..4] != [255; 4];
        let mut stream = if packed { lz4::block::decompress(payload, Some(size as i32)).unwrap() } else { payload.to_vec() };
        let Some(what) = change(&mut stream) else { continue };
        if packed { stream = lz4::block::compress(&stream, None, false).unwrap(); }
        let mut message = vec![];
        for (key, f) in &all {
            put_varint(*key, &mut message);
            match f {
                Field::Number(n) => put_varint(*n, &mut message),
                Field::Bytes(b) => { let b = if std::ptr::eq(*b, payload) { &stream } else { *b }; put_varint(b.len() as u64, &mut message); message.extend(b); }
            }
        }
        let mut made = src[..*at].to_vec();
        made.extend(ARROW.to_le_bytes());
        made.extend((message.len() as u64).to_le_bytes());
        made.extend(message);
        made.extend(&src[at + 16 + n..end]);
        made.extend([0; 16]);
        std::fs::write(out, made).unwrap();
        println!("{what} message {} of {}", i + 1, messages.len());
        return;
    }
    eprintln!("nothing to change");
    std::process::exit(1);
}

// ---- Longer MCAP files ----

/// Writes messages with the channels and schemas they came with.
struct Again { to: mcap::Writer<BufWriter<File>>, known: HashMap<u16, u16>, bytes: usize }
impl Again {
    fn new(out: &str, how: mcap::WriteOptions) -> Again { Again { to: how.create(BufWriter::new(File::create(out).unwrap())).unwrap(), known: HashMap::new(), bytes: 0 } }

    fn put(&mut self, m: &mcap::Message, later: u64) {
        let c = &m.channel;
        let id = *self.known.entry(c.id).or_insert_with(|| {
            let schema = c.schema.as_ref().map_or(0, |s| self.to.add_schema(&s.name, &s.encoding, &s.data).unwrap());
            self.to.add_channel(schema, &c.topic, &c.message_encoding, &c.metadata).unwrap()
        });
        let head = mcap::records::MessageHeader { channel_id: id, sequence: m.sequence, log_time: m.log_time + later, publish_time: m.publish_time + later };
        self.to.write_to_known_channel(&head, &m.data).unwrap();
        self.bytes += m.data.len();
    }
}

fn messages(b: &[u8]) -> Vec<mcap::Message<'_>> { mcap::MessageStream::new(b).unwrap().map(|m| m.unwrap()).collect() }

/// Until it has that many bytes of messages, to see how much memory something takes with a big file.
fn longer(from: &str, out: &str, gb: f64) {
    let b = std::fs::read(from).unwrap();
    let all = messages(&b);
    let (first, last) = (all.iter().map(|m| m.log_time).min().unwrap(), all.iter().map(|m| m.log_time).max().unwrap());
    let mut to = Again::new(out, mcap::WriteOptions::new().compression(None).chunk_size(Some(4 << 20)).emit_statistics(false));
    let mut turns = 0;
    while (to.bytes as f64) < gb * 1e9 {
        for m in &all { to.put(m, turns * (last - first + 50_000_000)); }
        turns += 1;
    }
    to.to.finish().unwrap();
    println!("{turns} times, {} bytes of messages", to.bytes);
}

/// The settings are what MCAP's own Python library uses unless told otherwise.
fn grow(from: &str, out: &str, repeats: u64) {
    let b = std::fs::read(from).unwrap();
    let mut all = messages(&b);
    all.sort_by_key(|m| m.log_time);
    let mut to = Again::new(out, mcap::WriteOptions::new().compression(Some(mcap::Compression::Zstd)).chunk_size(Some(1 << 20)));
    for k in 0..repeats { for m in &all { to.put(m, k * 6_000_000_000); } }
    to.to.finish().unwrap();
    println!("{} messages", all.len() as u64 * repeats);
}
