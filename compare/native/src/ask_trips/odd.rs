//! `trips-odd`: a small recording by Rerun's own library, and Arrow tables that are allowed but rare. Every table is
//! that recording's one chunk with another column of values, or other times, or other notes, and an ID of its own.
use super::chunks;
use crate::ask_answers::{Res, say};
use arrow::array::*;
use arrow::buffer::{NullBuffer, OffsetBuffer, ScalarBuffer};
use arrow::datatypes::*;
use arrow::ipc::{CompressionType, writer::{IpcWriteOptions, StreamWriter}};
use std::{collections::HashMap, sync::Arc};

/// How many ordinary tables there are, `plain 1.arrow` and up. No two have the same ID.
const PLAIN: usize = 40;
const ARRIVED: usize = 50;
const MANY: usize = 1_300_000;
const BIG: usize = 300_000_000;

pub fn write(folder: &str) -> Res<()> {
    let base = base(&format!("{folder}/base.rrd"))?;
    let mut m = Maker { folder, base, made: 0 };
    for (name, col) in kinds()? { m.put(&name, Change { values: Some(col), ..Default::default() })?; }
    for (name, t) in clocks()? { m.put(&name, Change { times: Some(t), ..Default::default() })?; }
    m.put("column by another name", Change { name: Some("/x:raw"), field_notes: vec![("rerun:component", "v")], ..Default::default() })?;
    m.put("field called t", Change { name: Some("t2"), field_notes: vec![("rerun:component", "t")], ..Default::default() })?;
    let clock = Field::new("t", DataType::Int64, false).with_metadata(notes(&[("rerun:kind", "time"), ("rerun:index_name", "t")]));
    m.put("other words", Change { clock: Some(clock), ..Default::default() })?;
    m.put("never null", Change { never_null: true, ..Default::default() })?;
    for i in 0..ARRIVED { m.put(&format!("arrival {i}"), Change { arrived: Some(i.to_string()), ..Default::default() })?; }
    for i in 1..=PLAIN { m.put(&format!("plain {i}"), Change::default())?; }
    let t = m.table(Change::default())?;
    save(folder, "no rows", &t.slice(0, 0), None)?;
    let t = m.table(Change::default())?;
    save(folder, "packed inside", &t, Some(CompressionType::ZSTD))?;
    save(folder, "old names", &old_names(&m.base)?, None)?;
    let long = lists(OffsetBuffer::from_lengths(std::iter::repeat_n(1, MANY)), None, Arc::new(Float64Array::from_iter_values((0..MANY).map(|i| i as f64))))?;
    m.put("many rows", Change { values: Some(long), ..Default::default() })?;
    let big = one_row(Arc::new(BinaryArray::from_vec(vec![&vec![0u8; BIG]])))?;
    m.put("one big value", Change { values: Some(big), ..Default::default() })?;
    println!("{} tables", m.made + 1);
    Ok(())
}

/// Logs one row with Rerun's library, and gives back its chunk as it was stored.
fn base(path: &str) -> Res<RecordBatch> {
    use re_sdk::RecordingStreamBuilder;
    use re_sdk_types::DynamicArchetype;
    let rec = RecordingStreamBuilder::new("odd").recording_id("odd").save(path).map_err(say("Rerun"))?;
    rec.set_time_sequence("t", 5);
    let v: ArrayRef = Arc::new(Int64Array::from(vec![1, 2, 3]));
    rec.log("/x", &DynamicArchetype::new_without_archetype().with_component_from_data("v", v)).map_err(say("Rerun"))?;
    rec.flush_blocking().map_err(say("Rerun"))?;
    drop(rec);
    let file = std::fs::read(path).map_err(say(path))?;
    for b in chunks::frames(&file)? {
        let t = chunks::stored(b)?.table;
        if t.schema().column_with_name("v").is_some() { return Ok(t); }
    }
    Err("Rerun didn't write the row".into())
}

// ---- Tables ----

