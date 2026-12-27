//! `rerun-native awkward`: one recording over two files, with everything that makes Rerun's rules hard to follow.
//! Rows at the same moment, times out of order, partial updates, nulls, empty lists, values with no clock that hide
//! others, clears with and without a clock, and data that's on only one of the two clocks.
//!
//! Clears that reach the paths below are left out. Rerun's dataframe engine blanks the moment of the clear but not
//! always what follows, so it can't be the judge of those.
use super::{Res, random::Random, say};
use arrow::array::{ArrayRef, BooleanArray, Float64Builder, Int64Array, ListBuilder, StringArray, StringBuilder};
use re_chunk::{Chunk, ChunkComponents, ChunkId, RowId, TimeColumn, TimelineName};
use re_log_types::TimeCell;
use re_sdk::{AsComponents, RecordingStream, RecordingStreamBuilder};
use re_sdk_types::{AnyValues, ComponentDescriptor, archetypes::{Clear, Points3D, Scalars, TextLog, Transform3D}, components::Color};
use std::sync::Arc;

pub fn write(seed: &str, outs: &[String]) -> Res<()> {
    let seed: u64 = seed.parse().map_err(say(seed))?;
    let mut r = Random::new(seed);
    let recs = outs.iter().map(|o| RecordingStreamBuilder::new("awkward").recording_id(format!("run-{seed}")).save(o).map_err(say(o))).collect::<Res<Vec<_>>>()?;
    for rec in &recs { rec.set_log_time_enabled(false); rec.set_log_tick_enabled(false); }
    for step in 0..700 {
        let rec = &recs[r.below(recs.len())];
        when(rec, &mut r);
        one(rec, &mut r).map_err(say("logging"))?;
        // Every other recording has clears without a clock.
        if seed % 2 == 1 && [150, 330, 580].contains(&step) { still(rec, r.of(&["arm/hand", "joint", "note", "joint/2"]), &Clear::flat())?; }
        if [200, 450, 600].contains(&step) {
            still(rec, "joint/2", &Scalars::new([step as f64]))?;
            still(rec, "arm", &Points3D::update_fields().with_labels([format!("fixed {step}")]))?;
        }
        if step % 90 == 0 { rec.flush_blocking().map_err(say("logging"))?; }
    }
    for rec in &recs { rec.send_chunk(holes(&mut r)?); rec.flush_blocking().map_err(say("logging"))?; rec.disconnect(); }
    Ok(())
}

fn still(rec: &RecordingStream, path: &str, what: &dyn AsComponents) -> Res<()> { rec.log_static(path, what).map_err(say(path)) }

/// Both clocks, or only one of them. Many rows get the same moment.
fn when(rec: &RecordingStream, r: &mut Random) {
    rec.reset_time();
    let k = r.below(5);
    if k != 0 { rec.set_time("frame", TimeCell::from_sequence(r.between(-5, 40))); }
    if k != 1 { rec.set_time("clock", TimeCell::from_duration_nanos(r.between(0, 60) * 100_000_000)); }
}

fn one(rec: &RecordingStream, r: &mut Random) -> re_sdk::RecordingStreamResult<()> {
    let n = r.below(4);
    let points = |r: &mut Random| -> Vec<[f32; 3]> { (0..n).map(|_| [r.unit() as f32, r.unit() as f32, r.unit() as f32]).collect() };
    match r.below(9) {
        0 => { let p = points(r); let c: Vec<Color> = p.iter().map(|_| Color::from_rgb(r.below(255) as u8, r.below(255) as u8, r.below(255) as u8)).collect(); rec.log("arm", &Points3D::new(p).with_colors(c)) }
        1 => rec.log("arm", &Points3D::update_fields().with_radii((0..n).map(|_| r.unit() as f32).collect::<Vec<_>>())),
        2 => rec.log("arm", &Transform3D::new().with_translation([r.unit() as f32, r.unit() as f32, r.unit() as f32])),
        3 => { let path = format!("joint/{}", r.below(3)); rec.log(path, &Scalars::new((0..1 + n).map(|_| r.unit()).collect::<Vec<_>>())) }
        4 => { let long = "x".repeat(40); let text = r.of(&["", "ok", "über", &long]).to_owned(); rec.log("note", &TextLog::new(text).with_level(r.of(&["INFO", "WARN"]))) }
        5 => {
            let count: ArrayRef = Arc::new(Int64Array::from(vec![r.between(-9, 9)]));
            let flag: ArrayRef = Arc::new(BooleanArray::from(vec![n % 2 == 1]));
            let tag: ArrayRef = Arc::new(StringArray::from_iter_values((0..n).map(|i| i.to_string())));
            rec.log("note", &AnyValues::default().with_component_from_data("count", count).with_component_from_data("flag", flag).with_component_from_data("tag", tag))
        }
        6 => rec.log(r.of(&["arm", "arm/hand", "note", "joint/1", "/"]), &Clear::flat()),
        7 => {
            let m = 1 + r.below(20);
            let path = format!("joint/{}", r.below(3));
            let times: Vec<i64> = (0..m).map(|_| r.between(-5, 40)).collect();
            let values = Scalars::new((0..m).map(|_| r.unit()).collect::<Vec<_>>()).columns_of_unit_batches()?;
            rec.send_columns(path, [TimeColumn::new_sequence("frame", times)], values)
        }
        _ => rec.log(r.of(&["arm/hand", "arm/hand/finger"]), &Scalars::new([r.unit()])),
    }
}

/// A table with nulls in it, with its rows in the order they were made.
fn holes(r: &mut Random) -> Res<Chunk> {
    let n = 30;
    let times: Vec<i64> = (0..n).map(|_| r.between(-5, 40)).collect();
    let (mut values, mut names) = (ListBuilder::new(Float64Builder::new()), ListBuilder::new(StringBuilder::new()));
    for _ in 0..n {
        let there = !r.chance(0.4);
        if there { let x = r.unit(); for _ in 0..r.below(3) { values.values().append_value(x); } }
        values.append(there);
        let there = !r.chance(0.4);
        if there { names.values().append_value(r.of(&["a", "", "ccc"])); }
        names.append(there);
    }
    let components: ChunkComponents = [(ComponentDescriptor::partial("value"), values.finish()), (ComponentDescriptor::partial("name"), names.finish())].into_iter().collect();
    let clock = (TimelineName::try_new("frame").map_err(say("frame"))?, TimeColumn::new_sequence("frame", times));
    let ids: Vec<RowId> = (0..n).map(|_| RowId::new()).collect();
    Chunk::from_native_row_ids(ChunkId::new(), "holes".into(), None, &ids, [clock].into_iter().collect(), components).map_err(say("holes"))
}
