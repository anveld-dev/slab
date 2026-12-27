//! Rerun's own logging library, writing a flight log to a file.
use re_chunk::{ArrowArray as _, TimeColumn};
use re_log_types::TimeCell;
use re_sdk::{RecordingStream, RecordingStreamBuilder};
use re_types_core::{ComponentDescriptor, SerializedComponentBatch, SerializedComponentColumn};
use std::{sync::Arc, time::Instant};

pub struct Column { pub kind: u8, pub name: String, pub data: Vec<u8> }
pub struct Source { pub path: String, pub rows: usize, pub cols: Vec<Column> }

/// Reads a flight log as `bench prepare` writes it. The first column is the clock, in nanoseconds.
pub fn parse(b: &[u8]) -> Vec<Source> {
    assert_eq!(&b[..4], b"LOG2");
    let mut at = 8;
    let u32_at = |at: usize| u32::from_le_bytes(b[at..at + 4].try_into().unwrap()) as usize;
    let text = |at: &mut usize| { let n = u16::from_le_bytes(b[*at..*at + 2].try_into().unwrap()) as usize; let s = String::from_utf8(b[*at + 2..*at + 2 + n].to_vec()).unwrap(); *at += 2 + n; s };
    (0..u32_at(4)).map(|_| {
        let (n, rows) = (u32_at(at), u32_at(at + 4));
        at += 8;
        let path = text(&mut at);
        let mut cols: Vec<Column> = (0..n).map(|_| { let kind = b[at]; at += 1; Column { kind, name: text(&mut at), data: vec![] } }).collect();
        for c in &mut cols { let size = rows * width(c.kind); c.data = b[at..at + size].to_vec(); at += size; }
        Source { path, rows, cols }
    }).collect()
}

fn width(kind: u8) -> usize { match kind { 0 | 1 | 6 => 8, 2 | 3 | 7 => 4, 4 | 8 => 2, 5 | 9 | 10 => 1, _ => panic!("kind {kind}") } }

/// Some rows of a column as an Arrow array of the same type.
fn array(c: &Column, from: usize, to: usize) -> arrow::array::ArrayRef {
    use arrow::array::*;
    let w = width(c.kind);
    let b = &c.data[from * w..to * w];
    macro_rules! of { ($a:ident, $t:ty) => { Arc::new($a::from_iter_values(b.chunks_exact(w).map(|x| <$t>::from_le_bytes(x.try_into().unwrap())))) as ArrayRef } }
    match c.kind { 0 => of!(Int64Array, i64), 1 => of!(Float64Array, f64), 2 => of!(Float32Array, f32), 3 => of!(Int32Array, i32), 4 => of!(Int16Array, i16), 5 => of!(Int8Array, i8), 6 => of!(UInt64Array, u64), 7 => of!(UInt32Array, u32), 8 => of!(UInt16Array, u16), 9 => of!(UInt8Array, u8), _ => Arc::new(BooleanArray::from_iter(b.iter().map(|x| Some(*x != 0)))) }
}

fn number(c: &Column, i: usize) -> f64 {
    let w = width(c.kind);
    let b = &c.data[i * w..(i + 1) * w];
    macro_rules! of { ($t:ty) => { <$t>::from_le_bytes(b.try_into().unwrap()) as f64 } }
    match c.kind { 0 => of!(i64), 1 => of!(f64), 2 => of!(f32), 3 => of!(i32), 4 => of!(i16), 5 => of!(i8), 6 => of!(u64), 7 => of!(u32), 8 => of!(u16), _ => b[0] as f64 }
}

/// Processor time used by the whole program, and the most memory it has had.
pub fn used() -> (f64, f64) {
    let mut u: libc::rusage = unsafe { std::mem::zeroed() };
    unsafe { libc::getrusage(libc::RUSAGE_SELF, &mut u) };
    let s = |t: libc::timeval| t.tv_sec as f64 + t.tv_usec as f64 / 1e6;
    let peak = std::fs::read_to_string("/proc/self/status").unwrap().lines().find_map(|l| l.strip_prefix("VmHWM:").map(|x| x.trim().trim_end_matches(" kB").trim().parse::<f64>().unwrap() / 1e3)).unwrap();
    (s(u.ru_utime) + s(u.ru_stime), peak)
}

