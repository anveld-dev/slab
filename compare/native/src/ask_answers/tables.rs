//! `rerun-native tables`: tables from Rerun's dataframe engine, in the form `slab table` writes.
//!
//! That form has each value once, with a number per row that says which one it shows, so there's more than one right
//! way to write a table. This one looks at Slab's to see which rows share a value, and lets them share it only if
//! Rerun's values there are the same too. So the two files are the same, byte for byte, if and only if every cell is.
use super::{Res, plain, recording::{self, Column, Laid}, say};
use arrow::array::Int64Array;
use re_dataframe::QueryEngine;
use re_log_types::{AbsoluteTimeRange, EntityPath};
use re_query::StorageEngine;
use re_sorbet::ComponentColumnSelector;
use std::collections::{BTreeMap, BTreeSet, HashSet};

const NONE: u32 = u32::MAX;

/// See `slab table` for the file it's from.
struct Question { clock: String, fill: bool, keep: Keep, when: When, others: Vec<String>, fields: Vec<recording::Field> }

/// All rows, only those where a field was given a value, or only those where it shows one.
enum Keep { All, Given(usize), Shown(usize) }

/// From and up to a time, or some moments.
enum When { Range(i64, i64), At(Vec<i64>) }

fn question(path: &str) -> Res<Question> {
    let text = std::fs::read_to_string(path).map_err(say(path))?;
    let l: Vec<Vec<&str>> = text.lines().map(|l| l.split('\t').collect()).collect();
    if l.len() < 4 || l[0].len() != 5 { return Err(format!("{path} isn't a question about a table")); }
    let numbers = |v: &[&str]| v.iter().map(|s| s.parse::<i64>().map_err(say(s))).collect::<Res<Vec<_>>>();
    let which = |s: &str| s.parse::<usize>().map_err(say(s));
    let keep = match l[0][4].split_once(' ') { None => Keep::All, Some(("given", n)) => Keep::Given(which(n)?), Some((_, n)) => Keep::Shown(which(n)?) };
    let when = if l[1][0] == "at" { When::At(numbers(&l[1][1..])?) } else { let v = numbers(&l[1])?; When::Range(v[0], v[1]) };
    let others = l[2].iter().filter(|s| !s.is_empty()).map(|s| s.to_string()).collect();
    Ok(Question { clock: l[0][2].into(), fill: l[0][3] == "fill", keep, when, others, fields: l[3..].iter().map(|x| (x[0].into(), x[1].into())).collect() })
}

/// Which of its values each row of each field shows in Slab's table. Nothing if the file doesn't add up.
fn shared(path: &str, q: &Question) -> Option<Vec<Vec<u32>>> {
    let b = std::fs::read(path).ok()?;
    let mut at = 0usize;
    let mut take = |n: usize| -> Option<&[u8]> { let to = at.checked_add(n)?; let x = b.get(at..to)?; at = to; Some(x) };
    let eight = |b: &[u8]| u64::from_le_bytes(b.try_into().unwrap()) as usize;
    let rows = eight(take(8)?);
    take(rows.checked_mul(8)?)?;
    for _ in &q.others { let n = eight(take(8)?); take(n.checked_mul(9)?)?; }
    let mut out = vec![];
    for _ in &q.fields {
        out.push(take(rows * 4)?.chunks_exact(4).map(|x| u32::from_le_bytes(x.try_into().unwrap())).collect());
        let n = eight(take(8)?);
        take(n)?;
    }
    Some(out)
}

/// Each line of the list is a question, Slab's answer, and where to write ours. Prints the microseconds for each.
pub fn write(list: &str, files: &[String]) -> Res<()> {
    let store = recording::open(files)?.store()?;
    let text = std::fs::read_to_string(list).map_err(say(list))?;
    let lines: Vec<&str> = text.lines().collect();
    let next = std::sync::atomic::AtomicUsize::new(0);
    // Each thread has an engine of its own, and takes the next line when it's free.
    let work = || -> Res<Vec<(usize, u128)>> {
        let engine = QueryEngine::from_store(store.clone());
        let mut took = vec![];
        loop {
            let i = next.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
            let Some(l) = lines.get(i) else { return Ok(took) };
            took.push((i, line(&engine, l)?));
        }
    };
    let done: Vec<Res<Vec<_>>> = std::thread::scope(|s| (0..THREADS).map(|_| s.spawn(work)).collect::<Vec<_>>().into_iter().map(|t| t.join().unwrap()).collect());
    let mut took = done.into_iter().collect::<Res<Vec<_>>>()?.concat();
    took.sort();
    for (_, us) in took { println!("us={us}"); }
    Ok(())
}

const THREADS: usize = 6;

fn line(engine: &QueryEngine<StorageEngine>, l: &str) -> Res<u128> {
    let [ask, theirs, out] = l.split('\t').collect::<Vec<_>>()[..] else { return Err(format!("not a line of three files: {l}")) };
    let q = question(ask)?;
    let started = std::time::Instant::now();
    let t = table(engine, &q).map_err(say(ask))?;
    let took = started.elapsed().as_micros();
    std::fs::write(out, bytes(&t, &q, shared(theirs, &q).as_deref())?).map_err(say(out))?;
    Ok(took)
}

