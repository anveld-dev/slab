//! One recording in one or more files, held in Rerun's own store, for the questions in `answers.rs` and `tables.rs`.
use super::{Res, say};
use arrow::array::{Array, ArrayRef, AsArray as _, RecordBatch, UInt32Array};
use arrow::datatypes::{DataType, Int64Type};
use re_chunk::{Chunk, TimelineName};
use re_chunk_store::{ChunkStore, ChunkStoreConfig, ChunkStoreHandle, ChunkStoreSubscriber as _};
use re_dataframe::{QueryEngine, QueryExpression, SparseFillStrategy, ViewContentsSelector};
use re_log_encoding::Decoder;
use re_log_msg::LogMsg;
use re_log_types::{EntityPath, StoreId, TimeInt};
use re_query::{QueryCache, StorageEngine};
use re_sorbet::ColumnDescriptor;
use std::{collections::{BTreeMap, BTreeSet}, fs::File, io::BufReader, sync::Arc};

/// A path and a field.
pub type Field = (String, String);

pub struct Recording { pub id: StoreId, pub chunks: Vec<Arc<Chunk>> }

/// The first recording in the first file, and every chunk of it in all of them. They're parts of the same one.
pub fn open(files: &[String]) -> Res<Recording> {
    let (mut id, mut chunks) = (None, vec![]);
    for f in files {
        for m in Decoder::<LogMsg>::decode_lazy(BufReader::new(File::open(f).map_err(say(f))?)) {
            if let LogMsg::ArrowMsg(of, a) = m.map_err(say(f))? {
                if !of.is_recording() || *id.get_or_insert_with(|| of.clone()) != of { continue; }
                chunks.push(Arc::new(Chunk::from_arrow_msg(&a).map_err(say(f))?));
            }
        }
    }
    Ok(Recording { id: id.ok_or("no recording in there")?, chunks })
}

impl Recording {
    /// Rerun puts the parts together itself.
    pub fn store(&self) -> Res<ChunkStoreHandle> {
        let mut s = ChunkStore::new(self.id.clone(), ChunkStoreConfig::COMPACTION_DISABLED);
        for c in &self.chunks { s.insert_chunk(c).map_err(say("Rerun's store"))?; }
        Ok(ChunkStoreHandle::new(s))
    }

    /// What Rerun's viewer asks. It has to see every chunk go into the store, or it doesn't know of any clears.
    pub fn viewer(&self) -> Res<QueryCache> {
        let store = ChunkStoreHandle::new(ChunkStore::new(self.id.clone(), ChunkStoreConfig::COMPACTION_DISABLED));
        let mut cache = QueryCache::new(store.clone());
        for c in &self.chunks {
            let events = store.write().insert_chunk(c).map_err(say("Rerun's store"))?;
            cache.on_events(&events);
        }
        Ok(cache)
    }
}

/// The columns of a table from Rerun's engine.
pub struct Laid { pub times: Vec<i64>, pub clocks: BTreeMap<String, Column>, pub fields: BTreeMap<Field, Column> }

/// A column of a table. The engine gives a row at a time, and rows that show the same picture share it. Put together,
/// they'd each have a copy, and 2 GB of those don't fit in an Arrow list. So a big column stays in pieces.
pub struct Column { kind: DataType, pieces: Vec<ArrayRef>, rows: Vec<(u32, u32)> }

/// Columns with fewer bytes than this are put together, which makes them quicker to read.
const BIG: usize = 256 << 20;

impl Column {
    pub fn new(kind: DataType, pieces: Vec<ArrayRef>) -> Res<Column> {
        let size = |a: &ArrayRef| a.to_data().get_slice_memory_size().unwrap_or(BIG);
        let big = pieces.iter().try_fold(0, |n, a| Some(n + size(a)).filter(|n| *n < BIG)).is_none();
        let pieces = if big || pieces.len() < 2 { pieces } else { vec![arrow::compute::concat(&pieces.iter().map(|a| &**a).collect::<Vec<_>>()).map_err(say("Rerun's table"))?] };
        let rows = pieces.iter().enumerate().flat_map(|(p, a)| (0..a.len()).map(move |i| (p as u32, i as u32))).collect();
        Ok(Column { kind, pieces, rows })
    }

    pub fn len(&self) -> usize { self.rows.len() }

    pub fn is_null(&self, i: usize) -> bool { let (p, k) = self.rows[i]; self.pieces[p as usize].is_null(k as usize) }

    /// A row as an array of its own.
    pub fn row(&self, i: usize) -> ArrayRef { let (p, k) = self.rows[i]; self.pieces[p as usize].slice(k as usize, 1) }

    /// The same column with only these rows.
    pub fn only(self, rows: &[usize]) -> Column { Column { rows: rows.iter().map(|i| self.rows[*i]).collect(), ..self } }

    /// Some rows as one array.
    pub fn take(&self, rows: &[u32]) -> Res<ArrayRef> {
        let at: Vec<(u32, u32)> = rows.iter().map(|i| self.rows[*i as usize]).collect();
        if at.is_empty() { return Ok(arrow::array::new_empty_array(&self.kind)); }
        if let [one] = &self.pieces[..] { return arrow::compute::take(&**one, &UInt32Array::from_iter_values(at.iter().map(|x| x.1)), None).map_err(say("choosing rows")); }
        arrow::compute::concat(&at.iter().map(|(p, k)| self.pieces[*p as usize].slice(*k as usize, 1)).collect::<Vec<_>>().iter().map(|a| &**a).collect::<Vec<_>>()).map_err(say("choosing rows"))
    }

