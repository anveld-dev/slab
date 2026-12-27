//! `rerun-native answers`: the same questions as `slab ask`, answered in the same form.
//!
//! "What was it at this moment" goes to Rerun's dataframe engine, which answers all of them in one table, and to the
//! query its viewer uses, which also says when the value was logged. "Everything from A to B" is a plain sort of the
//! rows in Rerun's chunks.
use super::{Res, plain, recording::{self, Field, Laid, Recording}, say};
use arrow::array::{Array, ArrayRef, Int64Array};
use re_chunk::{ComponentIdentifier, LatestAtQuery, RowId, TimelineName};
use re_chunk_store::ChunkTrackingMode;
use re_dataframe::QueryEngine;
use re_log_types::{EntityPath, TimeInt};
use re_query::{ComponentState, QueryCache};
use std::collections::{BTreeMap, BTreeSet, HashMap};

struct Question { field: Field, clock: String, from: i64, to: Option<i64> }

fn questions(path: &str) -> Res<Vec<Question>> {
    let text = std::fs::read_to_string(path).map_err(say(path))?;
    text.lines().map(|l| {
        let q: Vec<&str> = l.split('\t').collect();
        if q.len() != 6 && q.len() != 7 { return Err(format!("not a question: {l}")); }
        let time = |s: &str| s.parse::<i64>().map_err(say(s));
        Ok(Question { field: (q[2].into(), q[3].into()), clock: q[4].into(), from: time(q[5])?, to: q.get(6).map(|s| time(s)).transpose()? })
    }).collect()
}

/// Rerun's two engines don't agree, so nobody knows when it was logged.
const UNSURE: u8 = 2;

/// Whether there's an answer, whether it has no clock (1 or 0, or `UNSURE`), when it was logged, and the value.
#[derive(Default)]
struct Answer { found: bool, still: u8, time: i64, value: Vec<u8> }

/// One value as a column of its own.
fn one(col: &ArrayRef, i: usize) -> Res<Vec<u8>> { let mut o = vec![]; plain(&*col.slice(i, 1), &mut o)?; Ok(o) }

/// Prints how long the engine took, and how often the viewer's query gave another value than the engine.
pub fn write(questions_at: &str, out: &str, files: &[String]) -> Res<()> {
    let qs = questions(questions_at)?;
    let r = recording::open(files)?;
    let engine = QueryEngine::from_store(r.store()?);
    let started = std::time::Instant::now();
    let mut tables: HashMap<&str, Laid> = HashMap::new();
    for q in qs.iter().filter(|q| q.to.is_none()) {
        if tables.contains_key(q.clock.as_str()) { continue; }
        let mine = || qs.iter().filter(|x| x.to.is_none() && x.clock == q.clock);
        let mut ask = recording::about(&mine().map(|x| x.field.0.clone()).collect::<BTreeSet<_>>(), &q.clock, true)?;
        ask.using_index_values = Some(recording::moments(mine().map(|x| x.from)));
        tables.insert(&q.clock, recording::lay(&engine, ask)?);
    }
    let took = started.elapsed().as_secs_f64() * 1e3;
    let viewer = r.viewer()?;
    let rows = Rows::of(&r);
    let (mut bytes, mut apart) = (vec![], 0);
    for q in &qs {
        let a = match q.to {
            Some(to) => rows.between(q, to)?,
            None => {
                let mut a = moment(&tables[q.clock.as_str()], q)?;
                let seen = seen(&viewer, q)?;
                let same = seen.found == a.found && seen.value == a.value;
                if !same {
                    apart += 1;
                    if apart < 4 { eprintln!("the viewer's query disagrees with the engine: {} {} {} {}: {} and {}", q.field.0, q.field.1, q.clock, q.from, seen.found, a.found); }
                }
                (a.still, a.time) = if same { (seen.still, seen.time) } else { (UNSURE, 0) };
                a
            }
        };
        bytes.extend([a.found as u8, a.still]);
        bytes.extend(a.time.to_le_bytes());
        bytes.extend((a.value.len() as u64).to_le_bytes());
        bytes.extend(a.value);
    }
    std::fs::write(out, bytes).map_err(say(out))?;
    println!("us={:.0} apart={apart}", took * 1e3);
    Ok(())
}

