//! One Arrow column in the plainest form there is, the same one that `slab dump`, `ask`, `table` and `clips` write.
//! It's written from the Arrow format alone, so it can judge what Slab says.
//!
//! Every column starts with its length in 8 bytes, then a byte per row that says if it's there. After that come
//! the lengths of texts and lists, 4 bytes each, then the values, then the columns inside it, in this same form.
use super::Res;
use arrow::array::{Array, ArrayRef, AsArray as _, BinaryArray, FixedSizeListArray, GenericListArray, LargeBinaryArray, OffsetSizeTrait, StructArray, UInt32Array, UnionArray};
use arrow::compute::{cast, concat, take};
use arrow::datatypes::{DataType, IntervalUnit, UnionMode};

/// Adds a column to `out`. It fails for the few types that Rerun has no way to store.
pub fn plain(a: &dyn Array, out: &mut Vec<u8>) -> Res<()> {
    use DataType as T;
    let n = a.len();
    match a.data_type() {
        // Types we keep as something simpler, with a note of what they were.
        T::Dictionary(..) => { let d = a.as_any_dictionary(); return plain(&*take(d.values(), d.keys(), None).map_err(|e| e.to_string())?, out) }
        T::Utf8View => return plain(&*cast(a, &T::LargeUtf8).map_err(|e| e.to_string())?, out),
        T::BinaryView => return plain(&*cast(a, &T::LargeBinary).map_err(|e| e.to_string())?, out),
        T::Union(_, mode) => return union(a.as_union(), *mode, out),
        T::Null => { count(n, out); out.resize(out.len() + 2 * n, 0); return Ok(()) }
        _ => {}
    }
    count(n, out);
    out.extend((0..n).map(|i| a.is_valid(i) as u8));
    match a.data_type() {
        T::Struct(f) if f.is_empty() => out.resize(out.len() + n, 0),
        T::FixedSizeList(_, 0) => out.resize(out.len() + n, 0),
        T::Struct(_) => { let s: &StructArray = a.as_struct(); for c in s.columns() { plain(c, out)?; } }
        T::FixedSizeList(_, w) => { let l: &FixedSizeListArray = a.as_fixed_size_list(); plain(&*l.values().slice(0, n * *w as usize), out)?; }
        T::List(f) => {
            // Lists of bytes that can't be null are what Rerun has always used for blobs.
            let blob = f.data_type() == &T::UInt8 && f.name() == "item" && f.metadata().is_empty() && a.as_list::<i32>().values().null_count() == 0;
            list(a.as_list::<i32>(), blob, out)?;
        }
        T::LargeList(_) => list(a.as_list::<i64>(), false, out)?,
        T::Map(..) => {
            let m = a.as_map();
            let entries: ArrayRef = std::sync::Arc::new(m.entries().clone());
            rows(m.value_offsets(), a, &entries, false, out)?;
        }
        T::Utf8 | T::Binary => {
            let b: BinaryArray = if a.data_type() == &T::Utf8 { a.as_string::<i32>().clone().into() } else { a.as_binary::<i32>().clone() };
            bytes(b.value_offsets(), b.value_data(), a, out);
        }
        T::LargeUtf8 | T::LargeBinary => {
            let b: LargeBinaryArray = if a.data_type() == &T::LargeUtf8 { a.as_string::<i64>().clone().into() } else { a.as_binary::<i64>().clone() };
            bytes(b.value_offsets(), b.value_data(), a, out);
        }
        T::Boolean => { let b = a.as_boolean(); out.extend((0..n).map(|i| (b.is_valid(i) && b.value(i)) as u8)); }
        // These have no closer match, so we keep their bytes: as many columns of bytes as they're wide, and nulls as they are.
        T::FixedSizeBinary(w) => wide(a, *w as usize, out),
        T::Decimal32(..) | T::Interval(IntervalUnit::YearMonth) => wide(a, 4, out),
        T::Decimal64(..) | T::Interval(IntervalUnit::DayTime) => wide(a, 8, out),
        T::Decimal128(..) | T::Interval(IntervalUnit::MonthDayNano) => wide(a, 16, out),
        T::Decimal256(..) => wide(a, 32, out),
        t => {
            let w = t.primitive_width().ok_or_else(|| format!("can't write down a column of {t}"))?;
            let at = out.len();
            out.extend_from_slice(fixed(a, w));
            for i in 0..n { if a.is_null(i) { out[at + i * w..at + (i + 1) * w].fill(0); } }
        }
    }
    Ok(())
}

fn count(n: usize, out: &mut Vec<u8>) { out.extend_from_slice(&(n as u64).to_le_bytes()); }

fn length(n: usize, out: &mut Vec<u8>) -> Res<()> { out.extend_from_slice(&u32::try_from(n).map_err(|_| "a row of 4 GB or more")?.to_le_bytes()); Ok(()) }