fn table(engine: &QueryEngine<StorageEngine>, q: &Question) -> Res<Laid> {
    let paths: BTreeSet<String> = q.fields.iter().map(|f| f.0.clone()).collect();
    let mut ask = recording::about(&paths, &q.clock, q.fill)?;
    let column = |k: usize| ComponentColumnSelector { entity_path: EntityPath::parse_forgiving(&q.fields[k].0), component: q.fields[k].1.clone() };
    if let Keep::Given(k) = q.keep { ask.filtered_is_not_null = Some(column(k)); }
    let mut t = match &q.when {
        When::Range(from, to) => {
            if (*from, *to) != (i64::MIN, i64::MAX) { ask.filtered_index_range = Some(AbsoluteTimeRange::new(re_log_types::TimeInt::new_temporal(*from), re_log_types::TimeInt::new_temporal(*to - 1))); }
            recording::lay(engine, ask)?
        }
        When::At(v) => {
            // For a list of moments the engine doesn't look at which rows were given a value, so ask that separately.
            let given: Option<HashSet<i64>> = if ask.filtered_is_not_null.is_some() { Some(recording::lay(engine, ask.clone())?.times.into_iter().collect()) } else { None };
            ask.filtered_is_not_null = None;
            ask.using_index_values = Some(recording::moments(v.iter().copied()));
            let t = recording::lay(engine, ask)?;
            match given { Some(g) => { let keep: Vec<bool> = t.times.iter().map(|x| g.contains(x)).collect(); only(t, &keep) } None => t }
        }
    };
    if let Keep::Shown(k) = q.keep { let col = t.fields.get(&q.fields[k]).ok_or("a field that isn't in Rerun's table")?; let keep: Vec<bool> = (0..col.len()).map(|i| !col.is_null(i)).collect(); t = only(t, &keep); }
    // Both tables have to be about the same things.
    let (mine, asked): (BTreeSet<_>, BTreeSet<_>) = (t.fields.keys().collect(), q.fields.iter().collect());
    if mine != asked { return Err(format!("Rerun's table has other fields: {:?}", mine.symmetric_difference(&asked).take(3).collect::<Vec<_>>())); }
    let (mine, asked): (BTreeSet<_>, BTreeSet<_>) = (t.clocks.keys().collect(), q.others.iter().collect());
    if mine != asked { return Err(format!("Rerun's table has other clocks: {:?}", mine.symmetric_difference(&asked).take(3).collect::<Vec<_>>())); }
    Ok(t)
}

fn only(t: Laid, keep: &[bool]) -> Laid {
    let rows: Vec<usize> = (0..keep.len()).filter(|&i| keep[i]).collect();
    fn cut<K: Ord>(m: BTreeMap<K, Column>, rows: &[usize]) -> BTreeMap<K, Column> { m.into_iter().map(|(k, c)| (k, c.only(rows))).collect() }
    Laid { times: rows.iter().map(|i| t.times[*i]).collect(), clocks: cut(t.clocks, &rows), fields: cut(t.fields, &rows) }
}

fn bytes(t: &Laid, q: &Question, shared: Option<&[Vec<u32>]>) -> Res<Vec<u8>> {
    let mut out = (t.times.len() as u64).to_le_bytes().to_vec();
    out.extend(t.times.iter().flat_map(|x| x.to_le_bytes()));
    for c in &q.others {
        let (v, there) = recording::whole(&*t.clocks[c].whole()?)?;
        plain(&v.into_iter().zip(there).map(|(v, y)| y.then_some(v)).collect::<Int64Array>(), &mut out)?;
    }
    for (k, f) in q.fields.iter().enumerate() {
        let col = &t.fields[f];
        let hint = shared.map(|s| &s[k][..]).filter(|s| s.len() == col.len());
        let (picks, from) = once(col, hint);
        out.extend(picks.iter().flat_map(|x| x.to_le_bytes()));
        let mut one = vec![];
        plain(&*col.take(&from)?, &mut one)?;
        out.extend((one.len() as u64).to_le_bytes());
        out.extend(one);
    }
    Ok(out)
}

/// Which value each row shows, and a row that has each value. Rows only share one if `hint` says so and it's true.
fn once(col: &Column, hint: Option<&[u32]>) -> (Vec<u32>, Vec<u32>) {
    let mut first: BTreeMap<u32, u32> = BTreeMap::new();
    let mut picks = vec![NONE; col.len()];
    let mut alone = vec![];
    for i in 0..col.len() {
        if col.is_null(i) { continue; }
        let Some(h) = hint.map(|h| h[i]).filter(|h| *h != NONE) else { alone.push(i); continue };
        let j = *first.entry(h).or_insert(i as u32) as usize;
        if j == i || col.row(j) == col.row(i) { picks[i] = h; } else { alone.push(i); }
    }
    // Values are numbered from 0 with no gaps. If Slab's aren't, this won't be the same, and shouldn't be.
    let number: BTreeMap<u32, u32> = first.keys().enumerate().map(|(n, h)| (*h, n as u32)).collect();
    for p in &mut picks { if *p != NONE { *p = number[p]; } }
    let mut from: Vec<u32> = first.into_values().collect();
    for i in alone { picks[i] = from.len() as u32; from.push(i as u32); }
    (picks, from)
}

#[cfg(test)]
mod tests {
    use super::*;
    use arrow::datatypes::DataType;
    use std::sync::Arc;

    #[test]
    fn rows_share_a_value_only_if_it_is_the_same() {
        let col = Column::new(DataType::Int64, vec![Arc::new(Int64Array::from(vec![Some(5), None, Some(5), Some(6)]))]).unwrap();
        assert_eq!(once(&col, Some(&[1, NONE, 1, 0])), (vec![1, NONE, 1, 0], vec![3, 0]));
        assert_eq!(once(&col, Some(&[0, NONE, 0, 0])), (vec![0, NONE, 0, 1], vec![0, 3]));
        assert_eq!(once(&col, Some(&[0, NONE, 0, 2])), (vec![0, NONE, 0, 1], vec![0, 3]));
        assert_eq!(once(&col, None), (vec![0, NONE, 1, 2], vec![0, 2, 3]));
    }
}