/// What's different from the base.
#[derive(Default)]
struct Change<'a> {
    values: Option<ArrayRef>,
    times: Option<ArrayRef>,
    name: Option<&'a str>,
    field_notes: Vec<(&'a str, &'a str)>,
    clock: Option<Field>,
    never_null: bool,
    arrived: Option<String>,
}

struct Maker<'a> { folder: &'a str, base: RecordBatch, made: u64 }

impl Maker<'_> {
    fn put(&mut self, name: &str, c: Change<'_>) -> Res<()> { let t = self.table(c)?; save(self.folder, name, &t, None) }

    fn table(&mut self, c: Change<'_>) -> Res<RecordBatch> {
        self.made += 1;
        let schema = self.base.schema();
        let of = |kind: &str| schema.fields().iter().find(|f| f.metadata().get("rerun:kind").is_some_and(|k| k == kind)).cloned().ok_or(format!("no {kind} column"));
        let (id, clock, value) = (of("control")?, of("index")?, of("data")?);
        let n = c.values.as_ref().or(c.times.as_ref()).map_or(1, |a| a.len());
        let ids: Vec<[u8; 16]> = (0..n as u64).map(|k| ((u128::from(0x18F4_0000_0000_0000 + self.made) << 64) | u128::from(k)).to_be_bytes()).collect();
        let ids = FixedSizeBinaryArray::try_from_iter(ids.iter()).map_err(say("row IDs"))?;
        let values = match c.values { Some(v) => v, None => numbers(n)? };
        let times = c.times.unwrap_or_else(|| Arc::new(Int64Array::from_iter_values((0..n as i64).map(|k| 5 + k))));
        let mut about = schema.metadata().clone();
        about.insert("rerun:id".into(), format!("chunk_{:032x}", self.made));
        if let Some(x) = c.arrived { about.insert("rerun:latency:x".into(), x); }
        let mut said = value.metadata().clone();
        said.extend(notes(&c.field_notes));
        let clock = c.clock.unwrap_or_else(|| (*clock).clone()).with_data_type(times.data_type().clone());
        let value = Field::new(c.name.unwrap_or(value.name()), values.data_type().clone(), !c.never_null).with_metadata(said);
        let schema = Schema::new_with_metadata(vec![(*id).clone(), clock, value], about);
        RecordBatch::try_new(Arc::new(schema), vec![Arc::new(ids), times, values]).map_err(say("a table"))
    }
}

/// Lists of the numbers 1, 2 and 3.
fn numbers(n: usize) -> Res<ArrayRef> { lists(OffsetBuffer::from_lengths(std::iter::repeat_n(3, n)), None, Arc::new(Int64Array::from_iter_values((0..3 * n as i64).map(|i| i % 3 + 1)))) }

/// The base with names as they were before Rerun 0.23: dots, and no version.
fn old_names(b: &RecordBatch) -> Res<RecordBatch> {
    let about = b.schema().metadata().iter().filter(|(k, _)| *k != "sorbet:version").map(|(k, v)| (k.replace("rerun:", "rerun."), v.clone())).collect();
    let schema = b.schema().as_ref().clone().with_metadata(about);
    RecordBatch::try_new(Arc::new(schema), b.columns().to_vec()).map_err(say("a table"))
}

fn notes(l: &[(&str, &str)]) -> HashMap<String, String> { l.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect() }

fn save(folder: &str, name: &str, t: &RecordBatch, packed: Option<CompressionType>) -> Res<()> {
    let bad = |e| format!("{name}: {e}");
    let how = IpcWriteOptions::default().try_with_compression(packed).map_err(bad)?;
    let mut w = StreamWriter::try_new_with_options(vec![], &t.schema(), how).map_err(bad)?;
    w.write(t).map_err(bad)?;
    let b = w.into_inner().map_err(bad)?;
    std::fs::write(format!("{folder}/{name}.arrow"), b).map_err(say(name))
}

// ---- Values ----