fn moment(t: &Laid, q: &Question) -> Res<Answer> {
    let i = t.times.binary_search(&q.from).map_err(|_| format!("Rerun's table left out {} on {}", q.from, q.clock))?;
    let col = t.fields.get(&q.field).ok_or(format!("Rerun's table has no {} {}", q.field.0, q.field.1))?;
    if col.is_null(i) { return Ok(Answer::default()); }
    Ok(Answer { found: true, value: one(&col.row(i), 0)?, ..Default::default() })
}

/// What Rerun's viewer would show.
fn seen(cache: &QueryCache, q: &Question) -> Res<Answer> {
    let clock = TimelineName::try_new(&q.clock).map_err(say(&q.clock))?;
    let name: ComponentIdentifier = ComponentIdentifier::try_new(&q.field.1).map_err(say(&q.field.1))?;
    let ask = LatestAtQuery::new(clock, TimeInt::new_temporal(q.from));
    let got = cache.latest_at(ChunkTrackingMode::Report, &ask, &EntityPath::parse_forgiving(&q.field.0), [name]);
    let ComponentState::Loaded(u) = got.get(name) else { return Ok(Answer::default()) };
    let col: ArrayRef = std::sync::Arc::new(u.components().get(name).ok_or("a value without its column")?.list_array.clone());
    // A clear comes back as a value that's null.
    if col.is_null(0) { return Ok(Answer::default()); }
    let still = u.is_static();
    let time = if still { 0 } else { u.index(Some(&clock)).map_or(0, |(t, _)| t.as_i64()) };
    Ok(Answer { found: true, still: still as u8, time, value: one(&col, 0)? })
}

/// Where a value is: a column, and a row in it.
type Spot = (usize, usize);

/// Every value that isn't null, by field and clock.
#[derive(Default)]
struct Rows { columns: Vec<ArrayRef>, timed: HashMap<(Field, String), Vec<(i64, RowId, Spot)>>, still: HashMap<Field, (RowId, Spot)> }

impl Rows {
    fn of(r: &Recording) -> Rows {
        let mut out = Rows::default();
        for c in &r.chunks {
            let clocks: BTreeMap<String, &[i64]> = c.timelines().iter().map(|(n, t)| (n.to_string(), t.times_raw())).collect();
            for x in c.components().values() {
                let field = (c.entity_path().to_string(), x.descriptor.component.to_string());
                let real: Vec<(usize, RowId)> = c.row_ids_slice().iter().copied().enumerate().filter(|(i, _)| x.list_array.is_valid(*i)).collect();
                let k = out.columns.len();
                out.columns.push(std::sync::Arc::new(x.list_array.clone()));
                for (name, t) in &clocks { out.timed.entry((field.clone(), name.clone())).or_default().extend(real.iter().map(|(i, id)| (t[*i], *id, (k, *i)))); }
                // The newest of those without a clock hides everything else.
                if clocks.is_empty() { for (i, id) in real { let e = out.still.entry(field.clone()).or_insert((id, (k, i))); if id >= e.0 { *e = (id, (k, i)); } } }
            }
        }
        for v in out.timed.values_mut() { v.sort_by_key(|x| (x.0, x.1)); }
        out
    }

    /// The times, then the values. A field that's there but not in this stretch has none of either.
    fn between(&self, q: &Question, to: i64) -> Res<Answer> {
        if let Some((_, (k, i))) = self.still.get(&q.field) { return Ok(Answer { found: true, still: 1, time: 0, value: one(&self.columns[*k], *i)? }); }
        let Some(all) = self.timed.get(&(q.field.clone(), q.clock.clone())).filter(|v| !v.is_empty()) else { return Ok(Answer::default()) };
        let hit: Vec<_> = all.iter().filter(|(t, ..)| q.from <= *t && *t < to).collect();
        let mut value = vec![];
        plain(&Int64Array::from_iter_values(hit.iter().map(|x| x.0)), &mut value)?;
        let used: BTreeSet<usize> = hit.iter().map(|x| x.2.0).collect();
        let columns: Vec<&dyn Array> = used.iter().map(|k| &*self.columns[*k]).collect();
        let nth: HashMap<usize, usize> = used.iter().enumerate().map(|(i, k)| (*k, i)).collect();
        let picks: Vec<Spot> = hit.iter().map(|x| (nth[&x.2.0], x.2.1)).collect();
        if picks.is_empty() { plain(&*self.columns[all[0].2.0].slice(0, 0), &mut value)?; }
        else { plain(&*arrow::compute::interleave(&columns, &picks).map_err(say(&q.field.1))?, &mut value)?; }
        Ok(Answer { found: true, still: 0, time: 0, value })
    }
}