/// The bytes of values that all have the same width.
fn fixed<'a>(a: &'a dyn Array, w: usize) -> &'a [u8] {
    let d = a.to_data();
    let from = d.offset() * w;
    let b = &d.buffers()[0].as_slice()[from..from + a.len() * w];
    // The array holds on to the buffer, so it lives as long as the array does. `to_data` only shares it.
    unsafe { std::slice::from_raw_parts(b.as_ptr(), b.len()) }
}

fn wide(a: &dyn Array, w: usize, out: &mut Vec<u8>) {
    let n = a.len() * w;
    count(n, out);
    out.resize(out.len() + n, 1);
    out.extend_from_slice(fixed(a, w));
}

/// Lengths, then the bytes of the rows that are there. A null row can have bytes in Arrow, and they don't count.
fn bytes<O: OffsetSizeTrait>(ends: &[O], data: &[u8], a: &dyn Array, out: &mut Vec<u8>) {
    let span = |i: usize| if a.is_valid(i) { ends[i].as_usize()..ends[i + 1].as_usize() } else { 0..0 };
    for i in 0..a.len() { out.extend_from_slice(&(span(i).len() as u32).to_le_bytes()); }
    for i in 0..a.len() { out.extend_from_slice(&data[span(i)]); }
}

fn list<O: OffsetSizeTrait>(l: &GenericListArray<O>, blob: bool, out: &mut Vec<u8>) -> Res<()> { rows(l.value_offsets(), l, l.values(), blob, out) }

fn rows<O: OffsetSizeTrait>(ends: &[O], a: &dyn Array, kid: &ArrayRef, blob: bool, out: &mut Vec<u8>) -> Res<()> {
    let n = a.len();
    let len = |i: usize| if a.is_valid(i) { (ends[i + 1] - ends[i]).as_usize() } else { 0 };
    for i in 0..n { length(len(i), out)?; }
    let first = ends[0].as_usize();
    let kid = if a.null_count() == 0 {
        kid.slice(first, ends[n].as_usize() - first)
    } else {
        // Leave out whatever lies behind null rows.
        let some: Vec<ArrayRef> = (0..n).filter(|&i| len(i) > 0).map(|i| kid.slice(ends[i].as_usize(), len(i))).collect();
        let some: Vec<&dyn Array> = some.iter().map(|x| &**x).collect();
        if some.is_empty() { kid.slice(0, 0) } else { concat(&some).map_err(|e| e.to_string())? }
    };
    if blob { out.extend_from_slice(fixed(&*kid, 1)); Ok(()) } else { plain(&*kid, out) }
}

/// Which type each row has, counted from 0, then one column per type with only its own rows.
fn union(u: &UnionArray, mode: UnionMode, out: &mut Vec<u8>) -> Res<()> {
    let DataType::Union(fields, _) = u.data_type() else { unreachable!() };
    let n = u.len();
    count(n, out);
    out.resize(out.len() + n, 1);
    let codes: Vec<i8> = fields.iter().map(|(c, _)| c).collect();
    let mut which = Vec::with_capacity(n);
    for c in u.type_ids().iter() { which.push(codes.iter().position(|x| x == c).ok_or("a union with a type it doesn't list")? as u8); }
    out.extend_from_slice(&which);
    for (k, c) in codes.iter().enumerate() {
        let at = |i: usize| match mode { UnionMode::Dense => u.offsets().unwrap()[i] as u32, UnionMode::Sparse => i as u32 };
        let mine = UInt32Array::from_iter_values((0..n).filter(|&i| which[i] == k as u8).map(at));
        plain(&*take(&**u.child(*c), &mine, None).map_err(|e| e.to_string())?, out)?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use arrow::array::{Int32Array, ListArray, StringArray};

    fn of(a: &dyn Array) -> Vec<u8> { let mut o = vec![]; plain(a, &mut o).unwrap(); o }

    #[test]
    fn a_slice_is_the_same_as_its_own_rows() {
        let whole = StringArray::from(vec![Some("no"), Some("ab"), None, Some("c")]);
        assert_eq!(of(&whole.slice(1, 3)), of(&StringArray::from(vec![Some("ab"), None, Some("c")])));
        let l = ListArray::from_iter_primitive::<arrow::datatypes::Int32Type, _, _>(vec![Some(vec![Some(9)]), Some(vec![Some(1), None]), None]);
        assert_eq!(of(&l.slice(1, 2)), of(&ListArray::from_iter_primitive::<arrow::datatypes::Int32Type, _, _>(vec![Some(vec![Some(1), None]), None])));
    }

    #[test]
    fn nulls_are_zeros() {
        let a = Int32Array::from(vec![Some(7), None]);
        assert_eq!(of(&a), [&[2, 0, 0, 0, 0, 0, 0, 0, 1, 0, 7, 0, 0, 0][..], &[0; 4]].concat());
    }
}