/// Lists of `child`, which is what every component is in Rerun.
fn lists(ends: OffsetBuffer<i32>, there: Option<Vec<bool>>, child: ArrayRef) -> Res<ArrayRef> {
    let f = Field::new("item", child.data_type().clone(), true);
    lists_as(f, ends, there, child)
}

fn lists_as(f: Field, ends: OffsetBuffer<i32>, there: Option<Vec<bool>>, child: ArrayRef) -> Res<ArrayRef> {
    Ok(Arc::new(ListArray::try_new(Arc::new(f), ends, child, there.map(NullBuffer::from)).map_err(say("a list"))?))
}

fn ends(lengths: &[usize]) -> OffsetBuffer<i32> { OffsetBuffer::from_lengths(lengths.iter().copied()) }

fn one_row(child: ArrayRef) -> Res<ArrayRef> { lists(ends(&[child.len()]), None, child) }

fn bytes(l: Vec<Option<u8>>) -> ArrayRef { Arc::new(UInt8Array::from(l)) }

fn clocks() -> Res<Vec<(String, ArrayRef)>> {
    let v = vec![5, 6, i64::MAX];
    Ok(vec![
        ("clock timestamp".into(), Arc::new(TimestampNanosecondArray::from(v.clone()))),
        ("clock timestamp UTC".into(), Arc::new(TimestampNanosecondArray::from(v.clone()).with_timezone("UTC"))),
        ("clock duration".into(), Arc::new(DurationNanosecondArray::from(v.clone()))),
        ("clock int64".into(), Arc::new(Int64Array::from(v))),
    ])
}

fn kinds() -> Res<Vec<(String, ArrayRef)>> {
    let mut all = nested()?;
    all.extend(simple()?);
    all.extend(of_bytes()?);
    all.extend(unions()?);
    Ok(all.into_iter().map(|(n, a)| (n.to_string(), a)).collect())
}