    pub fn whole(&self) -> Res<ArrayRef> { self.take(&(0..self.len() as u32).collect::<Vec<_>>()) }
}

/// A question about every field on some paths, with nothing left out for being empty or a clear.
pub fn about(paths: &BTreeSet<String>, clock: &str, fill: bool) -> Res<QueryExpression> {
    Ok(QueryExpression {
        view_contents: Some(ViewContentsSelector(paths.iter().map(|p| (EntityPath::parse_forgiving(p), None)).collect())),
        filtered_index: Some(TimelineName::try_new(clock).map_err(say(clock))?),
        sparse_fill_strategy: if fill { SparseFillStrategy::LatestAtGlobal } else { SparseFillStrategy::None },
        include_semantically_empty_columns: true,
        include_tombstone_columns: true,
        ..Default::default()
    })
}

pub fn moments(at: impl IntoIterator<Item = i64>) -> BTreeSet<TimeInt> { at.into_iter().map(TimeInt::new_temporal).collect() }

pub fn lay(engine: &QueryEngine<StorageEngine>, q: QueryExpression) -> Res<Laid> {
    let clock = q.filtered_index.ok_or("a table needs a clock")?.to_string();
    let h = engine.query(q);
    let (schema, columns) = (h.schema().clone(), h.selected_contents().to_vec());
    let batches: Vec<RecordBatch> = h.into_batch_iter().collect();
    let (mut clocks, mut fields) = (BTreeMap::new(), BTreeMap::new());
    for (i, (_, d)) in columns.iter().enumerate() {
        let col = Column::new(schema.field(i).data_type().clone(), batches.iter().map(|b| b.column(i).clone()).collect())?;
        match d {
            ColumnDescriptor::Time(t) => { clocks.insert(t.timeline_name().to_string(), col); }
            ColumnDescriptor::Component(c) => { fields.insert((c.entity_path.to_string(), c.component.to_string()), col); }
            ColumnDescriptor::RowId(_) => {}
        }
    }
    let own = clocks.remove(&clock).ok_or(format!("Rerun's table has no clock {clock}"))?;
    let (times, there) = whole(&*own.whole()?)?;
    if there.contains(&false) { return Err(format!("Rerun's table has empty times on {clock}")); }
    Ok(Laid { times, clocks, fields })
}

/// The times in a column as plain numbers, and which of them are there.
pub fn whole(col: &dyn Array) -> Res<(Vec<i64>, Vec<bool>)> {
    let c = arrow::compute::cast(col, &DataType::Int64).map_err(say("times"))?;
    let c = c.as_primitive::<Int64Type>();
    Ok(((0..c.len()).map(|i| if c.is_valid(i) { c.value(i) } else { 0 }).collect(), (0..c.len()).map(|i| c.is_valid(i)).collect()))
}

/// What there is to ask about. First a line with the app and the recording. Then a line for each clock, with every
/// different time on it in order, and one for each field, with a path, a name, and `still` if some of it has no clock.
pub fn fields(files: &[String]) -> Res<()> {
    use std::io::Write as _;
    let r = open(files)?;
    let mut clocks: BTreeMap<String, BTreeSet<i64>> = BTreeMap::new();
    let mut fields: BTreeMap<Field, bool> = BTreeMap::new();
    for c in &r.chunks {
        for (name, t) in c.timelines() { clocks.entry(name.to_string()).or_default().extend(t.times_raw()); }
        for x in c.components().values() { *fields.entry((c.entity_path().to_string(), x.descriptor.component.to_string())).or_default() |= c.is_static(); }
    }
    let mut out = std::io::BufWriter::new(std::io::stdout().lock());
    let mut line = |s: String| writeln!(out, "{s}").map_err(say("writing"));
    line(format!("recording\t{}\t{}", r.id.application_id(), r.id.recording_id()))?;
    for (name, times) in clocks { line(format!("clock\t{name}{}", times.iter().map(|t| format!("\t{t}")).collect::<String>()))?; }
    for ((path, name), still) in fields { line(format!("field\t{path}\t{name}{}", if still { "\tstill" } else { "" }))?; }
    out.flush().map_err(say("writing"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use arrow::array::Int64Array;

    #[test]
    fn a_column_reads_the_same_in_pieces() {
        let part = |v: Vec<Option<i64>>| -> ArrayRef { Arc::new(Int64Array::from(v)) };
        let pieces = vec![part(vec![Some(1), None]), part(vec![Some(3)]), part(vec![Some(4)])];
        let rows = (0..3).flat_map(|p| (0..pieces[p].len()).map(move |i| (p as u32, i as u32))).collect();
        for c in [Column { kind: DataType::Int64, pieces: pieces.clone(), rows }, Column::new(DataType::Int64, pieces).unwrap()] {
            assert_eq!((c.len(), c.is_null(0), c.is_null(1)), (4, false, true));
            assert_eq!(&c.whole().unwrap(), &part(vec![Some(1), None, Some(3), Some(4)]));
            assert_eq!(&c.take(&[3, 0]).unwrap(), &part(vec![Some(4), Some(1)]));
            assert_eq!(c.take(&[]).unwrap().len(), 0);
            let c = c.only(&[1, 2]);
            assert_eq!((c.len(), &c.row(1), c.is_null(0)), (2, &part(vec![Some(3)]), true));
        }
    }
}
