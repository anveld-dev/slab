// Same rows as src/live.blood, written with the official MCAP library.
use std::{fs, io::{BufWriter, Write}, time::Instant, collections::BTreeMap};
const CH: u64 = 100; const START: u64 = 1_798_000_000_000_000_000; const STEP: u64 = 1_000_000;
fn mix(x: u64) -> u64 { let mut z = x.wrapping_add(0x9E3779B97F4A7C15); z = (z ^ (z >> 30)).wrapping_mul(0xBF58476D1CE4E5B9); z = (z ^ (z >> 27)).wrapping_mul(0x94D049BB133111EB); z ^ (z >> 31) }
// Every 50th pair of rows shares a timestamp.
fn time_of(c: u64, i: u64) -> u64 { let i = if i % 50 == 1 { i - 1 } else { i }; START + i * STEP + mix(c * 0x1_0000_0000 + i) % 900_000 }
fn load(p: &str) -> (Vec<Vec<u8>>, u64) {
    let b = fs::read(p).unwrap(); let u = |a: usize| u32::from_le_bytes(b[a..a + 4].try_into().unwrap()) as usize;
    let text = |a: usize| a + 2 + u16::from_le_bytes(b[a..a + 2].try_into().unwrap()) as usize;
    let (mut at, mut best) = (8, (vec![], 0u64));
    for _ in 0..u(4) { let (cols, rows) = (u(at), u(at + 4)); at = text(at + 8); let mut k = vec![]; for _ in 0..cols { k.push(b[at]); at = text(at + 1) } let mut f = vec![];
        for q in &k { let w = match q { 0 | 1 | 6 => 8, 2 | 3 | 7 => 4, 4 | 8 => 2, _ => 1 }; if *q == 2 { f.push(b[at..at + rows * w].to_vec()) } at += rows * w }
        if f.len() >= 6 && rows as u64 > best.1 { f.truncate(6); best = (f, rows as u64) } }
    best
}
fn row(g: &(Vec<Vec<u8>>, u64), c: u64, i: u64, o: &mut Vec<u8>) {
    o.clear(); let at = ((i + c * 997) % g.1) as usize * 4;
    for k in 0..6 { o.extend_from_slice(&g.0[k][at..at + 4]) }
    o.extend_from_slice(&((mix(c * 7 + i / 50) % 10000) as f64 / 100.0).to_le_bytes());
    o.extend_from_slice(&((mix(c * 11 + i / 400) % 2000) as f64 / 10.0).to_le_bytes());
    o.extend_from_slice(&i.to_le_bytes()); o.extend_from_slice(&((i / 5000) % 4).to_le_bytes());
}
fn delay(c: u64, i: u64) -> u64 { let h = mix(c * 0x1_0000_0000 + i + 77); if h % 100 != 0 { 0 } else { [137, 900, 1999][((h >> 32) % 3) as usize] } }
// The same messages, attachments and metadata again, with nothing packed: what `slab mcap-export` writes.
fn copy(from: &str, to: &str) {
    let f = fs::File::open(from).unwrap(); let m = unsafe { memmap(&f) }; let t = Instant::now(); let mut n = 0u64;
    let mut w = mcap::WriteOptions::new().compression(None).create(BufWriter::with_capacity(1 << 20, fs::File::create(to).unwrap())).unwrap();
    for x in mcap::MessageStream::new(m).unwrap() { w.write(&x.unwrap()).unwrap(); n += 1 }
    let s = mcap::Summary::read(m).unwrap().unwrap_or_default();
    for x in &s.attachment_indexes { w.attach(&mcap::read::attachment(m, x).unwrap()).unwrap() }
    for x in &s.metadata_indexes { w.write_metadata(&mcap::read::metadata(m, x).unwrap()).unwrap() }
    w.finish().unwrap(); w.into_inner().flush().unwrap();
    println!("copy: {n} messages, {} bytes, {:.3} s", fs::metadata(to).unwrap().len(), t.elapsed().as_secs_f64());
}
fn main() {
    let a: Vec<String> = std::env::args().collect();
    if a[1] == "copy" { copy(&a[2], &a[3]); return }
    let g = load(&a[2]);
    match a[1].as_str() {
        "write" => { // LOG OUT SECONDS zstd|zstd-noindex|lz4
            let n: u64 = a[4].parse::<u64>().unwrap() * 1000;
            // "zstd-noindex" leaves out the optional per-message index.
            let comp = if a[5] == "lz4" { mcap::Compression::Lz4 } else { mcap::Compression::Zstd };
            let mut w = mcap::WriteOptions::new().compression(Some(comp)).compression_threads(0).emit_message_indexes(a[5] != "zstd-noindex").create(BufWriter::new(fs::File::create(&a[3]).unwrap())).unwrap();
            let sid = w.add_schema("row", "raw", b"6f32 2f64 2i64").unwrap();
            let ids: Vec<u16> = (0..CH).map(|c| w.add_channel(sid, &format!("/c{c}"), "raw", &BTreeMap::new()).unwrap()).collect();
            let (mut buf, t, mut gen_only) = (vec![], Instant::now(), 0u64);
            for i in 0..n + 1999 { for c in 0..CH { for d in [0u64, 137, 900, 1999] { if i >= d && i - d < n && delay(c, i - d) == d {
                row(&g, c, i - d, &mut buf); gen_only += buf[0] as u64; let t = time_of(c, i - d);
                w.write_to_known_channel(&mcap::records::MessageHeader { channel_id: ids[c as usize], sequence: (i - d) as u32, log_time: t, publish_time: t }, &buf).unwrap(); } } } }
            w.finish().unwrap(); let mut f = w.into_inner(); f.flush().unwrap();
            let el = t.elapsed().as_secs_f64(); let size = fs::metadata(&a[3]).unwrap().len();
            let t = Instant::now(); for i in 0..n { for c in 0..CH { row(&g, c, i, &mut buf); gen_only += buf[0] as u64 } }
            let base = t.elapsed().as_secs_f64();
            println!("{} write: {:.2} s total, about {:.2} s of it making rows, {:.1} M values/s net, {} bytes ({})", a[5], el, base, (n * CH * 10) as f64 / 1e6 / (el - base), size, gen_only % 2);
        }
        "query" => { // LOG FILE
            let f = fs::File::open(&a[3]).unwrap(); let m = unsafe { memmap(&f) };
            let s = mcap::Summary::read(m).unwrap().unwrap(); let top = s.stats.as_ref().unwrap().message_count / CH;
            let (mut lat, mut seed, mut read, mut bad) = (vec![], 4242u64, 0u64, 0u64);
            for _ in 0..60 { seed = mix(seed); let c = seed % CH; let from = mix(seed) % (top - 10000 + 1); let (lo, hi) = (START + from * STEP, START + (from + 10000) * STEP);
                let id = s.channels.iter().find(|(_, x)| x.topic == format!("/c{c}")).map(|(i, _)| *i).unwrap();
                let t = Instant::now(); let mut out: Vec<(u64, f32)> = Vec::with_capacity(10000); let k = ((seed >> 32) % 6) as usize * 4;
                for x in &s.chunk_indexes { if x.message_end_time < lo || x.message_start_time >= hi { continue } read += x.compressed_size;
                    for r in s.stream_chunk(m, x).unwrap() { let r = r.unwrap(); if r.channel.id == id && r.log_time >= lo && r.log_time < hi { out.push((r.log_time, f32::from_le_bytes(r.data[k..k + 4].try_into().unwrap()))) } } }
                out.sort_by_key(|x| x.0); lat.push(t.elapsed().as_micros()); if out.len() != 10000 { bad += 1 } }
            lat.sort(); println!("{} query: half under {} us, 99% under {} us, worst {} us, {} MB read each, {} incomplete", a[3], lat[30], lat[59], lat[59], read / 60 / 1_000_000, bad);
        }
        _ => { // recover: LOG FILE
            let f = fs::File::open(&a[3]).unwrap(); let m = unsafe { memmap(&f) }; let t = Instant::now(); let mut n = 0u64;
            let r = mcap::MessageStream::new_with_options(m, enumset::EnumSet::from(mcap::read::Options::IgnoreEndMagic)).unwrap();
            let mut err = String::new(); for x in r { match x { Ok(_) => n += 1, Err(e) => { err = e.to_string(); break } } }
            println!("recover: {n} messages in {:.0} ms, ended with: {err}", t.elapsed().as_secs_f64() * 1e3);
        }
    }
}
unsafe fn memmap(f: &fs::File) -> &'static [u8] { let m = memmap2::Mmap::map(f).unwrap(); let s = std::slice::from_raw_parts(m.as_ptr(), m.len()); std::mem::forget(m); s }