type Named = Vec<(&'static str, ArrayRef)>;

fn nested() -> Res<Named> {
    let hollow = StructArray::new_empty_fields(3, Some(vec![true, false, true].into()));
    let none: ArrayRef = Arc::new(Int32Array::from(Vec::<i32>::new()));
    let vector = FixedSizeListArray::try_new_with_length(Arc::new(Field::new("item", DataType::Int32, true)), 0, none, Some(vec![true, true, false].into()), 3).map_err(say("a vector"))?;
    let (key, value) = (Field::new("key", DataType::Utf8, false), Field::new("value", DataType::Int64, true));
    let pairs = StructArray::try_new(vec![key, value].into(), vec![Arc::new(StringArray::from(vec!["q", "r"])), Arc::new(Int64Array::from(vec![Some(3), None]))], None).map_err(say("pairs"))?;
    let map = MapArray::try_new(Arc::new(Field::new("entries", pairs.data_type().clone(), false)), ends(&[2, 0, 0]), pairs, Some(vec![true, true, false].into()), false).map_err(say("a map"))?;
    Ok(vec![
        ("empty struct", lists(ends(&[2, 0, 1]), Some(vec![true, false, true]), Arc::new(hollow))?),
        ("empty vector", lists(ends(&[2, 1]), None, Arc::new(vector))?),
        ("map", lists(ends(&[1, 2, 0]), Some(vec![true, true, false]), Arc::new(map))?),
        ("nulls", lists(ends(&[2, 0, 0]), Some(vec![true, true, false]), Arc::new(NullArray::new(2)))?),
    ])
}

fn simple() -> Res<Named> {
    let small = |l: Vec<Option<i128>>, digits, scale| Decimal128Array::from(l).with_precision_and_scale(digits, scale).map_err(say("a decimal"));
    let wide = Decimal256Array::from_iter_values([5, 7, 8].map(i256::from)).with_precision_and_scale(50, 0).map_err(say("a decimal"))?;
    let words = StringViewArray::from(vec![Some("xyz"), None, Some("long enough to be somewhere else"), Some("another one that is quite long")]);
    let long = vec![b'x'; 99];
    let views = BinaryViewArray::from_iter_values([&b"abc"[..], &long]);
    let repeated = DictionaryArray::try_new(Int8Array::from(vec![Some(0), Some(1), None, Some(0), Some(1)]), Arc::new(StringArray::from(vec!["abc", "def"]))).map_err(say("repeats"))?;
    let some = lists(ends(&[2, 1]), None, Arc::new(Int32Array::from(vec![1, 2, 3])))?;
    let repeated_lists = DictionaryArray::try_new(UInt16Array::from(vec![1, 0, 1]), some).map_err(say("repeats"))?;
    let gap = IntervalMonthDayNanoArray::from(vec![IntervalMonthDayNano::new(1, 2, 3)]);
    Ok(vec![
        ("decimal", lists(ends(&[2, 1]), None, Arc::new(small(vec![Some(500), None, Some(700)], 9, 2)?))?),
        ("decimal256", lists(ends(&[1, 2]), None, Arc::new(wide))?),
        ("decimal with whole thousands", lists(ends(&[1, 2]), None, Arc::new(small(vec![Some(5), Some(7), None], 9, -3)?))?),
        ("string view", lists(ends(&[3, 0, 1]), None, Arc::new(words))?),
        ("binary view", one_row(Arc::new(views))?),
        ("dictionary", lists(ends(&[4, 0, 1]), Some(vec![true, false, true]), Arc::new(repeated))?),
        ("dictionary of lists", one_row(Arc::new(repeated_lists))?),
        ("interval", one_row(Arc::new(gap))?),
    ])
}

fn of_bytes() -> Res<Named> {
    let noted = Field::new("item", DataType::UInt8, true).with_metadata(notes(&[("required", "")]));
    let octets = lists_as(Field::new("octet", DataType::UInt8, false), ends(&[2]), None, bytes(vec![Some(1), Some(2)]))?;
    let large = LargeListArray::try_new(Arc::new(Field::new("item", DataType::UInt8, true)), OffsetBuffer::from_lengths([2]), bytes(vec![Some(1), Some(2)]), None).map_err(say("a list"))?;
    let gaps = lists(ends(&[3, 0, 1]), Some(vec![true, false, true]), bytes(vec![Some(1), None, Some(3), Some(4)]))?;
    let full = lists(ends(&[3, 1]), None, bytes(vec![Some(1), Some(2), Some(3), Some(4)]))?;
    Ok(vec![
        ("bytes some null", lists(ends(&[2, 1]), None, gaps)?),
        ("bytes maybe null", lists(ends(&[1, 1]), None, full)?),
        ("bytes with a note", lists_as(noted, ends(&[3]), None, bytes(vec![Some(1), None, Some(3)]))?),
        ("bytes by another name", one_row(octets)?),
        ("large list of bytes", one_row(Arc::new(large))?),
    ])
}

fn unions() -> Res<Named> {
    let make = |codes: [i8; 2], ids: Vec<i8>, at: Option<Vec<i32>>, nums: Vec<i32>, texts: Vec<&str>| {
        let fields = [("num", DataType::Int32), ("txt", DataType::Utf8)].map(|(n, t)| Arc::new(Field::new(n, t, true)));
        let fields: UnionFields = codes.into_iter().zip(fields).collect();
        UnionArray::try_new(fields, ScalarBuffer::from(ids), at.map(ScalarBuffer::from), vec![Arc::new(Int32Array::from(nums)), Arc::new(StringArray::from(texts))]).map_err(say("a union"))
    };
    Ok(vec![
        ("odd union", one_row(Arc::new(make([2, 5], vec![2, 5, 2], None, vec![1, 2, 3], vec!["a", "b", "c"])?))?),
        ("dense union", one_row(Arc::new(make([7, 1], vec![7, 1, 7], Some(vec![1, 0, 0]), vec![1, 2], vec!["a"])?))?),
    ])
}