/// `how`: `fields` logs one row at a time with a component per field, `list` logs each row's numbers as one list of
/// 64-bit floats (`Scalars`, which their docs suggest for sensors), `columns` sends 1,000 rows at a time.
/// The log is repeated `repeats` times, an hour apart. `speed` paces it against its own clock, and 0 means flat out.
pub fn record(input: &str, out: &str, how: &str, repeats: usize, speed: f64) {
    let src = parse(&std::fs::read(input).unwrap());
    // Every row of every channel in the order it happened.
    let clock = |c: usize, i: usize| i64::from_le_bytes(src[c].cols[0].data[i * 8..i * 8 + 8].try_into().unwrap());
    let mut order: Vec<(i64, u32, u32)> = src.iter().enumerate().flat_map(|(c, s)| (0..s.rows).map(move |i| (c, i))).map(|(c, i)| (clock(c, i), c as u32, i as u32)).collect();
    order.sort();
    let (first, last) = (order[0].0, order[order.len() - 1].0);
    let paths: Vec<re_log_types::EntityPath> = src.iter().map(|s| s.path.as_str().into()).collect();
    let names: Vec<Vec<ComponentDescriptor>> = src.iter().map(|s| s.cols[1..].iter().map(|c| ComponentDescriptor::partial(&*c.name.replace('[', "_").replace(']', "").leak())).collect()).collect();
    let values: usize = src.iter().map(|s| s.rows * (s.cols.len() - 1)).sum::<usize>() * repeats;
    let (cpu0, mem0) = used();
    let begun = Instant::now();
    let rec: RecordingStream = RecordingStreamBuilder::new("bench").recording_id("bench").save(out).unwrap();
    rec.set_log_time_enabled(false);      // we don't add a clock of our own either
    let mut calls: Vec<u32> = vec![];
    let step: i64 = if speed > 0.0 { last - first + 1_000_000 } else { 3_600_000_000_000 };
    for r in 0..repeats {
        let shift = r as i64 * step;
        if how == "columns" {
            for (c, s) in src.iter().enumerate() {
                let mut a = 0;
                while a < s.rows {
                    let b = (a + 1000).min(s.rows);
                    let t = Instant::now();
                    let times: Vec<i64> = (a..b).map(|i| clock(c, i) + shift).collect();
                    let time = TimeColumn::new(None, re_log_types::Timeline::new_duration("t"), times.into());
                    let cols = s.cols[1..].iter().zip(&names[c]).map(|(x, d)| {
                        let v = array(x, a, b);
                        let field = Arc::new(arrow::datatypes::Field::new_list_field(v.data_type().clone(), true));
                        SerializedComponentColumn { list_array: arrow::array::ListArray::new(field, arrow::buffer::OffsetBuffer::from_repeated_length(1, b - a), v, None), descriptor: d.clone() }
                    });
                    rec.send_columns(paths[c].clone(), [time], cols).unwrap();
                    calls.push(t.elapsed().as_nanos() as u32);
                    a = b;
                }
            }
            continue;
        }
        for (when, c, i) in &order {
            let (c, i) = (*c as usize, *i as usize);
            if speed > 0.0 {
                let due = std::time::Duration::from_secs_f64((when - first + shift) as f64 / 1e9 / speed);
                if let Some(d) = due.checked_sub(begun.elapsed()) { if d.as_micros() > 500 { std::thread::sleep(d); } }
            }
            let t = Instant::now();
            rec.set_time("t", TimeCell::from_duration_nanos(when + shift));
            let s = &src[c];
            if how == "list" { rec.log(paths[c].clone(), &re_sdk_types::archetypes::Scalars::new(s.cols[1..].iter().map(|x| number(x, i)))).unwrap(); }
            else { rec.log_serialized_batches(paths[c].clone(), false, s.cols[1..].iter().zip(&names[c]).map(|(x, d)| SerializedComponentBatch { array: array(x, i, i + 1), descriptor: d.clone() })).unwrap(); }
            calls.push(t.elapsed().as_nanos() as u32);
        }
    }
    let handed = begun.elapsed().as_secs_f64();
    rec.flush_blocking().unwrap();
    rec.disconnect();
    let all = begun.elapsed().as_secs_f64();
    let (cpu, mem) = used();
    let rows = order.len() * repeats;
    calls.sort();
    println!("{how}\t{rows} rows\t{values} values\thanded over in {handed:.3} s\tall in {all:.3} s\t{:.0} rows/s\t{:.0} ns of processor time a row\tpeak {mem:.0} MB, {mem0:.0} before\t{:.1} MB on disk\ta call: half under {} ns, 99% under {}, worst {}",
        rows as f64 / all, (cpu - cpu0) * 1e9 / rows as f64, std::fs::metadata(out).unwrap().len() as f64 / 1e6, calls[calls.len() / 2], calls[calls.len() * 99 / 100], calls[calls.len() - 1]);
}
